#[allow(clippy::wildcard_imports)]
use super::*;

#[tokio::test]
async fn gateway_path_routes_cannot_escape_the_request_host() {
    let cfg_dir = tempdir().unwrap();
    init_account_config(cfg_dir.path());
    let work = tempdir().unwrap();
    std::fs::write(work.path().join("secret.txt"), b"private drive bytes").unwrap();
    let mut daemon = Daemon::open(cfg_dir.path()).unwrap();
    daemon.import_source_dir(work.path()).await.unwrap();
    let server = GatewayServer::bind_with_tree(
        cfg_dir.path(),
        daemon.tree_handle(),
        GatewayBind::loopback_v4(0),
    )
    .await
    .unwrap();

    for host in [
        "rebound.example",
        "untrusted.npub1attacker.iris.localhost",
        "main.drive.iris.localhost",
    ] {
        let response = http_get(server.local_addr(), host, "/drive/main/secret.txt").await;
        assert!(
            response.starts_with("HTTP/1.1 400 Bad Request"),
            "{host}: {response}"
        );
        assert!(!response.contains("private drive bytes"), "{response}");
    }
    let response = http_get(server.local_addr(), "localhost", "/drive/main/secret.txt").await;
    assert!(response.starts_with("HTTP/1.1 200 OK"), "{response}");
    assert!(response.contains("private drive bytes"), "{response}");
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn gateway_private_apis_reject_untrusted_content_hosts_and_origins() {
    let cfg_dir = tempdir().unwrap();
    init_account_config(cfg_dir.path());
    let daemon = Daemon::open(cfg_dir.path()).unwrap();
    let server = GatewayServer::bind_with_tree(
        cfg_dir.path(),
        daemon.tree_handle(),
        GatewayBind::loopback_v4(0),
    )
    .await
    .unwrap();
    let action = br#"{"type":"create_share","source_path":"Private","display_name":"Private"}"#;
    for host in [
        "untrusted.npub1attacker.iris.localhost",
        "main.drive.iris.localhost",
    ] {
        let share = http_request(
            server.local_addr(),
            "POST",
            host,
            SHARE_ACTION_API_PATH,
            &[("content-type", "application/json")],
            action,
        )
        .await;
        assert!(share.starts_with("HTTP/1.1 400 Bad Request"), "{share}");
        let calendar = http_get(server.local_addr(), host, "/caldav/calendar.ics").await;
        assert!(
            calendar.starts_with("HTTP/1.1 400 Bad Request"),
            "{calendar}"
        );
    }
    for origin in [
        "http://untrusted.npub1attacker.iris.localhost",
        "http://main.drive.iris.localhost",
        "http://drive.iris.to",
        "https://drive.iris.to:444",
        "https://localhost:80@attacker.example",
        "null",
    ] {
        let share = http_request(
            server.local_addr(),
            "POST",
            "localhost",
            SHARE_ACTION_API_PATH,
            &[("origin", origin), ("content-type", "application/json")],
            action,
        )
        .await;
        assert!(
            share.starts_with("HTTP/1.1 403 Forbidden"),
            "{origin}: {share}"
        );
        let calendar = http_request(
            server.local_addr(),
            "PUT",
            "localhost",
            "/caldav/calendars/iris/calendar/untrusted.ics",
            &[("origin", origin)],
            b"BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n",
        )
        .await;
        assert!(calendar.starts_with("HTTP/1.1 403 Forbidden"), "{calendar}");
    }
    let config = AppConfig::load_or_default(config_path_in(cfg_dir.path())).unwrap();
    assert_eq!(config.shared_folders.len(), 0);
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn gateway_runtime_http_rejects_cross_origin_requests() {
    let cfg_dir = tempdir().unwrap();
    init_account_config(cfg_dir.path());
    let daemon = Daemon::open(cfg_dir.path()).unwrap();
    let htree = fake_runtime_htree_daemon().await;
    let server = GatewayServer::bind_with_tree_and_htree_daemon(
        cfg_dir.path(),
        daemon.tree_handle(),
        htree.addr.clone(),
        GatewayBind::loopback_v4(0),
    )
    .await
    .unwrap();
    let host = format!("video.{IRIS_SITES_PORTAL_NPUB}.iris.localhost");
    let path = "/__iris/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    for origin in [
        "https://attacker.example",
        "null",
        "http://localhost",
        "http://video.npub1attacker.iris.localhost",
        &format!("https://{host}"),
        &format!("http://{host}:444"),
    ] {
        let response = http_request(
            server.local_addr(),
            "PUT",
            &host,
            path,
            &[("origin", origin)],
            b"untrusted",
        )
        .await;
        assert!(
            response.starts_with("HTTP/1.1 403 Forbidden"),
            "{origin}: {response}"
        );
    }
    let origin = format!("http://{host}");
    let response = http_request(
        server.local_addr(),
        "PUT",
        &host,
        path,
        &[("origin", &origin)],
        b"trusted",
    )
    .await;
    assert!(response.starts_with("HTTP/1.1 201 Created"), "{response}");
    server.shutdown().await.unwrap();
    htree.shutdown().await;
}

#[tokio::test]
async fn gateway_runtime_websocket_rejects_cross_origin_upgrade() {
    let cfg_dir = tempdir().unwrap();
    init_account_config(cfg_dir.path());
    let daemon = Daemon::open(cfg_dir.path()).unwrap();
    let htree = fake_runtime_htree_daemon().await;
    let server = GatewayServer::bind_with_tree_and_htree_daemon(
        cfg_dir.path(),
        daemon.tree_handle(),
        htree.addr.clone(),
        GatewayBind::loopback_v4(0),
    )
    .await
    .unwrap();
    let mut request = format!("ws://{}/ws", server.local_addr())
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert(HOST, HeaderValue::from_static("iris.localhost"));
    request
        .headers_mut()
        .insert(ORIGIN, HeaderValue::from_static("https://attacker.example"));
    let result = tokio_tungstenite::connect_async(request).await;
    assert!(
        matches!(result,
        Err(tokio_tungstenite::tungstenite::Error::Http(ref response))
            if response.status() == StatusCode::FORBIDDEN),
        "foreign-origin WebSocket must be rejected"
    );
    let mut request = format!("ws://{}/ws", server.local_addr())
        .into_client_request()
        .unwrap();
    request.headers_mut().insert(
        ORIGIN,
        HeaderValue::from_str(&format!("http://{}", server.local_addr())).unwrap(),
    );
    let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            "trusted".into(),
        ))
        .await
        .unwrap();
    assert_eq!(
        socket.next().await.unwrap().unwrap(),
        tokio_tungstenite::tungstenite::Message::Text("upstream:trusted".into())
    );
    socket.close(None).await.unwrap();
    server.shutdown().await.unwrap();
    htree.shutdown().await;
}

