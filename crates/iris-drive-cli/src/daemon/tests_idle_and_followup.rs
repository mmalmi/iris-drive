#[test]
fn windows_cloud_local_state_write_skips_disk_write_when_unchanged() {
    let config_dir = tempfile::tempdir().unwrap();
    let sync_root = tempfile::tempdir().unwrap();
    let file_path = sync_root.path().join("note.txt");
    std::fs::write(&file_path, b"hello").unwrap();
    let entries = vec![WindowsCloudExpectedEntry {
        path: "note.txt".to_string(),
        kind: "file",
        size: 5,
        version: "v1".to_string(),
    }];

    write_windows_cloud_local_state(
        config_dir.path(),
        sync_root.path(),
        &entries,
        &[],
        &BTreeSet::new(),
    );
    let state_path = config_dir.path().join(WINDOWS_CLOUD_LOCAL_STATE_FILE);
    let sentinel = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&state_path)
        .unwrap()
        .set_modified(sentinel)
        .unwrap();

    write_windows_cloud_local_state(
        config_dir.path(),
        sync_root.path(),
        &entries,
        &[],
        &BTreeSet::new(),
    );
    assert_eq!(
        std::fs::metadata(&state_path).unwrap().modified().unwrap(),
        sentinel,
        "unchanged local state must not rewrite windows-cloud-local-state.json"
    );

    std::fs::write(&file_path, b"updated").unwrap();
    write_windows_cloud_local_state(
        config_dir.path(),
        sync_root.path(),
        &entries,
        &[],
        &BTreeSet::new(),
    );
    assert_ne!(
        std::fs::metadata(&state_path).unwrap().modified().unwrap(),
        sentinel,
        "changed local state must rewrite windows-cloud-local-state.json"
    );
}

