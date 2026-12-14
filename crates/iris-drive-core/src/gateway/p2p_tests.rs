#[allow(clippy::wildcard_imports)]
use super::*;
use std::net::UdpSocket;
use std::time::{Duration, Instant};

use base64::Engine as _;
use futures::{SinkExt, StreamExt};
use nostr_sdk::{EventBuilder, JsonUtil, Keys, Kind, Tag, Timestamp, ToBech32};
use tempfile::tempdir;
use tokio_tungstenite::tungstenite::{
    Message as TungsteniteMessage, client::IntoClientRequest,
};

use crate::config::Drive;
use crate::daemon::EmbeddedHashtreeHost;
use crate::gateway_p2p::{GatewayP2pConfig, save_gateway_p2p_config};
use crate::paths::config_path_in;
use crate::profile::Profile;

fn unused_udp_loopback_addr() -> String {
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    socket.local_addr().unwrap().to_string()
}

fn build_bud01_upload_auth(keys: &Keys, hash_hex: &str) -> String {
    let expiration = (Timestamp::now().as_secs() + 300).to_string();
    let event = EventBuilder::new(Kind::Custom(24242), "upload")
        .tags([
            Tag::parse(["t", "upload"]).unwrap(),
            Tag::parse(["x", hash_hex]).unwrap(),
            Tag::parse(["expiration", &expiration]).unwrap(),
        ])
        .sign_with_keys(keys)
        .unwrap();
    let encoded = base64::engine::general_purpose::STANDARD.encode(event.as_json().as_bytes());
    format!("Nostr {encoded}")
}

fn init_serverless_node(
    dir: &std::path::Path,
    rendezvous_addr: &str,
    writer_npub: &str,
    seed_legacy_key_copy: bool,
) -> (AppConfig, String) {
    let profile = Profile::create(dir, Some("gateway-p2p-test".into())).unwrap();
    let app_key_npub = profile.app_key.pubkey_bech32();
    let mut cfg = AppConfig {
        profile: Some(profile.state.clone()),
        relays: Vec::new(),
        blossom_servers: Vec::new(),
        ..AppConfig::default()
    };
    cfg.upsert_drive(Drive::primary(profile.state.root_scope_id()));
    cfg.save(config_path_in(dir)).unwrap();

    if seed_legacy_key_copy {
        let embedded_cfg_dir = crate::daemon::embedded_hashtree_state_root_in(dir).join("config");
        std::fs::create_dir_all(&embedded_cfg_dir).unwrap();
        std::fs::copy(key_path_in(dir), embedded_cfg_dir.join("keys")).unwrap();
    }

    let mut gateway_p2p = GatewayP2pConfig {
        enabled: true,
        serverless: true,
        enable_udp: true,
        enable_lan_discovery: false,
        enable_webrtc: false,
        enable_nostr_pubsub: true,
        fetch_from_peers: true,
        open_discovery_max_pending: 4,
        max_inbound_routed_pubsub_peers: 8,
        fips_relays: Some(Vec::new()),
        websocket_seed_urls: Some(Vec::new()),
        local_rendezvous_addr: Some(rendezvous_addr.to_owned()),
        allowed_write_npubs: vec![writer_npub.to_owned()],
        ..GatewayP2pConfig::default()
    };
    gateway_p2p.background_budget.enabled = true;
    gateway_p2p.background_budget.helpful_min_received_kib = 1;
    save_gateway_p2p_config(dir, &gateway_p2p).unwrap();

    (cfg, app_key_npub)
}

async fn gateway_status(
    client: &reqwest::Client,
    port: u16,
    host_header: &str,
    origin: &str,
) -> serde_json::Value {
    let response = client
        .get(format!("http://127.0.0.1:{port}/api/status"))
        .header("Host", host_header)
        .header("Origin", origin)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    response.json().await.unwrap()
}