#[tokio::test]
async fn gateway_sandboxes_drive_documents_on_the_privileged_loopback_origin() {
    let cfg_dir = tempdir().unwrap();
    init_account_config(cfg_dir.path());
    let work = tempdir().unwrap();
    std::fs::write(
        work.path().join("index.html"),
        b"<script>fetch('/api/iris-drive/share-action')</script>",
    )
    .unwrap();
    let mut daemon = Daemon::open(cfg_dir.path()).unwrap();
    daemon.import_source_dir(work.path()).await.unwrap();
    let server = GatewayServer::bind_with_tree(
        cfg_dir.path(),
        daemon.tree_handle(),
        GatewayBind::loopback_v4(0),
    )
    .await
    .unwrap();
    let response = http_get(server.local_addr(), "localhost", "/drive/main/").await;
    assert!(response.starts_with("HTTP/1.1 200 OK"), "{response}");
    assert!(
        response.contains("content-security-policy: sandbox\r\n"),
        "{response}"
    );
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn gateway_runtime_content_cannot_execute_on_a_shared_origin() {
    let cfg_dir = tempdir().unwrap();
    init_account_config(cfg_dir.path());
    let daemon = Daemon::open(cfg_dir.path()).unwrap();
    for content_type in ["text/html", "application/xhtml+xml", "image/svg+xml"] {
        let htree = fake_htree_daemon_with_content_type(
            "/htree/untrusted/index.html",
            "untrusted active content",
            content_type,
        )
        .await;
        let server = GatewayServer::bind_with_tree_and_htree_daemon(
            cfg_dir.path(),
            daemon.tree_handle(),
            htree.addr.clone(),
            GatewayBind::loopback_v4(0),
        )
        .await
        .unwrap();
        let response = http_get(
            server.local_addr(),
            "iris.localhost",
            "/htree/untrusted/index.html",
        )
        .await;
        assert!(
            response.starts_with("HTTP/1.1 403 Forbidden"),
            "{content_type}: {response}"
        );
        assert!(!response.contains("untrusted active content"), "{response}");
        server.shutdown().await.unwrap();
        htree.shutdown().await;
    }
}

#[test]
fn gateway_preserves_object_key_in_query_cookie_and_nhash() {
    use hashtree_core::{EncryptionMode, encrypt_object, sha256};
    for mode in [
        EncryptionMode::LegacyChk,
        EncryptionMode::ChkV1,
        EncryptionMode::RndV1,
        EncryptionMode::ChkDeflateV1,
        EncryptionMode::RndDeflateV1,
    ] {
        let (bytes, key) = encrypt_object(b"shared file", mode).unwrap();
        let hash = sha256(&bytes);
        let public = Cid::public(hash);
        let keyed = Cid::encrypted(hash, key);
        let nhash = nhash_encode_full(&NHashData {
            hash,
            decrypt_key: Some(key),
        })
        .unwrap();
        assert_eq!(cid_from_nhash(&nhash).unwrap(), keyed);
        let mut headers = HeaderMap::new();
        let uri: Uri = format!("/?k={}", key.to_hex()).parse().unwrap();
        let (from_query, to_cookie) = cid_with_request_key(public.clone(), &uri, &headers).unwrap();
        assert_eq!(from_query, keyed);
        headers.insert(
            COOKIE,
            format!("{KEY_COOKIE}={}", to_cookie.unwrap())
                .parse()
                .unwrap(),
        );
        assert_eq!(
            cid_with_request_key(public, &Uri::from_static("/"), &headers)
                .unwrap()
                .0,
            keyed
        );
    }
    let invalid: Uri = format!("/?k=05{}", "00".repeat(32)).parse().unwrap();
    assert!(cid_with_request_key(Cid::public([0; 32]), &invalid, &HeaderMap::new()).is_err());
}

#[tokio::test]
async fn gateway_enforces_iris_frame_policy_with_exact_publisher_and_port() {
    use axum::routing::get;

    let cfg_dir = tempdir().unwrap();
    init_account_config(cfg_dir.path());
    let daemon = Daemon::open(cfg_dir.path()).unwrap();

    let policy_json = r#"{
        "version": 1,
        "default": "none",
        "paths": {
            "/bridge.html": { "samePublisherApps": ["torrents", "social", "wallet", "bad.app", "*"] },
            "/embed.html": { "samePublisherApps": ["torrents"] }
        }
    }"#;
    let base = format!("/htree/{IRIS_SITES_PORTAL_NPUB}/wallet");
    let app = axum::Router::new()
        .route(
            &format!("{base}/index.html"),
            get(|| async {
                (
                    [(CONTENT_TYPE, "text/html; charset=utf-8")],
                    "<!doctype html><title>Wallet</title>",
                )
            }),
        )
        .route(
            &format!("{base}/bridge.html"),
            get(|| async {
                (
                    [(CONTENT_TYPE, "text/html; charset=utf-8")],
                    "<!doctype html><title>Bridge</title>",
                )
            }),
        )
        .route(
            &format!("{base}/embed.html"),
            get(|| async {
                (
                    [(CONTENT_TYPE, "text/html; charset=utf-8")],
                    "<!doctype html><title>Embed</title>",
                )
            }),
        )
        .route(
            &format!("{base}/assets/bridge.js"),
            get(|| async {
                (
                    [(CONTENT_TYPE, "application/javascript")],
                    "console.log('bridge');",
                )
            }),
        )
        .route(
            &format!("{base}/iris-frame-policy.json"),
            get(move || async move { ([(CONTENT_TYPE, "application/json")], policy_json) }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let htree_addr = listener.local_addr().unwrap().to_string();
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let htree_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = rx.await;
            })
            .await;
    });

    let server = GatewayServer::bind_with_tree_and_htree_daemon(
        cfg_dir.path(),
        daemon.tree_handle(),
        htree_addr,
        GatewayBind::loopback_v4(0),
    )
    .await
    .unwrap();
    let port = server.local_addr().port();
    let wallet_host = format!("wallet.{IRIS_SITES_PORTAL_NPUB}.iris.localhost:{port}");

    // Root / and /index.html deny framing completely.
    for path in ["/", "/index.html"] {
        let response = http_get(server.local_addr(), &wallet_host, path).await;
        assert!(
            response.starts_with("HTTP/1.1 200 OK"),
            "{path}: {response}"
        );
        assert!(
            response.contains("content-security-policy: frame-ancestors 'none'\r\n"),
            "{path}: {response}"
        );
        assert!(
            response.contains("x-frame-options: DENY\r\n"),
            "{path}: {response}"
        );
        assert!(
            response.contains("cross-origin-opener-policy: same-origin\r\n"),
            "{path}: {response}"
        );
    }

    // /bridge.html allows exact same-publisher + exact port whitelisted apps only (no self, no invalid labels).
    let bridge = http_get(server.local_addr(), &wallet_host, "/bridge.html").await;
    assert!(bridge.starts_with("HTTP/1.1 200 OK"), "{bridge}");
    let expected_csp = format!(
        "content-security-policy: frame-ancestors http://torrents.{IRIS_SITES_PORTAL_NPUB}.iris.localhost:{port} http://social.{IRIS_SITES_PORTAL_NPUB}.iris.localhost:{port}\r\n"
    );
    assert!(bridge.contains(&expected_csp), "{bridge}");
    assert!(!bridge.contains("x-frame-options:"), "{bridge}");
    assert!(
        bridge.contains("cross-origin-resource-policy: cross-origin\r\n"),
        "{bridge}"
    );

    // /embed.html allows its configured subset.
    let embed = http_get(server.local_addr(), &wallet_host, "/embed.html").await;
    assert!(embed.starts_with("HTTP/1.1 200 OK"), "{embed}");
    let expected_embed_csp = format!(
        "content-security-policy: frame-ancestors http://torrents.{IRIS_SITES_PORTAL_NPUB}.iris.localhost:{port}\r\n"
    );
    assert!(embed.contains(&expected_embed_csp), "{embed}");

    // Non-HTML assets remain untouched.
    let asset = http_get(server.local_addr(), &wallet_host, "/assets/bridge.js").await;
    assert!(asset.starts_with("HTTP/1.1 200 OK"), "{asset}");
    assert!(!asset.contains("content-security-policy:"), "{asset}");

    server.shutdown().await.unwrap();
    let _ = tx.send(());
    let _ = htree_handle.await;
}
