//! Admin-only encrypted contributor identity carried inside v2 guest room edit heads.
//!
//! Only attached when a guest actually publishes a root edit, and wrapped strictly
//! for active folder admin app keys so relays and other link visitors cannot read it.
use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use nostr_sdk::nips::nip44::{self, Version as Nip44Version};
use nostr_sdk::{Event, JsonUtil, Keys, PublicKey};
use serde::{Deserialize, Serialize};

use crate::NostrIdentityId;
use crate::sharing::{
    ResolvedShareRecipient, ShareMemberStatus, ShareRecipientProfileEvidence, ShareRole,
    SharedFolder, resolve_share_recipient_from_roster, shared_folder_app_key_can_admin,
};

const MAX_CONTRIBUTOR_PLAINTEXT: usize = 32_768;
const MAX_CONTRIBUTOR_CIPHERTEXT: usize = 60_000;
const MAX_CONTRIBUTOR_WRAPS: usize = 128;
const MAX_CONTRIBUTORS: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SealedContributor {
    pub ciphertext: String,
    pub wraps: BTreeMap<String, String>,
}

/// Verified profile of a guest who published edits through a v2 edit link.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkContributor {
    pub profile_id: NostrIdentityId,
    pub grant_pubkey: String,
    pub writer_pubkey: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    pub representative_pubkey: String,
    pub representative_npub: String,
    pub app_pubkeys: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub linked_social_pubkeys: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genesis_id: Option<String>,
    #[serde(default)]
    pub seen_at: i64,
}

impl LinkContributor {
    #[must_use]
    pub fn resolved(&self) -> ResolvedShareRecipient {
        ResolvedShareRecipient {
            profile_id: self.profile_id,
            representative_pubkey: self.representative_pubkey.clone(),
            representative_npub: self.representative_npub.clone(),
            display_name: self.display_name.clone(),
            app_pubkeys: self.app_pubkeys.clone(),
            linked_social_pubkeys: self.linked_social_pubkeys.clone(),
        }
    }
}

/// Active admin app-key pubkeys of `folder`, sorted deterministically.
#[must_use]
pub(crate) fn admin_pubkeys(folder: &SharedFolder) -> Vec<String> {
    let projection = folder.projection();
    let mut keys = projection
        .active_facets
        .keys()
        .filter(|pk| shared_folder_app_key_can_admin(folder, pk))
        .cloned()
        .collect::<Vec<_>>();
    keys.sort();
    keys.dedup();
    keys
}

fn generate_content_key() -> [u8; 32] {
    let keys = Keys::generate();
    let mut out = [0_u8; 32];
    // 32 ASCII URL-safe bytes so web and native unwrap identical UTF-8 bytes under NIP-44.
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    for (byte, random) in out.iter_mut().zip(keys.secret_key().as_secret_bytes()) {
        *byte = alphabet[(random & 63) as usize];
    }
    out
}

pub(super) fn seal(
    folder: &SharedFolder,
    device: &Keys,
    evidence: &ShareRecipientProfileEvidence,
) -> Result<Option<SealedContributor>> {
    let admins = admin_pubkeys(folder);
    if admins.is_empty() || admins.len() > MAX_CONTRIBUTOR_WRAPS {
        return Ok(None);
    }
    let payload = serde_json::to_vec(evidence)?;
    if payload.len() > MAX_CONTRIBUTOR_PLAINTEXT {
        return Ok(None);
    }
    let key = generate_content_key();
    let conv = nip44::v2::ConversationKey::new(key);
    let ciphertext = STANDARD.encode(nip44::v2::encrypt_to_bytes(&conv, &payload)?);
    if ciphertext.len() > MAX_CONTRIBUTOR_CIPHERTEXT {
        return Ok(None);
    }
    let mut wraps = BTreeMap::new();
    for admin in admins {
        let Ok(admin_pk) = PublicKey::from_hex(&admin) else {
            continue;
        };
        let wrap = nip44::encrypt(
            device.secret_key(),
            &admin_pk,
            key.as_slice(),
            Nip44Version::V2,
        )?;
        wraps.insert(admin, wrap);
    }
    if wraps.is_empty() {
        return Ok(None);
    }
    Ok(Some(SealedContributor { ciphertext, wraps }))
}

pub(super) fn open(
    folder: &SharedFolder,
    device: &Keys,
    writer_pubkey: &str,
    grant_pubkey: &str,
    sealed: &SealedContributor,
    seen_at: i64,
) -> Option<LinkContributor> {
    let device_pk = device.public_key().to_hex();
    if !shared_folder_app_key_can_admin(folder, &device_pk)
        || sealed.ciphertext.len() > MAX_CONTRIBUTOR_CIPHERTEXT
        || sealed.wraps.len() > MAX_CONTRIBUTOR_WRAPS
    {
        return None;
    }
    let wrap = sealed.wraps.get(&device_pk)?;
    let writer_pk = PublicKey::from_hex(writer_pubkey).ok()?;
    let key_bytes = nip44::decrypt_to_bytes(device.secret_key(), &writer_pk, wrap).ok()?;
    let key: [u8; 32] = key_bytes.try_into().ok()?;
    let conv = nip44::v2::ConversationKey::new(key);
    let plain =
        nip44::v2::decrypt_to_bytes(&conv, &STANDARD.decode(&sealed.ciphertext).ok()?).ok()?;
    if plain.len() > MAX_CONTRIBUTOR_PLAINTEXT {
        return None;
    }
    let mut evidence: ShareRecipientProfileEvidence = serde_json::from_slice(&plain).ok()?;
    verify_evidence(folder, &mut evidence, writer_pubkey, grant_pubkey, seen_at)
}

