use super::*;
use crate::guest_room::wire;
use crate::paths::config_path_in;
use crate::sharing::{
    create_shared_folder, share_recipient_profile_evidence_for_app_key, sign_share_access_snapshot,
};
use crate::{
    AppConfig, AppKeyRootRef, Profile, ShareAction, dispatch_share_action,
    revoke_shared_folder_member,
};
use hashtree_core::Cid;
use nostr_sdk::{JsonUtil, Timestamp};

struct Party {
    dir: tempfile::TempDir,
    profile: Profile,
}

fn party(label: &str) -> Party {
    let dir = tempfile::tempdir().unwrap();
    let profile = Profile::create(dir.path(), Some(label.into())).unwrap();
    Party { dir, profile }
}

fn owner_folder(owner: &Party) -> SharedFolder {
    create_shared_folder(
        owner.profile.app_key.keys(),
        owner.profile.state.profile_id,
        "Projects/Alpha",
        "Alpha",
        Some("Owner".into()),
        Vec::new(),
        10,
    )
    .unwrap()
}

fn evidence(guest: &Party, name: Option<&str>, at: i64) -> crate::ShareRecipientProfileEvidence {
    share_recipient_profile_evidence_for_app_key(
        guest.profile.state.profile_id,
        &guest.profile.state.profile_roster_ops,
        guest.profile.app_key.keys(),
        name.map(str::to_owned),
        at,
    )
    .unwrap()
}

fn owner_pubkey(owner: &Party) -> String {
    owner.profile.app_key.keys().public_key().to_hex()
}

fn sample_root(at: i64) -> AppKeyRootRef {
    let cid = Cid {
        hash: [0x11; 32],
        key: Some([0x22; 32].into()),
    };
    AppKeyRootRef {
        root_cid: cid.to_string(),
        published_at: at,
        dck_generation: 1,
        app_key_seq: 1,
        parents: Vec::new(),
        observed: std::collections::BTreeMap::new(),
        local_only: false,
    }
}

#[test]
fn link_roundtrips_through_web_url_and_native_scheme() {
    let owner = party("owner");
    let folder = owner_folder(&owner);
    let link = ShareJoinLink::new(&folder, &owner_pubkey(&owner), ShareRole::Editor).unwrap();
    let url = link.url();

    assert!(url.starts_with("https://drive.iris.to/#/share-join/"));
    assert!(ShareJoinLink::is_link(&url));
    assert_eq!(ShareJoinLink::parse(&url).unwrap(), link);
    let native = url.replace("https://drive.iris.to/#", "iris-drive:/");
    assert_eq!(ShareJoinLink::parse(&native).unwrap(), link);
    assert!(ShareJoinLink::new(&folder, &owner_pubkey(&owner), ShareRole::Admin).is_err());
}

#[test]
fn rejects_legacy_v1_link_with_clear_message() {
    // Legacy v1 link created by older Iris Drive versions.
    let legacy_web = "https://drive.iris.to/#/share-join/eyJ2IjoxLCJzaGFyZV9pZCI6IjExMTExMTExLTExMTEtNDExMS04MTExLTExMTExMTExMTExMSIsIm93bmVyX3Byb2ZpbGVfaWQiOiIyMjIyMjIyMi0yMjIyLTQyMjItODIyMi0yMjIyMjIyMjIyMjIiLCJhZG1pbiI6ImFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWEiLCJuYW1lIjoiVHJpcCBwaG90b3MiLCJyb2xlIjoicmVhZGVyIiwia2V5IjoiMDEwMTAxMDEwMTAxMDEwMTAxMDEwMTAxMDEwMTAxMDEwMTAxMDEwMTAxMDEwMTAxMDEwMTAxMDEwMTAxMDEwMSJ9";
    let err = ShareJoinLink::parse(legacy_web).unwrap_err().to_string();
    assert!(
        err.contains("no longer supported"),
        "expected clear legacy rejection, got: {err}"
    );
}

