use std::collections::BTreeSet;

use hashtree_core::{
    Cid, HashTree, HashTreeConfig, LinkKeyBytes, MemoryStore, ObjectKey, from_hex,
};
use nostr_sdk::nips::nip19::ToBech32;
use nostr_sdk::{Event, Keys, SecretKey};
use serde::Deserialize;

use super::*;
use crate::sharing::{
    ShareRecipient, ShareRole, create_shared_folder, invite_shared_folder_member,
};

#[derive(Debug, Deserialize)]
struct WebFixture {
    owner_secret_key: String,
    other_device_secret_key: String,
    member_secret_key: String,
    profile_id: String,
    share_id: String,
    cid_hash_hex: String,
    cid_key_hex: String,
    folder_record: LinkShare,
    file_record: LinkShare,
    doc_record: LinkShare,
    urls: WebFixtureUrls,
    link_share_note: Event,
    share_link_note: Event,
    hashtree_link_event: serde_json::Value,
    hashtree_public_event: serde_json::Value,
}

#[derive(Debug, Deserialize)]
struct WebFixtureUrls {
    folder: String,
    folder_inside: String,
    file: String,
    doc: String,
    copy_file: String,
    copy_folder: String,
    copy_doc: String,
    copy_sheet: String,
}

fn web_fixture() -> WebFixture {
    let raw = include_str!("../../tests/fixtures/link_share_web.json");
    serde_json::from_str(raw).expect("valid link_share_web.json fixture")
}

fn keys_from_hex(hex: &str) -> Keys {
    Keys::new(SecretKey::from_hex(hex).expect("valid secret hex"))
}

#[test]
fn web_fixture_urls_match_byte_for_byte() {
    let fx = web_fixture();
    assert_eq!(
        link_share_url(&fx.folder_record, &[]).as_deref(),
        Some(fx.urls.folder.as_str())
    );
    assert_eq!(
        link_share_url(
            &fx.folder_record,
            &["Day 1".to_owned(), "map 2.png".to_owned()]
        )
        .as_deref(),
        Some(fx.urls.folder_inside.as_str())
    );
    assert_eq!(
        link_share_url(&fx.file_record, &[]).as_deref(),
        Some(fx.urls.file.as_str())
    );
    assert_eq!(
        link_share_url(&fx.doc_record, &[]).as_deref(),
        Some(fx.urls.doc.as_str())
    );

    let cid = Cid {
        hash: from_hex(&fx.cid_hash_hex).unwrap(),
        key: Some(ObjectKey::from_hex(&fx.cid_key_hex).unwrap()),
    };
    let nhash = hashtree_core::nhash_encode_full(&hashtree_core::NHashData {
        hash: cid.hash,
        decrypt_key: cid.key,
    })
    .unwrap();
    assert_eq!(
        entry_copy_url(&nhash, "plan 1.txt", false),
        fx.urls.copy_file
    );
    assert_eq!(entry_copy_url(&nhash, "My Trip", true), fx.urls.copy_folder);
    assert_eq!(
        entry_copy_url(&nhash, "Notes.irisdoc", true),
        fx.urls.copy_doc
    );
    assert_eq!(
        entry_copy_url(&nhash, "Budget.irissheet", true),
        fx.urls.copy_sheet
    );
}