fn verify_evidence(
    folder: &SharedFolder,
    evidence: &mut ShareRecipientProfileEvidence,
    writer_pubkey: &str,
    grant_pubkey: &str,
    seen_at: i64,
) -> Option<LinkContributor> {
    let requester = evidence
        .representative_pubkey
        .as_deref()?
        .to_ascii_lowercase();
    if requester != writer_pubkey {
        return None;
    }
    evidence.representative_pubkey = Some(requester.clone());
    evidence.representative_npub = None;
    evidence.display_name = evidence
        .display_name
        .take()
        .map(|name| name.trim().chars().take(80).collect::<String>())
        .filter(|name| !name.is_empty());

    let roster_ops = evidence
        .roster_ops
        .iter()
        .map(|claimed| {
            let event = Event::from_json(&claimed.event_json).ok()?;
            crate::nostr_identity::parse_nostr_identity_roster_op_event(&event).ok()
        })
        .collect::<Option<Vec<_>>>()?;
    let acceptances = evidence
        .acceptances
        .iter()
        .map(|claimed| {
            let event = Event::from_json(&claimed.event_json).ok()?;
            crate::nostr_identity::parse_nostr_identity_facet_acceptance_event(&event).ok()
        })
        .collect::<Option<Vec<_>>>()?;
    let roster = crate::nostr_identity::project_nostr_identity_roster(
        evidence.profile_id,
        roster_ops.iter().cloned(),
    );
    let resolved = resolve_share_recipient_from_roster(
        &roster,
        &requester,
        &acceptances,
        evidence.display_name.clone(),
    )
    .ok()?;
    if !resolved.app_pubkeys.contains(&requester) {
        return None;
    }
    let genesis = roster
        .accepted_op_ids
        .first()
        .and_then(|id| roster_ops.iter().find(|op| op.op_id == *id))?;
    if !contributor_allowed(folder, &resolved, &genesis.op_id, &genesis.signer_pubkey) {
        return None;
    }
    Some(LinkContributor {
        profile_id: resolved.profile_id,
        grant_pubkey: grant_pubkey.to_owned(),
        writer_pubkey: writer_pubkey.to_owned(),
        display_name: resolved.display_name,
        representative_pubkey: resolved.representative_pubkey,
        representative_npub: resolved.representative_npub,
        app_pubkeys: resolved.app_pubkeys,
        linked_social_pubkeys: resolved.linked_social_pubkeys,
        genesis_id: Some(genesis.op_id.clone()),
        seen_at,
    })
}

fn contributor_allowed(
    folder: &SharedFolder,
    resolved: &ResolvedShareRecipient,
    genesis_id: &str,
    genesis_signer: &str,
) -> bool {
    if resolved.profile_id == folder.owner_profile_id || resolved.profile_id == folder.share_id {
        return false;
    }
    let members = folder.access_projection().members;
    if members
        .get(&resolved.profile_id.to_string())
        .is_some_and(|m| m.status == ShareMemberStatus::Revoked)
    {
        return false;
    }
    if resolved.app_pubkeys.iter().any(|key| {
        folder.access.tombstones.contains_key(key)
            || folder
                .access
                .devices
                .get(key)
                .is_some_and(|d| d.profile_id != Some(resolved.profile_id))
    }) {
        return false;
    }
    if let Some(existing) = folder.guest_room.contributors.get(&resolved.profile_id)
        && existing
            .genesis_id
            .as_deref()
            .is_some_and(|pinned| pinned != genesis_id)
    {
        return false;
    }
    let bound: BTreeSet<&str> = folder
        .access
        .devices
        .values()
        .filter(|d| d.profile_id == Some(resolved.profile_id))
        .map(|d| d.pubkey.as_str())
        .collect();
    if !bound.is_empty()
        && !bound.contains(genesis_signer)
        && !resolved
            .app_pubkeys
            .iter()
            .any(|key| bound.contains(key.as_str()))
    {
        return false;
    }
    true
}

