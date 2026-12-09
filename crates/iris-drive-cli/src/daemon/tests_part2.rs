#[test]
fn daemon_status_probe_uses_idle_safe_cadence() {
    assert_eq!(super::DIRECT_ROOT_PEER_REFRESH_INTERVAL_SECS, 30);
    assert_eq!(super::DIRECT_ROOT_REPAIR_INTERVAL_SECS, 300);
    assert_eq!(super::FIPS_STATUS_PROBE_INTERVAL_SECS, 2);
    assert_eq!(super::RELAY_STATUS_PROBE_INTERVAL_SECS, 120);
}

#[tokio::test]
async fn windows_cloud_rescan_upserts_nested_local_file() {
    let (_blocks, provider) = fresh_test_provider().await;
    let sync_root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(sync_root.path().join("codex-lab").join("run")).unwrap();
    std::fs::write(
        sync_root
            .path()
            .join("codex-lab")
            .join("run")
            .join("live.txt"),
        b"live",
    )
    .unwrap();

    for path in windows_cloud_local_projected_paths(sync_root.path()).unwrap() {
        apply_windows_cloud_upsert(&provider, sync_root.path(), &path, &BTreeSet::new())
            .await
            .unwrap();
    }

    let item = provider.item(&"codex-lab/run/live.txt".to_string()).await;
    assert!(item.is_ok());
}

#[test]
fn windows_cloud_recursive_recent_rescan_finds_nested_file_edit_under_old_parent() {
    let sync_root = tempfile::tempdir().unwrap();
    let nested_dir = sync_root.path().join("e2e").join("run").join("ops");
    std::fs::create_dir_all(&nested_dir).unwrap();
    let file = std::fs::File::create(nested_dir.join("create-edit.txt")).unwrap();
    // Keep timestamps distinct even on filesystems with coarse resolution.
    let cutoff = std::time::SystemTime::now() + std::time::Duration::from_secs(2);
    file.set_modified(cutoff + std::time::Duration::from_secs(2))
        .unwrap();

    let shallow =
        windows_cloud_local_projected_paths_since(sync_root.path(), Some(cutoff), false).unwrap();
    let recursive =
        windows_cloud_local_projected_paths_since(sync_root.path(), Some(cutoff), true).unwrap();

    assert!(!shallow.contains(&"e2e/run/ops/create-edit.txt".to_string()));
    assert!(recursive.contains(&"e2e/run/ops/create-edit.txt".to_string()));
}

#[test]
fn windows_cloud_rescan_batch_is_not_rescanned_again() {
    let changes = vec![WindowsCloudRootChange::Rescan {
        full: false,
        recover_cached_deletes: false,
        recursive_recent: false,
    }];

    assert_eq!(
        windows_cloud_changes_with_event_rescan(changes.clone()),
        changes
    );
}

#[test]
fn windows_cloud_local_state_loads_pascal_case_cache() {
    let config_dir = tempfile::tempdir().unwrap();
    std::fs::write(
        config_dir.path().join(WINDOWS_CLOUD_LOCAL_STATE_FILE),
        r#"{"entries":[{"Path":"remote.txt","Kind":"file","Size":4,"Sha256":"abcd","ProviderVersion":"remote-v1"},{"Path":".Trash-1000/nope","Kind":"file","Size":1,"Sha256":"eeee"}]}"#,
    )
    .unwrap();

    let state = load_windows_cloud_local_state(config_dir.path());

    assert_eq!(
        state,
        vec![WindowsCloudLocalStateEntry {
            path: "remote.txt".to_string(),
            kind: "file".to_string(),
            size: 4,
            sha256: Some("abcd".to_string()),
            provider_version: Some("remote-v1".to_string()),
        }]
    );
}

#[test]
fn windows_cloud_local_state_keeps_old_provider_version_for_unreplaced_placeholder() {
    let previous = WindowsCloudLocalStateEntry {
        path: "remote.txt".to_string(),
        kind: "file".to_string(),
        size: 4,
        sha256: None,
        provider_version: Some("remote-v1".to_string()),
    };
    let current = WindowsCloudExpectedEntry {
        path: "remote.txt".to_string(),
        kind: "file",
        size: 4,
        version: "remote-v2".to_string(),
    };

    let provider_version =
        windows_cloud_snapshot_provider_version(&current, Some(&previous), true, None);

    assert_eq!(provider_version.as_deref(), Some("remote-v1"));
}

