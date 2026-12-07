use super::*;
use std::collections::BTreeSet;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::DIRECT_ROOT_APP_TOPIC;
use fips_core::PeerIdentity;
use fips_tcp::{Config as TcpConfig, ConnectionId, State};
use fips_tcp_endpoint::FipsTcpEndpoint;
use hashtree_fips_transport::{BoundFipsEndpoint, FipsPeerConfig};
use nostr_sdk::{Alphabet, SingleLetterTag, Tag, TagKind};

use super::super::control_runtime::{
    BOOTSTRAP_STREAM_LIFETIME_MS, CONTROL_POLL_INTERVAL, DRIVE_CONTROL_SERVICE_PORT, encode_record,
};
use super::mesh_fallback::{bind_test_endpoint, reserve_udp_address, wait_for_peer_connection};

#[test]
fn control_poll_interval_is_idle_safe() {
    assert!(
        CONTROL_POLL_INTERVAL >= Duration::from_millis(250),
        "TCP/FIPS control polling below 250 ms keeps mobile runtimes busy while idle"
    );
    assert_eq!(BOOTSTRAP_STREAM_LIFETIME_MS, 5_000);
}

#[tokio::test]
async fn pubsub_roster_refresh_accepts_more_contacts_than_connection_slots() {
    let local = AppKey::generate("bounded-pubsub-roster");
    let bound = bind_test_endpoint(
        &local,
        "drive-roster-test",
        reserve_udp_address(),
        reserve_udp_address(),
        false,
    )
    .await
    .unwrap();
    let peers: Vec<_> = (0..70)
        .map(|_| PeerIdentity::from_hex(&AppKey::generate("roster-contact").pubkey_hex()).unwrap())
        .collect();
    let error = DriveNostrPubsubRuntime::bind(
        bound.native_endpoint.clone(),
        Vec::new(),
        vec!["invalid-explicit-key".to_string()],
        None,
        vec![nostr_pubsub::Filter::new()],
    )
    .await
    .err()
    .expect("invalid configured rater must fail shared validation");
    assert!(
        error
            .to_string()
            .contains("invalid trusted peer reputation rater")
    );
    let mut runtime = DriveNostrPubsubRuntime::bind(
        bound.native_endpoint.clone(),
        peers.clone(),
        Vec::new(),
        None,
        vec![nostr_pubsub::Filter::new()],
    )
    .await
    .unwrap();
    runtime.set_routed_peers(peers).unwrap();
    runtime.shutdown().await;
    bound.native_endpoint.shutdown().await.unwrap();
}

#[tokio::test]
async fn authorized_control_peers_connect_before_any_record_is_queued() {
    let alice = AppKey::generate("presence-alice");
    let bob = AppKey::generate("presence-bob");
    let rendezvous = reserve_udp_address();
    let alice_addr = reserve_udp_address();
    let bob_addr = reserve_udp_address();
    let alice_bound =
        bind_test_endpoint(&alice, "drive-presence-test", rendezvous, alice_addr, false)
            .await
            .unwrap();
    let bob_bound = bind_test_endpoint(&bob, "drive-presence-test", rendezvous, bob_addr, false)
        .await
        .unwrap();
    connect_endpoint_pair(&alice_bound, &alice, alice_addr, &bob_bound, &bob, bob_addr).await;

    let mut alice_runtime = DriveControlRuntime::bind(
        alice_bound.native_endpoint.clone(),
        BTreeSet::from([bob.pubkey_bech32()]),
        BTreeSet::new(),
    )
    .await
    .unwrap();
    let mut bob_runtime = DriveControlRuntime::bind(
        bob_bound.native_endpoint.clone(),
        BTreeSet::from([alice.pubkey_bech32()]),
        BTreeSet::new(),
    )
    .await
    .unwrap();
    let mut alice_presence = alice_runtime.subscribe_presence_changes();
    let mut bob_presence = bob_runtime.subscribe_presence_changes();

    tokio::time::timeout(Duration::from_secs(2), async {
        tokio::join!(
            async {
                loop {
                    if alice_presence.borrow().contains(&bob.pubkey_bech32()) {
                        break;
                    }
                    alice_presence.changed().await.unwrap();
                }
            },
            async {
                loop {
                    if bob_presence.borrow().contains(&alice.pubkey_bech32()) {
                        break;
                    }
                    bob_presence.changed().await.unwrap();
                }
            }
        );
    })
    .await
    .expect("both authorized peers did not signal online presence within two seconds");

    alice_runtime.shutdown().await.unwrap();
    bob_runtime.shutdown().await.unwrap();
    alice_bound.native_endpoint.shutdown().await.unwrap();
    bob_bound.native_endpoint.shutdown().await.unwrap();
}

