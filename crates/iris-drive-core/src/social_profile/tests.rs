use std::str::FromStr;

use nostr_sdk::{Event, Keys};
use tempfile::tempdir;

use super::*;
use crate::recovery_acceptance::{
    queue_facet_acceptance, queued_facet_acceptances, with_signer_index_tag,
};
use crate::share_person::{
    active_social_profile_acceptances_from_events, ranked_candidate_profile_ids_for_pubkey,
    resolve_share_recipient_from_events,
};
use crate::{
    AppKey, Profile, build_nostr_identity_facet_acceptance_event, drive_root_key_recipient_pubkeys,
};

fn sign_app_key_acceptance(
    keys: &Keys,
    profile_id: NostrIdentityId,
    roster_op_id: &str,
    accepted_at: i64,
) -> Event {
    let event = build_nostr_identity_facet_acceptance_event(
        keys,
        profile_id,
        [NostrIdentityKeyPurpose::AppKey],
        Some(roster_op_id.to_owned()),
        accepted_at,
    )
    .unwrap();
    with_signer_index_tag(&event, keys).unwrap()
}

fn roster_events(profile: &Profile) -> Vec<Event> {
    profile
        .state
        .profile_roster_ops
        .iter()
        .map(|op| Event::from_json(&op.event_json).unwrap())
        .collect()
}

/// Hash-parity fixture matching `nostr-social-graph` `buildNostrIdentityFacetAcceptanceEventDraft`
/// and `buildFactOpDraft` for kind 7368 social acceptance and revocation events.
#[test]
fn social_acceptance_and_revocation_match_web_event_ids() {
    let keys =
        Keys::parse("7f7ff03d123792d6ac594bfa67bf6d0c0ab55b6b1fdb6249303fe861f1ccba9a").unwrap();
    let profile_id = NostrIdentityId::from_str("4ec8a9da-89cd-452f-9b76-74170a5e6caf").unwrap();
    let roster_op_id = "2268b20912aeb07fd4055b9a4ea43d5d17dde6a1fe67e671ba1332b7716c5dfb";

    let acceptance = sign_social_profile_acceptance_with_nonce(
        &keys,
        profile_id,
        Some(roster_op_id),
        1_794_682_779,
        "fixture-social:accept",
    )
    .unwrap();
    assert_eq!(
        acceptance.id.to_hex(),
        "3f7b7874dd32010f5154f8adc433746b07cc27d8e91c38e99e674b0845011f0c"
    );

    let revocation = sign_social_profile_revocation_with_nonce(
        &keys,
        profile_id,
        [NostrIdentityKeyPurpose::SocialProfile],
        &[acceptance.id.to_hex()],
        1_794_682_800,
        "fixture-social:revoke",
    )
    .unwrap();
    assert_eq!(
        revocation.id.to_hex(),
        "acc3cd71211bb165e9e4b60d7cd300a4df294de687a99c70f12172295fdc9ff3"
    );

    let parsed = parse_nostr_identity_key_revocation_event(&revocation).unwrap();
    assert_eq!(parsed.content.profile_id, profile_id);
    assert_eq!(parsed.content.facet_pubkey, keys.public_key().to_hex());
    assert_eq!(parsed.content.revoked_at, 1_794_682_800);
    assert_eq!(
        parsed.content.replaced_acceptance_ids,
        vec![acceptance.id.to_hex()]
    );
    assert!(
        parsed
            .content
            .purposes
            .contains(&NostrIdentityKeyPurpose::SocialProfile)
    );
}

#[test]
fn linked_social_profile_has_zero_drive_authority_and_no_secret_wraps() {
    let dir = tempdir().unwrap();
    let mut profile = Profile::create(dir.path(), Some("Laptop".into())).unwrap();
    let dck_epoch_before = profile.state.profile_projection().secret_epochs.len();
    let social_keys = Keys::generate();
    let social_pubkey = social_keys.public_key().to_hex();

    let add_op = profile
        .add_social_profile(&social_pubkey, Some("Alice".into()))
        .unwrap();
    let projection = profile.state.profile_projection();
    let facet = projection.active_facets.get(&social_pubkey).unwrap();

    assert!(facet.has_purpose(NostrIdentityKeyPurpose::SocialProfile));
    assert!(!facet.is_app_key());
    assert!(!facet.capabilities.can_write_roots);
    assert!(!facet.capabilities.can_admin_profile);
    assert!(!facet.capabilities.can_recover_app_keys);
    assert!(!facet.capabilities.can_receive_secret_wraps);
    assert!(!facet.capabilities.can_decrypt_secret_epochs);
    assert_eq!(projection.secret_epochs.len(), dck_epoch_before);
    for epoch in projection.secret_epochs.values() {
        assert!(!epoch.wrapped_secrets.contains_key(&social_pubkey));
    }

    let drive = crate::Drive {
        drive_id: crate::PRIMARY_DRIVE_ID.to_owned(),
        root_scope_id: profile.state.root_scope_id(),
        display_name: "My Drive".to_owned(),
        role: crate::DriveRole::Owner,
        app_key_roots: std::collections::BTreeMap::default(),
        last_root_cid: None,
        key_hex: None,
    };
    let root_recipients = drive_root_key_recipient_pubkeys(&profile.state, &drive);
    assert!(!root_recipients.contains(&social_pubkey));

    // Idempotent repeat returns the same add op without appending another op.
    let op_count = profile.state.profile_roster_ops.len();
    let again = profile.add_social_profile(&social_pubkey, None).unwrap();
    assert_eq!(again.op_id, add_op.op_id);
    assert_eq!(profile.state.profile_roster_ops.len(), op_count);
}

