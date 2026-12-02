use super::control::connect_endpoint_pair;
use super::mesh_fallback::{bind_test_endpoint, reserve_udp_address};
use super::*;
use fips_core::discovery::nostr::{ADVERT_IDENTIFIER, ADVERT_KIND};
use hashtree_fips_transport::BoundFipsEndpoint;
use nostr_pubsub::{EventBus, EventSource, Filter, QueryOptions, VerifiedEvent};
use nostr_pubsub_fips::{FipsPubsubClient, FipsPubsubClientOptions};
use nostr_sdk::{Event, Tag, TagKind, Timestamp};
use std::net::SocketAddrV4;
use std::time::Duration;
use tokio::time::timeout;

const SCOPE: &str = "iris-drive:announcement-restart";

async fn endpoint(key: &AppKey, address: SocketAddrV4) -> BoundFipsEndpoint {
    let bound = bind_test_endpoint(key, SCOPE, reserve_udp_address(), address, false)
        .await
        .unwrap();
    assert_eq!(
        bound.native_endpoint.relay_statuses().await.unwrap().len(),
        0
    );
    bound
}

async fn drive(bound: &BoundFipsEndpoint, key: &AppKey) -> FipsBlockSync<MemoryStore> {
    FipsBlockSync::start_with_bound_endpoint_and_recent_peers(
        BoundFipsEndpoint {
            native_endpoint: bound.native_endpoint.clone(),
            local_peer_id: bound.local_peer_id.clone(),
            discovery_scope: bound.discovery_scope.clone(),
        },
        Arc::new(MemoryStore::new()),
        &AppConfig::default(),
        FipsTransportSettings {
            enable_mesh_pubsub: true,
            static_peer_hints: Vec::new(),
            bootstrap_peer_hints: Vec::new(),
            ..Default::default()
        },
        None,
        Some(recent_peers_file_path(key.path())),
        nostr_runtime::drive_subscription_filters(
            SCOPE,
            &crate::updater::product_update_reference(None).unwrap(),
        )
        .unwrap(),
    )
    .await
    .unwrap()
}