pub fn record(folder: &mut SharedFolder, incoming: LinkContributor) -> bool {
    if !folder
        .guest_room
        .contributors
        .contains_key(&incoming.profile_id)
        && folder.guest_room.contributors.len() >= MAX_CONTRIBUTORS
    {
        return false;
    }
    if let Some(existing) = folder.guest_room.contributors.get_mut(&incoming.profile_id) {
        if existing
            .genesis_id
            .as_deref()
            .is_some_and(|pinned| incoming.genesis_id.as_deref() != Some(pinned))
        {
            return false;
        }
        let mut next = existing.clone();
        next.grant_pubkey = incoming.grant_pubkey;
        next.writer_pubkey = incoming.writer_pubkey;
        if incoming.display_name.is_some() {
            next.display_name = incoming.display_name;
        }
        next.representative_pubkey = incoming.representative_pubkey;
        next.representative_npub = incoming.representative_npub;
        next.app_pubkeys = incoming.app_pubkeys;
        next.linked_social_pubkeys = incoming.linked_social_pubkeys;
        if next.genesis_id.is_none() {
            next.genesis_id = incoming.genesis_id;
        }
        next.seen_at = next.seen_at.max(incoming.seen_at);
        if *existing == next {
            return false;
        }
        *existing = next;
        return true;
    }
    folder
        .guest_room
        .contributors
        .insert(incoming.profile_id, incoming);
    true
}

/// Contributors who edited through an active v2 edit link and do not yet hold direct edit/admin access.
#[must_use]
pub fn active_contributors(folder: &SharedFolder) -> Vec<&LinkContributor> {
    let members = folder.access_projection().members;
    let mut list = folder
        .guest_room
        .contributors
        .values()
        .filter(|c| {
            super::link_role(&folder.access, &c.grant_pubkey) == Some(ShareRole::Editor)
                && c.profile_id != folder.owner_profile_id
                && c.profile_id != folder.share_id
                && !members.get(&c.profile_id.to_string()).is_some_and(|m| {
                    m.status == ShareMemberStatus::Revoked
                        || (m.status == ShareMemberStatus::Active && m.role != ShareRole::Reader)
                })
                && !c
                    .app_pubkeys
                    .iter()
                    .any(|key| folder.access.tombstones.contains_key(key))
        })
        .collect::<Vec<_>>();
    list.sort_by(|a, b| {
        b.seen_at
            .cmp(&a.seen_at)
            .then_with(|| a.profile_id.cmp(&b.profile_id))
    });
    list
}

/// Stage verified link contributors as permanent direct `Editor`s on `folder` without rotating
/// the key epoch yet. Returns newly added app-key pubkeys that should receive `ShareAddedNotice`.
pub(crate) fn stage_promotions(
    folder: &mut SharedFolder,
    signer: &Keys,
    profile_ids: &[NostrIdentityId],
    allowed_grants: Option<&BTreeSet<String>>,
    now: i64,
) -> Result<Vec<String>> {
    if profile_ids.is_empty() {
        return Ok(Vec::new());
    }
    ensure!(
        shared_folder_app_key_can_admin(folder, &signer.public_key().to_hex()),
        "Only an administrator can promote link contributors"
    );
    let requested: BTreeSet<NostrIdentityId> = profile_ids.iter().copied().collect();
    let eligible: Vec<LinkContributor> = active_contributors(folder)
        .into_iter()
        .filter(|c| {
            requested.contains(&c.profile_id)
                && allowed_grants.is_none_or(|grants| grants.contains(&c.grant_pubkey))
        })
        .cloned()
        .collect();
    let already_in = folder.projection().active_facets;
    let mut let_in = BTreeSet::new();
    let mut time = now;
    for contributor in eligible {
        let resolved = contributor.resolved();
        if resolved.app_pubkeys.iter().any(|key| {
            folder.access.tombstones.contains_key(key)
                || folder
                    .access
                    .devices
                    .get(key)
                    .is_some_and(|d| d.profile_id != Some(resolved.profile_id))
        }) {
            continue;
        }
        crate::sharing::stage_resolved_recipient(
            folder,
            signer,
            &resolved,
            ShareRole::Editor,
            time,
        )
        .context("promoting link contributor")?;
        for pk in &resolved.app_pubkeys {
            if !already_in.contains_key(pk) {
                let_in.insert(pk.clone());
            }
        }
        folder
            .guest_room
            .contributors
            .remove(&contributor.profile_id);
        time = time.saturating_add(1);
    }
    Ok(let_in.into_iter().collect())
}

/// Promote a single verified link contributor to permanent direct `Editor` and rotate the key epoch.
pub(crate) fn promote_one(
    folder: &mut SharedFolder,
    signer: &Keys,
    profile_id: NostrIdentityId,
    now: i64,
) -> Result<Vec<String>> {
    ensure!(
        shared_folder_app_key_can_admin(folder, &signer.public_key().to_hex()),
        "Only an administrator can promote link contributors"
    );
    ensure!(
        active_contributors(folder)
            .iter()
            .any(|c| c.profile_id == profile_id),
        "Contributor not found for this share link"
    );
    let let_in = stage_promotions(folder, signer, &[profile_id], None, now)?;
    crate::sharing::rotate_link_epoch(
        folder,
        signer,
        now.max(folder.access.updated_at.saturating_add(1)),
    )?;
    Ok(let_in)
}

pub(crate) fn prune_for_removed_grants(
    folder: &mut SharedFolder,
    removed_grants: &BTreeSet<String>,
) {
    folder
        .guest_room
        .contributors
        .retain(|_, c| !removed_grants.contains(&c.grant_pubkey));
}
