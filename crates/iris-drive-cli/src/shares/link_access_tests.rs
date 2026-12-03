//! End-to-end tests over a real Nostr relay and Blossom server for:
//! - General access (`link` / `public` / `off`) on folders, single files, and document folders
//! - Live republishing under the same link and unpublishing (`keyId` mismatch)
//! - Cross-device `iris-drive/link-share` sync and remote disable
//! - Direct `add_person_to_share` lookup + `iris-drive/share-added` auto-join
//! - `iris-drive/share-link` member notification without leaking link secret
//! - Native remote link browsing, file reading, and saving (`remote_link`)

use std::time::Duration;

use iris_drive_core::link_shares::{
    LinkAccess, LinkShareStore, link_share_url, publish_read_only_copy_link, set_link_access,
};
use iris_drive_core::remote_link::{
    collect_remote_link_files, inspect_remote_link, materialize_remote_link_file,
};
use iris_drive_core::share_person::add_person_to_share;
use iris_drive_core::{Daemon, ShareRole};
use nostr_sdk::nips::nip19::ToBech32;
use tempfile::tempdir;

use super::devices_tests::{block_on, link_device, new_profile, only_share_id, sync};
use super::*;

fn write_personal_file(config_dir: &Path, rel_path: &str, bytes: &[u8]) {
    block_on(async {
        let mut daemon = Daemon::open(config_dir).unwrap();
        let dir = tempdir().unwrap();
        // Materialize existing drive first so we don't drop sibling files.
        let config = daemon.config().clone();
        let visible = iris_drive_core::primary_merged_root(daemon.tree(), &config)
            .await
            .unwrap();
        let walked = daemon.tree().walk(&visible.root_cid, "").await.unwrap();
        for entry in walked {
            if entry.link_type == hashtree_core::LinkType::Dir || entry.path.is_empty() {
                continue;
            }
            if entry.path.split('/').any(|s| s.starts_with(".hashtree")) {
                continue;
            }
            let cid = hashtree_core::Cid {
                hash: entry.hash,
                key: entry.key,
            };
            if let Some(content) = daemon.tree().get(&cid, None).await.unwrap() {
                let target = dir.path().join(&entry.path);
                std::fs::create_dir_all(target.parent().unwrap()).unwrap();
                std::fs::write(&target, content).unwrap();
            }
        }
        let target = dir.path().join(rel_path);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(&target, bytes).unwrap();
        daemon.import_source_dir(dir.path()).await.unwrap();
    });
}

fn device_npub(dir: &Path) -> String {
    iris_drive_core::AppKey::load(iris_drive_core::paths::key_path_in(dir))
        .unwrap()
        .keys()
        .public_key()
        .to_bech32()
        .unwrap()
}

#[test]
fn link_visible_folder_public_file_doc_updates_and_turn_off() {
    let services = super::sharing_test_network::SharingTestServices::new();
    let owner = tempdir().unwrap();
    new_profile(owner.path(), "Owner");
    services.prepare(owner.path());

    write_personal_file(owner.path(), "Trip/plan.txt", b"day 1");
    write_personal_file(owner.path(), "Solo.txt", b"hello public");
    write_personal_file(owner.path(), "Notes.irisdoc/content.md", b"# Notes");

    let visitor = tempdir().unwrap();
    new_profile(visitor.path(), "Visitor");
    services.prepare(visitor.path());
    let timeout = Duration::from_secs(10);

    // 1. Folder link-visible
    let trip_record = block_on(set_link_access(owner.path(), "Trip", LinkAccess::Link))
        .unwrap()
        .unwrap();
    let trip_url = link_share_url(&trip_record, &[]).unwrap();
    assert!(trip_url.contains("?k="), "{trip_url}");

    let trip_view = block_on(inspect_remote_link(visitor.path(), &trip_url, "", timeout)).unwrap();
    assert_eq!(trip_view.kind, "directory");
    assert_eq!(trip_view.title, "Trip");
    assert_eq!(trip_view.entries.len(), 1);
    assert_eq!(trip_view.entries[0].name, "plan.txt");

    let preview = visitor.path().join("plan_preview.txt");
    let out = block_on(materialize_remote_link_file(
        visitor.path(),
        &trip_url,
        "plan.txt",
        &preview,
        timeout,
    ))
    .unwrap();
    assert_eq!(out.name, "plan.txt");
    assert_eq!(std::fs::read(&preview).unwrap(), b"day 1");

    // 2. Single file public
    let solo_record = block_on(set_link_access(
        owner.path(),
        "Solo.txt",
        LinkAccess::Public,
    ))
    .unwrap()
    .unwrap();
    let solo_url = link_share_url(&solo_record, &[]).unwrap();
    assert!(!solo_url.contains("?k="), "{solo_url}");
    assert!(solo_url.ends_with("/Solo.txt"), "{solo_url}");

    let solo_view = block_on(inspect_remote_link(visitor.path(), &solo_url, "", timeout)).unwrap();
    assert_eq!(solo_view.kind, "file");
    assert_eq!(solo_view.title, "Solo.txt");
    let solo_preview = visitor.path().join("solo_preview.txt");
    block_on(materialize_remote_link_file(
        visitor.path(),
        &solo_url,
        "",
        &solo_preview,
        timeout,
    ))
    .unwrap();
    assert_eq!(std::fs::read(&solo_preview).unwrap(), b"hello public");

    // 3. Document folder link-visible
    let doc_record = block_on(set_link_access(
        owner.path(),
        "Notes.irisdoc",
        LinkAccess::Link,
    ))
    .unwrap()
    .unwrap();
    let doc_url = link_share_url(&doc_record, &[]).unwrap();
    assert!(doc_url.contains("/Notes.irisdoc?k="), "{doc_url}");
    let doc_view = block_on(inspect_remote_link(visitor.path(), &doc_url, "", timeout)).unwrap();
    assert_eq!(doc_view.kind, "directory");
    assert!(doc_view.is_document);
    assert_eq!(doc_view.title, "Notes");
    assert_eq!(doc_view.entries[0].name, "content.md");

    // 4. Read-only copy link works across accounts via Blossom
    let copy_url = block_on(publish_read_only_copy_link(owner.path(), "Trip")).unwrap();
    assert!(copy_url.contains("?name=Trip"), "{copy_url}");
    let (copy_name, copy_is_dir, copy_files) = block_on(collect_remote_link_files(
        visitor.path(),
        &copy_url,
        "",
        timeout,
    ))
    .unwrap();
    assert_eq!(copy_name, "Trip");
    assert!(copy_is_dir);
    assert_eq!(copy_files, vec![("plan.txt".to_owned(), b"day 1".to_vec())]);

    // 5. Updating file and syncing republishes under the SAME link
    write_personal_file(owner.path(), "Trip/plan.txt", b"day 2 updated");
    sync(owner.path());
    block_on(materialize_remote_link_file(
        visitor.path(),
        &trip_url,
        "plan.txt",
        &preview,
        timeout,
    ))
    .unwrap();
    assert_eq!(std::fs::read(&preview).unwrap(), b"day 2 updated");

    // 6. Turning link off invalidates old link with keyId mismatch
    block_on(set_link_access(owner.path(), "Trip", LinkAccess::Off)).unwrap();
    let err = block_on(inspect_remote_link(visitor.path(), &trip_url, "", timeout)).unwrap_err();
    assert!(
        err.to_string().contains("no longer works"),
        "expected link mismatch error, got: {err:#}"
    );
}