#[test]
fn windows_cloud_idle_cache_skips_unchanged_periodic_validate_and_invalidates_on_changes() {
    let config_dir = tempfile::tempdir().unwrap();
    let sync_root = tempfile::tempdir().unwrap();
    let config_path = config_path_in(config_dir.path());
    std::fs::write(&config_path, b"version = 1\n").unwrap();
    std::fs::create_dir_all(sync_root.path().join("nested")).unwrap();
    let tracked_file = sync_root.path().join("nested").join("tracked.txt");
    std::fs::write(&tracked_file, b"ok").unwrap();
    let top_file = sync_root.path().join("top.txt");
    std::fs::write(&top_file, b"top").unwrap();

    let entries = vec![
        WindowsCloudExpectedEntry {
            path: "nested".to_string(),
            kind: "directory",
            size: 0,
            version: "dir-v1".to_string(),
        },
        WindowsCloudExpectedEntry {
            path: "nested/tracked.txt".to_string(),
            kind: "file",
            size: 2,
            version: "file-v1".to_string(),
        },
        WindowsCloudExpectedEntry {
            path: "top.txt".to_string(),
            kind: "file",
            size: 3,
            version: "top-v1".to_string(),
        },
    ];
    let written = write_windows_cloud_local_state(
        config_dir.path(),
        sync_root.path(),
        &entries,
        &[],
        &BTreeSet::new(),
    );
    let periodic = vec![windows_cloud_periodic_validate_change()];
    let settled_now = std::time::SystemTime::now() + std::time::Duration::from_secs(30);

    let mut cache = WindowsCloudIdleValidationCache::default();
    assert!(!cache.can_skip_periodic_validate_at(
        config_dir.path(),
        sync_root.path(),
        &periodic,
        settled_now,
    ));

    cache.record_completed_pass(config_dir.path(), sync_root.path(), &entries, &written, None);
    assert!(cache.can_skip_periodic_validate_at(
        config_dir.path(),
        sync_root.path(),
        &periodic,
        settled_now,
    ));

    // Recent unsettled top-level write must not fast-skip yet.
    assert!(!cache.can_skip_periodic_validate_at(
        config_dir.path(),
        sync_root.path(),
        &periodic,
        std::time::SystemTime::now(),
    ));

    // Non-periodic batches must never fast-skip.
    assert!(!cache.can_skip_periodic_validate_at(
        config_dir.path(),
        sync_root.path(),
        &[WindowsCloudRootChange::Upsert("top.txt".to_string())],
        settled_now,
    ));
    assert!(!cache.can_skip_periodic_validate_at(
        config_dir.path(),
        sync_root.path(),
        &[
            windows_cloud_periodic_validate_change(),
            WindowsCloudRootChange::Upsert("top.txt".to_string()),
        ],
        settled_now,
    ));
    assert!(!cache.can_skip_periodic_validate_at(
        config_dir.path(),
        sync_root.path(),
        &[WindowsCloudRootChange::Rescan {
            full: true,
            recover_cached_deletes: false,
            recursive_recent: false,
        }],
        settled_now,
    ));

    // Deleting a tracked nested file invalidates immediately.
    std::fs::remove_file(&tracked_file).unwrap();
    assert!(!cache.can_skip_periodic_validate_at(
        config_dir.path(),
        sync_root.path(),
        &periodic,
        settled_now,
    ));
    std::fs::write(&tracked_file, b"ok").unwrap();
    cache.record_completed_pass(config_dir.path(), sync_root.path(), &entries, &written, None);
    assert!(cache.can_skip_periodic_validate_at(
        config_dir.path(),
        sync_root.path(),
        &periodic,
        settled_now,
    ));

    // Adding a new top-level file invalidates immediately.
    let added = sync_root.path().join("new.txt");
    std::fs::write(&added, b"new").unwrap();
    assert!(!cache.can_skip_periodic_validate_at(
        config_dir.path(),
        sync_root.path(),
        &periodic,
        settled_now,
    ));
    std::fs::remove_file(&added).unwrap();
    cache.record_completed_pass(config_dir.path(), sync_root.path(), &entries, &written, None);
    assert!(cache.can_skip_periodic_validate_at(
        config_dir.path(),
        sync_root.path(),
        &periodic,
        settled_now,
    ));

    // Updating config.toml invalidates immediately.
    std::fs::write(&config_path, b"version = 2\nextra = true\n").unwrap();
    assert!(!cache.can_skip_periodic_validate_at(
        config_dir.path(),
        sync_root.path(),
        &periodic,
        settled_now,
    ));

    // Pending stale cleanup entry disables fast-skip until cleared.
    let mut cache_with_stale = WindowsCloudIdleValidationCache::default();
    let mut written_with_stale = written.clone();
    written_with_stale.push(WindowsCloudLocalStateEntry {
        path: "stale.txt".to_string(),
        kind: "file".to_string(),
        size: 1,
        sha256: Some("deadbeef".to_string()),
        provider_version: None,
    });
    cache_with_stale.record_completed_pass(
        config_dir.path(),
        sync_root.path(),
        &entries,
        &written_with_stale,
        None,
    );
    assert!(!cache_with_stale.can_skip_periodic_validate_at(
        config_dir.path(),
        sync_root.path(),
        &periodic,
        settled_now,
    ));
}

