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

#[test]
fn browser_share_info_link_access_copy_link_and_remote_open_work_end_to_end() {
    use crate::native_provider::browser_share::{
        remote_link_inspect_json, remote_link_read_file_json, remote_link_save_json,
        share_create_join_link_json, share_disable_join_links_json, share_info_json,
        share_publish_copy_link_json, share_set_link_access_json,
    };

    let (dir, profile) = offline_profile();
    let data = dir.path().to_str().unwrap();
    assert_eq!(add_json(data, &profile, "", "Trip", "")["path"], "Trip");
    let source = dir.path().join("note.txt");
    std::fs::write(&source, b"pack jacket").unwrap();
    assert_eq!(
        add_json(data, &profile, "Trip", "plan.txt", source.to_str().unwrap())["path"],
        "Trip/plan.txt"
    );
    assert_eq!(publish_json(data, &profile, false)["pending"], true);

    assert_initial_trip_share_info(data, &profile);

    // Enable People join link directly from folder
    let unavailable = share_create_join_link_json(data, &profile, "Trip", "editor");
    assert!(unavailable["url"].is_null() && unavailable["error"].is_string());
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let relay = runtime.block_on(crate::ffi::tests::sharing_network::LocalNostrRelay::spawn());
    let blossom = runtime.block_on(crate::ffi::tests::sharing_network::LocalBlossomServer::spawn());
    let mut config = iris_drive_core::AppConfig::load_or_default(
        iris_drive_core::paths::config_path_in(dir.path()),
    )
    .unwrap();
    config.relays = vec![relay.url.clone()];
    config.blossom_servers = vec![blossom.url.clone()];
    config
        .save(iris_drive_core::paths::config_path_in(dir.path()))
        .unwrap();
    let joined = share_create_join_link_json(data, &profile, "Trip", "editor");
    assert!(
        joined["url"]
            .as_str()
            .unwrap()
            .starts_with("https://drive.iris.to/#/share-join/"),
        "{joined}"
    );
    assert_eq!(joined["share_info"]["access"], "people");
    let listing = list_json(data, &profile, "");
    assert_eq!(listing["entries"][0]["access"], "people", "{listing}");

    // Enable General access (Anyone with the link) on folder -> leads badge + propagates to child
    let linked = share_set_link_access_json(data, &profile, "Trip", "link");
    let folder_url = linked["url"].as_str().unwrap().to_owned();
    assert!(folder_url.contains("?k="), "{linked}");
    assert_eq!(linked["share_info"]["link_access"], "link");
    assert_eq!(linked["share_info"]["access"], "link");

    let child_info = share_info_json(data, &profile, "Trip/plan.txt");
    assert_eq!(child_info["effective_link_access"], "link", "{child_info}");
    assert_eq!(child_info["inherited_from_path"], "Trip");
    assert!(
        child_info["effective_link_url"]
            .as_str()
            .unwrap()
            .contains("/plan.txt?k="),
        "{child_info}"
    );

    // Turn off General access and disable join links -> back to people (share still exists)
    let turned_off = share_set_link_access_json(data, &profile, "Trip", "off");
    assert_eq!(turned_off["share_info"]["link_access"], "off");
    let recreated = share_set_link_access_json(data, &profile, "Trip", "link");
    let new_url = recreated["url"].as_str().unwrap();
    assert_ne!(new_url.split("?k=").next(), folder_url.split("?k=").next());
    assert_ne!(new_url.split("?k=").nth(1), folder_url.split("?k=").nth(1));
    let reader = share_create_join_link_json(data, &profile, "Trip", "reader");
    let removed = crate::native_provider::browser_share::share_remove_link_json(
        data,
        &profile,
        "Trip",
        Some("editor"),
    );
    assert!(removed["share_info"]["join_link_editor"].is_null());
    assert_eq!(removed["share_info"]["join_link_reader"], reader["url"]);
    let disabled = share_disable_join_links_json(data, &profile, "Trip");
    assert!(disabled["share_info"]["join_link_editor"].is_null());

    // Read-only copy link for folder -> open natively via remote_link_inspect/read/save!
    let copy = share_publish_copy_link_json(data, &profile, "Trip");
    let copy_url = copy["url"].as_str().unwrap().to_owned();
    let remote = remote_link_inspect_json(data, &copy_url, "");
    assert_eq!(remote["kind"], "directory", "{remote}");
    assert_eq!(remote["title"], "Trip");
    assert_eq!(remote["web_url"], copy_url);
    assert_eq!(remote["entries"].as_array().unwrap().len(), 1);
    assert_eq!(remote["entries"][0]["name"], "plan.txt");

    let preview_out = dir.path().join("preview.txt");
    let read =
        remote_link_read_file_json(data, &copy_url, "plan.txt", preview_out.to_str().unwrap());
    assert_eq!(read["name"], "plan.txt", "{read}");
    assert_eq!(std::fs::read(&preview_out).unwrap(), b"pack jacket");

    // Save the remote directory copy into My Drive (should deduplicate to "Trip (2)")
    let saved = remote_link_save_json(data, &profile, &copy_url, "", "");
    assert_eq!(saved["kind"], "directory", "{saved}");
    assert_eq!(saved["path"], "Trip (2)");
    assert_eq!(saved["file_count"], 1);
    let saved_list = list_json(data, &profile, "Trip (2)");
    assert_eq!(saved_list["entries"][0]["display_name"], "plan.txt");
}

