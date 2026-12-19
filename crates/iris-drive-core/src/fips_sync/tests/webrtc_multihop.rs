use std::net::TcpListener;
use std::time::{Duration, Instant};

use fips_core::config::{
    NostrDiscoveryPolicy, PeerAddress, PeerConfig, RoutingMode, TcpConfig, TransportInstances,
    WebRtcConfig, WebSocketConfig,
};
use fips_core::{Config as FipsConfig, IdentityConfig, PeerIdentity};
use hashtree_core::{HashTree, HashTreeConfig};
use nostr_sdk::{Event, Tag};

use super::*;

fn reserve_tcp_addr() -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral tcp port");
    listener.local_addr().expect("local tcp addr")
}

fn webrtc_peer_config(npub: &str) -> PeerConfig {
    let identity = PeerIdentity::from_npub(npub).expect("valid peer npub");
    PeerConfig {
        npub: npub.to_string(),
        addresses: vec![PeerAddress::new(
            "webrtc",
            hex::encode(identity.pubkey_full().serialize()),
        )],
        ..PeerConfig::default()
    }
}

async fn start_ws_seed(scope: &str) -> (Arc<FipsEndpoint>, String) {
    let keys = Keys::generate();
    let addr = reserve_tcp_addr();
    let mut config = FipsConfig::new();
    config.node.identity = IdentityConfig {
        nsec: Some(keys.secret_key().to_bech32().unwrap()),
        persistent: false,
    };
    config.node.routing.mode = RoutingMode::ReplyLearned;
    config.node.limits.max_peers = 8;
    config.node.limits.max_links = 16;
    config.node.limits.max_connections = 16;
    config.node.limits.max_pending_inbound = 32;
    config.node.control.enabled = false;
    config.tun.enabled = false;
    config.dns.enabled = false;
    config.node.system_files_enabled = false;
    config.node.discovery.lan.enabled = false;
    config.node.discovery.local.enabled = false;
    config.node.discovery.nostr.enabled = false;
    config.node.discovery.nostr.app = scope.to_string();
    config.node.discovery.nostr.policy = NostrDiscoveryPolicy::Open;
    config.node.discovery.nostr.open_discovery_max_pending = 16;
    config.transports.websocket = TransportInstances::Single(WebSocketConfig {
        bind_addr: Some(addr.to_string()),
        path: Some("/fips".to_string()),
        ..WebSocketConfig::default()
    });
    let endpoint = Arc::new(
        Box::pin(
            FipsEndpoint::builder()
                .config(config)
                .discovery_scope(scope)
                .without_system_tun()
                .bind(),
        )
        .await
        .expect("bind WS bootstrap seed"),
    );
    (endpoint, format!("ws://{addr}/fips"))
}

async fn bind_webrtc_only_drive_endpoint(
    device: &AppKey,
    scope: &str,
    seed_urls: Vec<String>,
) -> BoundFipsEndpoint {
    let mut config = FipsConfig::new();
    config.node.identity = IdentityConfig {
        nsec: Some(device.keys().secret_key().to_bech32().unwrap()),
        persistent: false,
    };
    config.node.routing.mode = RoutingMode::ReplyLearned;
    config.node.limits.max_peers = 8;
    config.node.limits.max_links = 16;
    config.node.limits.max_connections = 16;
    config.node.limits.max_pending_inbound = 32;
    config.node.control.enabled = false;
    config.tun.enabled = false;
    config.dns.enabled = false;
    config.node.system_files_enabled = false;
    config.node.discovery.lan.enabled = false;
    config.node.discovery.local.enabled = false;
    config.node.discovery.nostr.enabled = false;
    config.node.discovery.nostr.advertise = false;
    config.node.discovery.nostr.app = scope.to_string();
    config.node.discovery.nostr.policy = NostrDiscoveryPolicy::ConfiguredOnly;
    config.node.retry.base_interval_secs = 1;
    config.node.retry.max_backoff_secs = 2;
    config.transports.websocket = TransportInstances::Single(WebSocketConfig {
        seed_urls,
        ..WebSocketConfig::default()
    });
    config.transports.webrtc = TransportInstances::Single(WebRtcConfig {
        advertise_on_nostr: Some(false),
        auto_connect: Some(true),
        accept_connections: Some(true),
        max_connections: Some(8),
        ice_gather_timeout_ms: Some(1_500),
        stun_servers: Some(Vec::new()),
        ..WebRtcConfig::default()
    });
    config.transports.tcp = TransportInstances::Single(TcpConfig::default());
    let endpoint = Arc::new(
        Box::pin(
            FipsEndpoint::builder()
                .config(config)
                .discovery_scope(scope)
                .without_system_tun()
                .bind(),
        )
        .await
        .expect("bind WebRTC-only Drive endpoint"),
    );
    BoundFipsEndpoint {
        local_peer_id: endpoint.npub().to_string(),
        native_endpoint: endpoint,
        discovery_scope: scope.to_string(),
    }
}