#[tokio::test]
async fn reliable_control_enforces_topic_acl_and_survives_service_restart() {
    let alice = AppKey::generate("control-alice");
    let bob = AppKey::generate("control-bob");
    let rendezvous = reserve_udp_address();
    let alice_addr = reserve_udp_address();
    let bob_addr = reserve_udp_address();
    let alice_bound =
        bind_test_endpoint(&alice, "drive-control-test", rendezvous, alice_addr, false)
            .await
            .unwrap();
    let bob_bound = bind_test_endpoint(&bob, "drive-control-test", rendezvous, bob_addr, false)
        .await
        .unwrap();
    connect_endpoint_pair(&alice_bound, &alice, alice_addr, &bob_bound, &bob, bob_addr).await;
    let alice_endpoint = alice_bound.native_endpoint;
    let bob_endpoint = bob_bound.native_endpoint;

    let mut alice_runtime = DriveControlRuntime::bind(
        alice_endpoint.clone(),
        BTreeSet::from([bob.pubkey_bech32()]),
        BTreeSet::new(),
    )
    .await
    .unwrap();
    let mut bob_runtime = DriveControlRuntime::bind(
        bob_endpoint.clone(),
        BTreeSet::new(),
        BTreeSet::from([APP_KEY_LINK_REQUEST_APP_TOPIC]),
    )
    .await
    .unwrap();
    let mut received = bob_runtime.subscribe();

    // An owner can already have queued protected roots before the newly
    // approved device receives the bootstrap records needed to authorize it.
    alice_runtime
        .send(
            bob.pubkey_bech32(),
            DIRECT_ROOT_APP_TOPIC.to_string(),
            b"early root".to_vec(),
        )
        .await
        .unwrap();
    alice_runtime
        .send(
            bob.pubkey_bech32(),
            APP_KEY_LINK_REQUEST_APP_TOPIC.to_string(),
            b"link request".to_vec(),
        )
        .await
        .unwrap();
    let request = tokio::time::timeout(Duration::from_secs(5), received.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(request.peer_id, alice.pubkey_bech32());
    assert_eq!(request.topic, APP_KEY_LINK_REQUEST_APP_TOPIC);

    // Approval requires more than one bootstrap record before the receiver
    // can authorize the peer. A reset after the first record must not leave
    // its transport marker replaying forever ahead of the next record.
    alice_runtime
        .send(
            bob.pubkey_bech32(),
            APP_KEY_LINK_REQUEST_APP_TOPIC.to_string(),
            b"next bootstrap record".to_vec(),
        )
        .await
        .unwrap();
    let next = tokio::time::timeout(Duration::from_secs(2), received.recv())
        .await
        .expect("second bootstrap record was blocked by replay of the first")
        .unwrap();
    assert_eq!(next.data, b"next bootstrap record");

    bob_runtime
        .set_policy(
            BTreeSet::from([alice.pubkey_bech32()]),
            BTreeSet::from([APP_KEY_LINK_REQUEST_APP_TOPIC]),
        )
        .await
        .unwrap();
    alice_runtime
        .send(
            bob.pubkey_bech32(),
            DIRECT_ROOT_APP_TOPIC.to_string(),
            b"authorized root".to_vec(),
        )
        .await
        .unwrap();
    let root = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let message = received.recv().await.unwrap();
            if message.data == b"early root" {
                continue;
            }
            break message;
        }
    })
    .await
    .unwrap();
    assert_eq!(root.topic, DIRECT_ROOT_APP_TOPIC);
    assert_eq!(root.data, b"authorized root");

    bob_runtime.shutdown().await.unwrap();
    alice_runtime
        .send(
            bob.pubkey_bech32(),
            DIRECT_ROOT_APP_TOPIC.to_string(),
            b"queued first during restart".to_vec(),
        )
        .await
        .unwrap();
    alice_runtime
        .send(
            bob.pubkey_bech32(),
            DIRECT_ROOT_APP_TOPIC.to_string(),
            b"queued second during restart".to_vec(),
        )
        .await
        .unwrap();
    let mut replacement = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match DriveControlRuntime::bind(
                bob_endpoint.clone(),
                BTreeSet::from([alice.pubkey_bech32()]),
                BTreeSet::new(),
            )
            .await
            {
                Ok(runtime) => break runtime,
                Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        }
    })
    .await
    .expect("Drive control service port was not released after shutdown");
    let mut replacement_received = replacement.subscribe();
    for expected in [
        b"queued first during restart".as_slice(),
        b"queued second during restart".as_slice(),
    ] {
        let next_queued_record = async {
            loop {
                let message = replacement_received.recv().await.unwrap();
                if matches!(
                    message.data.as_slice(),
                    b"link request" | b"authorized root"
                ) {
                    // Reliable control is intentionally at-least-once across
                    // a service restart. A record delivered just before the
                    // old runtime stopped may be replayed until its transport
                    // marker reaches the sender.
                    continue;
                }
                break message;
            }
        };
        let Ok(restarted) = tokio::time::timeout(Duration::from_secs(8), next_queued_record).await
        else {
            let alice_connected = alice_runtime.connected_peer_ids().await.unwrap();
            let replacement_connected = replacement.connected_peer_ids().await.unwrap();
            panic!(
                "queued Drive control record was not replayed after service restart; \
                 alice connected={alice_connected:?}, replacement connected={replacement_connected:?}"
            );
        };
        assert_eq!(restarted.data, expected);
    }

    replacement.shutdown().await.unwrap();
    alice_runtime.shutdown().await.unwrap();
    alice_endpoint.shutdown().await.unwrap();
    bob_endpoint.shutdown().await.unwrap();
}

