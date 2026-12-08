use std::collections::HashSet;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use nostr_sdk::{Event, EventId, JsonUtil, Timestamp};
use tokio::net::TcpListener;
use tokio::sync::Mutex;
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;

use super::mesh_fallback::{bind_test_endpoint, reserve_udp_address};
use super::*;
use crate::relay_sync::{
    DriveEventPublisher, NostrIdentityRosterOpApply, apply_remote_device_approval_receipt_event,
    connect, is_device_approval_receipt_event, publish_drive_root, shutdown_client,
};
use crate::{AppConfig, AppKeyRootRef, DirectRootExchange, Drive, PRIMARY_DRIVE_ID, Profile};

async fn configure_sync_peer(endpoint: &FipsEndpoint, local_npub: &str, peer: FipsPeerConfig) {
    set_drive_fips_peer_configs(
        endpoint,
        local_npub,
        std::slice::from_ref(&peer),
        &[],
        vec![peer.clone()],
    )
    .await
    .unwrap();
}

async fn connect_sync_pair<L: Store + Send + Sync + 'static>(
    left: &FipsBlockSync<L>,
    left_key: &AppKey,
    left_addr: std::net::SocketAddrV4,
    right: &FipsBlockSync<L>,
    right_key: &AppKey,
    right_addr: std::net::SocketAddrV4,
) {
    let left_npub = left_key.pubkey_bech32();
    let right_npub = right_key.pubkey_bech32();
    let left_peer = FipsPeerConfig {
        npub: right_npub.clone(),
        udp_addresses: vec![right_addr.to_string()],
    };
    let right_peer = FipsPeerConfig {
        npub: left_npub.clone(),
        udp_addresses: vec![left_addr.to_string()],
    };
    if left_npub < right_npub {
        configure_sync_peer(right.endpoint.as_ref(), &right_npub, right_peer).await;
        configure_sync_peer(left.endpoint.as_ref(), &left_npub, left_peer).await;
    } else {
        configure_sync_peer(left.endpoint.as_ref(), &left_npub, left_peer).await;
        configure_sync_peer(right.endpoint.as_ref(), &right_npub, right_peer).await;
    }
    tokio::time::timeout(Duration::from_secs(10), async {
        while !left.connected_peer_ids().await.contains(&right_npub)
            || !right.connected_peer_ids().await.contains(&left_npub)
        {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("FIPS endpoints should connect");
}

async fn spawn_local_relay(
    accept_events: bool,
) -> (String, Arc<Mutex<Vec<Event>>>, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let received = Arc::new(Mutex::new(Vec::<Event>::new()));
    let received_bg = received.clone();
    let task = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let received = received_bg.clone();
            tokio::spawn(async move {
                let Ok(ws) = accept_async(stream).await else {
                    return;
                };
                let (mut tx, mut rx) = ws.split();
                while let Some(Ok(msg)) = rx.next().await {
                    let text = match msg {
                        Message::Text(text) => text,
                        Message::Ping(payload) => {
                            let _ = tx.send(Message::Pong(payload)).await;
                            continue;
                        }
                        Message::Close(_) => break,
                        _ => continue,
                    };
                    let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) else {
                        continue;
                    };
                    if val.get(0).and_then(serde_json::Value::as_str) == Some("EVENT")
                        && let Some(ev) = val.get(1)
                    {
                        let id = ev["id"].as_str().unwrap_or_default().to_string();
                        if accept_events && let Ok(parsed) = Event::from_json(ev.to_string()) {
                            received.lock().await.push(parsed);
                        }
                        let reason = if accept_events {
                            ""
                        } else {
                            "blocked: test reject"
                        };
                        let ok = serde_json::json!(["OK", id, accept_events, reason]).to_string();
                        let _ = tx.send(Message::Text(ok)).await;
                    }
                }
            });
        }
    });
    (format!("ws://{addr}"), received, task)
}