#[tokio::test]
async fn windows_cloud_periodic_validate_fast_skips_when_idle_and_imports_on_change() {
    let config_dir = tempfile::tempdir().unwrap();
    let sync_root = tempfile::tempdir().unwrap();
    let profile = Profile::create(config_dir.path(), None).unwrap();
    let config = AppConfig {
        profile: Some(profile.state.clone()),
        drives: vec![Drive::primary(profile.state.root_scope_id())],
        ..AppConfig::default()
    };
    config.save(config_path_in(config_dir.path())).unwrap();
    let initial_file = sync_root.path().join("hello.txt");
    std::fs::write(&initial_file, b"hello").unwrap();

    let client = nostr_sdk::Client::default();
    let mut idle_cache = WindowsCloudIdleValidationCache::default();
    let mut direct_roots = DirectRootExchange::default();
    let daemon_tasks = DaemonTaskSet::default();

    // First full rescan imports hello.txt and populates the idle cache.
    let first = import_windows_cloud_root_changes_and_publish(
        &client,
        config_dir.path(),
        sync_root.path(),
        vec![WindowsCloudRootChange::Rescan {
            full: true,
            recover_cached_deletes: false,
            recursive_recent: false,
        }],
        &mut idle_cache,
        &mut direct_roots,
        None,
        &daemon_tasks,
    )
    .await
    .unwrap();
    assert!(matches!(first, WindowsCloudImportOutcome::Changed { .. }));
    daemon_tasks.abort_all().await;

    // Backdate files so they are past the 2s settle window, then record settled stamps
    // via one full unchanged pass.
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    let set_old = |path: &Path| {
        if path.is_file() {
            std::fs::OpenOptions::new()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(old)
                .unwrap();
        }
    };
    set_old(&initial_file);
    set_old(&config_path_in(config_dir.path()));
    let state_path = config_dir.path().join(WINDOWS_CLOUD_LOCAL_STATE_FILE);
    set_old(&state_path);

    let settle_pass = import_windows_cloud_root_changes_and_publish(
        &client,
        config_dir.path(),
        sync_root.path(),
        vec![windows_cloud_periodic_validate_change()],
        &mut idle_cache,
        &mut direct_roots,
        None,
        &daemon_tasks,
    )
    .await
    .unwrap();
    assert!(matches!(settle_pass, WindowsCloudImportOutcome::Unchanged));
    assert_eq!(
        std::fs::metadata(&state_path).unwrap().modified().unwrap(),
        old
    );

    // While holding ConfigMutationLock, an idle periodic validate must still return
    // immediately via the fast path without opening Daemon or acquiring the lock.
    let held_lock = ConfigMutationLock::acquire(config_dir.path()).await.unwrap();
    let fast_skip = tokio::time::timeout(
        std::time::Duration::from_millis(500),
        import_windows_cloud_root_changes_and_publish(
            &client,
            config_dir.path(),
            sync_root.path(),
            vec![windows_cloud_periodic_validate_change()],
            &mut idle_cache,
            &mut direct_roots,
            None,
            &daemon_tasks,
        ),
    )
    .await
    .expect("idle periodic validate must fast-skip without waiting on ConfigMutationLock")
    .unwrap();
    assert!(matches!(fast_skip, WindowsCloudImportOutcome::Unchanged));
    drop(held_lock);

    // Deleting the tracked file invalidates the idle cache and removes it from the drive.
    std::fs::remove_file(&initial_file).unwrap();
    let deleted = import_windows_cloud_root_changes_and_publish(
        &client,
        config_dir.path(),
        sync_root.path(),
        vec![windows_cloud_periodic_validate_change()],
        &mut idle_cache,
        &mut direct_roots,
        None,
        &daemon_tasks,
    )
    .await
    .unwrap();
    assert!(matches!(deleted, WindowsCloudImportOutcome::Changed { .. }));
    daemon_tasks.abort_all().await;
}

#[test]
fn desktop_fips_status_write_cache_suppresses_volatile_only_rewrites_until_interval() {
    let mut cache = DesktopFipsStatusWriteCache::default();
    let start = std::time::Instant::now();
    let first = json!({
        "running": true,
        "online_peer_count": 1,
        "peer_statuses": [{
            "npub": "npub1peer",
            "connected": true,
            "connection_label": "WEBSOCKET, 24 ms",
            "bytes_recv": 100,
            "bytes_sent": 50,
            "packets_recv": 10,
            "packets_sent": 5,
            "srtt_ms": 24,
            "ping_ms": 24,
        }],
        "updated_at": 1000,
    });
    assert!(cache.should_emit_at(Some(&first), &Value::Null, start));

    // Only volatile traffic/latency counters changed: must suppress write for <60s.
    let volatile_only = json!({
        "running": true,
        "online_peer_count": 1,
        "peer_statuses": [{
            "npub": "npub1peer",
            "connected": true,
            "connection_label": "WEBSOCKET, 31 ms",
            "bytes_recv": 9999,
            "bytes_sent": 4444,
            "packets_recv": 200,
            "packets_sent": 100,
            "srtt_ms": 31,
            "ping_ms": 31,
        }],
        "updated_at": 1002,
    });
    assert!(!cache.should_emit_at(
        Some(&volatile_only),
        &Value::Null,
        start + std::time::Duration::from_secs(2),
    ));
    assert!(!cache.should_emit_at(
        Some(&volatile_only),
        &Value::Null,
        start + std::time::Duration::from_secs(59),
    ));
    assert!(cache.should_emit_at(
        Some(&volatile_only),
        &Value::Null,
        start + std::time::Duration::from_secs(60),
    ));

    // Connectivity change must flush immediately.
    let disconnected = json!({
        "running": true,
        "online_peer_count": 0,
        "peer_statuses": [{
            "npub": "npub1peer",
            "connected": false,
            "connection_label": "Discovered",
            "bytes_recv": 9999,
            "bytes_sent": 4444,
            "packets_recv": 200,
            "packets_sent": 100,
            "srtt_ms": null,
            "ping_ms": null,
        }],
        "updated_at": 1062,
    });
    assert!(cache.should_emit_at(
        Some(&disconnected),
        &Value::Null,
        start + std::time::Duration::from_secs(62),
    ));

    // Error change must flush immediately.
    assert!(cache.should_emit_at(
        Some(&disconnected),
        &json!("FIPS status probe timed out"),
        start + std::time::Duration::from_secs(64),
    ));
}