#[tokio::test]
async fn shared_pubsub_carries_only_verified_nostr_events() {
    let alice = AppKey::generate("pubsub-alice");
    let bob = AppKey::generate("pubsub-bob");
    let rendezvous = reserve_udp_address();
    let alice_addr = reserve_udp_address();
    let bob_addr = reserve_udp_address();
    let alice_bound =
        bind_test_endpoint(&alice, "drive-pubsub-test", rendezvous, alice_addr, false)
            .await
            .unwrap();
    let bob_bound = bind_test_endpoint(&bob, "drive-pubsub-test", rendezvous, bob_addr, false)
        .await
        .unwrap();
    let alice_endpoint = alice_bound.native_endpoint.clone();
    let bob_endpoint = bob_bound.native_endpoint.clone();

    let mut alice_runtime = DriveNostrPubsubRuntime::bind(
        alice_endpoint.clone(),
        Vec::new(),
        vec![bob.pubkey_bech32()],
        None,
        vec![nostr_pubsub::Filter::new()],
    )
    .await
    .unwrap();
    let release_keys = Keys::generate();
    let tree_name = "releases/iris-drive";
    let reference = hashtree_updater::UpdateRef {
        npub: release_keys.public_key().to_bech32().unwrap(),
        tree_name: tree_name.to_string(),
        path: Some("latest".to_string()),
    };
    let filters =
        nostr_runtime::drive_subscription_filters("drive-pubsub-test", &reference).unwrap();
    let mut bob_runtime =
        DriveNostrPubsubRuntime::bind(bob_endpoint.clone(), Vec::new(), Vec::new(), None, filters)
            .await
            .unwrap();
    let mut received = bob_runtime.received.lock().await;
    let event = EventBuilder::new(Kind::Custom(30_064), "verified update")
        .tags([
            Tag::identifier(tree_name),
            Tag::custom(
                TagKind::SingleLetter(SingleLetterTag::lowercase(Alphabet::L)),
                ["hashtree"],
            ),
            Tag::custom(TagKind::Custom("hash".into()), ["42".repeat(32)]),
        ])
        .sign_with_keys(&release_keys)
        .unwrap();
    assert_eq!(alice_runtime.publish(event.clone()).await.unwrap(), 0);
    connect_endpoint_pair(&alice_bound, &alice, alice_addr, &bob_bound, &bob, bob_addr).await;
    let delivery = tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let delivery = received.recv().await.unwrap();
            if delivery.event.id == event.id {
                break delivery;
            }
        }
    })
    .await
    .expect("cached update was not replayed to a late FIPS peer");
    assert_eq!(delivery.event.id, event.id);
    assert_eq!(delivery.origin_peer_id, alice.pubkey_hex());
    // After Bob receives the cached release, Alice has Bob's real wire filters.
    // A matching publication would send an inventory instead of just caching it.
    let signed = |kind, identifier: &str, keys: &Keys| {
        EventBuilder::new(kind, "")
            .tag(Tag::identifier(identifier))
            .sign_with_keys(keys)
            .unwrap()
    };
    for excluded in [
        signed(Kind::TextNote, tree_name, &release_keys),
        signed(Kind::Custom(30_064), tree_name, &Keys::generate()),
        signed(Kind::Custom(30_064), "unrelated/tree", &release_keys),
        signed(
            Kind::Custom(fips_core::discovery::nostr::ADVERT_KIND),
            "unrelated-scope",
            &release_keys,
        ),
    ] {
        let report = nostr_pubsub::EventBus::publish(
            alice_runtime.stack_fixture_client().unwrap(),
            nostr_pubsub::VerifiedEvent::try_from(excluded).unwrap(),
            nostr_pubsub::EventSource::local_index("test"),
        )
        .await
        .unwrap();
        assert!(report.accepted);
        assert_eq!(
            report.reason.as_deref(),
            Some("cached for live FIPS subscriptions")
        );
    }

    let target_dir = tempfile::tempdir().unwrap();
    let mut exchange =
        crate::UpdateAnnouncementExchange::load_for_reference(target_dir.path(), &reference)
            .unwrap();
    assert!(
        exchange
            .handle_nostr_event(target_dir.path(), &delivery)
            .unwrap()
    );
    assert_eq!(
        exchange.latest_event().map(|event| event.id),
        Some(event.id)
    );
    let mut tampered = delivery.clone();
    tampered.event.content.push('!');
    assert!(
        exchange
            .handle_nostr_event(target_dir.path(), &tampered)
            .is_err()
    );
    tampered.event.kind = Kind::TextNote;
    assert!(
        !exchange
            .handle_nostr_event(target_dir.path(), &tampered)
            .unwrap()
    );

    drop(received);
    alice_runtime.shutdown().await;
    bob_runtime.shutdown().await;
    alice_endpoint.shutdown().await.unwrap();
    bob_endpoint.shutdown().await.unwrap();
}

