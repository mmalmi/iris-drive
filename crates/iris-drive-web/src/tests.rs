use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use axum::http::StatusCode;
use iris_drive_app_core::{FfiApp, NativeAppAction};
use iris_drive_core::daemon_liveness::daemon_lock_path;
use serde_json::{Value, json};
use tempfile::tempdir;

use crate::daemon_supervisor::{DaemonDesiredState, DaemonSupervisor, desired_daemon_state};
use crate::files::{format_bytes, widget_payload};
use crate::security::{validate_web_exposure, web_host_allowed, web_origin_allowed_for_scheme};
use crate::server::{ServerState, build_router};

fn test_state(dir: &std::path::Path, static_dir: Option<std::path::PathBuf>) -> ServerState {
    let version = "0.1.53-test".to_string();
    let core = FfiApp::new(dir.display().to_string(), version.clone());
    ServerState {
        core,
        data_dir: dir.to_path_buf(),
        supervisor: DaemonSupervisor::new(dir.to_path_buf(), None),
        static_dir,
        default_device_label: "Umbrel".to_string(),
        version,
    }
}

async fn spawn_test_server(
    state: ServerState,
    behind_trusted_proxy: bool,
) -> (SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("bind test server");
    let addr = listener.local_addr().expect("local addr");
    let router = build_router(state, behind_trusted_proxy);
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    (addr, handle)
}

#[test]
fn non_loopback_listener_requires_trusted_proxy() {
    let public_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 38190);
    assert!(validate_web_exposure(public_addr, false).is_err());
    assert!(validate_web_exposure(public_addr, true).is_ok());

    let loopback_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 38190);
    assert!(validate_web_exposure(loopback_addr, false).is_ok());
}

#[test]
fn host_and_origin_boundary_rejects_cross_origin_and_allows_umbrel_proxy() {
    assert!(web_host_allowed(Some("127.0.0.1:38190"), false));
    assert!(web_host_allowed(Some("localhost:38190"), false));
    assert!(!web_host_allowed(Some("umbrel.local:38190"), false));
    assert!(web_host_allowed(Some("umbrel.local:38190"), true));
    assert!(web_host_allowed(Some("web:38190"), true));
    assert!(!web_host_allowed(Some("evil@localhost:38190"), true));

    // No origin (e.g. Umbrel server-side widget fetch or curl) is allowed.
    assert!(web_origin_allowed_for_scheme(
        None,
        Some("web:38190"),
        false
    ));
    // Matching plain-HTTP Umbrel origin is allowed.
    assert!(web_origin_allowed_for_scheme(
        Some("http://umbrel.local:38190"),
        Some("umbrel.local:38190"),
        false,
    ));
    // Cross-origin request is rejected.
    assert!(!web_origin_allowed_for_scheme(
        Some("http://evil.example"),
        Some("umbrel.local:38190"),
        false,
    ));
    // HTTPS forwarded proto rejects plain HTTP origin.
    assert!(!web_origin_allowed_for_scheme(
        Some("http://drive.example"),
        Some("drive.example"),
        true,
    ));
    assert!(web_origin_allowed_for_scheme(
        Some("https://drive.example"),
        Some("drive.example"),
        true,
    ));
}

#[test]
fn format_bytes_produces_readable_sizes() {
    assert_eq!(format_bytes(0), "0 B");
    assert_eq!(format_bytes(999), "999 B");
    assert_eq!(format_bytes(1500), "1.5 KB");
    assert_eq!(format_bytes(2_340_000), "2.3 MB");
}

#[test]
fn desired_daemon_state_follows_setup_and_sync_preference() {
    let dir = tempdir().expect("tempdir");
    assert_eq!(desired_daemon_state(dir.path()), DaemonDesiredState::Stop);

    let app = FfiApp::new(dir.path().display().to_string(), "0.1.53".to_string());
    let created = app.dispatch(NativeAppAction::CreateProfile {
        app_key_label: "Umbrel".to_string(),
    });
    assert!(created.ui.setup_complete);
    assert!(matches!(
        desired_daemon_state(dir.path()),
        DaemonDesiredState::Run { .. }
    ));

    let _ = app.dispatch(NativeAppAction::StopSync);
    assert_eq!(desired_daemon_state(dir.path()), DaemonDesiredState::Stop);
}

