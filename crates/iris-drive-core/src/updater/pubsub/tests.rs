use super::*;
use std::time::Duration;

use fips_core::config::{PeerConfig, TransportInstances, UdpConfig};
use hashtree_resolver::RootResolver;
use hashtree_updater::{PubsubRootResolver, UpdateEventCache, UpdateRef};
use nostr_pubsub::{EventBus, EventSource, VerifiedEvent};
use nostr_sdk::{Event, EventBuilder, Kind, Tag, TagKind, Timestamp};

use crate::update_announcement::{load_update_event_cache, persist_update_event_cache};

async fn endpoint(peers: Vec<PeerConfig>) -> Arc<FipsEndpoint> {
    endpoint_with_keys(Keys::generate(), peers).await
}

async fn endpoint_with_keys(keys: Keys, peers: Vec<PeerConfig>) -> Arc<FipsEndpoint> {
    let mut config = fips_core::Config::new();
    config.node.control.enabled = false;
    config.node.discovery.nostr.enabled = false;
    config.node.discovery.local.enabled = false;
    config.node.discovery.lan.enabled = false;
    config.transports.udp = TransportInstances::Single(UdpConfig {
        bind_addr: Some("127.0.0.1:0".into()),
        advertise_on_nostr: Some(false),
        accept_connections: Some(true),
        ..Default::default()
    });
    config.peers = peers;
    Arc::new(
        Box::pin(
            FipsEndpoint::builder()
                .config(config)
                .identity_nsec(keys.secret_key().to_bech32().unwrap())
                .without_system_tun()
                .bind(),
        )
        .await
        .unwrap(),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shared_updater_routes_to_release_author_through_transit() {
    use hashtree_fips_transport::{FipsPeerConfig, set_fips_peer_configs};
    let keys = Keys::generate();
    let publisher_endpoint = endpoint_with_keys(keys.clone(), Vec::new()).await;
    let transit = endpoint(Vec::new()).await;
    let app_endpoint = endpoint(Vec::new()).await;
    let peer = |node: &Arc<FipsEndpoint>, address: String| FipsPeerConfig {
        npub: node.npub().to_owned(),
        udp_addresses: vec![address],
    };
    let publisher_address =
        publisher_endpoint.bound_udp_listen_addrs().await.unwrap()[0].to_string();
    let transit_address = transit.bound_udp_listen_addrs().await.unwrap()[0].to_string();
    let app_address = app_endpoint.bound_udp_listen_addrs().await.unwrap()[0].to_string();
    set_fips_peer_configs(
        &publisher_endpoint,
        vec![peer(&transit, transit_address.clone())],
    )
    .await
    .unwrap();
    set_fips_peer_configs(
        &transit,
        vec![
            peer(&publisher_endpoint, publisher_address),
            peer(&app_endpoint, app_address),
        ],
    )
    .await
    .unwrap();
    set_fips_peer_configs(&app_endpoint, vec![peer(&transit, transit_address)])
        .await
        .unwrap();
    let publisher = FipsPubsubClient::start(
        publisher_endpoint.clone(),
        FipsPubsubClientOptions {
            max_inbound_routed_peers: 2,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let event = release(&keys, 10, 0x53);
    publisher
        .publish(
            VerifiedEvent::try_from(event.clone()).unwrap(),
            EventSource::local_index("release"),
        )
        .await
        .unwrap();
    let app_client = Arc::new(
        FipsPubsubClient::start(app_endpoint.clone(), FipsPubsubClientOptions::default())
            .await
            .unwrap(),
    );
    let reference = UpdateRef {
        npub: keys.public_key().to_bech32().unwrap(),
        tree_name: "releases/iris-drive".into(),
        path: Some("latest".into()),
    };
    let directory = tempfile::tempdir().unwrap();
    let update_routes = register(directory.path(), &app_client);
    let provider = UpdatePubsub::connect(&ProductUpdateConfig {
        config_dir: Some(directory.path().to_path_buf()),
        update_ref: Some(format!(
            "htree://{}/releases%2Firis-drive/latest",
            reference.npub
        )),
        ..Default::default()
    })
    .await
    .unwrap();
    update_routes.set_application_peers(Vec::new()).unwrap();
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let peers = transit.peers().await.unwrap();
            let publisher_connected = peers
                .iter()
                .any(|p| p.connected && p.npub == publisher_endpoint.npub());
            let app_connected = peers
                .iter()
                .any(|p| p.connected && p.npub == app_endpoint.npub());
            if publisher_connected && app_connected {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("transit peer links did not establish");
    // The desktop listener must outlive a whole one-shot observation, receive
    // a later announcement and release only its own subscription on stop.
    let cache = UpdateEventCache::new(&reference).unwrap();
    let (listener, mut heads) = super::super::watch::subscribe(&*provider, vec![cache])
        .await
        .unwrap();
    let next_head = |heads: &[Option<Event>]| heads[0].as_ref().unwrap().id;
    tokio::time::timeout(Duration::from_secs(8), heads.changed())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(next_head(&heads.borrow_and_update()), event.id);
    let resolver = PubsubRootResolver::new(provider, Duration::from_millis(500));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    let observed = loop {
        let result = resolver.resolve(&reference.resolver_key()).await;
        if result.as_ref().is_ok_and(Option::is_some) || tokio::time::Instant::now() >= deadline {
            break result;
        }
    };
    let direct_provider_link = app_endpoint
        .peers()
        .await
        .unwrap()
        .iter()
        .any(|p| p.connected && p.npub == publisher_endpoint.npub());
    let _ = resolver.resolve(&reference.resolver_key()).await.unwrap();
    assert!(
        !heads.has_changed().unwrap(),
        "duplicate release woke the UI"
    );
    let event = release(&keys, 20, 0x43);
    publisher
        .publish(
            VerifiedEvent::try_from(event.clone()).unwrap(),
            EventSource::local_index("release"),
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(8), heads.changed())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(next_head(&heads.borrow_and_update()), event.id);
    listener.close().await.unwrap();
    drop(resolver);
    app_client.shutdown_shared().await;
    publisher.shutdown_shared().await;
    app_endpoint.shutdown().await.unwrap();
    publisher_endpoint.shutdown().await.unwrap();
    transit.shutdown().await.unwrap();
    assert!(
        !direct_provider_link,
        "the publisher must remain behind the transit peer"
    );
    assert_eq!(
        observed
            .expect("fresh shared updater must route to its configured release author")
            .unwrap()
            .hash,
        [0x53; 32]
    );
}

#[tokio::test]
async fn update_route_leases_preserve_peer_changes_and_release_capacity() {
    let endpoint = endpoint(Vec::new()).await;
    let identity =
        || fips_core::PeerIdentity::from_bytes(&Keys::generate().public_key().to_bytes()).unwrap();
    let original = identity();
    let publisher = identity();
    let replacement = identity();
    let client = Arc::new(
        FipsPubsubClient::start(
            endpoint.clone(),
            FipsPubsubClientOptions {
                max_connected_peers: 2,
                fanout: 2,
                routed_peers: vec![original],
                ..Default::default()
            },
        )
        .await
        .unwrap(),
    );
    let routes = UpdateRoutes::new(&client);
    let first = routes.lease(publisher).unwrap();
    let second = routes.lease(publisher).unwrap();
    assert!(routes.lease(replacement).is_err());
    routes.set_application_peers(vec![replacement]).unwrap();
    drop(first);
    assert!(
        routes.lease(original).is_err(),
        "the second check still owns the publisher route"
    );
    drop(second);
    let third = routes.lease(original).unwrap();
    assert!(
        routes.lease(publisher).is_err(),
        "the new application peer must survive check cleanup"
    );
    drop(third);
    let fourth = routes.lease(publisher).unwrap();
    assert!(routes.lease(original).is_err());
    drop(fourth);
    client.shutdown_shared().await;
    endpoint.shutdown().await.unwrap();
}

#[tokio::test]
async fn idle_update_watch_is_cancellable_before_any_peer_connects() {
    let directory = tempfile::tempdir().unwrap();
    let mesh = endpoint(Vec::new()).await;
    let shared = Arc::new(
        FipsPubsubClient::start(mesh.clone(), FipsPubsubClientOptions::default())
            .await
            .unwrap(),
    );
    let _routes = register(directory.path(), &shared);
    let baseline = shared.active_subscription_count().unwrap();
    let wait_for_count = |count| {
        let client = shared.clone();
        async move {
            tokio::time::timeout(Duration::from_secs(5), async {
                while client.active_subscription_count().unwrap() != count {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
        }
    };
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let watch = super::super::watch_app_updates(
        directory.path().to_owned(),
        "0.1.0".into(),
        move |result| {
            let _ = tx.send(result);
        },
    )
    .unwrap();
    wait_for_count(baseline + 1).await;
    drop(watch);
    wait_for_count(baseline).await;
    assert!(
        tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
            .is_none()
    );
    shared.shutdown_shared().await;
    mesh.shutdown().await.unwrap();
}

#[tokio::test]
async fn shared_update_check_waits_for_a_connected_peer_at_startup() {
    // A check can race app startup, before the shared client has any peers.
    let directory = tempfile::tempdir().unwrap();
    let mesh = endpoint(Vec::new()).await;
    let shared = Arc::new(
        FipsPubsubClient::start(mesh.clone(), FipsPubsubClientOptions::default())
            .await
            .unwrap(),
    );
    let _routes = register(directory.path(), &shared);
    let provider = UpdatePubsub::connect(&ProductUpdateConfig {
        config_dir: Some(directory.path().to_path_buf()),
        ..Default::default()
    })
    .await
    .unwrap();
    assert!(provider.connections.owned_fips.is_none());
    let error = provider
        .wait_for_mesh_peer(Duration::ZERO)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("no FIPS pubsub peer connected"));
    drop(provider);
    shared.shutdown_shared().await;
    mesh.shutdown().await.unwrap();
}

#[tokio::test]
async fn standalone_check_reports_a_missing_mesh_link_apart_from_a_quiet_window() {
    let lonely_endpoint = endpoint(Vec::new()).await;
    let lonely =
        FipsPubsubClient::start(lonely_endpoint.clone(), FipsPubsubClientOptions::default())
            .await
            .unwrap();
    let error = wait_for_pubsub_peer(&lonely, Duration::from_millis(300))
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("no FIPS pubsub peer connected"), "{error}");

    let peer_endpoint = endpoint(Vec::new()).await;
    let peer = FipsPubsubClient::start(peer_endpoint.clone(), FipsPubsubClientOptions::default())
        .await
        .unwrap();
    let address = peer_endpoint.bound_udp_listen_addrs().await.unwrap()[0].to_string();
    let reader_endpoint =
        endpoint(vec![PeerConfig::new(peer_endpoint.npub(), "udp", &address)]).await;
    let reader =
        FipsPubsubClient::start(reader_endpoint.clone(), FipsPubsubClientOptions::default())
            .await
            .unwrap();
    // The window may start only once this link can carry the subscription.
    wait_for_pubsub_peer(&reader, Duration::from_secs(10))
        .await
        .unwrap();
    assert!(reader.connected_peer_count().unwrap() > 0);

    for client in [lonely, peer, reader] {
        client.shutdown().await;
    }
    for endpoint in [lonely_endpoint, peer_endpoint, reader_endpoint] {
        endpoint.shutdown().await.unwrap();
    }
}

fn release(keys: &Keys, created_at: u64, byte: u8) -> Event {
    EventBuilder::new(Kind::Custom(30_064), "")
        .tags([
            Tag::identifier("releases/iris-drive"),
            Tag::custom(TagKind::Custom("l".into()), ["hashtree"]),
            Tag::custom(
                TagKind::Custom("hash".into()),
                [format!("{byte:02x}").repeat(32)],
            ),
        ])
        .custom_created_at(Timestamp::from(created_at))
        .sign_with_keys(keys)
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shared_fips_provider_refreshes_cached_release_and_fails_offline() {
    let publisher_endpoint = endpoint(Vec::new()).await;
    let publisher = FipsPubsubClient::start(
        publisher_endpoint.clone(),
        FipsPubsubClientOptions::default(),
    )
    .await
    .unwrap();
    let keys = Keys::generate();
    let reference = UpdateRef {
        npub: keys.public_key().to_bech32().unwrap(),
        tree_name: "releases/iris-drive".into(),
        path: Some("latest".into()),
    };
    let event = release(&keys, 10, 0x42);
    publisher
        .publish(
            VerifiedEvent::try_from(event.clone()).unwrap(),
            EventSource::local_index("release"),
        )
        .await
        .unwrap();
    publisher
        .publish(
            VerifiedEvent::try_from(release(&Keys::generate(), 30, 0x99)).unwrap(),
            EventSource::local_index("untrusted-release"),
        )
        .await
        .unwrap();
    let address = publisher_endpoint.bound_udp_listen_addrs().await.unwrap()[0].to_string();
    let app_endpoint = endpoint(vec![PeerConfig::new(
        publisher_endpoint.npub(),
        "udp",
        &address,
    )])
    .await;
    let app_client = Arc::new(
        FipsPubsubClient::start(app_endpoint.clone(), FipsPubsubClientOptions::default())
            .await
            .unwrap(),
    );
    let baseline = app_client.active_subscription_count().unwrap();
    let filter = UpdateEventCache::new(&reference).unwrap().filter().clone();
    let mut app_subscription = app_client.subscribe(vec![filter.clone()]).await.unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(8), app_subscription.recv())
            .await
            .unwrap()
            .unwrap()
            .event
            .as_event()
            .id,
        event.id
    );

    let directory = tempfile::tempdir().unwrap();
    register(directory.path(), &app_client);
    let relays = AppConfig::default().relays;
    assert!(
        !relays.is_empty(),
        "exercise legacy populated relay defaults"
    );
    let provider = UpdatePubsub::connect(&ProductUpdateConfig {
        relays,
        config_dir: Some(directory.path().to_path_buf()),
        ..Default::default()
    })
    .await
    .unwrap();
    let UpdatePubsub { connections, .. } = provider.as_ref();
    assert!(
        connections.owned_fips.is_none(),
        "must reuse the app endpoint"
    );
    assert!(
        connections.relay.is_none(),
        "FIPS mode must ignore legacy configured relay defaults"
    );
    let resolver = PubsubRootResolver::new(provider, Duration::from_millis(500));
    let key = reference.resolver_key();
    for _ in 0..2 {
        assert_eq!(
            resolver.resolve(&key).await.unwrap().unwrap().hash,
            [0x42; 32]
        );
    }

    publisher.shutdown_shared().await;
    publisher_endpoint.shutdown().await.unwrap();
    let mut cached = app_client.subscribe(vec![filter]).await.unwrap();
    assert_eq!(cached.recv().await.unwrap().event.as_event().id, event.id);
    drop(cached);
    assert!(
        resolver.resolve(&key).await.is_err(),
        "cached signed roots cannot confirm freshness"
    );
    drop(resolver);
    // Dropping an updater must leave the app's ordinary subscription intact.
    assert_eq!(
        app_client.active_subscription_count().unwrap(),
        baseline + 1
    );
    drop(app_subscription);
    app_client.shutdown_shared().await;
    app_endpoint.shutdown().await.unwrap();
}

#[test]
fn older_check_does_not_overwrite_newer_persisted_release() {
    let keys = Keys::generate();
    let reference = UpdateRef {
        npub: keys.public_key().to_bech32().unwrap(),
        tree_name: "releases/iris-drive".into(),
        path: None,
    };
    let directory = tempfile::tempdir().unwrap();
    let mut older = UpdateEventCache::new(&reference).unwrap();
    older.ingest_event(release(&keys, 10, 1)).unwrap();
    let mut newer = older.clone();
    newer.ingest_event(release(&keys, 20, 2)).unwrap();
    persist_update_event_cache(directory.path(), &newer).unwrap();
    persist_update_event_cache(directory.path(), &older).unwrap();
    assert_eq!(
        load_update_event_cache(directory.path(), &reference)
            .unwrap()
            .latest(),
        newer.latest()
    );
}

#[tokio::test]
async fn update_reads_fill_the_running_store_without_retaining_a_closed_profile() {
    use hashtree_core::{MemoryStore, Store, StoreBlobRoute, sha256};
    use hashtree_network::{BlobRouteEntry, BlobRouter, BlobRouterConfig};
    let directory = tempfile::tempdir().unwrap();
    let primary = Arc::new(MemoryStore::new());
    let peer = Arc::new(MemoryStore::new());
    let bytes = b"public software update block".to_vec();
    let hash = sha256(&bytes);
    peer.put(hash, bytes.clone()).await.unwrap();
    let route = Arc::new(
        BlobRouter::new(
            vec![BlobRouteEntry::new(
                "peer",
                Arc::new(StoreBlobRoute::new(peer)),
            )],
            Some(primary.clone()),
            BlobRouterConfig::default(),
        )
        .unwrap(),
    );
    register_storage(directory.path(), &primary, &route);
    let (cache, peers) = storage(Some(directory.path())).unwrap();
    let updates = hashtree_updater::build_update_store(
        cache,
        Some(peers),
        hashtree_updater::SecurePubsubBlossomConfig::default(),
    )
    .unwrap();
    assert_eq!(updates.get(&hash).await.unwrap(), Some(bytes.clone()));
    assert_eq!(primary.get(&hash).await.unwrap(), Some(bytes));
    drop(updates);
    drop(route);
    drop(primary);
    assert!(storage(Some(directory.path())).is_none());
}

#[test]
fn standalone_update_watch_keeps_default_dialers_without_duplicate_discovery() {
    let mut settings = FipsTransportSettings::default();
    let options = standalone_options(&settings, true, false).unwrap();
    let ws = options.websocket.unwrap();
    assert_eq!(ws.seed_urls, settings.websocket_seed_urls);
    assert_eq!(ws.max_connections, Some(1));
    assert!(!options.enable_local_rendezvous);
    assert!(!options.enable_lan_discovery);
    assert!(!options.enable_webrtc);

    // Explicit networks, including a local-only deployment, stay available.
    assert!(
        standalone_options(&settings, true, true)
            .unwrap()
            .enable_local_rendezvous
    );
    assert!(
        standalone_options(&settings, false, false)
            .unwrap()
            .enable_local_rendezvous
    );
    settings.websocket_seed_urls.clear();
    let local = standalone_options(&settings, true, false).unwrap();
    assert!(local.websocket.is_none());
    assert!(local.enable_local_rendezvous);
}