#[test]
fn windows_cloud_stale_cleanup_removes_unchanged_synced_file() {
    let sync_root = tempfile::tempdir().unwrap();
    let path = sync_root.path().join("remote.txt");
    std::fs::write(&path, b"same").unwrap();
    let state = vec![WindowsCloudLocalStateEntry {
        path: "remote.txt".to_string(),
        kind: "file".to_string(),
        size: 4,
        sha256: Some(to_hex(&hashtree_core::sha256(b"same"))),
        provider_version: None,
    }];

    let removed = windows_cloud_remove_stale_synced_local_items(
        sync_root.path(),
        &BTreeSet::new(),
        &state,
        &BTreeSet::new(),
    );

    assert_eq!(removed, vec!["remote.txt".to_string()]);
    assert!(!path.exists());
}

#[test]
fn windows_cloud_stale_cleanup_preserves_local_edit() {
    let sync_root = tempfile::tempdir().unwrap();
    let path = sync_root.path().join("remote.txt");
    std::fs::write(&path, b"edited").unwrap();
    let state = vec![WindowsCloudLocalStateEntry {
        path: "remote.txt".to_string(),
        kind: "file".to_string(),
        size: 4,
        sha256: Some(to_hex(&hashtree_core::sha256(b"same"))),
        provider_version: None,
    }];

    let removed = windows_cloud_remove_stale_synced_local_items(
        sync_root.path(),
        &BTreeSet::new(),
        &state,
        &BTreeSet::new(),
    );

    assert_eq!(removed.len(), 0);
    assert!(path.exists());
}

#[test]
fn windows_cloud_stale_cleanup_preserves_protected_local_mutation() {
    let sync_root = tempfile::tempdir().unwrap();
    let dir = sync_root.path().join("smoke");
    let file = dir.join("from-windows.txt");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(&file, b"same").unwrap();
    let state = vec![
        WindowsCloudLocalStateEntry {
            path: "smoke".to_string(),
            kind: "directory".to_string(),
            size: 0,
            sha256: None,
            provider_version: None,
        },
        WindowsCloudLocalStateEntry {
            path: "smoke/from-windows.txt".to_string(),
            kind: "file".to_string(),
            size: 4,
            sha256: Some(to_hex(&hashtree_core::sha256(b"same"))),
            provider_version: None,
        },
    ];
    let protected = BTreeSet::from(["smoke".to_string()]);

    let removed = windows_cloud_remove_stale_synced_local_items(
        sync_root.path(),
        &BTreeSet::new(),
        &state,
        &protected,
    );

    assert_eq!(removed.len(), 0);
    assert!(dir.exists());
    assert!(file.exists());
}

#[test]
fn windows_cloud_local_state_records_imported_local_mutation_after_apply() {
    let sync_root = tempfile::tempdir().unwrap();
    std::fs::create_dir(sync_root.path().join("smoke")).unwrap();
    std::fs::write(
        sync_root.path().join("smoke").join("from-windows.txt"),
        b"same",
    )
    .unwrap();
    let entries = vec![
        WindowsCloudExpectedEntry {
            path: "smoke".to_string(),
            kind: "directory",
            size: 0,
            version: "dir-v1".to_string(),
        },
        WindowsCloudExpectedEntry {
            path: "smoke/from-windows.txt".to_string(),
            kind: "file",
            size: 4,
            version: "file-v1".to_string(),
        },
    ];

    let state =
        snapshot_windows_cloud_local_state(sync_root.path(), &entries, &[], &BTreeSet::new());

    assert!(state.contains(&WindowsCloudLocalStateEntry {
        path: "smoke/from-windows.txt".to_string(),
        kind: "file".to_string(),
        size: 4,
        sha256: Some(to_hex(&hashtree_core::sha256(b"same"))),
        provider_version: Some("file-v1".to_string()),
    }));

    let config_dir = tempfile::tempdir().unwrap();
    write_windows_cloud_local_state(
        config_dir.path(),
        sync_root.path(),
        &entries,
        &[],
        &BTreeSet::new(),
    );
    let raw = std::fs::read_to_string(config_dir.path().join(WINDOWS_CLOUD_LOCAL_STATE_FILE))
        .unwrap();
    let value: Value = serde_json::from_str(&raw).unwrap();
    let provider_version = value
        .get("entries")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .find(|entry| {
            entry.get("path").and_then(Value::as_str) == Some("smoke/from-windows.txt")
        })
        .and_then(|entry| entry.get("providerVersion"))
        .and_then(Value::as_str);
    assert_eq!(provider_version, Some("file-v1"));
}

