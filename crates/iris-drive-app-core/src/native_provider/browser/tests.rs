use super::{add_json, list_json, publish_json};
use crate::{FfiApp, NativeAppAction};
use iris_drive_core::{AppConfig, paths::config_path_in};
use serde_json::json;

fn offline_profile() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().to_str().unwrap();
    let app = FfiApp::new(data.into(), "test".into());
    let state = app.dispatch(NativeAppAction::CreateProfile {
        app_key_label: "Browser test".into(),
    });
    let profile = state.ui.profile.unwrap().profile_id;
    let config_file = config_path_in(dir.path());
    let mut config = AppConfig::load_or_default(&config_file).unwrap();
    config.relays.clear();
    config.blossom_servers.clear();
    config.save(&config_file).unwrap();

    (dir, profile)
}

#[test]
fn browser_keeps_nested_additions_and_pending_uploads_offline() {
    let (dir, profile) = offline_profile();
    let data = dir.path().to_str().unwrap();
    let root = list_json(data, &profile, "");
    assert_eq!(root["entries"], json!([]), "{root}");
    assert_eq!(root["writable"], true);
    assert_eq!(add_json(data, &profile, "", "Plans", "")["path"], "Plans");
    assert_eq!(list_json(data, &profile, "Plans")["entries"], json!([]));
    let source = dir.path().join("source");
    std::fs::write(&source, b"one").unwrap();
    let source_path = source.to_str().unwrap();
    assert_eq!(
        add_json(data, &profile, "Plans", "a.txt", source_path)["path"],
        "Plans/a.txt"
    );
    std::fs::write(&source, b"two").unwrap();
    assert_eq!(
        add_json(data, &profile, "Plans", "a.txt", source_path)["path"],
        "Plans/a (2).txt"
    );
    assert_eq!(
        add_json(data, &profile, "Plans", "z", "")["path"],
        "Plans/z"
    );
    let list = list_json(data, &profile, "Plans");
    let rows = list["entries"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["path"], "Plans/z");
    assert_eq!(
        list_json(data, &profile, "")["entries"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    for (name, contents) in [("Plans/a.txt", b"one"), ("Plans/a (2).txt", b"two")] {
        let read = super::super::native_provider_read_json(data, name, source_path);
        assert!(read.get("error").is_none(), "{read}");
        assert_eq!(&std::fs::read(&source).unwrap(), contents);
    }
    assert_eq!(publish_json(data, &profile, false)["pending"], true);
    for parent in ["Gone", "Plans/a.txt"] {
        assert!(list_json(data, &profile, parent)["error"].is_string());
        assert!(add_json(data, &profile, parent, "child", "")["error"].is_string());
    }
    for name in ["..", "nested/folder", "", ".hashtree"] {
        assert!(
            add_json(data, &profile, "", name, "")["error"].is_string(),
            "{name}"
        );
    }
    assert!(list_json(data, "changed", "")["error"].is_string());
    assert!(add_json(data, "changed", "Plans", "private", source_path)["error"].is_string());
}

#[test]
fn browser_serializes_competing_creates() {
    let (dir, profile) = offline_profile();
    let data = dir.path().to_str().unwrap();
    let create = || add_json(data, &profile, "", "Receipts", "");
    let (one, two) = std::thread::scope(|scope| {
        let other = scope.spawn(create);
        (create(), other.join().unwrap())
    });
    let mut paths = [one["path"].as_str().unwrap(), two["path"].as_str().unwrap()];
    paths.sort_unstable();
    assert_eq!(paths, ["Receipts", "Receipts (2)"]);
    assert_eq!(
        list_json(data, &profile, "")["entries"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn browser_checks_shared_folder_access_again_after_listing() {
    use iris_drive_core::{NostrIdentityId, ShareShortcut, create_shared_folder};
    let (dir, profile) = offline_profile();
    let data = dir.path().to_str().unwrap();
    assert_eq!(add_json(data, &profile, "", "Plans", "")["path"], "Plans");
    assert_eq!(list_json(data, &profile, "Plans")["writable"], true);
    let config_file = config_path_in(dir.path());
    let mut config = AppConfig::load_or_default(&config_file).unwrap();
    let share = create_shared_folder(
        &nostr_sdk::Keys::generate(),
        NostrIdentityId::new_v4(),
        "Source",
        "Plans",
        None,
        vec![],
        1,
    )
    .unwrap();
    let shortcut = ShareShortcut::new(share.share_id, "Plans", "").unwrap();
    config.upsert_shared_folder(share);
    config.upsert_share_shortcut(shortcut);
    config.save(&config_file).unwrap();

    let list = list_json(data, &profile, "Plans");
    assert_eq!(list["writable"], false, "{list}");
    let result = add_json(data, &profile, "Plans", "New", "");
    assert!(
        result["error"].as_str().unwrap().contains("read-only"),
        "{result}"
    );
    assert_eq!(list_json(data, &profile, "Plans")["entries"], json!([]));
}