#[test]
fn parses_a_v2_link_made_by_iris_drive_web() {
    let json = serde_json::json!({
        "v": 2,
        "guest": true,
        "share_id": "11111111-1111-4111-8111-111111111111",
        "owner_profile_id": "22222222-2222-4222-8222-222222222222",
        "admin": "a".repeat(64),
        "name": "Trip photos",
        "role": "reader",
        "key": "01".repeat(32),
    });
    let encoded = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&json).unwrap());
    let web = format!("https://drive.iris.to/#/share-join/{encoded}");
    let link = ShareJoinLink::parse(&web).unwrap();
    assert_eq!(link.v, 2);
    assert!(link.guest);
    assert_eq!(link.name, "Trip photos");
    assert_eq!(link.role, ShareRole::Reader);
    assert_eq!(link.admin, "a".repeat(64));
    assert_eq!(
        link.share_id.to_string(),
        "11111111-1111-4111-8111-111111111111"
    );
}

#[test]
fn rejects_malformed_links() {
    assert!(ShareJoinLink::parse("https://drive.iris.to/#/share-join/notjson").is_err());
    let owner = party("owner");
    let folder = owner_folder(&owner);
    let mut link = ShareJoinLink::new(&folder, &owner_pubkey(&owner), ShareRole::Reader).unwrap();
    link.doc = Some("a/b".into());
    assert!(ShareJoinLink::parse(&link.url()).is_err());
}

#[test]
fn v2_link_opens_from_admin_snapshot_and_ignores_forged_admin() {
    let owner = party("owner");
    let guest = party("guest");
    let stranger = party("stranger");
    let mut folder = owner_folder(&owner);
    let link = ShareJoinLink::new(&folder, &owner_pubkey(&owner), ShareRole::Editor).unwrap();
    let guest_pubkey = guest.profile.app_key.keys().public_key().to_hex();

    // Before enabling the link on the ACL, the snapshot does not open it.
    let before = sign_share_access_snapshot(owner.profile.app_key.keys(), &folder, 20).unwrap();
    let before = Event::from_json(&before.event_json).unwrap();
    assert!(shared_folder_from_access_event_for_join(&link, &before, &guest_pubkey).is_none());

    crate::guest_room::enable(&mut folder, owner.profile.app_key.keys(), &link, 25).unwrap();
    let snapshot = sign_share_access_snapshot(
        owner.profile.app_key.keys(),
        &folder,
        folder.access.updated_at,
    )
    .unwrap();
    let event = Event::from_json(&snapshot.event_json).unwrap();
    let joined = shared_folder_from_access_event_for_join(&link, &event, &guest_pubkey).unwrap();
    assert_eq!(joined.share_id, folder.share_id);
    assert_eq!(joined.local_role, ShareRole::Editor);
    assert_eq!(
        crate::guest_room::held_role(&joined, &guest_pubkey),
        Some(ShareRole::Editor)
    );

    // A snapshot signed by anyone other than the link's admin is ignored.
    let mut forged = owner_folder(&stranger);
    forged.share_id = folder.share_id;
    forged.access.resource_id = folder.share_id;
    let forged_snap =
        sign_share_access_snapshot(stranger.profile.app_key.keys(), &forged, 50).unwrap();
    let forged_event = Event::from_json(&forged_snap.event_json).unwrap();
    assert!(
        shared_folder_from_access_event_for_join(&link, &forged_event, &guest_pubkey).is_none()
    );
}

#[test]
fn legacy_guest_access_toml_loads_and_drops_on_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = config_path_in(dir.path());
    let sample = format!(
        "schema_version = {}\n\n[guest_access.\"11111111-1111-4111-8111-111111111111\".active]\n\"{}\" = \"editor\"\n",
        crate::CONFIG_SCHEMA_VERSION,
        "a".repeat(64)
    );
    std::fs::write(&path, sample).unwrap();
    let cfg = AppConfig::load_or_default(&path).unwrap();
    cfg.save(&path).unwrap();
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(!saved.contains("guest_access"));
}