#[test]
fn windows_cloud_local_state_omits_protected_local_mutation() {
    let sync_root = tempfile::tempdir().unwrap();
    std::fs::create_dir(sync_root.path().join("smoke")).unwrap();
    std::fs::write(
        sync_root.path().join("smoke").join("from-windows.txt"),
        b"same",
    )
    .unwrap();
    let entries = vec![
        WindowsCloudExpectedEntry {
            path: "smoke".to_string(),
            kind: "directory",
            size: 0,
            version: "dir-v1".to_string(),
        },
        WindowsCloudExpectedEntry {
            path: "smoke/from-windows.txt".to_string(),
            kind: "file",
            size: 4,
            version: "file-v1".to_string(),
        },
    ];
    let protected = BTreeSet::from(["smoke/from-windows.txt".to_string()]);

    let state = snapshot_windows_cloud_local_state(sync_root.path(), &entries, &[], &protected);

    assert_eq!(state.len(), 0);
}

#[test]
fn windows_cloud_local_state_does_not_retain_protected_previous_state() {
    let sync_root = tempfile::tempdir().unwrap();
    std::fs::create_dir(sync_root.path().join("smoke")).unwrap();
    std::fs::write(
        sync_root.path().join("smoke").join("from-windows.txt"),
        b"same",
    )
    .unwrap();
    let previous = vec![
        WindowsCloudLocalStateEntry {
            path: "smoke".to_string(),
            kind: "directory".to_string(),
            size: 0,
            sha256: None,
            provider_version: None,
        },
        WindowsCloudLocalStateEntry {
            path: "smoke/from-windows.txt".to_string(),
            kind: "file".to_string(),
            size: 4,
            sha256: Some(to_hex(&hashtree_core::sha256(b"same"))),
            provider_version: None,
        },
    ];
    let protected = BTreeSet::from(["smoke/from-windows.txt".to_string()]);

    let state =
        snapshot_windows_cloud_local_state(sync_root.path(), &[], &previous, &protected);

    assert_eq!(state.len(), 0);
}

#[test]
fn windows_cloud_state_retains_unremoved_stale_synced_file_for_retry() {
    let sync_root = tempfile::tempdir().unwrap();
    std::fs::write(sync_root.path().join("remote.txt"), b"same").unwrap();
    let previous = vec![WindowsCloudLocalStateEntry {
        path: "remote.txt".to_string(),
        kind: "file".to_string(),
        size: 4,
        sha256: Some(to_hex(&hashtree_core::sha256(b"same"))),
        provider_version: None,
    }];

    let retained = windows_cloud_retained_stale_local_state(
        sync_root.path(),
        &BTreeSet::new(),
        &previous,
        &BTreeSet::new(),
    );

    assert_eq!(retained, previous);
}

#[test]
fn windows_cloud_state_drops_stale_file_after_local_edit() {
    let sync_root = tempfile::tempdir().unwrap();
    std::fs::write(sync_root.path().join("remote.txt"), b"edited").unwrap();
    let previous = vec![WindowsCloudLocalStateEntry {
        path: "remote.txt".to_string(),
        kind: "file".to_string(),
        size: 4,
        sha256: Some(to_hex(&hashtree_core::sha256(b"same"))),
        provider_version: None,
    }];

    let retained = windows_cloud_retained_stale_local_state(
        sync_root.path(),
        &BTreeSet::new(),
        &previous,
        &BTreeSet::new(),
    );

    assert_eq!(retained.len(), 0);
}