#[tokio::test]
async fn disallowed_malformed_and_partial_streams_are_reset_and_release_capacity() {
    let server_key = AppKey::generate("control-reset-server");
    let client_key = AppKey::generate("control-reset-client");
    let rendezvous = reserve_udp_address();
    let server_addr = reserve_udp_address();
    let client_addr = reserve_udp_address();
    let server_bound = bind_test_endpoint(
        &server_key,
        "drive-control-reset-test",
        rendezvous,
        server_addr,
        false,
    )
    .await
    .unwrap();
    let client_bound = bind_test_endpoint(
        &client_key,
        "drive-control-reset-test",
        rendezvous,
        client_addr,
        false,
    )
    .await
    .unwrap();
    connect_endpoint_pair(
        &server_bound,
        &server_key,
        server_addr,
        &client_bound,
        &client_key,
        client_addr,
    )
    .await;

    let bootstrap_lifetime_ms = 300;
    let mut server = DriveControlRuntime::bind_with_lifetime(
        server_bound.native_endpoint.clone(),
        BTreeSet::new(),
        BTreeSet::from([APP_KEY_LINK_REQUEST_APP_TOPIC]),
        bootstrap_lifetime_ms,
    )
    .await
    .unwrap();
    let mut deliveries = server.subscribe();
    let mut client = FipsTcpEndpoint::bind(
        client_bound.native_endpoint.clone(),
        DRIVE_CONTROL_SERVICE_PORT,
        TcpConfig {
            max_connections: 2,
            max_connections_per_peer: 2,
            ..TcpConfig::default()
        },
        now_ms(),
    )
    .await
    .unwrap();
    let server_peer = PeerIdentity::from_npub(&server_key.pubkey_bech32()).unwrap();

    let disallowed = client.connect(server_peer, now_ms()).await.unwrap();
    wait_for_tcp_state(
        &mut client,
        disallowed,
        Some(State::Established),
        Duration::from_secs(5),
    )
    .await;
    let record = encode_record(DIRECT_ROOT_APP_TOPIC, b"unauthorized root").unwrap();
    client.write(disallowed, &record, now_ms()).await.unwrap();
    wait_for_tcp_state(&mut client, disallowed, None, Duration::from_secs(5)).await;
    assert!(
        tokio::time::timeout(Duration::from_millis(300), deliveries.recv())
            .await
            .is_err(),
        "an unauthorized peer delivered a protected Drive control topic"
    );

    let malformed = client.connect(server_peer, now_ms()).await.unwrap();
    wait_for_tcp_state(
        &mut client,
        malformed,
        Some(State::Established),
        Duration::from_secs(5),
    )
    .await;
    client
        .write(malformed, &[0, 0, 0, 0], now_ms())
        .await
        .unwrap();
    wait_for_tcp_state(&mut client, malformed, None, Duration::from_secs(5)).await;

    let partial = client.connect(server_peer, now_ms()).await.unwrap();
    wait_for_tcp_state(
        &mut client,
        partial,
        Some(State::Established),
        Duration::from_secs(5),
    )
    .await;
    let record = encode_record(APP_KEY_LINK_REQUEST_APP_TOPIC, b"partial").unwrap();
    client
        .write(partial, &record[..record.len() - 1], now_ms())
        .await
        .unwrap();
    wait_for_tcp_state(
        &mut client,
        partial,
        None,
        Duration::from_millis(bootstrap_lifetime_ms + 2_000),
    )
    .await;

    let valid = client.connect(server_peer, now_ms()).await.unwrap();
    wait_for_tcp_state(
        &mut client,
        valid,
        Some(State::Established),
        Duration::from_secs(5),
    )
    .await;
    let record = encode_record(APP_KEY_LINK_REQUEST_APP_TOPIC, b"valid").unwrap();
    client.write(valid, &record, now_ms()).await.unwrap();
    let delivered = tokio::time::timeout(Duration::from_secs(5), deliveries.recv())
        .await
        .expect("valid bootstrap record was not admitted after reset slots were released")
        .unwrap();
    assert_eq!(delivered.peer_id, client_key.pubkey_bech32());
    assert_eq!(delivered.data, b"valid");

    drop(client);
    server.shutdown().await.unwrap();
    client_bound.native_endpoint.shutdown().await.unwrap();
    server_bound.native_endpoint.shutdown().await.unwrap();
}