#[test]
fn daemon_heartbeat_write_due_skips_recently_updated_status_and_stays_within_fresh_window() {
    const {
        assert!(crate::publish::DAEMON_HEARTBEAT_INTERVAL_SECS >= 8);
        assert!(crate::publish::DAEMON_HEARTBEAT_INTERVAL_SECS < 15);
    }
    let dir = tempfile::tempdir().unwrap();
    assert!(crate::publish::daemon_heartbeat_write_due(
        dir.path(),
        std::time::SystemTime::now(),
    ));
    write_daemon_status(dir.path(), json!({"event": "heartbeat"}));
    let modified = std::fs::metadata(crate::status::daemon_status_path(dir.path()))
        .unwrap()
        .modified()
        .unwrap();
    assert!(!crate::publish::daemon_heartbeat_write_due(
        dir.path(),
        modified + std::time::Duration::from_secs(2),
    ));
    assert!(crate::publish::daemon_heartbeat_write_due(
        dir.path(),
        modified + std::time::Duration::from_secs(6),
    ));
}

#[tokio::test]
async fn windows_cloud_populated_drive_idle_ticks_stay_zero_write_and_fast() {
    let config_dir = tempfile::tempdir().unwrap();
    let sync_root = tempfile::tempdir().unwrap();
    let profile = Profile::create(config_dir.path(), None).unwrap();
    let config = AppConfig {
        profile: Some(profile.state.clone()),
        drives: vec![Drive::primary(profile.state.root_scope_id())],
        ..AppConfig::default()
    };
    config.save(config_path_in(config_dir.path())).unwrap();

    // Populate 64 files across 8 nested folders to match a real populated Drive.
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    for folder in 0u8..8 {
        let dir = sync_root.path().join(format!("folder-{folder}"));
        std::fs::create_dir_all(&dir).unwrap();
        for idx in 0u8..8 {
            let path = dir.join(format!("file-{idx}.bin"));
            std::fs::write(&path, vec![folder * 8 + idx; 4096]).unwrap();
            std::fs::OpenOptions::new()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(old)
                .unwrap();
        }
    }

    let client = nostr_sdk::Client::default();
    let mut idle_cache = WindowsCloudIdleValidationCache::default();
    let mut direct_roots = DirectRootExchange::default();
    let daemon_tasks = DaemonTaskSet::default();

    let first = import_windows_cloud_root_changes_and_publish(
        &client,
        config_dir.path(),
        sync_root.path(),
        vec![WindowsCloudRootChange::Rescan {
            full: true,
            recover_cached_deletes: false,
            recursive_recent: false,
        }],
        &mut idle_cache,
        &mut direct_roots,
        None,
        &daemon_tasks,
    )
    .await
    .unwrap();
    assert!(matches!(first, WindowsCloudImportOutcome::Changed { .. }));
    daemon_tasks.abort_all().await;

    // Backdate config and local-state so the settle check is deterministic.
    let set_old = |path: &Path| {
        if let Ok(file) = std::fs::OpenOptions::new().write(true).open(path) {
            let _ = file.set_modified(old);
        }
    };
    set_old(&config_path_in(config_dir.path()));
    let state_path = config_dir.path().join(WINDOWS_CLOUD_LOCAL_STATE_FILE);
    set_old(&state_path);

    // One pass records the settled stamps; 10 subsequent idle ticks must fast-skip
    // without touching windows-cloud-local-state.json or acquiring ConfigMutationLock.
    let _ = import_windows_cloud_root_changes_and_publish(
        &client,
        config_dir.path(),
        sync_root.path(),
        vec![windows_cloud_periodic_validate_change()],
        &mut idle_cache,
        &mut direct_roots,
        None,
        &daemon_tasks,
    )
    .await
    .unwrap();
    set_old(&state_path);
    let settled_now = std::time::SystemTime::now() + std::time::Duration::from_secs(30);
    let periodic = vec![windows_cloud_periodic_validate_change()];
    for _ in 0..10 {
        assert!(idle_cache.can_skip_periodic_validate_at(
            config_dir.path(),
            sync_root.path(),
            &periodic,
            settled_now,
        ));
    }
    assert_eq!(
        std::fs::metadata(&state_path).unwrap().modified().unwrap(),
        old
    );
}