#[test]
fn transitive_lookup_resolves_devices_approved_by_roster_admin() {
    let dir1 = tempdir().unwrap();
    let mut device1 = Profile::create(dir1.path(), Some("Mac".into())).unwrap();
    let device2_dir = tempdir().unwrap();
    let device2_key = AppKey::generate(device2_dir.path().join("key"));
    let device2_pubkey = device2_key.pubkey_hex();
    let social_keys = Keys::generate();
    let social_pubkey = social_keys.public_key().to_hex();

    // Device 1 links the user's Nostr identity key as zero-authority social_profile.
    let social_add_op = device1
        .add_social_profile(&social_pubkey, Some("Alice".into()))
        .unwrap();
    let social_acc =
        sign_social_profile_acceptance(&social_keys, device1.state.profile_id, &social_add_op)
            .unwrap();

    // Device 1 (roster admin) later approves Device 2 without idkey signing anything again.
    device1
        .approve_app_key(&device2_pubkey, Some("Phone".into()))
        .unwrap();

    let dev1_add_op = &device1.state.profile_roster_ops[0];
    let dev2_add_op = device1
        .state
        .profile_roster_ops
        .iter()
        .find(|op| {
            matches!(
                &op.content.op,
                NostrIdentityRosterOp::AddFacet { facet } if facet.pubkey == device2_pubkey
            )
        })
        .unwrap();
    let dev1_acc = sign_app_key_acceptance(
        device1.app_key.keys(),
        device1.state.profile_id,
        &dev1_add_op.op_id,
        dev1_add_op.content.created_at,
    );
    let dev2_acc = sign_app_key_acceptance(
        device2_key.keys(),
        device1.state.profile_id,
        &dev2_add_op.op_id,
        dev2_add_op.content.created_at,
    );

    let mut all_profile_events = roster_events(&device1);
    all_profile_events.extend([social_acc.clone(), dev1_acc, dev2_acc]);

    let resolved = resolve_share_recipient_from_events(
        &social_pubkey,
        std::slice::from_ref(&social_acc),
        &all_profile_events,
    )
    .expect("social_profile lookup should resolve transitively to both devices");

    assert_eq!(resolved.profile_id, device1.state.profile_id);
    assert_eq!(resolved.representative_pubkey, social_pubkey);
    assert!(resolved.app_pubkeys.contains(&device1.state.app_key_pubkey));
    assert!(resolved.app_pubkeys.contains(&device2_pubkey));
    assert!(!resolved.app_pubkeys.contains(&social_pubkey));
    assert_eq!(resolved.linked_social_pubkeys, vec![social_pubkey.clone()]);
}