async fn wait_for_ws_seed_count(endpoint: &FipsEndpoint, expected: usize) {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(peers) = endpoint.peers().await
                && peers
                    .iter()
                    .filter(|p| p.connected && p.transport_type.as_deref() == Some("websocket"))
                    .count()
                    >= expected
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("timed out waiting for WS seed connection");
}

async fn wait_for_webrtc_link(endpoint: &FipsEndpoint, target_npub: &str) {
    let waited = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Ok(peers) = endpoint.peers().await
                && peers.iter().any(|peer| {
                    peer.npub == target_npub
                        && peer.connected
                        && peer.transport_type.as_deref() == Some("webrtc")
                })
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    if waited.is_err() {
        let peers = endpoint.peers().await.unwrap_or_default();
        panic!(
            "timed out waiting for direct WebRTC peer {target_npub}; peers={:?}",
            peers
                .iter()
                .map(|p| (&p.npub, p.connected, &p.transport_type, &p.transport_addr))
                .collect::<Vec<_>>()
        );
    }
}

async fn webrtc_peer_npubs(endpoint: &FipsEndpoint) -> Vec<String> {
    let mut npubs = endpoint
        .peers()
        .await
        .unwrap()
        .into_iter()
        .filter(|peer| peer.connected && peer.transport_type.as_deref() == Some("webrtc"))
        .map(|peer| peer.npub)
        .collect::<Vec<_>>();
    npubs.sort();
    npubs.dedup();
    npubs
}

