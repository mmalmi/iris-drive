#[test]
fn direct_root_state_request_timeout_keeps_followup_on_block_pull_path() {
    let config = AppConfig {
        blossom_servers: Vec::new(),
        ..AppConfig::default()
    };

    assert!(DIRECT_ROOT_STATE_REQUEST_SEND_TIMEOUT_SECS < event_block_pull_timeout_secs(&config));
    const { assert!(DIRECT_ROOT_STATE_REQUEST_SEND_TIMEOUT_SECS <= 1) };
}

#[test]
fn direct_root_recovery_state_request_bypasses_short_throttle() {
    let root_scope_id = format!(
        "test-{}",
        iris_drive_core::NostrIdentityId::new_v4()
    );

    assert!(should_publish_direct_root_state_request(
        &root_scope_id,
        ["peer-a"],
        false,
    ));
    assert!(!should_publish_direct_root_state_request(
        &root_scope_id,
        ["peer-a"],
        false,
    ));
    assert!(should_publish_direct_root_state_request(
        &root_scope_id,
        ["peer-b"],
        false,
    ));
    assert!(should_publish_direct_root_state_request(
        &root_scope_id,
        ["peer-a"],
        true,
    ));
    assert!(!should_publish_direct_root_state_request(
        &root_scope_id,
        ["peer-a"],
        false,
    ));
}

#[tokio::test]
async fn provider_root_wake_listener_reads_fragmented_payload() {
    use tokio::io::AsyncWriteExt as _;

    let config_dir = tempfile::tempdir().unwrap();
    let (mut rx, task, _status) = start_provider_root_wake_listener(config_dir.path())
        .await
        .unwrap();
    let wake_path = iris_drive_core::paths::provider_root_wake_path_in(config_dir.path());
    let endpoint: Value = serde_json::from_slice(&std::fs::read(wake_path).unwrap()).unwrap();
    let port = u16::try_from(endpoint["port"].as_u64().unwrap()).unwrap();
    let payload = json!({
        "root_cid": "root-fragmented",
        "file_count": 7,
        "top_level_entries": 2,
        "staged": true,
    });
    let bytes = serde_json::to_vec(&payload).unwrap();
    let split = bytes.len() / 2;
    let mut stream = tokio::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port))
        .await
        .unwrap();
    stream.write_all(&bytes[..split]).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    stream.write_all(&bytes[split..]).await.unwrap();
    stream.shutdown().await.unwrap();

    let received = tokio::time::timeout(std::time::Duration::from_secs(1), rx.recv())
        .await
        .unwrap()
        .unwrap();
    task.abort();

    assert_eq!(received, Some(payload));
}

#[test]
fn guest_held_shared_folder_root_uses_shared_folder_followup_key() {
    let dir = tempfile::tempdir().unwrap();
    let owner_keys = nostr_sdk::Keys::generate();
    let guest_keys = nostr_sdk::Keys::generate();
    let guest_pk = guest_keys.public_key().to_hex();
    let owner_pk = owner_keys.public_key().to_hex();
    let owner_id = iris_drive_core::NostrIdentityId::new_v4();
    let mut folder = iris_drive_core::create_shared_folder(
        &owner_keys,
        owner_id,
        "Cabin",
        "Cabin",
        None,
        vec![],
        10,
    )
    .unwrap();
    let link = iris_drive_core::share_join::ShareJoinLink::new(
        &folder,
        &owner_pk,
        iris_drive_core::ShareRole::Editor,
    )
    .unwrap();
    let link_pk = link.pubkey().unwrap();
    folder.access.grants.push(iris_drive_core::ShareAccessGrant {
        target: iris_drive_core::ShareAccessTarget::Pubkey {
            pubkey: link_pk.clone(),
        },
        status: iris_drive_core::ShareMemberStatus::Active,
        role: iris_drive_core::ShareRole::Editor,
        display_name: Some(iris_drive_core::guest_room::LINK_LABEL.into()),
        representative_npub_hint: None,
    });
    folder.guest_room =
        serde_json::from_value(json!({ "device": guest_pk, "links": [link_pk] })).unwrap();
    folder.app_key_roots.insert(
        owner_pk,
        iris_drive_core::AppKeyRootRef {
            root_cid: "owner-root-v2".into(),
            dck_generation: 1,
            app_key_seq: 2,
            published_at: 30,
            parents: Vec::new(),
            observed: std::collections::BTreeMap::new(),
            local_only: false,
        },
    );
    let mut join_store = iris_drive_core::share_join::ShareJoinStore::default();
    join_store.received.push(link);
    join_store.save(dir.path()).unwrap();
    let config = AppConfig {
        profile: Some(iris_drive_core::ProfileState {
            profile_id: iris_drive_core::NostrIdentityId::new_v4(),
            app_key_pubkey: guest_pk,
            app_key_link_secret: String::new(),
            authorization_state: iris_drive_core::AppKeyAuthorizationState::Authorized,
            app_key_label: None,
            app_keys: None,
            profile_roster_ops: Vec::new(),
            profile_roster_projection: None,
            outbound_app_key_link_request: None,
            inbound_app_key_link_requests: Vec::new(),
            handled_app_key_link_requests: Vec::new(),
            pending_device_approval_receipts: Vec::new(),
        }),
        shared_folders: vec![folder],
        ..AppConfig::default()
    };
    config.save(config_path_in(dir.path())).unwrap();
    let loaded = AppConfig::load_or_default(config_path_in(dir.path())).unwrap();

    let key = root_apply_followup_key(&loaded, Some("owner-root-v2"), true);
    assert!(
        matches!(key, Some(RootApplyFollowupKey::SharedFolder(ref versions)) if versions.len() == 1 && versions[0].cid == "owner-root-v2"),
        "expected SharedFolder followup key for guest-held share root, got {key:?}"
    );
}