#[test]
fn web_fixture_device_notes_roundtrip_and_validate() {
    let fx = web_fixture();
    let owner = keys_from_hex(&fx.owner_secret_key);
    let other_device = keys_from_hex(&fx.other_device_secret_key);
    let member = keys_from_hex(&fx.member_secret_key);

    let active_devices: BTreeSet<String> = [
        owner.public_key().to_hex(),
        other_device.public_key().to_hex(),
    ]
    .into_iter()
    .collect();

    // Rust reads note signed by iris-drive-web
    let parsed_link_note = read_link_share_note(
        &fx.link_share_note,
        &other_device,
        &fx.profile_id,
        &active_devices,
    )
    .expect("read web link-share note");
    assert_eq!(parsed_link_note, fx.folder_record);

    // Rust generates note with exact same kind, d-tag, l-tag, p-tag
    let built_notes = build_link_share_notes(
        &owner,
        &fx.folder_record,
        &[other_device.public_key().to_hex()],
        1_700_000_001,
    )
    .expect("build link-share note");
    assert_eq!(built_notes.len(), 1);
    assert_eq!(built_notes[0].kind, fx.link_share_note.kind);
    assert_eq!(
        built_notes[0].tags.identifier(),
        fx.link_share_note.tags.identifier()
    );
    assert_eq!(
        read_link_share_note(
            &built_notes[0],
            &other_device,
            &fx.profile_id,
            &active_devices
        ),
        Some(fx.folder_record.clone())
    );

    // Share-link note from web: build a matching shared folder where owner is admin & member is editor
    let owner_profile_id: crate::NostrIdentityId = fx.profile_id.parse().unwrap();
    let share_id: crate::NostrIdentityId = fx.share_id.parse().unwrap();
    let member_profile_id = crate::NostrIdentityId::new_v4();
    let mut folder = create_shared_folder(
        &owner,
        owner_profile_id,
        "Trip",
        "Trip",
        None,
        Vec::new(),
        10,
    )
    .unwrap();
    folder.share_id = share_id;
    folder.access.resource_id = share_id;
    invite_shared_folder_member(
        &mut folder,
        &owner,
        ShareRecipient {
            profile_id: member_profile_id,
            app_pubkey: member.public_key().to_hex(),
            role: ShareRole::Editor,
            label: None,
            representative_npub_hint: None,
            display_name: None,
        },
        11,
    )
    .unwrap();

    let parsed_share_note = read_share_link_note(
        &fx.share_link_note,
        &member,
        &member_profile_id.to_string(),
        &[folder.clone()],
    )
    .expect("read web share-link note");
    assert_eq!(
        parsed_share_note.share.as_deref(),
        Some(fx.share_id.as_str())
    );
    assert_eq!(parsed_share_note.path, "Day 1");
    assert_eq!(parsed_share_note.key, "");
    assert_eq!(parsed_share_note.access, LinkAccess::Link);

    let built_share_notes = build_share_link_notes(
        &owner,
        &fx.folder_record,
        &fx.share_id,
        &["Day 1".to_owned()],
        &[member.public_key().to_hex()],
        1_700_000_002,
    )
    .expect("build share-link note");
    assert_eq!(
        built_share_notes[0].tags.identifier(),
        fx.share_link_note.tags.identifier()
    );
    let reparsed = read_share_link_note(
        &built_share_notes[0],
        &member,
        &member_profile_id.to_string(),
        &[folder],
    )
    .expect("reparse rust share-link note");
    assert_eq!(reparsed, parsed_share_note);
}

#[test]
fn web_fixture_hashtree_events_match_tags_and_key_masking() {
    let fx = web_fixture();
    let owner = keys_from_hex(&fx.owner_secret_key);
    let cid = Cid {
        hash: from_hex(&fx.cid_hash_hex).unwrap(),
        key: Some(ObjectKey::from_hex(&fx.cid_key_hex).unwrap()),
    };
    let link_key = LinkKeyBytes::from_hex(&fx.folder_record.key).unwrap();

    let (link_event, used) = build_hashtree_link_event(
        &owner,
        "Trip",
        &cid,
        LinkAccess::Link,
        Some(&link_key),
        1_796_301_355,
        1_796_301_355_888,
    )
    .expect("build link-visible hashtree event");
    assert_eq!(used, Some(link_key));
    assert_eq!(link_event.kind.as_u16(), 30064);
    assert_eq!(link_event.content, "");

    let tag_value = |event: &Event, name: &str| -> Option<String> {
        event
            .tags
            .iter()
            .map(Tag::as_slice)
            .find(|slice| slice.first().map(String::as_str) == Some(name))
            .and_then(|slice| slice.get(1).cloned())
    };
    let fixture_tag = |val: &serde_json::Value, name: &str| -> Option<String> {
        val["tags"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tag| tag[0].as_str() == Some(name))
            .and_then(|tag| tag[1].as_str().map(ToOwned::to_owned))
    };

    assert_eq!(
        tag_value(&link_event, "d"),
        fixture_tag(&fx.hashtree_link_event, "d")
    );
    assert_eq!(
        tag_value(&link_event, "l"),
        fixture_tag(&fx.hashtree_link_event, "l")
    );
    assert_eq!(
        tag_value(&link_event, "hash"),
        fixture_tag(&fx.hashtree_link_event, "hash")
    );
    assert_eq!(
        tag_value(&link_event, "encryptedKey"),
        fixture_tag(&fx.hashtree_link_event, "encryptedKey")
    );
    assert_eq!(
        tag_value(&link_event, "keyId"),
        fixture_tag(&fx.hashtree_link_event, "keyId")
    );
    assert!(tag_value(&link_event, "selfEncryptedKey").is_some());
    assert!(tag_value(&link_event, "selfEncryptedLinkKey").is_some());

    // Verify LinkKeyBytes::unmask recovers exact ObjectKey
    let enc_bytes = hex::decode(tag_value(&link_event, "encryptedKey").unwrap()).unwrap();
    let unmasked = link_key
        .unmask(&enc_bytes, tag_value(&link_event, "keyId").as_deref())
        .expect("unmask root key");
    assert_eq!(unmasked, cid.key.unwrap());

    let (pub_event, pub_used) = build_hashtree_link_event(
        &owner,
        "plan 1.txt",
        &cid,
        LinkAccess::Public,
        None,
        1_796_301_355,
        1_796_301_355_897,
    )
    .expect("build public hashtree event");
    assert!(pub_used.is_none());
    assert_eq!(pub_event.kind.as_u16(), 30064);
    assert_eq!(
        tag_value(&pub_event, "key"),
        fixture_tag(&fx.hashtree_public_event, "key")
    );
    assert!(tag_value(&pub_event, "encryptedKey").is_none());
}