#[tokio::test]
async fn ungraceful_peer_restart_replaces_stale_stream_without_livelock() {
    // Exercise both lexicographic npub orderings so both stale Outbound (keeper < restarting)
    // and stale Inbound (keeper > restarting) zombie streams are covered deterministically.
    for keeper_prefers_outbound in [true, false] {
        let first = AppKey::generate("stale-stream-a");
        let second = AppKey::generate("stale-stream-b");
        let (keeper_key, restarting_key) =
            if (first.pubkey_bech32() < second.pubkey_bech32()) == keeper_prefers_outbound {
                (first, second)
            } else {
                (second, first)
            };
        let rendezvous = reserve_udp_address();
        let keeper_addr = reserve_udp_address();
        let restarting_addr = reserve_udp_address();
        let keeper_bound = bind_test_endpoint(
            &keeper_key,
            "drive-stale-stream-test",
            rendezvous,
            keeper_addr,
            false,
        )
        .await
        .unwrap();
        let restarting_bound = bind_test_endpoint(
            &restarting_key,
            "drive-stale-stream-test",
            rendezvous,
            restarting_addr,
            false,
        )
        .await
        .unwrap();
        connect_endpoint_pair(
            &keeper_bound,
            &keeper_key,
            keeper_addr,
            &restarting_bound,
            &restarting_key,
            restarting_addr,
        )
        .await;

        let mut keeper = DriveControlRuntime::bind(
            keeper_bound.native_endpoint.clone(),
            BTreeSet::from([restarting_key.pubkey_bech32()]),
            BTreeSet::new(),
        )
        .await
        .unwrap();
        let restarting_old = DriveControlRuntime::bind(
            restarting_bound.native_endpoint.clone(),
            BTreeSet::from([keeper_key.pubkey_bech32()]),
            BTreeSet::new(),
        )
        .await
        .unwrap();
        let mut keeper_presence = keeper.subscribe_presence_changes();
        let mut old_presence = restarting_old.subscribe_presence_changes();
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if keeper_presence
                    .borrow()
                    .contains(&restarting_key.pubkey_bech32())
                    && old_presence.borrow().contains(&keeper_key.pubkey_bech32())
                {
                    break;
                }
                tokio::select! {
                    r = keeper_presence.changed() => r.unwrap(),
                    r = old_presence.changed() => r.unwrap(),
                }
            }
        })
        .await
        .expect("initial control stream did not connect");

        // Drop without graceful shutdown (simulates iOS process termination / crash),
        // leaving `keeper` holding an Established zombie stream.
        drop(old_presence);
        drop(restarting_old);

        let mut restarting_new = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match DriveControlRuntime::bind(
                    restarting_bound.native_endpoint.clone(),
                    BTreeSet::from([keeper_key.pubkey_bech32()]),
                    BTreeSet::new(),
                )
                .await
                {
                    Ok(runtime) => break runtime,
                    Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
                }
            }
        })
        .await
        .expect("control service port was not released after ungraceful drop");

        let mut keeper_deliveries = keeper.subscribe();
        let mut new_deliveries = restarting_new.subscribe();
        let mut new_presence = restarting_new.subscribe_presence_changes();
        let flap_counter = tokio::spawn(async move {
            let mut changes = 0usize;
            while new_presence.changed().await.is_ok() {
                changes += 1;
            }
            changes
        });

        restarting_new
            .send(
                keeper_key.pubkey_bech32(),
                DIRECT_ROOT_APP_TOPIC.to_string(),
                b"after-ungraceful-restart".to_vec(),
            )
            .await
            .unwrap();
        let delivered_to_keeper =
            tokio::time::timeout(Duration::from_secs(6), keeper_deliveries.recv())
                .await
                .unwrap_or_else(|_| {
                    panic!(
                        "restarted peer could not deliver to keeper holding stale stream \
                         (keeper_prefers_outbound={keeper_prefers_outbound})"
                    )
                })
                .unwrap();
        assert_eq!(delivered_to_keeper.data, b"after-ungraceful-restart");

        keeper
            .send(
                restarting_key.pubkey_bech32(),
                DIRECT_ROOT_APP_TOPIC.to_string(),
                b"reply-on-replacement-stream".to_vec(),
            )
            .await
            .unwrap();
        let delivered_to_restarted =
            tokio::time::timeout(Duration::from_secs(4), new_deliveries.recv())
                .await
                .expect("keeper did not deliver on replacement stream")
                .unwrap();
        assert_eq!(delivered_to_restarted.data, b"reply-on-replacement-stream");

        // Let the link sit briefly to ensure presence does not oscillate.
        tokio::time::sleep(Duration::from_millis(500)).await;
        restarting_new.shutdown().await.unwrap();
        drop(restarting_new);
        let presence_changes = flap_counter.await.unwrap();
        assert!(
            presence_changes <= 8,
            "control presence flapped {presence_changes} times after ungraceful restart \
             (keeper_prefers_outbound={keeper_prefers_outbound})"
        );

        keeper.shutdown().await.unwrap();
        keeper_bound.native_endpoint.shutdown().await.unwrap();
        restarting_bound.native_endpoint.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn repeated_remote_reset_backs_off_without_presence_flap_storm() {
    let server_key = AppKey::generate("reset-storm-server");
    let client_key = AppKey::generate("reset-storm-client");
    let rendezvous = reserve_udp_address();
    let server_addr = reserve_udp_address();
    let client_addr = reserve_udp_address();
    let server_bound = bind_test_endpoint(
        &server_key,
        "drive-reset-storm-test",
        rendezvous,
        server_addr,
        false,
    )
    .await
    .unwrap();
    let client_bound = bind_test_endpoint(
        &client_key,
        "drive-reset-storm-test",
        rendezvous,
        client_addr,
        false,
    )
    .await
    .unwrap();
    connect_endpoint_pair(
        &server_bound,
        &server_key,
        server_addr,
        &client_bound,
        &client_key,
        client_addr,
    )
    .await;

    let mut hostile_server = FipsTcpEndpoint::bind(
        server_bound.native_endpoint.clone(),
        DRIVE_CONTROL_SERVICE_PORT,
        TcpConfig {
            max_connections: 4,
            max_connections_per_peer: 4,
            ..TcpConfig::default()
        },
        now_ms(),
    )
    .await
    .unwrap();

    let mut client = DriveControlRuntime::bind(
        client_bound.native_endpoint.clone(),
        BTreeSet::from([server_key.pubkey_bech32()]),
        BTreeSet::new(),
    )
    .await
    .unwrap();
    let mut client_presence = client.subscribe_presence_changes();
    let flap_counter = tokio::spawn(async move {
        let mut changes = 0usize;
        while client_presence.changed().await.is_ok() {
            changes += 1;
        }
        changes
    });

    client
        .send(
            server_key.pubkey_bech32(),
            DIRECT_ROOT_APP_TOPIC.to_string(),
            b"queued-during-reset-storm".to_vec(),
        )
        .await
        .unwrap();

    // Simulate an unpatched remote peer that immediately RSTs every accepted stream.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    let mut accepted_and_aborted = 0usize;
    while tokio::time::Instant::now() < deadline {
        let now = now_ms();
        let _ = tokio::time::timeout(
            Duration::from_millis(20),
            hostile_server.receive_report(now),
        )
        .await;
        while let Some(id) = hostile_server.accept() {
            accepted_and_aborted += 1;
            hostile_server.abort(id).await.unwrap();
        }
        let _ = hostile_server.poll(now).await;
    }

    client.shutdown().await.unwrap();
    drop(client);
    let presence_changes = flap_counter.await.unwrap();
    assert!(
        accepted_and_aborted <= 5,
        "client hammered resetting peer with {accepted_and_aborted} reconnects in 2s"
    );
    assert!(
        presence_changes <= 10,
        "client presence flapped {presence_changes} times in 2s against resetting peer"
    );

    drop(hostile_server);
    server_bound.native_endpoint.shutdown().await.unwrap();
    client_bound.native_endpoint.shutdown().await.unwrap();
}