async fn wait_for_pubsub_event_ids<L: Store + Send + Sync + 'static>(
    sync: &FipsBlockSync<L>,
    expected: &HashSet<EventId>,
) -> Vec<Event> {
    let mut remaining = expected.clone();
    let mut delivered = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), async {
        while !remaining.is_empty() {
            let message = sync.recv_nostr_pubsub_event().await;
            if remaining.remove(&message.event.id) {
                delivered.push(message.event);
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for FIPS pubsub events: {remaining:?}"));
    delivered
}

fn setup_approved_pair(
    admin_dir: &Path,
    linked_dir: &Path,
) -> (
    Profile,
    Profile,
    crate::profile::PendingDeviceApprovalReceipt,
    Event,
) {
    let mut admin = Profile::create(admin_dir, Some("Admin".into())).unwrap();
    let mut linked = Profile::link_to_profile(
        linked_dir,
        admin.state.profile_id,
        admin.state.app_key_pubkey.clone(),
        Some("Linked".into()),
    )
    .unwrap();
    let approval = crate::app_key_link_transport::create_app_key_approval_bootstrap(
        linked.app_key.keys(),
        linked.state.app_key_label.as_deref(),
    )
    .unwrap();
    linked
        .state
        .queue_outbound_app_key_link_request(
            admin.state.app_key_pubkey.clone(),
            &crate::profile::app_key_link_invite_pubkey(&admin.state.app_key_link_secret).unwrap(),
            Timestamp::now().as_secs() + 86_400,
            approval.url,
            approval.request_keys.secret_key().to_secret_hex(),
        )
        .unwrap();
    admin
        .approve_device_bootstrap(&approval.bootstrap, linked.state.app_key_label.clone())
        .unwrap();
    let pending_receipt = admin
        .state
        .pending_device_approval_receipts
        .last()
        .cloned()
        .unwrap();
    let receipt_event = Event::from_json(&pending_receipt.event_json).unwrap();
    (admin, linked, pending_receipt, receipt_event)
}

fn test_fips_settings() -> FipsTransportSettings {
    FipsTransportSettings {
        enable_mesh_pubsub: true,
        ..FipsTransportSettings::default()
    }
}

#[tokio::test]
async fn drive_event_publisher_routes_roster_receipt_ack_and_root_to_both_fips_and_relay() {
    let admin_dir = tempfile::tempdir().unwrap();
    let linked_dir = tempfile::tempdir().unwrap();
    let (admin, mut linked, pending_receipt, receipt_event) =
        setup_approved_pair(admin_dir.path(), linked_dir.path());
    let mut linked_config = AppConfig {
        profile: Some(linked.state.clone()),
        ..AppConfig::default()
    };
    assert_eq!(
        apply_remote_device_approval_receipt_event(&mut linked_config, &receipt_event).unwrap(),
        NostrIdentityRosterOpApply::Applied
    );
    linked.state = linked_config.profile.clone().unwrap();
    for op in &admin.state.profile_roster_ops {
        let op_event = Event::from_json(&op.event_json).unwrap();
        let _ = crate::relay_sync::apply_remote_nostr_identity_roster_op_event(
            &mut linked_config,
            &op_event,
        )
        .unwrap();
    }
    linked.state = linked_config.profile.clone().unwrap();
    let ack_event = crate::app_key_link_transport::device_approval_applied_ack_events(
        &linked.state,
        linked.app_key.keys(),
        Timestamp::now().as_secs(),
    )
    .unwrap()
    .pop()
    .unwrap();

    let admin_config = AppConfig {
        profile: Some(admin.state.clone()),
        drives: vec![Drive::primary(admin.state.root_scope_id())],
        ..AppConfig::default()
    };
    admin_config.save(config_path_in(admin_dir.path())).unwrap();
    linked_config
        .save(config_path_in(linked_dir.path()))
        .unwrap();

    let rendezvous = reserve_udp_address();
    let (admin_addr, linked_addr) = (reserve_udp_address(), reserve_udp_address());
    let admin_bound = bind_test_endpoint(
        &admin.app_key,
        "pubsub-router-test",
        rendezvous,
        admin_addr,
        false,
    )
    .await
    .unwrap();
    let linked_bound = bind_test_endpoint(
        &linked.app_key,
        "pubsub-router-test",
        rendezvous,
        linked_addr,
        false,
    )
    .await
    .unwrap();
    let admin_sync = FipsBlockSync::start_with_bound_endpoint(
        admin_bound,
        Arc::new(MemoryStore::new()),
        &admin_config,
        test_fips_settings(),
        None,
    )
    .await
    .unwrap();
    let linked_sync = FipsBlockSync::start_with_bound_endpoint(
        linked_bound,
        Arc::new(MemoryStore::new()),
        &linked_config,
        test_fips_settings(),
        None,
    )
    .await
    .unwrap();
    admin_sync.register_drive_pubsub_client(admin_dir.path());
    admin_sync
        .admit_drive_feed_peers(admin_sync.drive_feed_peer_identities(), Vec::new())
        .await;
    linked_sync
        .admit_drive_feed_peers(linked_sync.drive_feed_peer_identities(), Vec::new())
        .await;
    connect_sync_pair(
        &admin_sync,
        &admin.app_key,
        admin_addr,
        &linked_sync,
        &linked.app_key,
        linked_addr,
    )
    .await;
    // Wait until FIPS pubsub connects the Drive feed between both endpoints.
    tokio::time::timeout(Duration::from_secs(10), async {
        while admin_sync.mesh_peer_count() == 0 || linked_sync.mesh_peer_count() == 0 {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("FIPS pubsub link should establish");

    let (relay_url, relay_events, relay_task) = spawn_local_relay(true).await;
    let client = connect(&[relay_url]).await.unwrap();
    let publisher = DriveEventPublisher::for_config_dir(admin_dir.path(), &client);
    assert!(publisher.has_fips_route());

    let roster_ids = publisher
        .publish_nostr_identity_roster_ops(&admin.state.profile_roster_ops)
        .await
        .unwrap();
    let receipt_id = publisher
        .publish_pending_device_approval_receipt(&pending_receipt)
        .await
        .unwrap();
    let ack_id = publisher
        .publish_device_approval_applied_ack(&ack_event)
        .await
        .unwrap();
    let root_ref = AppKeyRootRef::legacy(
        format!("{}:{}", "a".repeat(64), "b".repeat(64)),
        i64::try_from(Timestamp::now().as_secs()).unwrap(),
        1,
    );
    let root_id = publish_drive_root(
        admin_dir.path(),
        &client,
        admin.app_key.keys(),
        &admin.state.root_scope_id(),
        PRIMARY_DRIVE_ID,
        &root_ref,
        &[
            admin.state.app_key_pubkey.clone(),
            linked.state.app_key_pubkey.clone(),
        ],
    )
    .await
    .unwrap();

    let mut expected: HashSet<EventId> = roster_ids.into_iter().collect();
    expected.insert(receipt_id);
    expected.insert(ack_id);
    expected.insert(root_id);

    // Every single published event reached the relay AND arrived on Linked via nostr-pubsub-fips.
    let fips_delivered = wait_for_pubsub_event_ids(&linked_sync, &expected).await;
    assert_eq!(fips_delivered.len(), expected.len());
    let relay_ids: HashSet<EventId> = relay_events
        .lock()
        .await
        .iter()
        .map(|event| event.id)
        .collect();
    assert_eq!(relay_ids, expected);

    shutdown_client(&client).await;
    relay_task.abort();
    admin_sync.shutdown().await.unwrap();
    linked_sync.shutdown().await.unwrap();
}

#[tokio::test]
async fn drive_event_publisher_delivers_to_fips_when_relays_reject_and_supports_fips_only_mode() {
    let admin_dir = tempfile::tempdir().unwrap();
    let linked_dir = tempfile::tempdir().unwrap();
    let (admin, mut linked, pending_receipt, receipt_event) =
        setup_approved_pair(admin_dir.path(), linked_dir.path());
    let mut linked_config = AppConfig {
        profile: Some(linked.state.clone()),
        ..AppConfig::default()
    };
    apply_remote_device_approval_receipt_event(&mut linked_config, &receipt_event).unwrap();
    for op in &admin.state.profile_roster_ops {
        let op_event = Event::from_json(&op.event_json).unwrap();
        let _ = crate::relay_sync::apply_remote_nostr_identity_roster_op_event(
            &mut linked_config,
            &op_event,
        )
        .unwrap();
    }
    linked.state = linked_config.profile.clone().unwrap();
    let admin_config = AppConfig {
        profile: Some(admin.state.clone()),
        ..AppConfig::default()
    };

    let rendezvous = reserve_udp_address();
    let (admin_addr, linked_addr) = (reserve_udp_address(), reserve_udp_address());
    let admin_bound = bind_test_endpoint(
        &admin.app_key,
        "pubsub-router-reject-test",
        rendezvous,
        admin_addr,
        false,
    )
    .await
    .unwrap();
    let linked_bound = bind_test_endpoint(
        &linked.app_key,
        "pubsub-router-reject-test",
        rendezvous,
        linked_addr,
        false,
    )
    .await
    .unwrap();
    let admin_sync = FipsBlockSync::start_with_bound_endpoint(
        admin_bound,
        Arc::new(MemoryStore::new()),
        &admin_config,
        test_fips_settings(),
        None,
    )
    .await
    .unwrap();
    let linked_sync = FipsBlockSync::start_with_bound_endpoint(
        linked_bound,
        Arc::new(MemoryStore::new()),
        &linked_config,
        test_fips_settings(),
        None,
    )
    .await
    .unwrap();
    admin_sync
        .admit_drive_feed_peers(admin_sync.drive_feed_peer_identities(), Vec::new())
        .await;
    linked_sync
        .admit_drive_feed_peers(linked_sync.drive_feed_peer_identities(), Vec::new())
        .await;
    connect_sync_pair(
        &admin_sync,
        &admin.app_key,
        admin_addr,
        &linked_sync,
        &linked.app_key,
        linked_addr,
    )
    .await;
    tokio::time::timeout(Duration::from_secs(10), async {
        while admin_sync.mesh_peer_count() == 0 || linked_sync.mesh_peer_count() == 0 {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("FIPS pubsub link should establish");

    // 1. Relay rejects -> error is surfaced so relay retry still runs, YET FIPS peer still received the receipt.
    let (reject_url, _, reject_task) = spawn_local_relay(false).await;
    let rejecting_client = connect(&[reject_url]).await.unwrap();
    let publisher = DriveEventPublisher::for_fips_sync(&rejecting_client, Some(&admin_sync));
    let err = publisher
        .publish_pending_device_approval_receipt(&pending_receipt)
        .await
        .expect_err("rejecting relay should still surface relay error");
    assert!(
        err.to_string().contains("blocked: test reject"),
        "unexpected error: {err}"
    );
    let expected_receipt = HashSet::from([receipt_event.id]);
    wait_for_pubsub_event_ids(&linked_sync, &expected_receipt).await;
    shutdown_client(&rejecting_client).await;
    reject_task.abort();

    // 2. Pure FIPS mode (0 relays configured) succeeds through NostrPubsubRouter and delivers roster ops.
    let empty_client = connect(&[]).await.unwrap();
    let pure_fips = DriveEventPublisher::for_fips_sync(&empty_client, Some(&admin_sync));
    let roster_ids = pure_fips
        .publish_nostr_identity_roster_ops(&admin.state.profile_roster_ops)
        .await
        .expect("0-relay client with active FIPS route should succeed");
    let expected_roster: HashSet<EventId> = roster_ids.into_iter().collect();
    wait_for_pubsub_event_ids(&linked_sync, &expected_roster).await;

    // 3. 0 relays and NO FIPS route still fails closed.
    let no_transport = DriveEventPublisher::for_client(&empty_client);
    assert!(
        no_transport
            .publish_pending_device_approval_receipt(&pending_receipt)
            .await
            .is_err()
    );

    shutdown_client(&empty_client).await;
    admin_sync.shutdown().await.unwrap();
    linked_sync.shutdown().await.unwrap();
}

#[tokio::test]
async fn awaiting_approval_joiner_receives_seeded_receipt_over_fips_feed_and_outsiders_stay_excluded()
 {
    let admin_dir = tempfile::tempdir().unwrap();
    let joiner_dir = tempfile::tempdir().unwrap();
    let (mut admin, joiner, _, receipt_event) =
        setup_approved_pair(admin_dir.path(), joiner_dir.path());

    // Record an unapproved third-party inbound join request on Admin to verify
    // it is NEVER admitted to the private Drive feed.
    let outsider = AppKey::generate(admin_dir.path().join("outsider.key"));
    let outsider_bootstrap = crate::app_key_link_transport::create_app_key_approval_bootstrap(
        outsider.keys(),
        Some("Outsider"),
    )
    .unwrap();
    let invite_pubkey =
        crate::profile::app_key_link_invite_pubkey(&admin.state.app_key_link_secret).unwrap();
    admin
        .state
        .record_inbound_app_key_link_request(
            admin.state.profile_id,
            &outsider.pubkey_hex(),
            Some("Outsider".into()),
            &invite_pubkey,
            outsider_bootstrap.url,
            Timestamp::now().as_secs(),
        )
        .unwrap();

    let admin_config = AppConfig {
        profile: Some(admin.state.clone()),
        drives: vec![Drive::primary(admin.state.root_scope_id())],
        ..AppConfig::default()
    };
    let joiner_config = AppConfig {
        profile: Some(joiner.state.clone()),
        ..AppConfig::default()
    };
    admin_config.save(config_path_in(admin_dir.path())).unwrap();
    joiner_config
        .save(config_path_in(joiner_dir.path()))
        .unwrap();

    let rendezvous = reserve_udp_address();
    let (admin_addr, joiner_addr) = (reserve_udp_address(), reserve_udp_address());
    let admin_bound = bind_test_endpoint(
        &admin.app_key,
        "awaiting-feed-test",
        rendezvous,
        admin_addr,
        false,
    )
    .await
    .unwrap();
    let joiner_bound = bind_test_endpoint(
        &joiner.app_key,
        "awaiting-feed-test",
        rendezvous,
        joiner_addr,
        false,
    )
    .await
    .unwrap();
    let admin_store =
        Arc::new(hashtree_fs::FsBlobStore::new(admin_dir.path().join("blocks")).unwrap());
    let joiner_store =
        Arc::new(hashtree_fs::FsBlobStore::new(joiner_dir.path().join("blocks")).unwrap());
    let admin_sync = FipsBlockSync::start_with_bound_endpoint(
        admin_bound,
        admin_store,
        &admin_config,
        test_fips_settings(),
        None,
    )
    .await
    .unwrap();
    let joiner_sync = FipsBlockSync::start_with_bound_endpoint(
        joiner_bound,
        joiner_store,
        &joiner_config,
        test_fips_settings(),
        None,
    )
    .await
    .unwrap();

    // Security boundary assertions before any connection exists:
    let admin_feed_keys: Vec<String> = admin_sync
        .drive_feed_peer_identities()
        .into_iter()
        .map(|id| id.pubkey_hex())
        .collect();
    assert!(admin_feed_keys.contains(&joiner.app_key.pubkey_hex()));
    assert!(
        !admin_feed_keys.contains(&outsider.pubkey_hex()),
        "unapproved inbound requester must never be admitted to the private Drive feed"
    );
    assert!(
        joiner_sync.authorized_peer_identities().is_empty(),
        "joiner is still AwaitingApproval"
    );
    let joiner_feed_keys: Vec<String> = joiner_sync
        .drive_feed_peer_identities()
        .into_iter()
        .map(|id| id.pubkey_hex())
        .collect();
    assert_eq!(joiner_feed_keys, vec![admin.app_key.pubkey_hex()]);

    // Seed local events and admit feed peers BEFORE connecting endpoints (mobile DirectRootExchange path).
    let mut admin_exchange = DirectRootExchange::default();
    let mut joiner_exchange = DirectRootExchange::default();
    admin_exchange
        .announce_current_state(admin_dir.path(), &admin_sync)
        .await
        .unwrap();
    joiner_exchange
        .announce_current_state(joiner_dir.path(), &joiner_sync)
        .await
        .unwrap();

    // Connect AFTER seeding: Negentropy reconciles the approval receipt immediately.
    connect_sync_pair(
        &admin_sync,
        &admin.app_key,
        admin_addr,
        &joiner_sync,
        &joiner.app_key,
        joiner_addr,
    )
    .await;

    let expected = HashSet::from([receipt_event.id]);
    let delivered = wait_for_pubsub_event_ids(&joiner_sync, &expected).await;
    assert_eq!(delivered.len(), 1);
    assert!(is_device_approval_receipt_event(&delivered[0]));

    let mut reloaded_joiner =
        AppConfig::load_or_default(config_path_in(joiner_dir.path())).unwrap();
    assert_eq!(
        apply_remote_device_approval_receipt_event(&mut reloaded_joiner, &delivered[0]).unwrap(),
        NostrIdentityRosterOpApply::Applied
    );
    assert!(
        reloaded_joiner.profile.as_ref().unwrap().is_authorized(),
        "joiner should become authorized from the receipt received over nostr-pubsub-fips"
    );

    admin_sync.shutdown().await.unwrap();
    joiner_sync.shutdown().await.unwrap();
}
