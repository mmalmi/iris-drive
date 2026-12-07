use super::*;

#[tokio::test]
async fn device_approval_handoff_creates_a_publishable_empty_main_root() {
    let cfg_dir = tempdir().unwrap();
    let account = init_config_with_account(cfg_dir.path());
    let mut daemon = Daemon::open(cfg_dir.path()).unwrap();

    let report = daemon
        .materialize_primary_merged_root_for_device_approval()
        .await
        .unwrap()
        .expect("empty profiles still need an explicit root handoff");

    assert_eq!(report.file_count, 0);
    let root = daemon
        .config()
        .drive(PRIMARY_DRIVE_ID)
        .unwrap()
        .app_key_roots
        .get(&account.state.app_key_pubkey)
        .unwrap();
    assert!(!root.local_only);
    assert!(Cid::parse(&root.root_cid).unwrap().is_encrypted());
    assert!(
        daemon
            .materialize_primary_merged_root_for_device_approval()
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn materialize_primary_merged_root_converges_accepted_remote_files() {
    let cfg_dir = tempdir().unwrap();
    let mut account = init_config_with_account(cfg_dir.path());
    let remote = Identity::generate(cfg_dir.path().join("remote.key")).pubkey_hex();
    let mut daemon = Daemon::open(cfg_dir.path()).unwrap();

    let local_dir = tempdir().unwrap();
    std::fs::write(local_dir.path().join("mac.txt"), b"from mac").unwrap();
    daemon.import_source_dir(local_dir.path()).await.unwrap();

    let remote_dir = tempdir().unwrap();
    std::fs::write(remote_dir.path().join("pixel.txt"), b"from pixel").unwrap();
    let remote_meta = DriveRootMeta {
        schema: DriveRootMeta::SCHEMA,
        drive_id: PRIMARY_DRIVE_ID.into(),
        app_key_pubkey: remote.clone(),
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
    drop(daemon);

    account
        .approve_app_key(&remote, Some("Pixel".into()))
        .unwrap();
    let mut config = AppConfig::load_or_default(config_path_in(cfg_dir.path())).unwrap();
    config.profile = Some(account.state.clone());
    let mut drive = config.drive(PRIMARY_DRIVE_ID).unwrap().clone();
    drive.app_key_roots.insert(
        remote.clone(),
        AppKeyRootRef::from_meta(remote_root.to_string(), 100, &remote_meta),
    );
    config.upsert_drive(drive);
    config.save(config_path_in(cfg_dir.path())).unwrap();

    let mut daemon = Daemon::open(cfg_dir.path()).unwrap();
    let report = daemon
        .materialize_primary_merged_root()
        .await
        .unwrap()
        .expect("merged root should become this device's next root");
    assert_eq!(report.file_count, 2);

    let root = daemon
        .config()
        .drive(PRIMARY_DRIVE_ID)
        .unwrap()
        .app_key_roots
        .get(&account.state.app_key_pubkey)
        .unwrap();
    assert_eq!(root.app_key_seq, 2);
    assert!(root.local_only);
    let root_cid = Cid::parse(&root.root_cid).unwrap();
    let meta = crate::indexer::read_root_meta(daemon.tree(), &root_cid)
        .await
        .unwrap()
        .expect("materialized root has causal metadata");
    assert!(meta.local_only);
    assert_eq!(
        meta.observed
            .get(&remote)
            .map(|observed| observed.root_cid.clone()),
        Some(remote_root.to_string())
    );
    let (files, _) = crate::merge::walk_app_key_tree(daemon.tree(), &root_cid)
        .await
        .unwrap();
    assert_eq!(
        files
            .iter()
            .map(|file| file.path.as_str())
            .collect::<Vec<_>>(),
        vec!["mac.txt", "pixel.txt"]
    );

    account.revoke_app_key(&remote).unwrap();
    let mut converged = daemon.config().clone();
    converged.profile = Some(account.state.clone());
    converged
        .drives
        .iter_mut()
        .find(|drive| drive.drive_id == PRIMARY_DRIVE_ID)
        .unwrap()
        .app_key_roots
        .remove(&remote);
    converged.save(config_path_in(cfg_dir.path())).unwrap();

    let daemon = Daemon::open(cfg_dir.path()).unwrap();
    let view = crate::primary_merged_view(daemon.tree(), daemon.config())
        .await
        .unwrap();
    assert_eq!(
        view.view
            .files
            .iter()
            .map(|entry| entry.path.as_str())
            .collect::<Vec<_>>(),
        vec!["mac.txt", "pixel.txt"]
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn device_approval_handoff_materializes_complete_publishable_view_once() {
    let cfg_dir = tempdir().unwrap();
    let mut account = init_config_with_account(cfg_dir.path());
    let remote = Identity::generate(cfg_dir.path().join("remote-approval.key")).pubkey_hex();
    let mut daemon = Daemon::open(cfg_dir.path()).unwrap();

    let local_dir = tempdir().unwrap();
    std::fs::write(local_dir.path().join("ios.txt"), b"from ios").unwrap();
    daemon.import_source_dir(local_dir.path()).await.unwrap();
    let remote_dir = tempdir().unwrap();
    std::fs::write(remote_dir.path().join("web.txt"), b"from web").unwrap();
    let remote_meta = DriveRootMeta {
        schema: DriveRootMeta::SCHEMA,
        drive_id: PRIMARY_DRIVE_ID.into(),
        app_key_pubkey: remote.clone(),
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
    drop(daemon);

    account
        .approve_app_key(&remote, Some("Web".into()))
        .unwrap();
    let mut config = AppConfig::load_or_default(config_path_in(cfg_dir.path())).unwrap();
    config.profile = Some(account.state.clone());
    let mut drive = config.drive(PRIMARY_DRIVE_ID).unwrap().clone();
    drive.app_key_roots.insert(
        remote.clone(),
        AppKeyRootRef::from_meta(remote_root.to_string(), 100, &remote_meta),
    );
    config.upsert_drive(drive);
    config.save(config_path_in(cfg_dir.path())).unwrap();

    let mut daemon = Daemon::open(cfg_dir.path()).unwrap();
    let report = daemon
        .materialize_primary_merged_root_for_device_approval()
        .await
        .unwrap()
        .expect("two-AppKey view needs a handoff snapshot");
    assert_eq!(report.file_count, 2);
    let root = daemon
        .config()
        .drive(PRIMARY_DRIVE_ID)
        .unwrap()
        .app_key_roots
        .get(&account.state.app_key_pubkey)
        .unwrap();
    assert!(!root.local_only);
    let remote_root_string = remote_root.to_string();
    assert_eq!(
        root.observed
            .get(&remote)
            .map(|seen| seen.root_cid.as_str()),
        Some(remote_root_string.as_str())
    );
    let cid = Cid::parse(&root.root_cid).unwrap();
    let (files, _) = crate::merge::walk_app_key_tree(daemon.tree(), &cid)
        .await
        .unwrap();
    assert_eq!(
        files
            .iter()
            .map(|file| file.path.as_str())
            .collect::<Vec<_>>(),
        vec!["ios.txt", "web.txt"]
    );
    assert!(
        daemon
            .materialize_primary_merged_root_for_device_approval()
            .await
            .unwrap()
            .is_none(),
        "approval publish retries must reuse the already complete root"
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn materialize_primary_merged_root_is_idempotent_with_shared_folders() {
    let cfg_dir = tempdir().unwrap();
    let mut account = init_config_with_account(cfg_dir.path());
    let remote = Identity::generate(cfg_dir.path().join("remote-shared.key")).pubkey_hex();

    let local_dir = tempdir().unwrap();
    std::fs::create_dir_all(local_dir.path().join("Shared/TeamNotes")).unwrap();
    std::fs::write(
        local_dir.path().join("Shared/TeamNotes/plan.txt"),
        b"team plan",
    )
    .unwrap();
    std::fs::write(local_dir.path().join("personal.txt"), b"from mac").unwrap();
    {
        let mut daemon = Daemon::open(cfg_dir.path()).unwrap();
        daemon.import_source_dir(local_dir.path()).await.unwrap();
    }

    crate::share_actions::dispatch_share_action_with_content(
        cfg_dir.path(),
        crate::ShareAction::CreateShare {
            source_path: "Shared/TeamNotes".into(),
            display_name: None,
        },
        10,
    )
    .await
    .unwrap();
    crate::shared_content::prepare_shared_folder_roots(cfg_dir.path())
        .await
        .unwrap();

    let remote_dir = tempdir().unwrap();
    std::fs::write(remote_dir.path().join("from-iphone.txt"), b"from iphone").unwrap();
    let remote_meta = DriveRootMeta {
        schema: DriveRootMeta::SCHEMA,
        drive_id: PRIMARY_DRIVE_ID.into(),
        app_key_pubkey: remote.clone(),
        app_key_seq: 1,
        dck_generation: 1,
        local_only: false,
        parents: Vec::new(),
        observed: BTreeMap::new(),
        created_at: 100,
    };
    let remote_root = {
        let daemon = Daemon::open(cfg_dir.path()).unwrap();
        crate::indexer::index_dir_with_history_and_meta(
            daemon.tree(),
            remote_dir.path(),
            None,
            100,
            Some(&remote_meta),
        )
        .await
        .unwrap()
    };

    account
        .approve_app_key(&remote, Some("iPhone".into()))
        .unwrap();
    let mut config = AppConfig::load_or_default(config_path_in(cfg_dir.path())).unwrap();
    config.profile = Some(account.state.clone());
    let mut drive = config.drive(PRIMARY_DRIVE_ID).unwrap().clone();
    drive.app_key_roots.insert(
        remote.clone(),
        AppKeyRootRef::from_meta(remote_root.to_string(), 100, &remote_meta),
    );
    config.upsert_drive(drive);
    config.save(config_path_in(cfg_dir.path())).unwrap();

    let mut daemon = Daemon::open(cfg_dir.path()).unwrap();
    let first = daemon
        .materialize_primary_merged_root()
        .await
        .unwrap()
        .expect("merged root with shared folder should materialize once");
    assert_eq!(
        first.file_count, 2,
        "materialized personal root must keep all personal files (not empty delta)"
    );
    let seq_after_first = daemon
        .config()
        .drive(PRIMARY_DRIVE_ID)
        .unwrap()
        .app_key_roots
        .get(&account.state.app_key_pubkey)
        .unwrap()
        .app_key_seq;

    let second = daemon.materialize_primary_merged_root().await.unwrap();
    assert!(
        second.is_none(),
        "second materialize_primary_merged_root with shared folders must converge and return None"
    );
    let seq_after_second = daemon
        .config()
        .drive(PRIMARY_DRIVE_ID)
        .unwrap()
        .app_key_roots
        .get(&account.state.app_key_pubkey)
        .unwrap()
        .app_key_seq;
    assert_eq!(seq_after_first, seq_after_second);

    let approval_first = daemon
        .materialize_primary_merged_root_for_device_approval()
        .await
        .unwrap()
        .expect("approval handoff should produce publishable personal root");
    assert_eq!(approval_first.file_count, 2);
    let approval_second = daemon
        .materialize_primary_merged_root_for_device_approval()
        .await
        .unwrap();
    assert!(
        approval_second.is_none(),
        "second approval materialization with shared folders must be idempotent"
    );
}