#[test]
fn contributor_identity_is_admin_only_and_attached_only_on_edit() {
    let owner = party("Owner");
    let alice = party("Alice");
    let bob = party("Bob");
    let mut folder = owner_folder(&owner);
    let link = ShareJoinLink::new(&folder, &owner_pubkey(&owner), ShareRole::Editor).unwrap();
    crate::guest_room::enable(&mut folder, owner.profile.app_key.keys(), &link, 20).unwrap();

    let epoch_secret =
        crate::current_shared_folder_key(&folder, owner.profile.app_key.keys()).unwrap();
    let epoch = wire::Epoch::from_secret(&epoch_secret);
    let link_keys = Keys::new(SecretKey::from_hex(&link.key).unwrap());
    let stream = Keys::generate();
    let alice_ev = evidence(&alice, Some("Alice"), 30);

    // 1) Rootless enrollment head must NOT attach contributor identity even when evidence is passed.
    let enroll = wire::create(
        &folder,
        &epoch,
        alice.profile.app_key.keys(),
        &stream,
        &link_keys,
        Timestamp::from(30),
        Some(&alice_ev),
    )
    .unwrap();
    let opened_by_owner =
        wire::open(&folder, &epoch, &enroll, owner.profile.app_key.keys()).unwrap();
    assert!(opened_by_owner.root.is_none());
    assert!(opened_by_owner.contributor.is_none());

    // 2) Head with an actual root edit attaches admin-only encrypted contributor identity.
    let mut alice_folder = folder.clone();
    alice_folder.guest_room.openers = vec![SecretKey::from_hex(&link.key).unwrap()];
    alice_folder.app_key_roots.insert(
        alice.profile.app_key.keys().public_key().to_hex(),
        sample_root(31),
    );
    let edit_head = wire::create(
        &alice_folder,
        &epoch,
        alice.profile.app_key.keys(),
        &stream,
        &link_keys,
        Timestamp::from(31),
        Some(&alice_ev),
    )
    .unwrap();

    // Admin decrypts and verifies Alice's identity.
    let admin_head = wire::open(&folder, &epoch, &edit_head, owner.profile.app_key.keys()).unwrap();
    assert!(admin_head.root.is_some());
    let contributor = admin_head
        .contributor
        .expect("admin should see contributor");
    assert_eq!(contributor.profile_id, alice.profile.state.profile_id);
    assert_eq!(contributor.display_name.as_deref(), Some("Alice"));
    assert_eq!(
        contributor.writer_pubkey,
        alice.profile.app_key.keys().public_key().to_hex()
    );

    // Another link visitor (Bob) can open the edit root, but CANNOT decrypt Alice's identity.
    let mut bob_folder = folder.clone();
    bob_folder.guest_room.openers = vec![SecretKey::from_hex(&link.key).unwrap()];
    let bob_head = wire::open(&bob_folder, &epoch, &edit_head, bob.profile.app_key.keys()).unwrap();
    assert!(bob_head.root.is_some());
    assert!(bob_head.contributor.is_none());

    // Spoofed evidence (Alice tries to pass Bob's evidence) is rejected by admin while edit still opens.
    let bob_ev = evidence(&bob, Some("Bob"), 32);
    let spoofed = wire::create(
        &alice_folder,
        &epoch,
        alice.profile.app_key.keys(),
        &stream,
        &link_keys,
        Timestamp::from(32),
        Some(&bob_ev),
    )
    .unwrap();
    let spoofed_opened =
        wire::open(&folder, &epoch, &spoofed, owner.profile.app_key.keys()).unwrap();
    assert!(spoofed_opened.root.is_some());
    assert!(spoofed_opened.contributor.is_none());
}