#[tokio::test]
async fn api_setup_qr_widget_and_file_crud_round_trip() {
    let dir = tempdir().expect("data tempdir");
    let static_dir = tempdir().expect("static tempdir");
    std::fs::write(static_dir.path().join("index.html"), "<html>ok</html>").expect("index.html");

    let state = test_state(dir.path(), Some(static_dir.path().to_path_buf()));
    let (addr, handle) = spawn_test_server(state, true).await;
    let base = format!("http://{addr}");
    let client = reqwest::Client::new();

    // Health check + static index
    let health = client
        .get(format!("{base}/api/health"))
        .send()
        .await
        .expect("health");
    assert_eq!(health.status(), StatusCode::OK);
    assert_eq!(health.text().await.expect("body"), "ok");

    let index = client.get(format!("{base}/")).send().await.expect("index");
    assert_eq!(index.status(), StatusCode::OK);
    assert!(
        index
            .text()
            .await
            .expect("index body")
            .contains("<html>ok</html>")
    );

    // Cross-origin rejected
    let bad = client
        .get(format!("{base}/api/state"))
        .header("origin", "https://attacker.example")
        .send()
        .await
        .expect("bad origin");
    assert_eq!(bad.status(), StatusCode::FORBIDDEN);

    // Uninitialized state (?refresh=1 and ?refresh=true both accepted) + widget
    let initial_numeric = client
        .get(format!("{base}/api/state?refresh=1"))
        .send()
        .await
        .expect("state refresh=1");
    assert_eq!(initial_numeric.status(), StatusCode::OK);
    let initial: Value = client
        .get(format!("{base}/api/state?refresh=true"))
        .send()
        .await
        .expect("state")
        .json()
        .await
        .expect("json");
    assert_eq!(initial["state"]["ui"]["setup_complete"], json!(false));

    let widget_before: Value = client
        .get(format!("{base}/api/umbrel/widget"))
        .send()
        .await
        .expect("widget")
        .json()
        .await
        .expect("widget json");
    assert_eq!(widget_before["type"], json!("four-stats"));
    assert_eq!(widget_before["items"][0]["text"], json!("Needs setup"));

    // Create profile via /api/action
    let created: Value = client
        .post(format!("{base}/api/action"))
        .json(&json!({
            "type": "create_profile",
            "app_key_label": "Umbrel"
        }))
        .send()
        .await
        .expect("create profile")
        .json()
        .await
        .expect("created json");
    assert_eq!(created["state"]["ui"]["setup_complete"], json!(true));
    assert_eq!(created["state"]["error"], json!(""));
    let navigation = created["state"]["ui"]["navigation"].as_array().unwrap();
    assert_eq!(
        navigation
            .iter()
            .map(|page| page["title"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["My Drive", "Devices", "Shares", "Backups", "Settings"]
    );

    // Keep the test offline and deterministic by clearing default public endpoints.
    let _ = client
        .post(format!("{base}/api/action"))
        .json(&json!({ "type": "replace_relays", "urls": [] }))
        .send()
        .await
        .expect("clear relays");
    let _ = client
        .post(format!("{base}/api/action"))
        .json(&json!({ "type": "replace_blossom_servers", "urls": [] }))
        .send()
        .await
        .expect("clear blossom");

    // Mark current process as live daemon lock for local provider mutation checks in this unit test.
    std::fs::write(
        daemon_lock_path(dir.path()),
        format!("{}\n", std::process::id()),
    )
    .expect("daemon lock");

    // QR matrix endpoint
    let qr: Value = client
        .post(format!("{base}/api/qr_matrix"))
        .json(&json!({ "value": "https://drive.iris.to/#/link" }))
        .send()
        .await
        .expect("qr")
        .json()
        .await
        .expect("qr json");
    assert!(qr["size"].as_u64().unwrap_or_default() >= 21);

    // Create folder, upload file, list, download, rename, delete
    let mkdir = client
        .post(format!("{base}/api/files/mkdir"))
        .json(&json!({ "parent": "", "name": "Photos" }))
        .send()
        .await
        .expect("mkdir");
    assert_eq!(mkdir.status(), StatusCode::OK);

    let upload = client
        .post(format!(
            "{base}/api/files/upload?parent=Photos&name=hello.txt"
        ))
        .body("hello from umbrel")
        .send()
        .await
        .expect("upload");
    assert_eq!(upload.status(), StatusCode::OK);

    let listed: Value = client
        .get(format!("{base}/api/files?path=Photos"))
        .send()
        .await
        .expect("list")
        .json()
        .await
        .expect("list json");
    let entries = listed["entries"].as_array().expect("entries array");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["display_name"], json!("hello.txt"));

    let downloaded = client
        .get(format!("{base}/api/files/download?path=Photos/hello.txt"))
        .send()
        .await
        .expect("download");
    assert_eq!(downloaded.status(), StatusCode::OK);
    assert_eq!(downloaded.text().await.expect("text"), "hello from umbrel");

    let inline_download = client
        .get(format!(
            "{base}/api/files/download?path=Photos/hello.txt&inline=1"
        ))
        .send()
        .await
        .expect("inline download");
    assert_eq!(inline_download.status(), StatusCode::OK);
    assert!(
        inline_download
            .headers()
            .get("content-security-policy")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.contains("sandbox"))
    );

    let renamed = client
        .post(format!("{base}/api/files/rename"))
        .json(&json!({
            "old_path": "Photos/hello.txt",
            "new_path": "Photos/renamed.txt"
        }))
        .send()
        .await
        .expect("rename");
    assert_eq!(renamed.status(), StatusCode::OK);

    let deleted = client
        .post(format!("{base}/api/files/delete"))
        .json(&json!({ "path": "Photos/renamed.txt" }))
        .send()
        .await
        .expect("delete");
    assert_eq!(deleted.status(), StatusCode::OK);

    let after_delete: Value = client
        .get(format!("{base}/api/files?path=Photos"))
        .send()
        .await
        .expect("list after delete")
        .json()
        .await
        .expect("json");
    assert_eq!(
        after_delete["entries"].as_array().expect("entries").len(),
        0
    );

    // Share people search endpoint returns direct npub matches cleanly.
    let direct_npub = "npub1xdhnr9mrv47kkrn95k6cwecearydeh8e895990n3acntwvmgk2dsdeeycm";
    let search_res: Value = client
        .get(format!(
            "{base}/api/share-people/search?q={direct_npub}&limit=4"
        ))
        .send()
        .await
        .expect("share people search")
        .json()
        .await
        .expect("share people search json");
    let contacts = search_res["contacts"].as_array().expect("contacts array");
    assert_eq!(contacts.len(), 1);
    assert_eq!(contacts[0]["npub"], json!(direct_npub));
    assert_eq!(contacts[0]["subtitle"], "Generated name");
    assert!(
        !contacts[0]["display_name"]
            .as_str()
            .unwrap()
            .contains("npub")
    );

    // Widget payload reflects live state
    let final_state = FfiApp::new(dir.path().display().to_string(), "0.1.53".to_string()).state();
    let widget_after = widget_payload(&final_state, true);
    assert_eq!(widget_after["items"][3]["text"], json!("1"));

    handle.abort();
}