#[test]
fn shared_writer_roots_get_distinct_followups_and_retries_after_restart() {
    use iris_drive_core::sharing::{ShareRecipient, ShareRole, create_shared_folder};
    let dir = tempfile::tempdir().unwrap();
    let owner = Profile::create(dir.path(), None).unwrap();
    let editor_dir = tempfile::tempdir().unwrap();
    let editor = Profile::create(editor_dir.path(), None).unwrap();
    let mut folder = create_shared_folder(
        owner.app_key.keys(),
        owner.state.profile_id,
        "Picnic",
        "Picnic",
        None,
        vec![ShareRecipient {
            profile_id: editor.state.profile_id,
            app_pubkey: editor.state.app_key_pubkey.clone(),
            role: ShareRole::Editor,
            label: None,
            representative_npub_hint: None,
            display_name: None,
        }],
        1,
    )
    .unwrap();
    folder.app_key_roots.insert(
        owner.state.app_key_pubkey.clone(),
        AppKeyRootRef::legacy("owner-share-root", 1, 1),
    );
    folder.app_key_roots.insert(
        editor.state.app_key_pubkey.clone(),
        AppKeyRootRef::legacy("editor-share-root", 1, 1),
    );
    let share_scope = folder.share_id.to_string();
    let mut config = AppConfig {
        profile: Some(owner.state.clone()),
        drives: vec![Drive::primary(owner.state.root_scope_id())],
        shared_folders: vec![folder],
        ..AppConfig::default()
    };
    let initial = root_apply_followup_key(&config, Some("editor-share-root"), true).unwrap();
    let queue = root_apply_followup_queue_key(&config, Some("editor-share-root"), true).unwrap();
    assert_ne!(
        Some(queue.clone()),
        root_apply_followup_queue_key(&config, Some("owner-share-root"), true)
    );
    assert_eq!(
        startup_root_cids_needing_sync(dir.path(), &config),
        ["editor-share-root", "owner-share-root"]
    );
    config.save(config_path_in(dir.path())).unwrap();
    assert!(!root_apply_followup_is_stale(dir.path(), Some(&initial)));

    let next = AppKeyRootRef {
        app_key_seq: 2,
        ..AppKeyRootRef::legacy("editor-latest-root", 2, 1)
    };
    config.shared_folders[0]
        .app_key_roots
        .insert(editor.state.app_key_pubkey.clone(), next.clone());
    assert!(accepted_current_drive_root(
        &config,
        &(
            editor.state.app_key_pubkey,
            share_scope,
            PRIMARY_DRIVE_ID.into(),
            next
        )
    ));
    config.save(config_path_in(dir.path())).unwrap();
    assert!(root_apply_followup_is_stale(dir.path(), Some(&initial)));
    assert_eq!(
        Some(queue),
        root_apply_followup_queue_key(&config, Some("editor-latest-root"), true)
    );
}