#[test]
fn link_tree_name_avoids_reserved_and_collisions_and_strips_doc_extension() {
    let npub = Keys::generate().public_key().to_bech32().unwrap();
    let reserved = LinkSubject {
        path: vec!["Main".to_owned()],
        share: None,
    };
    assert_eq!(link_tree_name(&reserved, &npub, &[], "Shared"), "Main (2)");

    let doc = LinkSubject {
        path: vec!["Plans".to_owned(), "Notes.irisdoc".to_owned()],
        share: None,
    };
    assert_eq!(link_tree_name(&doc, &npub, &[], "Shared"), "Notes");

    let existing = vec![LinkShare {
        profile: "p1".to_owned(),
        path: "Other/Notes.irisdoc".to_owned(),
        share: None,
        file: None,
        npub: npub.clone(),
        tree: "Notes".to_owned(),
        key: String::new(),
        access: LinkAccess::Public,
        at: 1,
    }];
    assert_eq!(
        link_tree_name(&doc, &npub, &existing, "Shared"),
        "Notes (2)"
    );
}

#[tokio::test]
async fn published_content_wraps_files_and_docs_but_not_ordinary_folders() {
    let store = std::sync::Arc::new(MemoryStore::new());
    let tree = HashTree::new(HashTreeConfig::new(store));
    let (file_cid, file_size) = tree.put_file(b"hello world").await.unwrap();
    let doc_dir = tree
        .put_directory(vec![
            hashtree_core::DirEntry::from_cid("content.md", &file_cid)
                .with_size(file_size)
                .with_link_type(hashtree_core::LinkType::File),
        ])
        .await
        .unwrap();
    let trip_dir = tree
        .put_directory(vec![
            hashtree_core::DirEntry::from_cid("plan.txt", &file_cid)
                .with_size(file_size)
                .with_link_type(hashtree_core::LinkType::File),
            hashtree_core::DirEntry::from_cid("Notes.irisdoc", &doc_dir)
                .with_link_type(hashtree_core::LinkType::Dir),
        ])
        .await
        .unwrap();
    let root = tree
        .put_directory(vec![
            hashtree_core::DirEntry::from_cid("Trip", &trip_dir)
                .with_link_type(hashtree_core::LinkType::Dir),
        ])
        .await
        .unwrap();

    // Ordinary folder: published directly
    let (pub_folder, is_file) = published_content_for_link(&tree, &root, &["Trip".to_owned()])
        .await
        .unwrap()
        .unwrap();
    assert!(!is_file);
    assert_eq!(pub_folder, trip_dir);

    // Document folder: wrapped as [Notes.irisdoc -> doc_dir]
    let (pub_doc, is_file) = published_content_for_link(
        &tree,
        &root,
        &["Trip".to_owned(), "Notes.irisdoc".to_owned()],
    )
    .await
    .unwrap()
    .unwrap();
    assert!(!is_file);
    assert_eq!(
        tree.resolve(&pub_doc, "Notes.irisdoc").await.unwrap(),
        Some(doc_dir)
    );

    // Single file: wrapped as [plan.txt -> file_cid]
    let (pub_file, is_file) =
        published_content_for_link(&tree, &root, &["Trip".to_owned(), "plan.txt".to_owned()])
            .await
            .unwrap()
            .unwrap();
    assert!(is_file);
    assert_eq!(
        tree.resolve(&pub_file, "plan.txt").await.unwrap(),
        Some(file_cid)
    );
}
