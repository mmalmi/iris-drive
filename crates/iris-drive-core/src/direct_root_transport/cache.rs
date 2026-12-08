use std::path::Path;
use std::time::SystemTime;

use crate::paths::config_path_in;

use super::DirectRootEvent;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DirectRootFileMeta {
    len: u64,
    modified: Option<SystemTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DirectRootConfigFingerprint {
    config: Option<DirectRootFileMeta>,
    roster_sidecar: Option<DirectRootFileMeta>,
}

#[derive(Debug, Clone)]
pub(super) struct CachedLocalDirectRootEvents {
    pub(super) fingerprint: DirectRootConfigFingerprint,
    pub(super) root_scope_id: Option<String>,
    pub(super) events: Vec<DirectRootEvent>,
    pub(super) pending_approval_receipts: Vec<nostr_sdk::Event>,
}

fn direct_root_file_meta(path: &Path) -> Option<DirectRootFileMeta> {
    let metadata = std::fs::metadata(path).ok()?;
    Some(DirectRootFileMeta {
        len: metadata.len(),
        modified: metadata.modified().ok(),
    })
}

pub(super) fn direct_root_config_fingerprint(config_dir: &Path) -> DirectRootConfigFingerprint {
    let config_path = config_path_in(config_dir);
    let sidecar_path = config_dir.join("profile-roster-events.json");
    DirectRootConfigFingerprint {
        config: direct_root_file_meta(&config_path),
        roster_sidecar: direct_root_file_meta(&sidecar_path),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::time::{Duration, Instant};

    use super::super::*;
    use crate::{AppConfig, AppKey, AppKeyRootRef, Drive, PRIMARY_DRIVE_ID, Profile};

    fn sample_root_cid(hash_char: char, key_char: char) -> String {
        format!(
            "{}:{}",
            hash_char.to_string().repeat(64),
            key_char.to_string().repeat(64)
        )
    }

    #[tokio::test]
    async fn direct_root_events_skip_local_only_primary_root_and_reuse_publishable_parent() {
        let dir = tempfile::tempdir().unwrap();
        let owner = Profile::create(dir.path(), Some("iPhone".to_string())).unwrap();
        let config = AppConfig {
            profile: Some(owner.state.clone()),
            drives: vec![Drive::primary(owner.state.root_scope_id())],
            ..AppConfig::default()
        };
        config.save(config_path_in(dir.path())).unwrap();

        let files = tempfile::tempdir().unwrap();
        std::fs::write(files.path().join("note.txt"), b"hello").unwrap();
        let mut daemon = crate::Daemon::open(dir.path()).unwrap();
        let published = daemon.import_source_dir(files.path()).await.unwrap();
        let remote = AppKey::generate(dir.path().join("remote.key"));
        let remote_dir = tempfile::tempdir().unwrap();
        std::fs::write(remote_dir.path().join("mac.txt"), b"from mac").unwrap();
        let remote_meta = crate::root_meta::DriveRootMeta {
            schema: crate::root_meta::DriveRootMeta::SCHEMA,
            drive_id: PRIMARY_DRIVE_ID.into(),
            app_key_pubkey: remote.pubkey_hex(),
            app_key_seq: 1,
            dck_generation: 1,
            local_only: false,
            parents: Vec::new(),
            observed: BTreeMap::new(),
            created_at: 100,
        };
        let remote_root = crate::indexer::index_dir_with_history_and_meta(
            daemon.tree(),
            remote_dir.path(),
            None,
            100,
            Some(&remote_meta),
        )
        .await
        .unwrap();
        // Simulate a local-only convergence projection sitting on top of the publishable root.
        let mut config = daemon.config().clone();
        let mut state = config.profile.clone().unwrap();
        let mut profile = Profile::load(state.clone(), dir.path()).unwrap();
        profile
            .approve_app_key(&remote.pubkey_hex(), Some("Mac".into()))
            .unwrap();
        state = profile.state;
        config.profile = Some(state.clone());
        let mut drive = config.drive(PRIMARY_DRIVE_ID).unwrap().clone();
        drive.app_key_roots.insert(
            remote.pubkey_hex(),
            AppKeyRootRef::from_meta(remote_root.to_string(), 100, &remote_meta),
        );
        config.upsert_drive(drive);
        config.save(config_path_in(dir.path())).unwrap();

        let mut daemon = crate::Daemon::open(dir.path()).unwrap();
        let _ = daemon.materialize_primary_merged_root().await.unwrap();
        let loaded = AppConfig::load_or_default(config_path_in(dir.path())).unwrap();
        let state = loaded.profile.as_ref().unwrap();
        let own_root = loaded
            .drive(PRIMARY_DRIVE_ID)
            .unwrap()
            .app_key_roots
            .get(&state.app_key_pubkey)
            .unwrap();
        assert!(own_root.local_only, "precondition: own root is local_only");

        let sync_events = build_current_direct_root_events(dir.path(), &loaded, state).unwrap();
        assert!(
            !sync_events
                .iter()
                .any(|event| event.key.starts_with("drive-root:")),
            "sync builder must never emit a local_only primary root"
        );

        let async_events = build_current_direct_root_events_async(dir.path(), &loaded, state)
            .await
            .unwrap();
        let drive_root = async_events
            .iter()
            .find(|event| event.key.starts_with("drive-root:"))
            .expect("async builder should resolve nearest publishable ancestor");
        assert!(
            drive_root.key.contains(&published.root_cid),
            "expected publishable parent root {}, got {}",
            published.root_cid,
            drive_root.key
        );
        assert!(
            !drive_root.key.contains(&own_root.root_cid),
            "must never publish local_only projection root"
        );
    }

    #[tokio::test]
    async fn direct_root_exchange_caches_built_events_for_unchanged_config() {
        let dir = tempfile::tempdir().unwrap();
        let owner = Profile::create(dir.path(), Some("iPhone".to_string())).unwrap();
        let mut drive = Drive::primary(owner.state.root_scope_id());
        drive.app_key_roots.insert(
            owner.state.app_key_pubkey.clone(),
            AppKeyRootRef::legacy(sample_root_cid('a', 'b'), 1_700_000_000, 1),
        );
        let config = AppConfig {
            profile: Some(owner.state.clone()),
            drives: vec![drive],
            ..AppConfig::default()
        };
        config.save(config_path_in(dir.path())).unwrap();

        let mut exchange = DirectRootExchange::default();
        let first = exchange
            .load_or_build_local_events(dir.path(), None)
            .await
            .unwrap();
        let clock_after_first = std::fs::read(dir.path().join("drive-root-clock.json")).unwrap();
        let second = exchange
            .load_or_build_local_events(dir.path(), None)
            .await
            .unwrap();
        let clock_after_second = std::fs::read(dir.path().join("drive-root-clock.json")).unwrap();

        assert_eq!(first.len(), second.len());
        assert_eq!(
            first.iter().map(|e| &e.event_id).collect::<Vec<_>>(),
            second.iter().map(|e| &e.event_id).collect::<Vec<_>>(),
            "unchanged config must reuse signed events with identical event_ids"
        );
        assert_eq!(
            clock_after_first, clock_after_second,
            "unchanged config must not advance drive-root-clock.json"
        );
    }

    #[test]
    fn direct_root_state_request_reply_is_throttled_per_peer() {
        let mut exchange = DirectRootExchange::default();
        let now = Instant::now();
        assert!(exchange.should_reply_state_request("scope", "peer-a", now));
        assert!(!exchange.should_reply_state_request(
            "scope",
            "peer-a",
            now + Duration::from_secs(DIRECT_ROOT_STATE_REQUEST_REPLY_INTERVAL_SECS - 1),
        ));
        assert!(exchange.should_reply_state_request(
            "scope",
            "peer-b",
            now + Duration::from_secs(1),
        ));
        assert!(exchange.should_reply_state_request(
            "scope",
            "peer-a",
            now + Duration::from_secs(DIRECT_ROOT_STATE_REQUEST_REPLY_INTERVAL_SECS),
        ));
    }
}
