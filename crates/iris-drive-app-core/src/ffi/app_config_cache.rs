use std::collections::BTreeMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

#[cfg(any(test, target_os = "ios", target_os = "android"))]
use iris_drive_core::paths::config_path_in;
use iris_drive_core::paths::key_path_in;
use iris_drive_core::{AppConfig, Profile, ProfileState};

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileMetaStamp {
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    ino: u64,
    #[cfg(unix)]
    ctime: i64,
    #[cfg(unix)]
    ctime_nsec: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ConfigFileFingerprint {
    config: Option<FileMetaStamp>,
    roster_sidecar: Option<FileMetaStamp>,
    guest_rooms: Option<FileMetaStamp>,
    content_hash: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ProfileKeyStamp {
    key: Option<FileMetaStamp>,
}

#[derive(Clone)]
pub(super) struct RuntimeConfigCacheEntry {
    fingerprint: ConfigFileFingerprint,
    pub(super) config: AppConfig,
    loaded_profile_stamp: Option<ProfileKeyStamp>,
    loaded_profile: Option<Result<ProfileState, String>>,
}

pub(super) static NATIVE_RUNTIME_CONFIG_CACHE: LazyLock<
    Mutex<BTreeMap<PathBuf, RuntimeConfigCacheEntry>>,
> = LazyLock::new(|| Mutex::new(BTreeMap::new()));

#[cfg(any(test, target_os = "ios", target_os = "android"))]
#[derive(Debug, Default)]
pub(super) struct NativeAppConfigCache {
    fingerprint: Option<ConfigFileFingerprint>,
    config: Option<AppConfig>,
}

#[cfg(any(test, target_os = "ios", target_os = "android"))]
impl NativeAppConfigCache {
    pub(super) fn load_with_change(
        &mut self,
        config_dir: &Path,
    ) -> Result<(AppConfig, bool), String> {
        let config_path = config_path_in(config_dir);
        let fingerprint =
            config_file_fingerprint_with_cached(&config_path, self.fingerprint.as_ref())
                .map_err(|error| format!("reading config metadata: {error}"))?;
        if self.fingerprint.as_ref() == Some(&fingerprint)
            && let Some(config) = self.config.as_ref()
        {
            return Ok((config.clone(), false));
        }

        let config = AppConfig::load_or_default(&config_path)
            .map_err(|error| format!("loading config: {error}"))?;
        self.fingerprint = Some(fingerprint);
        self.config = Some(config.clone());
        Ok((config, true))
    }
}

pub(crate) fn load_native_runtime_config_cached(config_path: &Path) -> Result<AppConfig, String> {
    let cached_fingerprint = NATIVE_RUNTIME_CONFIG_CACHE.lock().ok().and_then(|cache| {
        cache
            .get(config_path)
            .map(|entry| entry.fingerprint.clone())
    });
    let fingerprint = config_file_fingerprint_with_cached(config_path, cached_fingerprint.as_ref())
        .map_err(|error| format!("reading config metadata: {error}"))?;
    if let Ok(cache) = NATIVE_RUNTIME_CONFIG_CACHE.lock()
        && let Some(entry) = cache.get(config_path)
        && entry.fingerprint == fingerprint
    {
        return Ok(entry.config.clone());
    }

    let config = AppConfig::load_or_default(config_path)
        .map_err(|error| format!("loading config: {error}"))?;
    if let Ok(mut cache) = NATIVE_RUNTIME_CONFIG_CACHE.lock() {
        cache.insert(
            config_path.to_path_buf(),
            RuntimeConfigCacheEntry {
                fingerprint,
                config: config.clone(),
                loaded_profile_stamp: None,
                loaded_profile: None,
            },
        );
    }
    Ok(config)
}

/// Load `Profile` using the cached config entry so idle refreshes do not
/// re-verify every Schnorr roster signature or re-decrypt NIP-44 device labels
/// when `config.toml`, `profile-roster-events.json`, and `device.key` have not changed.
pub(super) fn load_native_runtime_profile_cached(
    config_dir: &Path,
    raw_account: &ProfileState,
) -> Result<ProfileState, String> {
    let config_path = iris_drive_core::paths::config_path_in(config_dir);
    let key_stamp = ProfileKeyStamp {
        key: file_meta_stamp(&key_path_in(config_dir)).ok().flatten(),
    };
    if let Ok(cache) = NATIVE_RUNTIME_CONFIG_CACHE.lock()
        && let Some(entry) = cache.get(&config_path)
        && entry.loaded_profile_stamp.as_ref() == Some(&key_stamp)
        && entry.config.profile.as_ref() == Some(raw_account)
        && let Some(result) = entry.loaded_profile.as_ref()
    {
        return result.clone();
    }

    let loaded = Profile::load(raw_account.clone(), config_dir)
        .map(|profile| profile.state)
        .map_err(|error| error.to_string());
    if let Ok(mut cache) = NATIVE_RUNTIME_CONFIG_CACHE.lock()
        && let Some(entry) = cache.get_mut(&config_path)
        && entry.config.profile.as_ref() == Some(raw_account)
    {
        entry.loaded_profile_stamp = Some(key_stamp);
        entry.loaded_profile = Some(loaded.clone());
    }
    loaded
}

#[cfg(all(not(test), target_os = "android"))]
pub(crate) fn invalidate_native_runtime_config_cache(config_path: &Path) {
    if let Ok(mut cache) = NATIVE_RUNTIME_CONFIG_CACHE.lock() {
        cache.remove(config_path);
    }
}

fn file_meta_stamp(path: &Path) -> std::io::Result<Option<FileMetaStamp>> {
    match std::fs::metadata(path) {
        Ok(metadata) => {
            #[cfg(unix)]
            use std::os::unix::fs::MetadataExt;
            Ok(Some(FileMetaStamp {
                len: metadata.len(),
                modified: metadata.modified().ok(),
                #[cfg(unix)]
                ino: metadata.ino(),
                #[cfg(unix)]
                ctime: metadata.ctime(),
                #[cfg(unix)]
                ctime_nsec: metadata.ctime_nsec(),
            }))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

const CONFIG_FINGERPRINT_SETTLE_WINDOW: std::time::Duration = std::time::Duration::from_secs(2);

fn config_file_fingerprint_with_cached(
    path: &Path,
    cached: Option<&ConfigFileFingerprint>,
) -> std::io::Result<ConfigFileFingerprint> {
    let config = file_meta_stamp(path)?;
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let sidecar_path = parent.join("profile-roster-events.json");
    let roster_sidecar = file_meta_stamp(&sidecar_path)?;
    let guest_rooms = file_meta_stamp(&parent.join("guest-rooms"))?;
    let content_hash = match config.as_ref() {
        Some(stamp) => {
            let settled = stamp
                .modified
                .and_then(|ts| SystemTime::now().duration_since(ts).ok())
                .is_some_and(|age| age >= CONFIG_FINGERPRINT_SETTLE_WINDOW);
            if let Some(prev) = cached
                && prev.config.as_ref() == Some(stamp)
                && prev.content_hash.is_some()
                && settled
            {
                prev.content_hash
            } else {
                Some(config_file_content_hash(path)?)
            }
        }
        None => None,
    };
    Ok(ConfigFileFingerprint {
        config,
        roster_sidecar,
        guest_rooms,
        content_hash,
    })
}

fn config_file_content_hash(path: &Path) -> std::io::Result<u64> {
    let bytes = std::fs::read(path)?;
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    Ok(hasher.finish())
}