fn assert_initial_trip_share_info(data: &str, profile: &str) {
    use crate::native_provider::browser_share::share_info_json;

    let folder_info = share_info_json(data, profile, "Trip");
    assert_eq!(folder_info["is_dir"], true, "{folder_info}");
    assert_eq!(folder_info["can_share_people"], true);
    assert_eq!(folder_info["can_set_link_access"], true);
    assert_eq!(folder_info["link_access"], "off");
    assert!(
        folder_info["copy_link"]
            .as_str()
            .unwrap()
            .contains("?name=Trip"),
        "{folder_info}"
    );

    let file_info = share_info_json(data, profile, "Trip/plan.txt");
    assert_eq!(file_info["is_dir"], false, "{file_info}");
    assert_eq!(file_info["can_share_people"], true);
    assert_eq!(file_info["can_set_link_access"], true);
    assert!(
        file_info["copy_link"]
            .as_str()
            .unwrap()
            .ends_with("/plan.txt"),
        "{file_info}"
    );
}

#[test]
fn browser_share_exposes_and_promotes_link_contributors() {
    use crate::native_provider::browser_share::{
        share_create_join_link_json, share_info_json, share_promote_link_contributor_json,
        share_remove_link_keeping_json,
    };
    use iris_drive_core::guest_room::contributors::LinkContributor;

    let (dir, profile) = offline_profile();
    let data = dir.path().to_str().unwrap();
    assert_eq!(add_json(data, &profile, "", "Docs", "")["path"], "Docs");

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let relay = runtime.block_on(crate::ffi::tests::sharing_network::LocalNostrRelay::spawn());
    let blossom = runtime.block_on(crate::ffi::tests::sharing_network::LocalBlossomServer::spawn());
    let config_file = config_path_in(dir.path());
    let mut cfg = AppConfig::load_or_default(&config_file).unwrap();
    cfg.relays = vec![relay.url.clone()];
    cfg.blossom_servers = vec![blossom.url.clone()];
    cfg.save(&config_file).unwrap();

    let joined = share_create_join_link_json(data, &profile, "Docs", "editor");
    let link_url = joined["url"].as_str().unwrap().to_owned();
    let link = iris_drive_core::share_join::ShareJoinLink::parse(&link_url).unwrap();
    let grant_pubkey = nostr_sdk::Keys::new(nostr_sdk::SecretKey::from_hex(&link.key).unwrap())
        .public_key()
        .to_hex();

    // Seed two verified link contributors into the share's local room.
    let alice_id = iris_drive_core::NostrIdentityId::new_v4();
    let alice_keys = nostr_sdk::Keys::generate();
    let bob_id = iris_drive_core::NostrIdentityId::new_v4();
    let bob_keys = nostr_sdk::Keys::generate();
    let mut cfg = AppConfig::load_or_default(&config_file).unwrap();
    let folder = cfg
        .shared_folders
        .iter_mut()
        .find(|f| f.share_id == link.share_id)
        .unwrap();
    for (id, keys, name, seen) in [
        (alice_id, &alice_keys, "Alice", 100_i64),
        (bob_id, &bob_keys, "Bob", 101_i64),
    ] {
        let pk = keys.public_key().to_hex();
        let npub = nostr_sdk::ToBech32::to_bech32(&keys.public_key()).unwrap();
        iris_drive_core::guest_room::contributors::record(
            folder,
            LinkContributor {
                profile_id: id,
                grant_pubkey: grant_pubkey.clone(),
                writer_pubkey: pk.clone(),
                display_name: Some(name.into()),
                representative_pubkey: pk.clone(),
                representative_npub: npub,
                app_pubkeys: vec![pk],
                linked_social_pubkeys: vec![],
                genesis_id: None,
                seen_at: seen,
            },
        );
    }
    cfg.save(&config_file).unwrap();

    let info = share_info_json(data, &profile, "Docs");
    let contributors = info["link_contributors"].as_array().unwrap();
    assert_eq!(contributors.len(), 2, "{info}");

    // Promote Bob directly.
    let promoted = share_promote_link_contributor_json(data, &profile, "Docs", &bob_id.to_string());
    assert!(promoted.get("error").is_none(), "{promoted}");
    let remaining = promoted["share_info"]["link_contributors"]
        .as_array()
        .unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0]["profile_id"], alice_id.to_string());

    // Remove edit link while keeping Alice as permanent editor.
    let keep_json = json!([alice_id.to_string()]).to_string();
    let removed = share_remove_link_keeping_json(
        data,
        &profile,
        "Docs",
        Some("editor"),
        &keep_json,
    );
    assert!(removed.get("error").is_none(), "{removed}");
    assert!(removed["share_info"]["join_link_editor"].is_null());
    assert_eq!(
        removed["share_info"]["link_contributors"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    let members = removed["share_info"]["members"].as_array().unwrap();
    assert!(
        members
            .iter()
            .any(|m| m["profile_id"] == alice_id.to_string() && m["role"] == "editor"),
        "{removed}"
    );
    assert!(
        members
            .iter()
            .any(|m| m["profile_id"] == bob_id.to_string() && m["role"] == "editor"),
        "{removed}"
    );
}
