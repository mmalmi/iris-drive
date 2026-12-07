use std::collections::BTreeMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use iris_drive_core::AppConfig;

const PROVIDER_LIST_CACHE_CAP: usize = 16;
const PROVIDER_LIST_STORAGE_REFRESH_RECHECK: Duration = Duration::from_mins(30);

#[derive(Clone)]
struct CachedProviderListEntry {
    fingerprint: u64,
    value: serde_json::Value,
    storage_checked_at: Option<Instant>,
}

static PROVIDER_LIST_CACHE: LazyLock<Mutex<BTreeMap<PathBuf, CachedProviderListEntry>>> =
    LazyLock::new(|| Mutex::new(BTreeMap::new()));

pub(crate) fn provider_list_fingerprint(config_dir: &Path, config: &AppConfig) -> u64 {
    let mut hasher = DefaultHasher::new();
    if let Some(profile) = config.profile.as_ref() {
        profile.profile_id.hash(&mut hasher);
        profile.app_key_pubkey.hash(&mut hasher);
        std::mem::discriminant(&profile.authorization_state).hash(&mut hasher);
        if let Some(app_keys) = profile.current_app_keys_projection() {
            app_keys.dck_generation.hash(&mut hasher);
            for actor in &app_keys.app_actors {
                actor.pubkey.hash(&mut hasher);
            }
        }
    }
    if let Some(drive) = config.drive(iris_drive_core::PRIMARY_DRIVE_ID) {
        drive.root_scope_id.hash(&mut hasher);
        drive.last_root_cid.hash(&mut hasher);
        for (key, root) in &drive.app_key_roots {
            key.hash(&mut hasher);
            root.root_cid.hash(&mut hasher);
            root.app_key_seq.hash(&mut hasher);
            root.local_only.hash(&mut hasher);
            root.published_at.hash(&mut hasher);
        }
    }
    for folder in &config.shared_folders {
        folder.share_id.hash(&mut hasher);
        folder.source_path.hash(&mut hasher);
        folder.owner_profile_id.hash(&mut hasher);
        folder.access.updated_at.hash(&mut hasher);
        if let Ok(room_bytes) = serde_json::to_vec(&folder.guest_room) {
            room_bytes.hash(&mut hasher);
        }
        for (key, root) in &folder.app_key_roots {
            key.hash(&mut hasher);
            root.root_cid.hash(&mut hasher);
            root.app_key_seq.hash(&mut hasher);
            root.local_only.hash(&mut hasher);
        }
    }
    for shortcut in &config.share_shortcuts {
        shortcut.share_id.hash(&mut hasher);
        shortcut.path.hash(&mut hasher);
        shortcut.target_path.hash(&mut hasher);
    }
    if let Ok(meta) = std::fs::metadata(iris_drive_core::paths::provider_root_signal_path_in(
        config_dir,
    )) {
        meta.len().hash(&mut hasher);
        meta.modified().ok().hash(&mut hasher);
    }
    hasher.finish()
}

pub(crate) fn get_cached_provider_list(
    config_dir: &Path,
    fingerprint: u64,
    refresh_storage: bool,
) -> Option<serde_json::Value> {
    let now = Instant::now();
    let cache = PROVIDER_LIST_CACHE.lock().ok()?;
    let entry = cache.get(config_dir)?;
    if entry.fingerprint != fingerprint {
        return None;
    }
    if refresh_storage
        && !entry.storage_checked_at.is_some_and(|checked| {
            now.duration_since(checked) < PROVIDER_LIST_STORAGE_REFRESH_RECHECK
        })
    {
        return None;
    }
    Some(entry.value.clone())
}

pub(crate) fn store_cached_provider_list(
    config_dir: &Path,
    fingerprint: u64,
    refresh_storage: bool,
    value: &serde_json::Value,
) {
    let Ok(mut cache) = PROVIDER_LIST_CACHE.lock() else {
        return;
    };
    if cache.len() >= PROVIDER_LIST_CACHE_CAP
        && !cache.contains_key(config_dir)
        && let Some(oldest) = cache.keys().next().cloned()
    {
        cache.remove(&oldest);
    }
    let storage_checked_at = if refresh_storage {
        Some(Instant::now())
    } else {
        cache
            .get(config_dir)
            .filter(|existing| existing.fingerprint == fingerprint)
            .and_then(|existing| existing.storage_checked_at)
    };
    cache.insert(
        config_dir.to_path_buf(),
        CachedProviderListEntry {
            fingerprint,
            value: value.clone(),
            storage_checked_at,
        },
    );
}
