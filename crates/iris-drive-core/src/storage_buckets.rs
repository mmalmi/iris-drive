//! Local storage bucket configuration and live deduplicated usage reporting.
//!
//! Persists optional user-configured bucket limits in `<config_dir>/buckets.toml`
//! (kept separate from `config.toml` so existing installs and older binaries
//! remain unaffected).

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::path::Path;

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use crate::config_lock::ConfigMutationLock;
use crate::daemon::embedded_hashtree_state_root_in;
use crate::device_storage::disk;
use crate::friend_backup::FriendBackupConfig;
use crate::friend_backup::storage::FriendBackupStore;

pub const BUCKETS_FILE: &str = "buckets.toml";
pub const DEFAULT_CACHE_BUCKET_MAX_BYTES: u64 = 1_000_000_000;
pub const MIN_CACHE_BUCKET_MAX_BYTES: u64 = 100_000_000;
pub const MAX_CUSTOM_BUCKETS: usize = 32;
pub const DEFAULT_STORE_ID: &str = "default";
const MAX_BUCKETS_CONFIG_BYTES: u64 = 64 * 1024;
const BUILTIN_BUCKET_NAMES: [&str; 3] = ["own", "cache", "friend-backups"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageBucketRole {
    Cache,
    Own,
    Hosted,
}

impl StorageBucketRole {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cache => "cache",
            Self::Own => "own",
            Self::Hosted => "hosted",
        }
    }

    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "cache" => Ok(Self::Cache),
            "own" => Ok(Self::Own),
            "hosted" => Ok(Self::Hosted),
            other => bail!("unsupported bucket role `{other}` (expected cache, own, or hosted)"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageReadScope {
    Private,
    Allowed,
    Public,
}

impl StorageReadScope {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Private => "private",
            Self::Allowed => "allowed",
            Self::Public => "public",
        }
    }

    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "private" => Ok(Self::Private),
            "allowed" => Ok(Self::Allowed),
            "public" => Ok(Self::Public),
            other => {
                bail!(
                    "unsupported bucket read scope `{other}` (expected private, allowed, or public)"
                )
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomStorageBucket {
    pub name: String,
    pub role: StorageBucketRole,
    pub max_bytes: u64,
    #[serde(default = "default_read_scope")]
    pub read_scope: StorageReadScope,
    #[serde(default = "default_store_id")]
    pub store_id: String,
}

fn default_read_scope() -> StorageReadScope {
    StorageReadScope::Private
}

fn default_store_id() -> String {
    DEFAULT_STORE_ID.to_owned()
}

fn default_cache_max_bytes() -> u64 {
    DEFAULT_CACHE_BUCKET_MAX_BYTES
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StorageBucketsConfig {
    #[serde(default = "default_cache_max_bytes")]
    pub cache_max_bytes: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buckets: Vec<CustomStorageBucket>,
}

impl Default for StorageBucketsConfig {
    fn default() -> Self {
        Self {
            cache_max_bytes: DEFAULT_CACHE_BUCKET_MAX_BYTES,
            buckets: Vec::new(),
        }
    }
}

impl StorageBucketsConfig {
    pub fn load(config_dir: &Path) -> Result<Self> {
        let path = config_dir.join(BUCKETS_FILE);
        let file = match std::fs::File::open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => return Err(error).with_context(|| format!("opening {}", path.display())),
        };
        let mut contents = String::new();
        file.take(MAX_BUCKETS_CONFIG_BYTES + 1)
            .read_to_string(&mut contents)?;
        ensure!(
            contents.len() as u64 <= MAX_BUCKETS_CONFIG_BYTES,
            "bucket settings file is too large"
        );
        let mut config: Self =
            toml::from_str(&contents).context("reading storage bucket config")?;
        config.normalize()?;
        config.validate()?;
        Ok(config)
    }

    /// Rounded embedded `htree` cache size in whole gigabytes (at least 1 GB).
    #[must_use]
    pub fn embedded_storage_max_size_gb(&self) -> u64 {
        self.cache_max_bytes.div_ceil(1_000_000_000).max(1)
    }

    fn normalize(&mut self) -> Result<()> {
        for bucket in &mut self.buckets {
            bucket.name = normalize_identifier(&bucket.name, "bucket name")?;
            bucket.store_id = if bucket.store_id.trim().is_empty() {
                DEFAULT_STORE_ID.to_owned()
            } else {
                normalize_identifier(&bucket.store_id, "store id")?
            };
        }
        self.buckets
            .sort_by(|left, right| left.name.cmp(&right.name));
        Ok(())
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            self.cache_max_bytes >= MIN_CACHE_BUCKET_MAX_BYTES,
            "cache bucket limit must be at least 100 MB"
        );
        ensure!(
            self.buckets.len() <= MAX_CUSTOM_BUCKETS,
            "at most {MAX_CUSTOM_BUCKETS} custom buckets are supported"
        );
        let mut seen = BTreeSet::new();
        for bucket in &self.buckets {
            ensure!(
                !BUILTIN_BUCKET_NAMES.contains(&bucket.name.as_str()),
                "bucket `{}` is built-in and cannot be redefined",
                bucket.name
            );
            ensure!(
                seen.insert(bucket.name.clone()),
                "duplicate bucket `{}`",
                bucket.name
            );
            if bucket.role != StorageBucketRole::Own {
                ensure!(
                    bucket.max_bytes > 0,
                    "bucket `{}` requires a positive size limit",
                    bucket.name
                );
            }
        }
        Ok(())
    }

    fn save_locked(&self, config_dir: &Path) -> Result<()> {
        std::fs::create_dir_all(config_dir)?;
        let encoded = toml::to_string_pretty(self).context("encoding storage bucket config")?;
        let mut file = tempfile::NamedTempFile::new_in(config_dir)?;
        file.write_all(encoded.as_bytes())?;
        file.as_file().sync_all()?;
        file.persist(config_dir.join(BUCKETS_FILE))
            .map_err(|error| error.error)
            .context("writing storage bucket config")?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageBucketEntry {
    pub name: String,
    pub label: String,
    pub role: StorageBucketRole,
    pub read_scope: StorageReadScope,
    pub store_id: String,
    pub max_bytes: u64,
    pub logical_bytes: u64,
    pub physical_bytes: u64,
    pub builtin: bool,
    pub editable: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StorageBucketsOverview {
    pub cache_max_bytes: u64,
    pub total_logical_bytes: u64,
    pub total_physical_bytes: u64,
    pub dedup_saved_bytes: u64,
    pub buckets: Vec<StorageBucketEntry>,
}

pub fn set_cache_bucket_size(config_dir: &Path, max_bytes: u64) -> Result<StorageBucketsConfig> {
    let _lock = ConfigMutationLock::acquire_blocking(config_dir)?;
    let mut config = StorageBucketsConfig::load(config_dir)?;
    config.cache_max_bytes = max_bytes;
    config.validate()?;
    config.save_locked(config_dir)?;
    Ok(config)
}

pub fn upsert_custom_bucket(
    config_dir: &Path,
    bucket: &CustomStorageBucket,
) -> Result<StorageBucketsConfig> {
    let _lock = ConfigMutationLock::acquire_blocking(config_dir)?;
    let mut config = StorageBucketsConfig::load(config_dir)?;
    let normalized = CustomStorageBucket {
        name: normalize_identifier(&bucket.name, "bucket name")?,
        role: bucket.role,
        max_bytes: bucket.max_bytes,
        read_scope: bucket.read_scope,
        store_id: if bucket.store_id.trim().is_empty() {
            DEFAULT_STORE_ID.to_owned()
        } else {
            normalize_identifier(&bucket.store_id, "store id")?
        },
    };
    if let Some(existing) = config
        .buckets
        .iter_mut()
        .find(|entry| entry.name == normalized.name)
    {
        *existing = normalized;
    } else {
        config.buckets.push(normalized);
    }
    config.normalize()?;
    config.validate()?;
    config.save_locked(config_dir)?;
    Ok(config)
}

pub fn remove_custom_bucket(config_dir: &Path, name: &str) -> Result<StorageBucketsConfig> {
    let normalized = normalize_identifier(name, "bucket name")?;
    ensure!(
        !BUILTIN_BUCKET_NAMES.contains(&normalized.as_str()),
        "bucket `{normalized}` is built-in and cannot be removed"
    );
    let _lock = ConfigMutationLock::acquire_blocking(config_dir)?;
    let mut config = StorageBucketsConfig::load(config_dir)?;
    let before = config.buckets.len();
    config.buckets.retain(|entry| entry.name != normalized);
    ensure!(
        config.buckets.len() < before,
        "bucket `{normalized}` does not exist"
    );
    config.save_locked(config_dir)?;
    Ok(config)
}

pub fn storage_buckets_overview(
    config_dir: &Path,
    visible_drive_bytes: u64,
) -> Result<StorageBucketsOverview> {
    let config = StorageBucketsConfig::load(config_dir)?;
    let own_physical = disk::stored_bytes(&config_dir.join("blocks"));
    let own_logical = visible_drive_bytes.max(own_physical);

    let embedded_data_dir = embedded_hashtree_state_root_in(config_dir).join("data");
    let cache_physical = dir_tree_bytes(&embedded_data_dir);

    let friend_cfg = FriendBackupConfig::load(config_dir).unwrap_or_default();
    let friend_dir = config_dir.join("friend-backups");
    let (friend_logical, friend_physical) = if friend_dir.exists() {
        let store = FriendBackupStore::open(&friend_dir)?;
        let logical: u64 = store.all_usage_bytes()?.values().copied().sum();
        let (_, physical_v2) = store.physical_blocks_stats()?;
        let physical = if physical_v2 > 0 {
            physical_v2
        } else {
            logical
        };
        (logical, physical)
    } else {
        (0, 0)
    };
    let friend_saved = friend_logical.saturating_sub(friend_physical);
    let friend_detail = if friend_saved > 0 {
        format!(
            "{} friend(s) · deduplicated store saves {} bytes on disk",
            friend_cfg.friends.len(),
            friend_saved
        )
    } else if friend_cfg.friends.is_empty() {
        "Shared deduplicated ciphertext store for trusted friends".to_owned()
    } else {
        format!(
            "{} friend(s) sharing one deduplicated ciphertext store",
            friend_cfg.friends.len()
        )
    };

    let mut buckets = vec![
        StorageBucketEntry {
            name: "own".to_owned(),
            label: "My Drive".to_owned(),
            role: StorageBucketRole::Own,
            read_scope: StorageReadScope::Private,
            store_id: "drive-blocks".to_owned(),
            max_bytes: 0,
            logical_bytes: own_logical,
            physical_bytes: own_physical,
            builtin: true,
            editable: false,
            detail: "Pinned Drive blocks protected from cache eviction".to_owned(),
        },
        StorageBucketEntry {
            name: "cache".to_owned(),
            label: "Hashtree cache".to_owned(),
            role: StorageBucketRole::Cache,
            read_scope: StorageReadScope::Private,
            store_id: DEFAULT_STORE_ID.to_owned(),
            max_bytes: config.cache_max_bytes,
            logical_bytes: cache_physical,
            physical_bytes: cache_physical,
            builtin: true,
            editable: true,
            detail: format!(
                "Embedded htree cache cap ({} GB applied on daemon reload)",
                config.embedded_storage_max_size_gb()
            ),
        },
        StorageBucketEntry {
            name: "friend-backups".to_owned(),
            label: "Friend backups".to_owned(),
            role: StorageBucketRole::Hosted,
            read_scope: StorageReadScope::Allowed,
            store_id: "friend-backups".to_owned(),
            max_bytes: friend_cfg.capacity_bytes,
            logical_bytes: friend_logical,
            physical_bytes: friend_physical,
            builtin: true,
            editable: false,
            detail: friend_detail,
        },
    ];

    for custom in &config.buckets {
        buckets.push(StorageBucketEntry {
            name: custom.name.clone(),
            label: custom.name.clone(),
            role: custom.role,
            read_scope: custom.read_scope,
            store_id: custom.store_id.clone(),
            max_bytes: custom.max_bytes,
            logical_bytes: 0,
            physical_bytes: 0,
            builtin: false,
            editable: true,
            detail: format!(
                "Custom {} bucket on store `{}` ({} read scope)",
                custom.role.as_str(),
                custom.store_id,
                custom.read_scope.as_str()
            ),
        });
    }

    let total_logical_bytes = own_logical
        .saturating_add(cache_physical)
        .saturating_add(friend_logical);
    let total_physical_bytes = own_physical
        .saturating_add(cache_physical)
        .saturating_add(friend_physical);
    let dedup_saved_bytes = friend_saved;

    Ok(StorageBucketsOverview {
        cache_max_bytes: config.cache_max_bytes,
        total_logical_bytes,
        total_physical_bytes,
        dedup_saved_bytes,
        buckets,
    })
}

fn normalize_identifier(raw: &str, kind: &str) -> Result<String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    ensure!(
        !trimmed.is_empty() && trimmed.len() <= 64,
        "{kind} must be 1..=64 characters"
    );
    let mut chars = trimmed.chars();
    let first = chars.next().context("missing first character")?;
    ensure!(
        first.is_ascii_lowercase() || first.is_ascii_digit(),
        "{kind} must start with an ASCII letter or digit"
    );
    ensure!(
        chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-' || ch == '_'),
        "{kind} may contain only ASCII letters, digits, '-' and '_'"
    );
    Ok(trimmed)
}

fn dir_tree_bytes(root: &Path) -> u64 {
    if !root.exists() {
        return 0;
    }
    let mut stack = vec![root.to_path_buf()];
    let mut total = 0_u64;
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                stack.push(entry.path());
            } else if meta.is_file() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_buckets_file_preserves_legacy_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = StorageBucketsConfig::load(dir.path()).unwrap();
        assert_eq!(cfg.cache_max_bytes, DEFAULT_CACHE_BUCKET_MAX_BYTES);
        assert_eq!(cfg.embedded_storage_max_size_gb(), 1);
        assert_eq!(cfg.buckets.len(), 0);

        let overview = storage_buckets_overview(dir.path(), 4096).unwrap();
        assert_eq!(overview.buckets.len(), 3);
        assert_eq!(overview.buckets[0].name, "own");
        assert_eq!(overview.buckets[1].name, "cache");
        assert_eq!(overview.buckets[2].name, "friend-backups");
    }

    #[test]
    fn custom_buckets_and_cache_cap_persist_and_validate() {
        let dir = tempfile::tempdir().unwrap();
        assert!(set_cache_bucket_size(dir.path(), 1_000).is_err());

        let updated = set_cache_bucket_size(dir.path(), 5_000_000_000).unwrap();
        assert_eq!(updated.embedded_storage_max_size_gb(), 5);

        let added = upsert_custom_bucket(
            dir.path(),
            &CustomStorageBucket {
                name: "Archive-1".to_owned(),
                role: StorageBucketRole::Hosted,
                max_bytes: 20_000_000_000,
                read_scope: StorageReadScope::Allowed,
                store_id: "default".to_owned(),
            },
        )
        .unwrap();
        assert_eq!(added.buckets.len(), 1);
        assert_eq!(added.buckets[0].name, "archive-1");

        // Built-in names cannot be overwritten or deleted.
        assert!(
            upsert_custom_bucket(
                dir.path(),
                &CustomStorageBucket {
                    name: "cache".to_owned(),
                    role: StorageBucketRole::Cache,
                    max_bytes: 2_000_000_000,
                    read_scope: StorageReadScope::Private,
                    store_id: "default".to_owned(),
                },
            )
            .is_err()
        );
        assert!(remove_custom_bucket(dir.path(), "own").is_err());

        let overview = storage_buckets_overview(dir.path(), 0).unwrap();
        assert_eq!(overview.buckets.len(), 4);
        assert_eq!(overview.buckets[3].name, "archive-1");

        let removed = remove_custom_bucket(dir.path(), "archive-1").unwrap();
        assert_eq!(removed.buckets.len(), 0);
    }
}