fn advert(keys: &Keys, scope: &str, content: &str, created_at: Timestamp) -> Event {
    EventBuilder::new(Kind::Custom(ADVERT_KIND), content)
        .tags([
            Tag::identifier(scope),
            Tag::custom(TagKind::custom("protocol"), [scope]),
            Tag::custom(TagKind::custom("version"), ["1"]),
            Tag::expiration(Timestamp::from(created_at.as_secs() + 3600)),
        ])
        .custom_created_at(created_at)
        .sign_with_keys(keys)
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn restarted_drive_serves_valid_peer_announcements_without_relays_or_original_peer() {
    let device_dir = tempfile::tempdir().unwrap();
    let key = AppKey::load_or_generate(device_dir.path().join("key")).unwrap();
    let original = AppKey::generate("announcement-carrier");
    let addr = reserve_udp_address();
    let author_addr = reserve_udp_address();
    let bound = endpoint(&key, addr).await;
    let author_bound = endpoint(&original, author_addr).await;
    let first = drive(&bound, &key).await;
    let author = FipsPubsubClient::start(
        author_bound.native_endpoint.clone(),
        FipsPubsubClientOptions::default(),
    )
    .await
    .unwrap();
    connect_endpoint_pair(&bound, &key, addr, &author_bound, &original, author_addr).await;

    let content = serde_json::json!({
        "identifier": ADVERT_IDENTIFIER, "version": 1,
        "endpoints": [{"transport": "tcp", "addr": "absent-peer.invalid:2121"}]
    })
    .to_string();
    let keys = Keys::generate();
    let now = Timestamp::now();
    let older = advert(&keys, SCOPE, &content, Timestamp::from(now.as_secs() - 1));
    let valid = advert(&keys, SCOPE, &content, now);
    let malformed = advert(&Keys::generate(), SCOPE, "{}", now);
    let other_scope = advert(&Keys::generate(), "iris-drive:other", &content, now);
    assert!(
        bound
            .native_endpoint
            .ingest_nostr_discovery_event(older.clone())
            .await
            .unwrap()
    );
    for event in [&valid, &malformed] {
        author
            .publish(
                VerifiedEvent::try_from(event.clone()).unwrap(),
                EventSource::local_index("fixture"),
            )
            .await
            .unwrap();
        timeout(Duration::from_secs(10), async {
            while first.recv_nostr_pubsub_event().await.event.id != event.id {}
        })
        .await
        .expect("Drive processed the signed event from its peer");
    }
    let excluded = author
        .publish(
            VerifiedEvent::try_from(other_scope.clone()).unwrap(),
            EventSource::local_index("fixture"),
        )
        .await
        .unwrap();
    assert!(excluded.accepted);
    assert_eq!(
        excluded.reason.as_deref(),
        Some("cached for live FIPS subscriptions")
    );
    author.shutdown().await;
    author_bound.native_endpoint.shutdown().await.unwrap();
    first.shutdown().await.unwrap();
    drop(bound);

    // A fresh Drive endpoint and a reader that has never met the author.
    let key = AppKey::load_or_generate(device_dir.path().join("key")).unwrap();
    let reader_key = AppKey::generate("announcement-reader");
    let new_addr = reserve_udp_address();
    let reader_addr = reserve_udp_address();
    let bound = endpoint(&key, new_addr).await;
    let reader_bound = endpoint(&reader_key, reader_addr).await;
    let reopened = drive(&bound, &key).await;
    // Before connecting the new reader, FIPS already knows the newer advert.
    assert!(
        !bound
            .native_endpoint
            .ingest_nostr_discovery_event(older)
            .await
            .unwrap()
    );
    let reader = FipsPubsubClient::start(
        reader_bound.native_endpoint.clone(),
        FipsPubsubClientOptions {
            query_timeout: Duration::from_millis(500),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    connect_endpoint_pair(
        &bound,
        &key,
        new_addr,
        &reader_bound,
        &reader_key,
        reader_addr,
    )
    .await;
    timeout(Duration::from_secs(10), async {
        while reader.connected_peer_count().unwrap() != 1 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("fresh reader connected to Drive");
    let events = reader
        .query(
            vec![Filter::new().id(valid.id)],
            QueryOptions { limit: Some(1) },
        )
        .await
        .unwrap()
        .events;
    assert_eq!(events.len(), 1, "valid announcement survived restart");
    assert_eq!(events[0].event.as_event(), &valid);
    assert_eq!(events[0].source.id.as_str(), key.pubkey_bech32());
    let rejected = reader
        .query(
            vec![Filter::new().ids([malformed.id, other_scope.id])],
            QueryOptions { limit: Some(2) },
        )
        .await
        .unwrap()
        .events;
    assert!(
        rejected.is_empty(),
        "rejected advertisements must not be replayed"
    );
    reader.shutdown().await;
    reader_bound.native_endpoint.shutdown().await.unwrap();
    reopened.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_drive_provider_exposes_authenticated_accepting_udp_hints() {
    let directory = tempfile::tempdir().unwrap();
    let key = AppKey::load_or_generate(directory.path().join("key")).unwrap();
    let observer_key = AppKey::generate("local-provider-observer");
    let rendezvous = reserve_udp_address();
    let provider = bind_test_endpoint(&key, SCOPE, rendezvous, reserve_udp_address(), true)
        .await
        .unwrap();
    let observer = bind_test_endpoint(
        &observer_key,
        SCOPE,
        rendezvous,
        reserve_udp_address(),
        true,
    )
    .await
    .unwrap();
    let serving = drive(&provider, &key).await;

    timeout(Duration::from_secs(10), async {
        loop {
            if observer
                .native_endpoint
                .local_instance_advertisements()
                .unwrap()
                .iter()
                .any(|advert| {
                    advert.npub == key.pubkey_bech32()
                        && advert
                            .capability(nostr_pubsub_fips::FIPS_NOSTR_PUBSUB_CAPABILITY)
                            .is_some()
                })
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the local observer discovers the actual Drive provider");

    // The fixture hides its UDP listener from public discovery. Only the
    // authenticated local roster may supply its accepting socket addresses.
    let hints = observer
        .native_endpoint
        .authenticated_local_udp_listen_addrs(
            fips_core::PeerIdentity::from_npub(&key.pubkey_bech32()).unwrap(),
        )
        .await
        .unwrap();
    let listeners = provider
        .native_endpoint
        .bound_udp_listen_addrs()
        .await
        .unwrap();
    assert!(
        !hints.is_empty(),
        "the first lookup includes listener metadata"
    );
    assert!(
        hints.iter().all(|hint| {
            hint.ip().is_loopback() && hint.port() != 0 && listeners.contains(hint)
        })
    );
    assert!(
        !provider
            .native_endpoint
            .routing_status()
            .await
            .unwrap()
            .client_only
    );
    assert!(
        observer
            .native_endpoint
            .authenticated_local_udp_listen_addrs(
                fips_core::PeerIdentity::from_npub(
                    &AppKey::generate("unrelated-provider").pubkey_bech32(),
                )
                .unwrap(),
            )
            .await
            .unwrap()
            .is_empty(),
        "an undiscovered identity cannot acquire authenticated listener hints"
    );

    observer.native_endpoint.shutdown().await.unwrap();
    serving.shutdown().await.unwrap();
}