pub(super) async fn connect_endpoint_pair(
    left: &BoundFipsEndpoint,
    left_key: &AppKey,
    left_addr: std::net::SocketAddrV4,
    right: &BoundFipsEndpoint,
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

    // Configure the elected passive side first so the single automatic dial
    // always arrives at an endpoint that already recognizes its peer.
    if left_npub < right_npub {
        configure_application_peer(right, &right_npub, right_peer).await;
        configure_application_peer(left, &left_npub, left_peer).await;
    } else {
        configure_application_peer(left, &left_npub, left_peer).await;
        configure_application_peer(right, &right_npub, right_peer).await;
    }
    wait_for_peer_connection(left, &right_key.pubkey_bech32()).await;
    wait_for_peer_connection(right, &left_key.pubkey_bech32()).await;
}

async fn configure_application_peer(
    endpoint: &BoundFipsEndpoint,
    local_npub: &str,
    peer: FipsPeerConfig,
) {
    set_drive_fips_peer_configs(
        endpoint.native_endpoint.as_ref(),
        local_npub,
        std::slice::from_ref(&peer),
        &[],
        vec![peer.clone()],
    )
    .await
    .unwrap();
}

pub(super) async fn wait_for_tcp_state(
    tcp: &mut FipsTcpEndpoint,
    id: ConnectionId,
    expected: Option<State>,
    timeout: Duration,
) {
    tokio::time::timeout(timeout, async {
        loop {
            let now = now_ms();
            let _ = tokio::time::timeout(Duration::from_millis(20), tcp.receive_report(now)).await;
            tcp.poll(now).await.unwrap();
            if tcp.state(id) == expected {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("TCP/FIPS stream did not reach {expected:?}"));
}

pub(super) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}