fn drive_root_event(device: &AppKey, label: &str) -> Event {
    EventBuilder::new(Kind::Custom(30_078), label)
        .tags([Tag::identifier(format!(
            "iris-drive/webrtc-2hop/primary/{label}"
        ))])
        .sign_with_keys(device.keys())
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn drive_full_p2p_2hop_webrtc_pubsub_and_blob_seeding_without_relays_or_blossom() {
    let scope = format!("drive-webrtc-2hop-{}", uuid::Uuid::new_v4());
    let (seed_ab, seed_ab_url) = start_ws_seed(&scope).await;
    let (seed_bc, seed_bc_url) = start_ws_seed(&scope).await;

    let alice = AppKey::generate("webrtc-2hop-alice");
    let transit = AppKey::generate("webrtc-2hop-transit");
    let bob = AppKey::generate("webrtc-2hop-bob");
    let alice_npub = alice.pubkey_bech32();
    let transit_npub = transit.pubkey_bech32();
    let bob_npub = bob.pubkey_bech32();

    // Strict 2-hop topology: Alice <-> Transit <-> Bob (no direct Alice <-> Bob link).
    let alice_bound =
        bind_webrtc_only_drive_endpoint(&alice, &scope, vec![seed_ab_url.clone()]).await;
    let transit_bound =
        bind_webrtc_only_drive_endpoint(&transit, &scope, vec![seed_ab_url, seed_bc_url.clone()])
            .await;
    let bob_bound = bind_webrtc_only_drive_endpoint(&bob, &scope, vec![seed_bc_url]).await;

    // Signaling needs both ends of each seed connection. A client seeing its
    // own link does not mean the seed can already forward the first offer.
    tokio::join!(
        wait_for_ws_seed_count(&seed_ab, 2),
        wait_for_ws_seed_count(&seed_bc, 2),
        wait_for_ws_seed_count(&alice_bound.native_endpoint, 1),
        wait_for_ws_seed_count(&transit_bound.native_endpoint, 2),
        wait_for_ws_seed_count(&bob_bound.native_endpoint, 1),
    );
    alice_bound
        .native_endpoint
        .update_peers(vec![webrtc_peer_config(&transit_npub)])
        .await
        .unwrap();
    transit_bound
        .native_endpoint
        .update_peers(vec![
            webrtc_peer_config(&alice_npub),
            webrtc_peer_config(&bob_npub),
        ])
        .await
        .unwrap();
    bob_bound
        .native_endpoint
        .update_peers(vec![webrtc_peer_config(&transit_npub)])
        .await
        .unwrap();

    let alice_store = Arc::new(MemoryStore::new());
    let transit_store = Arc::new(MemoryStore::new());
    let bob_store = Arc::new(MemoryStore::new());

    let alice_blobs = DriveBlobRuntime::bind(
        alice_bound.native_endpoint.clone(),
        alice_store.clone(),
        &[
            FipsPeerConfig::new(transit_npub.clone()),
            FipsPeerConfig::new(bob_npub.clone()),
        ],
        None,
    )
    .await
    .unwrap();
    let transit_blobs = DriveBlobRuntime::bind(
        transit_bound.native_endpoint.clone(),
        transit_store.clone(),
        &[
            FipsPeerConfig::new(alice_npub.clone()),
            FipsPeerConfig::new(bob_npub.clone()),
        ],
        None,
    )
    .await
    .unwrap();
    let bob_blobs = DriveBlobRuntime::bind(
        bob_bound.native_endpoint.clone(),
        bob_store.clone(),
        &[
            FipsPeerConfig::new(transit_npub.clone()),
            FipsPeerConfig::new(alice_npub.clone()),
        ],
        None,
    )
    .await
    .unwrap();

    let alice_id = PeerIdentity::from_hex(&alice.pubkey_hex()).unwrap();
    let bob_id = PeerIdentity::from_hex(&bob.pubkey_hex()).unwrap();

    let update_ref = hashtree_updater::UpdateRef {
        npub: Keys::generate().public_key().to_bech32().unwrap(),
        tree_name: "releases/iris-drive".to_string(),
        path: Some("latest".to_string()),
    };
    let filters = nostr_runtime::drive_subscription_filters(&scope, &update_ref).unwrap();
    let mut alice_pubsub = DriveNostrPubsubRuntime::bind(
        alice_bound.native_endpoint.clone(),
        vec![bob_id],
        Vec::new(),
        None,
        filters.clone(),
    )
    .await
    .unwrap();
    let mut bob_pubsub = DriveNostrPubsubRuntime::bind(
        bob_bound.native_endpoint.clone(),
        vec![alice_id],
        Vec::new(),
        None,
        filters,
    )
    .await
    .unwrap();

    tokio::join!(
        wait_for_webrtc_link(&alice_bound.native_endpoint, &transit_npub),
        wait_for_webrtc_link(&transit_bound.native_endpoint, &alice_npub),
        wait_for_webrtc_link(&transit_bound.native_endpoint, &bob_npub),
        wait_for_webrtc_link(&bob_bound.native_endpoint, &transit_npub),
    );

    // Tear down BOTH WebSocket bootstrap seeds before any Drive traffic runs.
    seed_ab.shutdown().await.unwrap();
    seed_bc.shutdown().await.unwrap();

    assert_eq!(
        webrtc_peer_npubs(&alice_bound.native_endpoint).await,
        vec![transit_npub.clone()]
    );
    assert_eq!(
        webrtc_peer_npubs(&bob_bound.native_endpoint).await,
        vec![transit_npub.clone()]
    );

    // 1. 2-hop WebRTC nostr-pubsub Drive root subscribe + live delivery (0 relays).
    let initial_root = drive_root_event(&alice, "webrtc-2hop-initial");
    alice_pubsub
        .admit_drive_feed_peers(vec![bob_id], vec![initial_root.clone()])
        .await;
    bob_pubsub
        .admit_drive_feed_peers(vec![alice_id], Vec::new())
        .await;

    let started = Instant::now();
    {
        let mut bob_rx = bob_pubsub.received.lock().await;
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let msg = bob_rx.recv().await.unwrap();
                if msg.event.id == initial_root.id {
                    break;
                }
            }
        })
        .await
        .expect("Bob did not receive initial Drive root over 2-hop WebRTC");

        let live_root = drive_root_event(&alice, "webrtc-2hop-live");
        alice_pubsub
            .admit_drive_feed_peers(vec![bob_id], vec![live_root.clone()])
            .await;
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let msg = bob_rx.recv().await.unwrap();
                if msg.event.id == live_root.id {
                    break;
                }
            }
        })
        .await
        .expect("Bob did not receive live Drive root over 2-hop WebRTC");
    }

    // 2. 2-hop WebRTC CHK-encrypted hashtree file seeding (Alice -> Transit -> Bob, 0 Blossom).
    let alice_tree = HashTree::new(HashTreeConfig::new(alice_store.clone()));
    let payload = b"encrypted drive file seeded over 2-hop WebRTC without Blossom".to_vec();
    let (file_cid, _) = alice_tree.put(&payload).await.unwrap();
    let root_cid = alice_tree
        .put_directory(vec![DirEntry {
            name: "doc.txt".to_string(),
            hash: file_cid.hash,
            key: file_cid.key,
            link_type: LinkType::File,
            size: payload.len() as u64,
            meta: None,
        }])
        .await
        .unwrap();

    let report = download_tree_with_router(bob_store.clone(), &root_cid, bob_blobs.router.clone())
        .await
        .expect("Bob must download Drive tree over 2-hop WebRTC");
    assert_eq!(report.fetched, 2);
    assert!(bob_store.has(&root_cid.hash).await.unwrap());
    assert!(bob_store.has(&file_cid.hash).await.unwrap());
    assert!(
        started.elapsed() < Duration::from_secs(15),
        "2-hop WebRTC Drive pubsub + tree sync exceeded latency budget: {:?}",
        started.elapsed()
    );

    // 3. Idle & connection-bound checks.
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(
        webrtc_peer_npubs(&alice_bound.native_endpoint).await,
        vec![transit_npub.clone()]
    );
    assert_eq!(
        webrtc_peer_npubs(&bob_bound.native_endpoint).await,
        vec![transit_npub]
    );
    assert!(transit_bound.native_endpoint.peers().await.unwrap().len() <= 8);

    alice_pubsub.shutdown().await;
    bob_pubsub.shutdown().await;
    drop(alice_blobs);
    drop(transit_blobs);
    drop(bob_blobs);
    alice_bound.native_endpoint.shutdown().await.unwrap();
    transit_bound.native_endpoint.shutdown().await.unwrap();
    bob_bound.native_endpoint.shutdown().await.unwrap();
}