async fn connect_gateway_ws(
    port: u16,
    host_header: &str,
    origin: &str,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>> {
    let mut request = format!("ws://127.0.0.1:{port}/ws")
        .into_client_request()
        .unwrap();
    request.headers_mut().insert(
        "Host",
        http::HeaderValue::from_str(host_header).unwrap(),
    );
    request.headers_mut().insert(
        "Origin",
        http::HeaderValue::from_str(origin).unwrap(),
    );
    let (stream, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    stream
}

#[test]
fn iris_drive_gateway_provides_serverless_p2p_blobs_reciprocity_and_nostr_pubsub() {
    let dir_a = tempdir().unwrap();
    let dir_b = tempdir().unwrap();
    let rendezvous_addr = unused_udp_loopback_addr();
    let writer_keys = Keys::generate();
    let writer_npub = writer_keys.public_key().to_bech32().unwrap();

    let (cfg_a, app_key_npub_a) =
        init_serverless_node(dir_a.path(), &rendezvous_addr, &writer_npub, true);
    let (cfg_b, app_key_npub_b) =
        init_serverless_node(dir_b.path(), &rendezvous_addr, &writer_npub, false);

    let embedded_a = EmbeddedHashtreeHost::start(dir_a.path(), &cfg_a).unwrap();
    let embedded_b = EmbeddedHashtreeHost::start(dir_b.path(), &cfg_b).unwrap();

    // Legacy copied Drive AppKey must be replaced with an isolated gateway identity.
    assert_ne!(embedded_a.status().self_npub, app_key_npub_a);
    assert_ne!(embedded_b.status().self_npub, app_key_npub_b);
    assert_ne!(embedded_a.status().self_npub, embedded_b.status().self_npub);

    let daemon_a = Daemon::open(dir_a.path()).unwrap();
    let daemon_b = Daemon::open(dir_b.path()).unwrap();
    let base_url_a = embedded_a.status().base_url.clone();
    let base_url_b = embedded_b.status().base_url.clone();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async move {
        let gw_a = GatewayServer::bind_with_tree_and_htree_daemon(
            dir_a.path(),
            daemon_a.tree_handle(),
            base_url_a,
            GatewayBind::loopback_v4(0),
        )
        .await
        .unwrap();
        let gw_b = GatewayServer::bind_with_tree_and_htree_daemon(
            dir_b.path(),
            daemon_b.tree_handle(),
            base_url_b,
            GatewayBind::loopback_v4(0),
        )
        .await
        .unwrap();

    let port_a = gw_a.local_addr().port();
    let port_b = gw_b.local_addr().port();
    let host_a = format!("git.{IRIS_SITES_PORTAL_NPUB}.iris.localhost:{port_a}");
    let host_b = format!("git.{IRIS_SITES_PORTAL_NPUB}.iris.localhost:{port_b}");
    let origin_a = format!("http://{host_a}");
    let origin_b = format!("http://{host_b}");

    let client = reqwest::Client::builder().no_proxy().build().unwrap();

    // Wait for direct serverless FIPS discovery over loopback rendezvous (0 servers).
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let status_a = gateway_status(&client, port_a, &host_a, &origin_a).await;
        let status_b = gateway_status(&client, port_b, &host_b, &origin_b).await;
        if status_a["fips"]["connected_peers"].as_u64().unwrap_or(0) >= 1
            && status_b["fips"]["connected_peers"].as_u64().unwrap_or(0) >= 1
        {
            assert_eq!(status_a["fips"]["enabled"], true);
            assert_eq!(status_b["fips"]["enabled"], true);
            assert_eq!(status_a["fips"]["peer_budget"]["enabled"], true);
            assert_eq!(status_b["fips"]["peer_budget"]["enabled"], true);
            assert_eq!(status_a["upstream"]["nostr_relays"].as_u64(), Some(0));
            assert_eq!(status_b["upstream"]["nostr_relays"].as_u64(), Some(0));
            assert_eq!(status_a["upstream"]["blossom_servers"].as_u64(), Some(0));
            assert_eq!(status_b["upstream"]["blossom_servers"].as_u64(), Some(0));
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for serverless Iris Drive gateway FIPS link: a={status_a} b={status_b}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // 1. Seed a 4 KiB blob through Node A's *.iris.localhost gateway via signed BUD-01 PUT /upload.
    let payload = vec![0x5a_u8; 4096];
    let hash_hex = to_hex(&sha256(&payload));
    let auth_header = build_bud01_upload_auth(&writer_keys, &hash_hex);
    let upload_resp = client
        .put(format!("http://127.0.0.1:{port_a}/upload"))
        .header("Host", &host_a)
        .header("Origin", &origin_a)
        .header("Authorization", auth_header)
        .body(payload.clone())
        .send()
        .await
        .unwrap();
    assert!(
        upload_resp.status().is_success(),
        "unexpected upload status {}",
        upload_resp.status()
    );

    // 2. Fetch the blob through Node B's *.iris.localhost gateway over serverless FIPS P2P.
    //    Wait briefly for the FIPS blob service advertisement to finish settling after link-up.
    let fetch_deadline = Instant::now() + Duration::from_secs(15);
    let fetched_bytes = loop {
        let fetch_resp = client
            .get(format!("http://127.0.0.1:{port_b}/{hash_hex}"))
            .header("Host", &host_b)
            .header("Origin", &origin_b)
            .send()
            .await
            .unwrap();
        if fetch_resp.status() == reqwest::StatusCode::OK {
            break fetch_resp.bytes().await.unwrap();
        }
        let status = fetch_resp.status();
        let body = fetch_resp.text().await.unwrap_or_default();
        assert!(
            Instant::now() < fetch_deadline,
            "timed out fetching blob over serverless Iris Drive gateway FIPS P2P: status={status} body={body}"
        );
        tokio::time::sleep(Duration::from_millis(150)).await;
    };
    assert_eq!(fetched_bytes.as_ref(), payload.as_slice());

    // Verify Node B recorded SHA-256-verified received bytes and promoted Node A to Helpful.
    let status_b_after = gateway_status(&client, port_b, &host_b, &origin_b).await;
    assert!(
        status_b_after["fips"]["peer_budget"]["total_verified_received_bytes"]
            .as_u64()
            .unwrap_or(0)
            >= 4096,
        "expected Node B to record verified received bytes: {status_b_after}"
    );
    assert!(
        status_b_after["fips"]["peer_budget"]["helpful_peers"]
            .as_u64()
            .unwrap_or(0)
            >= 1,
        "expected Node A to promote into Node B's helpful tier: {status_b_after}"
    );

    // 3. Publish a signed git repo announcement (kind 30617) on Node A's /ws and
    //    verify Node B receives it over serverless FIPS nostr-pubsub (0 external relays).
    let repo_event = EventBuilder::new(Kind::Custom(30617), "")
        .tags([
            Tag::parse(["d", "serverless-git-test"]).unwrap(),
            Tag::parse(["name", "serverless-git-test"]).unwrap(),
        ])
        .sign_with_keys(&writer_keys)
        .unwrap();
    let repo_event_id = repo_event.id.to_hex();
    let writer_hex = writer_keys.public_key().to_hex();

    let mut ws_a = connect_gateway_ws(port_a, &host_a, &origin_a).await;
    let publish_msg = serde_json::json!(["EVENT", repo_event]).to_string();
    ws_a.send(TungsteniteMessage::Text(publish_msg)).await.unwrap();
    let ok_frame = tokio::time::timeout(Duration::from_secs(5), ws_a.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let ok_json: serde_json::Value = serde_json::from_str(&ok_frame.into_text().unwrap()).unwrap();
    assert_eq!(ok_json[0], "OK");
    assert_eq!(ok_json[1], repo_event_id);
    assert_eq!(ok_json[2], true);

    let ws_deadline = Instant::now() + Duration::from_secs(15);
    let mut found_on_b = false;
    while Instant::now() < ws_deadline && !found_on_b {
        let mut ws_b = connect_gateway_ws(port_b, &host_b, &origin_b).await;
        let req_msg = serde_json::json!([
            "REQ",
            "repo-sub",
            { "kinds": [30617], "authors": [writer_hex] }
        ])
        .to_string();
        ws_b.send(TungsteniteMessage::Text(req_msg)).await.unwrap();
        while let Ok(Some(Ok(frame))) = tokio::time::timeout(Duration::from_secs(2), ws_b.next()).await
        {
            if let Ok(text) = frame.into_text()
                && let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&text)
            {
                if parsed[0] == "EVENT" && parsed[2]["id"].as_str() == Some(repo_event_id.as_str()) {
                    found_on_b = true;
                    break;
                }
                if parsed[0] == "EOSE" {
                    break;
                }
            }
        }
        let _ = ws_b.close(None).await;
        if !found_on_b {
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
    assert!(
        found_on_b,
        "expected kind 30617 event published on Node A /ws to reach Node B /ws via serverless FIPS nostr-pubsub"
    );

        let _ = ws_a.close(None).await;
        gw_a.shutdown().await.unwrap();
        gw_b.shutdown().await.unwrap();
    });
    drop(embedded_a);
    drop(embedded_b);
}