#[test]
fn removing_edit_link_promotes_selected_contributors_and_revokes_others() {
    let owner = party("Owner");
    let alice = party("Alice");
    let bob = party("Bob");
    let dir = owner.dir.path();
    let folder = owner_folder(&owner);
    let share_id = folder.share_id;
    let mut cfg = AppConfig::load_or_default(config_path_in(dir)).unwrap();
    cfg.profile = Some(owner.profile.state.clone());
    cfg.upsert_shared_folder(folder);
    cfg.save(config_path_in(dir)).unwrap();

    // Create v2 edit link.
    let created = dispatch_share_action(
        dir,
        ShareAction::CreateShareJoinLink {
            share_id,
            role: ShareRole::Editor,
        },
        20,
    )
    .unwrap();
    let link = ShareJoinLink::parse(created.share_join_link.as_deref().unwrap()).unwrap();
    let link_keys = Keys::new(SecretKey::from_hex(&link.key).unwrap());

    // Simulate Alice and Bob both publishing edits with encrypted contributor identity.
    let mut cfg = AppConfig::load_or_default(config_path_in(dir)).unwrap();
    let folder = cfg
        .shared_folders
        .iter_mut()
        .find(|f| f.share_id == share_id)
        .unwrap();
    let epoch_secret =
        crate::current_shared_folder_key(folder, owner.profile.app_key.keys()).unwrap();
    let epoch = wire::Epoch::from_secret(&epoch_secret);
    for (person, name, ts) in [(&alice, "Alice", 25_i64), (&bob, "Bob", 26_i64)] {
        let mut guest_folder = folder.clone();
        guest_folder.app_key_roots.insert(
            person.profile.app_key.keys().public_key().to_hex(),
            sample_root(ts),
        );
        let ev = evidence(person, Some(name), ts);
        let event = wire::create(
            &guest_folder,
            &epoch,
            person.profile.app_key.keys(),
            &Keys::generate(),
            &link_keys,
            Timestamp::from(u64::try_from(ts).unwrap()),
            Some(&ev),
        )
        .unwrap();
        let head = wire::open(folder, &epoch, &event, owner.profile.app_key.keys()).unwrap();
        assert!(crate::guest_room::contributors::record(
            folder,
            head.contributor.unwrap()
        ));
    }
    cfg.save(config_path_in(dir)).unwrap();

    // Both Alice and Bob appear as link_contributors in admin view.
    let state = crate::share_actions::share_action_state(dir).unwrap();
    let view = state
        .shares
        .iter()
        .find(|s| s.share_id == share_id)
        .unwrap();
    assert_eq!(view.link_contributors.len(), 2);

    // Promote Bob directly first via PromoteLinkContributor.
    let promoted = dispatch_share_action(
        dir,
        ShareAction::PromoteLinkContributor {
            share_id,
            profile_id: bob.profile.state.profile_id,
        },
        30,
    )
    .unwrap();
    let view = promoted
        .shares
        .iter()
        .find(|s| s.share_id == share_id)
        .unwrap();
    assert_eq!(view.link_contributors.len(), 1);
    assert_eq!(
        view.link_contributors[0].profile_id,
        alice.profile.state.profile_id
    );

    // Remove edit link while keeping Alice as a permanent Editor.
    let removed = dispatch_share_action(
        dir,
        ShareAction::RemoveShareJoinLink {
            share_id,
            role: ShareRole::Editor,
            keep_contributors: vec![alice.profile.state.profile_id],
        },
        35,
    )
    .unwrap();
    let view = removed
        .shares
        .iter()
        .find(|s| s.share_id == share_id)
        .unwrap();
    assert_eq!(view.link_contributors.len(), 0);

    let cfg = AppConfig::load_or_default(config_path_in(dir)).unwrap();
    let folder = cfg.shared_folder(share_id).unwrap();
    assert!(!crate::guest_room::matches_link(&folder.access, &link));
    assert_eq!(
        folder
            .active_member_for_app_key(&alice.profile.app_key.keys().public_key().to_hex())
            .map(|m| m.role),
        Some(ShareRole::Editor)
    );
    assert_eq!(
        folder
            .active_member_for_app_key(&bob.profile.app_key.keys().public_key().to_hex())
            .map(|m| m.role),
        Some(ShareRole::Editor)
    );
    assert!(crate::current_shared_folder_key(folder, alice.profile.app_key.keys()).is_ok());
    assert!(crate::current_shared_folder_key(folder, bob.profile.app_key.keys()).is_ok());
    // The removed link key no longer has a wrap in the latest key epoch.
    assert!(crate::current_shared_folder_key(folder, &link_keys).is_err());

    // Revoking Alice ensures a future edit cannot re-expose her as an active contributor.
    let mut folder = folder.clone();
    revoke_shared_folder_member(
        &mut folder,
        owner.profile.app_key.keys(),
        alice.profile.state.profile_id,
        None,
        40,
    )
    .unwrap();
    assert_eq!(crate::guest_room::active_contributors(&folder).len(), 0);
}