#[tokio::test]
async fn windows_cloud_projection_removes_changed_synced_file() {
    let config_dir = tempfile::tempdir().unwrap();
    let sync_root = tempfile::tempdir().unwrap();
    let (_blocks, provider) = fresh_test_provider().await;
    write_provider_file(&provider, "remote.txt", b"new bytes")
        .await
        .unwrap();
    std::fs::write(sync_root.path().join("remote.txt"), b"old bytes").unwrap();
    let previous = vec![WindowsCloudLocalStateEntry {
        path: "remote.txt".to_string(),
        kind: "file".to_string(),
        size: 9,
        sha256: Some(to_hex(&hashtree_core::sha256(b"old bytes"))),
        provider_version: None,
    }];
    let entries = vec![WindowsCloudExpectedEntry {
        path: "remote.txt".to_string(),
        kind: "file",
        size: 9,
        version: "remote-v2".to_string(),
    }];

    let removed = windows_cloud_remove_changed_synced_local_files(
        config_dir.path(),
        sync_root.path(),
        &provider,
        &entries,
        &previous,
        &BTreeSet::new(),
    )
    .await
    .unwrap();

    assert_eq!(removed, vec!["remote.txt".to_string()]);
    assert!(!sync_root.path().join("remote.txt").exists());
    assert!(consume_windows_cloud_cleanup_delete_marker(
        config_dir.path(),
        "remote.txt",
    ));
}

#[tokio::test]
async fn windows_cloud_projection_preserves_local_edit_over_remote_change() {
    let config_dir = tempfile::tempdir().unwrap();
    let sync_root = tempfile::tempdir().unwrap();
    let (_blocks, provider) = fresh_test_provider().await;
    write_provider_file(&provider, "remote.txt", b"new bytes")
        .await
        .unwrap();
    std::fs::write(sync_root.path().join("remote.txt"), b"local edit").unwrap();
    let previous = vec![WindowsCloudLocalStateEntry {
        path: "remote.txt".to_string(),
        kind: "file".to_string(),
        size: 9,
        sha256: Some(to_hex(&hashtree_core::sha256(b"old bytes"))),
        provider_version: None,
    }];
    let entries = vec![WindowsCloudExpectedEntry {
        path: "remote.txt".to_string(),
        kind: "file",
        size: 9,
        version: "remote-v2".to_string(),
    }];

    let removed = windows_cloud_remove_changed_synced_local_files(
        config_dir.path(),
        sync_root.path(),
        &provider,
        &entries,
        &previous,
        &BTreeSet::new(),
    )
    .await
    .unwrap();

    assert_eq!(removed.len(), 0);
    assert_eq!(
        std::fs::read(sync_root.path().join("remote.txt")).unwrap(),
        b"local edit"
    );
}

#[tokio::test]
async fn windows_cloud_upsert_prunes_ignored_local_tree_from_provider() {
    let (_blocks, provider) = fresh_test_provider().await;
    write_provider_file(&provider, ".Trash-1000/files/removed.txt", b"trash")
        .await
        .unwrap();
    write_provider_file(&provider, "keep.txt", b"keep")
        .await
        .unwrap();

    let sync_root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(sync_root.path().join(".Trash-1000").join("files")).unwrap();
    std::fs::write(
        sync_root
            .path()
            .join(".Trash-1000")
            .join("files")
            .join("removed.txt"),
        b"trash",
    )
    .unwrap();

    assert!(
        apply_windows_cloud_upsert(
            &provider,
            sync_root.path(),
            ".Trash-1000",
            &BTreeSet::new(),
        )
        .await
        .unwrap()
    );
    let trash = ".Trash-1000".to_string();
    let keep = "keep.txt".to_string();
    assert!(provider.item(&trash).await.is_err());
    assert!(provider.item(&keep).await.is_ok());
}

#[tokio::test]
async fn windows_cloud_provider_prune_removes_ignored_merged_paths() {
    let (_blocks, provider) = fresh_test_provider().await;
    write_provider_file(&provider, "noise/.DS_Store", b"finder")
        .await
        .unwrap();
    write_provider_file(&provider, "$RECYCLE.BIN/S-1-5-21/removed.txt", b"recycle")
        .await
        .unwrap();
    write_provider_file(&provider, "keep.txt", b"keep")
        .await
        .unwrap();

    let pruned = prune_ignored_provider_paths(&provider).await.unwrap();

    assert_eq!(
        pruned,
        vec!["$RECYCLE.BIN".to_string(), "noise/.DS_Store".to_string()]
    );
    let recycle = "$RECYCLE.BIN".to_string();
    let noise = "noise".to_string();
    let keep = "keep.txt".to_string();
    assert!(provider.item(&recycle).await.is_err());
    assert!(provider.item(&noise).await.is_ok());
    assert!(provider.item(&keep).await.is_ok());
}