#[test]
fn newer_profile_acceptance_supersedes_older_profile_and_revocation_clears_link() {
    let dir_a = tempdir().unwrap();
    let dir_b = tempdir().unwrap();
    let mut profile_a = Profile::create(dir_a.path(), Some("Old Mac".into())).unwrap();
    let mut profile_b = Profile::create(dir_b.path(), Some("New Mac".into())).unwrap();
    let social_keys = Keys::generate();
    let social_pubkey = social_keys.public_key().to_hex();

    let add_a = profile_a.add_social_profile(&social_pubkey, None).unwrap();
    let acc_a = sign_social_profile_acceptance_with_nonce(
        &social_keys,
        profile_a.state.profile_id,
        Some(&add_a.op_id),
        add_a.content.created_at + 10,
        "acc-a",
    )
    .unwrap();
    let first_device_acceptance = sign_app_key_acceptance(
        profile_a.app_key.keys(),
        profile_a.state.profile_id,
        &profile_a.state.profile_roster_ops[0].op_id,
        profile_a.state.profile_roster_ops[0].content.created_at,
    );

    let add_b = profile_b.add_social_profile(&social_pubkey, None).unwrap();
    let acc_b = sign_social_profile_acceptance_with_nonce(
        &social_keys,
        profile_b.state.profile_id,
        Some(&add_b.op_id),
        add_a.content.created_at + 50,
        "acc-b",
    )
    .unwrap();
    let second_device_acceptance = sign_app_key_acceptance(
        profile_b.app_key.keys(),
        profile_b.state.profile_id,
        &profile_b.state.profile_roster_ops[0].op_id,
        profile_b.state.profile_roster_ops[0].content.created_at,
    );

    let own = vec![acc_a.clone(), acc_b.clone()];
    let mut all_events = roster_events(&profile_a);
    all_events.extend(roster_events(&profile_b));
    all_events.extend([
        acc_a.clone(),
        acc_b.clone(),
        first_device_acceptance,
        second_device_acceptance,
    ]);

    // Newest acceptance (Profile B) wins automatically over Profile A.
    let ranked = ranked_candidate_profile_ids_for_pubkey(&social_pubkey, &own);
    assert_eq!(ranked[0], profile_b.state.profile_id);
    let resolved = resolve_share_recipient_from_events(&social_pubkey, &own, &all_events).unwrap();
    assert_eq!(resolved.profile_id, profile_b.state.profile_id);
    assert_eq!(
        resolved.app_pubkeys,
        vec![profile_b.state.app_key_pubkey.clone()]
    );

    // Revoking Profile B and Profile A from the identity key alone stops lookup cleanly.
    let rev_a = sign_social_profile_revocation(
        &social_keys,
        profile_a.state.profile_id,
        &[acc_a.id.to_hex()],
        add_a.content.created_at + 60,
    )
    .unwrap();
    let rev_b = sign_social_profile_revocation(
        &social_keys,
        profile_b.state.profile_id,
        &[acc_b.id.to_hex()],
        add_a.content.created_at + 61,
    )
    .unwrap();

    let own_revoked = vec![acc_a.clone(), acc_b.clone(), rev_a.clone(), rev_b.clone()];
    all_events.extend([rev_a, rev_b]);
    assert_eq!(
        active_social_profile_acceptances_from_events(&social_pubkey, &own_revoked),
        Vec::new()
    );
    assert!(
        resolve_share_recipient_from_events(&social_pubkey, &own_revoked, &all_events).is_none()
    );

    // Re-accepting Profile B with a newer timestamp makes it active again.
    let acc_b2 = sign_social_profile_acceptance_with_nonce(
        &social_keys,
        profile_b.state.profile_id,
        Some(&add_b.op_id),
        add_a.content.created_at + 100,
        "acc-b2",
    )
    .unwrap();
    let mut own_relinked = own_revoked;
    own_relinked.push(acc_b2.clone());
    all_events.push(acc_b2);
    let resolved_again =
        resolve_share_recipient_from_events(&social_pubkey, &own_relinked, &all_events).unwrap();
    assert_eq!(resolved_again.profile_id, profile_b.state.profile_id);
}

#[test]
fn drive_admin_can_unlink_and_relink_social_profile_and_queue_revocation() {
    let dir = tempdir().unwrap();
    let mut profile = Profile::create(dir.path(), Some("Mac".into())).unwrap();
    let social_keys = Keys::generate();
    let social_pubkey = social_keys.public_key().to_hex();

    let add_op = profile.add_social_profile(&social_pubkey, None).unwrap();
    assert_eq!(
        profile.state.active_social_profile_pubkeys(),
        vec![social_pubkey.clone()]
    );

    profile.remove_social_profile(&social_pubkey).unwrap();
    assert_eq!(
        profile.state.active_social_profile_pubkeys(),
        Vec::<String>::new()
    );

    // Re-linking the same zero-authority social_profile pubkey is permitted.
    let relink_op = profile.add_social_profile(&social_pubkey, None).unwrap();
    assert_ne!(relink_op.op_id, add_op.op_id);
    assert_eq!(
        profile.state.active_social_profile_pubkeys(),
        vec![social_pubkey.clone()]
    );

    // Both social acceptance and revocation verify inside the shared acceptance queue.
    let acc =
        sign_social_profile_acceptance(&social_keys, profile.state.profile_id, &relink_op).unwrap();
    let rev = sign_social_profile_revocation(
        &social_keys,
        profile.state.profile_id,
        &[acc.id.to_hex()],
        relink_op.content.created_at + 2,
    )
    .unwrap();
    queue_facet_acceptance(dir.path(), &acc).unwrap();
    queue_facet_acceptance(dir.path(), &rev).unwrap();
    assert_eq!(queued_facet_acceptances(dir.path()).len(), 2);
}
