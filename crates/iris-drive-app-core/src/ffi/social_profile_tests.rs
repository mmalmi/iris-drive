use std::time::Duration;

use iris_drive_core::app_key_summary::pubkey_npub;
use iris_drive_core::paths::config_path_in;
use iris_drive_core::share_person::find_share_recipient;
use iris_drive_core::{AppConfig, AppKey, NostrIdentityKeyPurpose, NostrIdentityRosterOp};
use nostr_sdk::nips::nip19::ToBech32;
use nostr_sdk::{Keys, Kind};
use tempfile::tempdir;

use super::tests::sharing_network::SharingTestServices;
use super::{FfiApp, NativeAppAction};

#[test]
#[allow(clippy::too_many_lines)]
fn social_profile_link_transitive_npub_invite_and_revocation_over_relay() {
    let services = SharingTestServices::new();

    // Alice Device 1 (admin) creates her Drive profile and points it at the loopback relay.
    let alice1_dir = tempdir().unwrap();
    let alice1_path = alice1_dir.path().to_string_lossy().to_string();
    let alice1 = FfiApp::new(alice1_path.clone(), "0.1.0-test".into());
    let state = alice1.dispatch(NativeAppAction::CreateProfile {
        app_key_label: "Alice Mac".into(),
    });
    assert!(
        state.error.is_empty(),
        "create profile failed: {}",
        state.error
    );
    services.prepare(alice1_dir.path());
    let alice1_profile_id = state.ui.profile.as_ref().unwrap().profile_id.clone();

    // Alice Device 2 starts a join request and is approved by Device 1 (roster admin).
    let alice2_dir = tempdir().unwrap();
    let alice2 = FfiApp::new(
        alice2_dir.path().to_string_lossy().to_string(),
        "0.1.0-test".into(),
    );
    let join_state = alice2.dispatch(NativeAppAction::StartJoinRequest {
        app_key_label: "Alice Phone".into(),
    });
    assert!(
        join_state.error.is_empty(),
        "start join failed: {}",
        join_state.error
    );
    let join_request = join_state
        .ui
        .profile
        .as_ref()
        .unwrap()
        .app_key_link_request
        .clone();
    let alice2_key = AppKey::load(iris_drive_core::paths::key_path_in(alice2_dir.path())).unwrap();
    let alice2_pubkey = alice2_key.pubkey_hex();
    let approved = alice1.dispatch(NativeAppAction::ApproveDevice {
        request: join_request,
        label: "Alice Phone".into(),
    });
    assert!(
        approved.error.is_empty(),
        "approve failed: {}",
        approved.error
    );

    // Publish Device 2's own app_key acceptance to the relay (normally done by Device 2 on start).
    let alice1_cfg = AppConfig::load_or_default(config_path_in(alice1_dir.path())).unwrap();
    let alice1_profile = alice1_cfg.profile.as_ref().unwrap();
    let dev2_add_op = alice1_profile
        .profile_roster_ops
        .iter()
        .find(|op| {
            matches!(
                &op.content.op,
                NostrIdentityRosterOp::AddFacet { facet } if facet.pubkey == alice2_pubkey
            )
        })
        .unwrap();
    let dev2_acc_raw = iris_drive_core::build_nostr_identity_facet_acceptance_event(
        alice2_key.keys(),
        alice1_profile.profile_id,
        [NostrIdentityKeyPurpose::AppKey],
        Some(dev2_add_op.op_id.clone()),
        dev2_add_op.content.created_at,
    )
    .unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let client = iris_drive_core::relay_sync::connect(&alice1_cfg.relays)
            .await
            .unwrap();
        let _ = client.send_event(&dev2_acc_raw).await;
        // Also ensure self-p-tagged acceptance is on the relay for device 2.
        let signer_tag = nostr_sdk::Tag::public_key(alice2_key.keys().public_key());
        let mut tags: Vec<nostr_sdk::Tag> = dev2_acc_raw.tags.iter().cloned().collect();
        tags.push(signer_tag);
        let tagged = nostr_sdk::EventBuilder::new(Kind::from(7368), "")
            .tags(tags)
            .allow_self_tagging()
            .custom_created_at(dev2_acc_raw.created_at)
            .sign_with_keys(alice2_key.keys())
            .unwrap();
        let _ = client.send_event(&tagged).await;
        iris_drive_core::relay_sync::shutdown_client(&client).await;
    });

    // Alice links her existing Nostr identity key as a zero-authority social_profile.
    let social_keys = Keys::generate();
    let social_nsec = social_keys.secret_key().to_bech32().unwrap();
    let social_pubkey = social_keys.public_key().to_hex();
    let social_npub = pubkey_npub(&social_pubkey);
    let linked = alice1.dispatch(NativeAppAction::LinkSocialProfile {
        signer: social_nsec.clone(),
        label: "Alice Nostr".into(),
    });
    assert!(
        linked.error.is_empty(),
        "link social failed: {}",
        linked.error
    );
    let linked_profile = linked.ui.profile.as_ref().unwrap();
    assert_eq!(linked_profile.social_profile_facet_count, 1);
    assert_eq!(
        linked_profile.linked_social_names[&social_npub],
        "Alice Nostr"
    );
    assert_eq!(
        linked_profile.linked_social_npubs,
        vec![social_npub.clone()]
    );

    // Bob creates his own Drive profile, creates a shared folder, and invites Alice by her Nostr npub.
    let bob_dir = tempdir().unwrap();
    let bob_path = bob_dir.path().to_string_lossy().to_string();
    let bob = FfiApp::new(bob_path.clone(), "0.1.0-test".into());
    let bob_state = bob.dispatch(NativeAppAction::CreateProfile {
        app_key_label: "Bob Mac".into(),
    });
    assert!(
        bob_state.error.is_empty(),
        "bob create failed: {}",
        bob_state.error
    );
    services.prepare(bob_dir.path());

    let shared = bob.dispatch(NativeAppAction::CreateShare {
        source_path: "Projects/Alpha".into(),
        display_name: "Alpha".into(),
    });
    assert!(
        shared.error.is_empty(),
        "create share failed: {}",
        shared.error
    );
    let share_id = shared.ui.shares[0].share_id.clone();

    let invited = bob.dispatch(NativeAppAction::AddSharePerson {
        share_id: share_id.clone(),
        pubkey: format!("nostr:{social_npub}"),
        role: "editor".into(),
        display_name: "Alice".into(),
    });
    assert!(
        invited.error.is_empty(),
        "add share person failed: {}",
        invited.error
    );
    let share = invited
        .ui
        .shares
        .iter()
        .find(|s| s.share_id == share_id)
        .unwrap();
    // Alice was resolved by her Nostr npub and BOTH of her Drive devices (npub1 + npub2) were granted transitively!
    let alice_member = share
        .members
        .iter()
        .find(|m| m.profile_id == alice1_profile_id)
        .expect("Alice should be in share members");
    assert_eq!(alice_member.role, "editor");
    assert_eq!(alice_member.app_key_count, 2);
    assert_eq!(alice_member.representative_npub_hint, social_npub);

    // Alice publishes a kind 7368 revocation from her Nostr identity key alone.
    let revoked = alice1.dispatch(NativeAppAction::RevokeSocialProfileLink {
        signer: social_nsec,
        profile_id: String::new(),
    });
    assert!(
        revoked.error.is_empty(),
        "revoke social failed: {}",
        revoked.error
    );
    assert_eq!(
        revoked.ui.profile.as_ref().unwrap().linked_social_npubs,
        Vec::<String>::new()
    );

    // Relay lookup for Alice's Nostr npub now returns None.
    let bob_cfg = AppConfig::load_or_default(config_path_in(bob_dir.path())).unwrap();
    let after_revoke = rt.block_on(async {
        let client = iris_drive_core::relay_sync::connect(&bob_cfg.relays)
            .await
            .unwrap();
        let found = find_share_recipient(&client, &social_npub, Duration::from_secs(3))
            .await
            .unwrap();
        iris_drive_core::relay_sync::shutdown_client(&client).await;
        found
    });
    assert!(
        after_revoke.is_none(),
        "revoked social_profile should no longer resolve"
    );
}