#[tokio::test]
async fn windows_cloud_event_delete_skips_when_local_directory_exists() {
    let (_blocks, provider) = fresh_test_provider().await;
    write_provider_file(&provider, "codex-lab/run/live.txt", b"live")
        .await
        .unwrap();
    let before = provider.current_root().await;

    let sync_root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(sync_root.path().join("codex-lab").join("run")).unwrap();

    assert!(
        !apply_windows_cloud_delete_if_local_missing(
            &provider,
            sync_root.path(),
            "codex-lab/run",
        )
        .await
        .unwrap()
    );
    assert_eq!(provider.current_root().await, before);
    assert!(
        provider
            .item(&"codex-lab/run/live.txt".to_string())
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn windows_cloud_event_delete_applies_when_local_path_is_missing() {
    let (_blocks, provider) = fresh_test_provider().await;
    write_provider_file(&provider, "codex-lab/run/gone.txt", b"gone")
        .await
        .unwrap();

    let sync_root = tempfile::tempdir().unwrap();

    assert!(
        apply_windows_cloud_delete_if_local_missing(
            &provider,
            sync_root.path(),
            "codex-lab/run",
        )
        .await
        .unwrap()
    );
    assert!(
        provider
            .item(&"codex-lab/run/gone.txt".to_string())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn root_apply_followup_skips_refresh_when_blocks_are_missing() {
    let config_dir = tempfile::tempdir().unwrap();
    let mut config = AppConfig::default();
    config.blossom_servers.clear();
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);

    let task = spawn_root_apply_followup(
        config_dir.path().to_path_buf(),
        config,
        Some("not-a-cid".to_string()),
        None,
        true,
        "test_refresh",
        Some(tx),
    )
    .expect("followup should be spawned");

    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(200), rx.recv())
            .await
            .is_err()
    );
    task.abort();
    let _ = task.await;
}

#[tokio::test]
async fn blossom_can_complete_while_fips_block_search_is_still_pending() {
    let fips = Box::pin(std::future::pending::<Result<DownloadReport, String>>());
    let blossom = Box::pin(std::future::ready(Ok(DownloadReport {
        total_hashes: 1,
        fetched: 1,
        already_local: 0,
    })));

    let outcome = tokio::time::timeout(
        std::time::Duration::from_millis(100),
        first_successful_block_download(Some(fips), Some(blossom)),
    )
    .await
    .expect("Blossom must not wait behind the FIPS timeout")
    .expect("Blossom download should succeed");

    assert_eq!(outcome.transport, BlockDownloadTransport::Blossom);
    assert_eq!(outcome.report.fetched, 1);
}

#[tokio::test]
async fn concurrent_block_download_preserves_an_earlier_transport_error() {
    let fips = Box::pin(std::future::ready(Err("fips unavailable".to_string())));
    let blossom = Box::pin(async {
        tokio::task::yield_now().await;
        Ok(DownloadReport::default())
    });

    let outcome = first_successful_block_download(Some(fips), Some(blossom))
        .await
        .expect("Blossom download should succeed after FIPS failure");

    assert_eq!(outcome.transport, BlockDownloadTransport::Blossom);
    assert_eq!(outcome.prior_errors.len(), 1);
    assert_eq!(outcome.prior_errors[0].transport, BlockDownloadTransport::Fips);
    assert_eq!(outcome.prior_errors[0].message, "fips unavailable");
}

#[test]
fn applied_or_stale_current_drive_root_schedules_followup() {
    let expected = DriveRootFollowupPlan {
        pull_blocks: true,
        refresh_projection: true,
    };

    assert_eq!(drive_root_followup_plan(false, true), expected);
    assert_eq!(
        drive_root_followup_plan(true, false),
        expected
    );
}

#[test]
fn startup_root_sync_collects_unsynced_remote_roots() {
    let config_dir = tempfile::tempdir().unwrap();
    let store = FsBlobStore::new(config_dir.path().join("blocks")).unwrap();
    let bytes = b"transferred root";
    let hash = hashtree_core::sha256(bytes);
    let synced_cid = hashtree_core::to_hex(&hash);
    store.put_sync(hash, bytes).unwrap();
    let synced = AppKeyRootRef::legacy(synced_cid.clone(), 10, 1);
    let needs_sync = AppKeyRootRef::legacy("needs-sync", 20, 1);
    let duplicate = AppKeyRootRef::legacy("needs-sync", 21, 1);
    let mut projected = AppKeyRootRef::legacy("local-only", 30, 1);
    projected.local_only = true;
    let mut drive = Drive {
        root_scope_id: iris_drive_core::NostrIdentityId::new_v4().to_string(),
        drive_id: PRIMARY_DRIVE_ID.to_string(),
        display_name: "My Drive".to_string(),
        role: DriveRole::Owner,
        app_key_roots: BTreeMap::new(),
        last_root_cid: None,
        key_hex: None,
    };
    drive.app_key_roots.insert("device-a".to_string(), synced);
    drive
        .app_key_roots
        .insert("device-b".to_string(), needs_sync);
    drive.app_key_roots.insert("device-c".to_string(), duplicate);
    drive
        .app_key_roots
        .insert("device-d".to_string(), projected);
    let mut config = AppConfig::default();
    config.drives.push(drive);
    record_block_sync(
        config_dir.path(),
        &synced_cid,
        "fips",
        &DownloadReport::default(),
    );

    let roots = startup_root_cids_needing_sync(config_dir.path(), &config);

    assert_eq!(roots, vec!["needs-sync".to_string()]);
    record_block_sync_error(
        config_dir.path(),
        &synced_cid,
        "a nested block became unavailable",
    );
    write_daemon_status(config_dir.path(), json!({"event": "heartbeat"}));
    assert!(!root_has_successful_block_sync(
        config_dir.path(),
        &synced_cid
    ));
    record_block_sync(
        config_dir.path(),
        &synced_cid,
        "blossom",
        &DownloadReport::default(),
    );
    assert!(root_has_successful_block_sync(
        config_dir.path(),
        &synced_cid
    ));
    store.delete_sync(&hash).unwrap();
    assert!(startup_root_cids_needing_sync(config_dir.path(), &config).contains(&synced_cid));
}

#[test]
fn startup_root_sync_retries_failed_remote_roots() {
    let config_dir = tempfile::tempdir().unwrap();
    let mut drive = Drive {
        root_scope_id: iris_drive_core::NostrIdentityId::new_v4().to_string(),
        drive_id: PRIMARY_DRIVE_ID.to_string(),
        display_name: "My Drive".to_string(),
        role: DriveRole::Owner,
        app_key_roots: BTreeMap::new(),
        last_root_cid: None,
        key_hex: None,
    };
    drive.app_key_roots.insert(
        "device-a".to_string(),
        AppKeyRootRef::legacy("failed-root", 10, 1),
    );
    let mut config = AppConfig::default();
    config.drives.push(drive);
    record_block_sync_error(config_dir.path(), "failed-root", "timed out after 15s");

    let roots = startup_root_cids_needing_sync(config_dir.path(), &config);

    assert_eq!(roots, vec!["failed-root".to_string()]);
}

#[test]
fn pending_block_repair_stops_for_a_superseded_or_revoked_peer() {
    let dir = tempfile::tempdir().unwrap();
    let mut profile = iris_drive_core::Profile::create(dir.path(), Some("local".into())).unwrap();
    let peer = nostr_sdk::Keys::generate().public_key().to_hex();
    profile.approve_app_key(&peer, Some("peer".into())).unwrap();
    let initial = profile.state.clone();
    let mut drive = Drive::primary(initial.root_scope_id());
    drive
        .app_key_roots
        .insert(peer.clone(), AppKeyRootRef::legacy("original", 1, 1));
    let mut config = AppConfig {
        profile: Some(initial.clone()),
        drives: vec![drive],
        ..AppConfig::default()
    };
    let expected = [(peer.clone(), "original".into(), 0)];
    assert!(is_current_peer_block_repair(
        &config, &initial, "original", &expected
    ));
    config.drives[0]
        .app_key_roots
        .get_mut(&peer)
        .unwrap()
        .app_key_seq = 2;
    assert!(!is_current_peer_block_repair(
        &config, &initial, "original", &expected
    ));
    config.drives[0]
        .app_key_roots
        .get_mut(&peer)
        .unwrap()
        .app_key_seq = 0;
    profile.revoke_app_key(&peer).unwrap();
    config.profile = Some(profile.state);
    assert!(!is_current_peer_block_repair(
        &config, &initial, "original", &expected
    ));
}

#[test]
fn known_remote_root_without_blocks_counts_as_pending() {
    let config_dir = tempfile::tempdir().unwrap();
    let bytes = b"pending device root";
    let hash = hashtree_core::sha256(bytes);
    let root_cid = hashtree_core::to_hex(&hash);
    let store = FsBlobStore::new(config_dir.path().join("blocks")).unwrap();
    let mut drive = Drive {
        root_scope_id: iris_drive_core::NostrIdentityId::new_v4().to_string(),
        drive_id: PRIMARY_DRIVE_ID.to_string(),
        display_name: "My Drive".to_string(),
        role: DriveRole::Owner,
        app_key_roots: BTreeMap::new(),
        last_root_cid: None,
        key_hex: None,
    };
    drive.app_key_roots.insert(
        "device-a".to_string(),
        AppKeyRootRef::legacy(root_cid.clone(), 10, 1),
    );
    let config = AppConfig {
        drives: vec![drive],
        ..AppConfig::default()
    };

    assert_eq!(
        remote_root_blocks_pending_count(config_dir.path(), &config),
        1
    );

    store.put_sync(hash, bytes).unwrap();
    record_block_sync(
        config_dir.path(),
        &root_cid,
        "fips",
        &DownloadReport::default(),
    );

    assert_eq!(
        remote_root_blocks_pending_count(config_dir.path(), &config),
        0
    );
}

#[tokio::test]
async fn windows_cloud_upsert_skips_matching_existing_file() {
    let (_blocks, provider) = fresh_test_provider().await;
    write_provider_file(&provider, "remote.txt", b"same")
        .await
        .unwrap();
    let before = provider.current_root().await;

    let sync_root = tempfile::tempdir().unwrap();
    std::fs::write(sync_root.path().join("remote.txt"), b"same").unwrap();

    assert!(
        !apply_windows_cloud_upsert(
            &provider,
            sync_root.path(),
            "remote.txt",
            &BTreeSet::new(),
        )
        .await
        .unwrap()
    );
    assert_eq!(provider.current_root().await, before);
}

#[tokio::test]
async fn windows_cloud_upsert_skips_existing_directory() {
    let (_blocks, provider) = fresh_test_provider().await;
    create_provider_dir(&provider, "existing").await.unwrap();
    let before = provider.current_root().await;

    let sync_root = tempfile::tempdir().unwrap();
    std::fs::create_dir(sync_root.path().join("existing")).unwrap();

    assert!(
        !apply_windows_cloud_upsert(&provider, sync_root.path(), "existing", &BTreeSet::new(),)
            .await
            .unwrap()
    );
    assert_eq!(provider.current_root().await, before);
}

#[tokio::test]
async fn windows_cloud_upsert_skips_stale_cached_placeholder() {
    let (_blocks, provider) = fresh_test_provider().await;
    let before = provider.current_root().await;

    let sync_root = tempfile::tempdir().unwrap();
    std::fs::write(sync_root.path().join("remote-deleted.txt"), b"stale").unwrap();
    let placeholder_paths = BTreeSet::from(["remote-deleted.txt".to_string()]);

    assert!(
        !apply_windows_cloud_upsert(
            &provider,
            sync_root.path(),
            "remote-deleted.txt",
            &placeholder_paths,
        )
        .await
        .unwrap()
    );
    assert_eq!(provider.current_root().await, before);
    assert!(
        provider
            .item(&"remote-deleted.txt".to_string())
            .await
            .is_err()
    );
}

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