#[test]
fn link_share_notes_sync_across_devices_and_remote_disable_unpublishes() {
    let services = super::sharing_test_network::SharingTestServices::new();
    let laptop = tempdir().unwrap();
    new_profile(laptop.path(), "Laptop");
    services.prepare(laptop.path());
    write_personal_file(laptop.path(), "Trip/plan.txt", b"v1");

    let phone = tempdir().unwrap();
    link_device(laptop.path(), phone.path(), "Phone");
    services.prepare(phone.path());
    sync(phone.path());

    let visitor = tempdir().unwrap();
    new_profile(visitor.path(), "Visitor");
    services.prepare(visitor.path());
    let timeout = Duration::from_secs(10);

    // Laptop turns link on -> sends iris-drive/link-share note to Phone
    let record = block_on(set_link_access(laptop.path(), "Trip", LinkAccess::Link))
        .unwrap()
        .unwrap();
    let url = link_share_url(&record, &[]).unwrap();

    // Phone syncs and receives the exact LinkShare record including secret key
    sync(phone.path());
    let phone_store = LinkShareStore::load(phone.path()).unwrap();
    assert!(
        phone_store
            .records
            .iter()
            .any(|r| r.path == "Trip" && r.access == LinkAccess::Link && r.key == record.key),
        "{phone_store:?}"
    );

    // Phone disables the link -> Laptop syncs -> Laptop unpublishes the tree!
    block_on(set_link_access(phone.path(), "Trip", LinkAccess::Off)).unwrap();
    sync(laptop.path());

    let err = block_on(inspect_remote_link(visitor.path(), &url, "", timeout)).unwrap_err();
    assert!(
        err.to_string().contains("no longer works"),
        "expected remote disable to unpublish link, got: {err:#}"
    );
}

#[test]
fn direct_add_person_auto_joins_via_share_added_and_receives_share_link_note() {
    let services = super::sharing_test_network::SharingTestServices::new();
    let owner = tempdir().unwrap();
    new_profile(owner.path(), "Owner");
    services.prepare(owner.path());
    write_personal_file(owner.path(), "Projects/Alpha/readme.txt", b"team doc");
    cmd_shares_create(owner.path(), "Projects/Alpha", None).unwrap();
    let share_id = only_share_id(owner.path());

    let bob = tempdir().unwrap();
    new_profile(bob.path(), "Bob");
    services.prepare(bob.path());
    // Bob syncs once so his roster ops & facet acceptance are on the relay.
    sync(bob.path());
    let bob_npub = device_npub(bob.path());

    // Owner looks up Bob directly by npub on relays and adds him!
    let resolved = block_on(add_person_to_share(
        owner.path(),
        share_id,
        &bob_npub,
        ShareRole::Editor,
        Some("Bob".to_owned()),
        Duration::from_secs(10),
    ))
    .unwrap();
    assert_eq!(resolved.representative_npub, bob_npub);

    // Bob syncs -> receives iris-drive/share-added -> verifies access snapshot -> auto-joins!
    sync(bob.path());
    let bob_config = AppConfig::load_or_default(config_path_in(bob.path())).unwrap();
    assert!(
        bob_config.shared_folder(share_id).is_some(),
        "Bob should have auto-joined share via share-added notice"
    );

    // Owner enables General access (link) on the shared folder -> Bob receives iris-drive/share-link without secret key!
    let record = block_on(set_link_access(
        owner.path(),
        "Projects/Alpha",
        LinkAccess::Link,
    ))
    .unwrap()
    .unwrap();
    assert_ne!(record.key, "");

    sync(bob.path());
    let bob_links = LinkShareStore::load(bob.path()).unwrap();
    let received = bob_links
        .records
        .iter()
        .find(|r| r.share.as_deref() == Some(&share_id.to_string()))
        .expect("Bob should receive share-link note for shared folder");
    assert_eq!(received.access, LinkAccess::Link);
    assert_eq!(
        received.key, "",
        "share-link note must never reveal link secret"
    );
}