#[test]
fn search_share_people_json_ranks_followed_contacts_for_linked_social_profile() {
    use std::collections::BTreeMap;

    let dir = tempfile::TempDir::new().unwrap();
    let app = FfiApp::new(dir.path().display().to_string(), "0.1.60".to_string());
    let created = app.dispatch(NativeAppAction::CreateProfile {
        app_key_label: "Mac".to_string(),
    });
    assert!(created.error.is_empty(), "create failed: {}", created.error);

    let social_keys = Keys::generate();
    let social_hex = social_keys.public_key().to_hex();
    let friend_keys = Keys::generate();
    let friend_hex = friend_keys.public_key().to_hex();
    let friend_npub = friend_keys.public_key().to_bech32().unwrap();

    // Link social_profile locally with empty relays/blossom so search uses cached graph offline.
    let mut cfg = AppConfig::load_or_default(config_path_in(dir.path())).unwrap();
    cfg.relays.clear();
    cfg.blossom_servers.clear();
    let mut profile =
        iris_drive_core::Profile::load(cfg.profile.clone().unwrap(), dir.path()).unwrap();
    profile
        .add_social_profile(&social_hex, Some("Public Nostr".into()))
        .unwrap();
    cfg.profile = Some(profile.state);
    cfg.save(config_path_in(dir.path())).unwrap();

    let mut graph = iris_drive_core::share_people_search::SocialGraph::new(&social_hex);
    graph.handle_event(
        &iris_drive_core::share_people_search::NostrEvent {
            created_at: 200,
            content: String::new(),
            tags: vec![vec!["p".to_owned(), friend_hex.clone()]],
            kind: 3,
            pubkey: social_hex.clone(),
            id: "ev-social-follows".to_owned(),
            sig: "00".repeat(64),
        },
        true,
        1.0,
    );
    graph.recalculate_follow_distances();
    iris_drive_core::share_people_search::save_cached_social_graph(dir.path(), &graph).unwrap();

    let mut profiles = BTreeMap::new();
    profiles.insert(
        friend_hex.clone(),
        iris_drive_core::share_people_search::CachedSocialProfile {
            name: Some("carol".into()),
            display_name: Some("Carol Friend".into()),
            nip05: Some("carol@example.com".into()),
            picture: None,
            picture_checked: true,
            created_at: 200,
        },
    );
    iris_drive_core::share_people_search::save_cached_social_profiles(dir.path(), &profiles)
        .unwrap();

    let payload = crate::search_share_people_json(&dir.path().display().to_string(), "carol", 6);
    let contacts = payload["contacts"].as_array().expect("contacts array");
    assert_eq!(contacts.len(), 1);
    assert_eq!(contacts[0]["pubkey"], friend_hex);
    assert_eq!(contacts[0]["npub"], friend_npub);
    assert_eq!(contacts[0]["display_name"], "Carol Friend");
    assert_eq!(contacts[0]["subtitle"], "You follow them");
    let person = &contacts[0]["person"];
    assert_eq!(person["badge"], "Following");
    assert_eq!(person["indirect"], false);
    let directory = crate::people::People::new(dir.path(), &cfg);
    let row = directory.member(&friend_npub, "friend", false);
    assert_eq!(serde_json::to_value(row).unwrap(), *person);
    let decoded: crate::ShareSuggestion = serde_json::from_value(contacts[0].clone()).unwrap();
    assert_eq!(decoded.person.badge, "Following");
    assert!(person["avatar_png"].as_str().unwrap().starts_with("iVBOR"));
    let other = Keys::generate().public_key().to_hex();
    let direct = crate::search_share_people_json(&dir.path().display().to_string(), &other, 6);
    let unknown = &direct["contacts"][0]["person"];
    assert_eq!(unknown["badge"], "");
    assert_ne!(person["avatar_png"], unknown["avatar_png"]);
    assert_eq!(contacts[0]["follow_distance"], 1);
}
