//! Direct person lookup, self-signed facet acceptance publishing, and
//! receiving `iris-drive/share-added` notices so people can add each other by
//! npub/pubkey across web and mobile Drive.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use nostr_sdk::{Alphabet, Client, Event, Filter, Kind, PublicKey, SingleLetterTag};
use serde::{Deserialize, Serialize};

use crate::config::AppConfig;
use crate::identity::AppKey;
use crate::link_input::normalize_app_key_pubkey;
use crate::nostr_identity::{
    KIND_NOSTR_IDENTITY_FACET_ACCEPTANCE, KIND_NOSTR_IDENTITY_ROSTER_OP, NostrIdentityId,
    NostrIdentityKeyPurpose, NostrIdentityRosterOp, SignedNostrIdentityFacetAcceptance,
    SignedNostrIdentityRosterOp, build_nostr_identity_facet_acceptance_event,
    parse_nostr_identity_facet_acceptance_event, parse_nostr_identity_roster_op_event,
};
use crate::paths::{config_path_in, key_path_in};
use crate::relay_filters::share_access_snapshot_filter;
use crate::share_added::{read_share_added_notice, share_added_filter};
use crate::share_index::ShareIndex;
use crate::share_join::{ShareAnchor, shared_folder_from_access_event};
use crate::sharing::{
    ResolvedShareRecipient, ShareRole, invite_shared_folder_resolved_recipient,
    resolve_share_recipient_from_profile_evidence_with_revocations,
    shared_folder_app_key_can_admin,
};
use crate::social_profile::{
    SignedNostrIdentityKeyRevocation, is_acceptance_revoked_for_purpose,
    parse_nostr_identity_key_revocation_event,
};

pub const SHARE_ACCEPTANCE_FILE: &str = "share-acceptance.json";

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ShareAcceptanceMarker {
    marker: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ShareAddedSyncReport {
    pub notices_seen: usize,
    pub joined: Vec<NostrIdentityId>,
}

fn now_secs() -> i64 {
    i64::try_from(nostr_sdk::Timestamp::now().as_secs()).unwrap_or(i64::MAX)
}

/// Publish this device's self-signed facet acceptance once per active roster op
/// so others can look up this user's devices on relays and add them directly.
pub async fn publish_own_share_acceptance_once(
    config_dir: &Path,
    client: &Client,
    timeout: Duration,
) -> Result<bool> {
    let config = AppConfig::load_or_default(config_path_in(config_dir))?;
    let Some(profile) = config.profile.as_ref() else {
        return Ok(false);
    };
    if !profile.is_authorized() {
        return Ok(false);
    }
    let Some(added) = profile
        .profile_roster_ops
        .iter()
        .filter(|op| {
            matches!(
                &op.content.op,
                NostrIdentityRosterOp::AddFacet { facet }
                    if facet.pubkey == profile.app_key_pubkey
            )
        })
        .max_by(|a, b| {
            a.content
                .created_at
                .cmp(&b.content.created_at)
                .then_with(|| a.op_id.cmp(&b.op_id))
        })
    else {
        return Ok(false);
    };
    let marker = format!(
        "{}:{}:{}",
        profile.profile_id, profile.app_key_pubkey, added.op_id
    );
    let marker_path = config_dir.join(SHARE_ACCEPTANCE_FILE);
    if let Ok(bytes) = std::fs::read(&marker_path)
        && let Ok(saved) = serde_json::from_slice::<ShareAcceptanceMarker>(&bytes)
        && saved.marker == marker
    {
        return Ok(false);
    }
    let app_key = AppKey::load(key_path_in(config_dir)).context("loading app key")?;
    let publisher = crate::relay_sync::DriveEventPublisher::for_config_dir(config_dir, client);
    // Ensure the profile's roster ops are also present on the relay/FIPS mesh
    // so others looking up this device's npub can verify the complete roster chain.
    for op in &profile.profile_roster_ops {
        if let Ok(roster_event) = serde_json::from_str::<Event>(&op.event_json) {
            let _ = tokio::time::timeout(
                timeout,
                publisher.publish_event(&roster_event, str::to_owned),
            )
            .await;
        }
    }
    let event = build_nostr_identity_facet_acceptance_event(
        app_key.keys(),
        profile.profile_id,
        [NostrIdentityKeyPurpose::AppKey],
        Some(added.op_id.clone()),
        added.content.created_at,
    )?;
    let event = crate::recovery_acceptance::with_signer_index_tag(&event, app_key.keys())
        .map_err(|error| anyhow::anyhow!("tagging share facet acceptance: {error}"))?;
    tokio::time::timeout(
        timeout,
        publisher.publish_event(&event, |e| {
            format!("publishing share facet acceptance: {e}")
        }),
    )
    .await
    .context("publishing share facet acceptance timed out")?
    .map_err(|error| anyhow::anyhow!("publishing share facet acceptance: {error}"))?;
    let _ = crate::atomic_write(
        &marker_path,
        &serde_json::to_vec(&ShareAcceptanceMarker { marker })?,
    );
    Ok(true)
}

/// Rank candidate `profile_id`s from events signed by `pubkey_hex`, ordered by
/// newest non-revoked acceptance (or roster op) descending so linking a newer
/// Drive profile supersedes an older one automatically.
#[must_use]
pub fn ranked_candidate_profile_ids_for_pubkey(
    pubkey_hex: &str,
    own_events: &[Event],
) -> Vec<NostrIdentityId> {
    let mut revocations: Vec<SignedNostrIdentityKeyRevocation> = Vec::new();
    for event in own_events {
        if let Ok(rev) = parse_nostr_identity_key_revocation_event(event)
            && rev.signer_pubkey == pubkey_hex
        {
            revocations.push(rev);
        }
    }

    let mut latest_by_profile: BTreeMap<NostrIdentityId, (i64, String)> = BTreeMap::new();
    let mut record = |profile_id: NostrIdentityId, ts: i64, id: String| {
        let replace = latest_by_profile
            .get(&profile_id)
            .is_none_or(|(prev_ts, prev_id)| (ts, id.as_str()) > (*prev_ts, prev_id.as_str()));
        if replace {
            latest_by_profile.insert(profile_id, (ts, id));
        }
    };

    for event in own_events {
        if let Ok(acc) = parse_nostr_identity_facet_acceptance_event(event)
            && acc.signer_pubkey == pubkey_hex
        {
            let active_purpose = [
                NostrIdentityKeyPurpose::SocialProfile,
                NostrIdentityKeyPurpose::AppKey,
            ]
            .into_iter()
            .any(|purpose| {
                acc.content.purposes.contains(&purpose)
                    && !is_acceptance_revoked_for_purpose(&acc, purpose, &revocations)
            });
            if active_purpose {
                record(
                    acc.content.profile_id,
                    acc.content.accepted_at,
                    acc.acceptance_id,
                );
            }
            continue;
        }
        if let Ok(op) = parse_nostr_identity_roster_op_event(event)
            && op.signer_pubkey == pubkey_hex
        {
            record(op.content.profile_id, op.content.created_at, op.op_id);
        }
    }

    let mut ranked: Vec<(NostrIdentityId, i64, String)> = latest_by_profile
        .into_iter()
        .map(|(profile_id, (ts, id))| (profile_id, ts, id))
        .collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.2.cmp(&a.2)));
    ranked
        .into_iter()
        .map(|(profile_id, _, _)| profile_id)
        .collect()
}

/// Active `social_profile` acceptances signed by `pubkey_hex`, grouped by
/// `profile_id` and ordered newest-first. Used when revoking old links from an
/// identity key.
#[must_use]
pub fn active_social_profile_acceptances_from_events(
    pubkey_hex: &str,
    own_events: &[Event],
) -> Vec<(NostrIdentityId, Vec<String>)> {
    let mut revocations: Vec<SignedNostrIdentityKeyRevocation> = Vec::new();
    for event in own_events {
        if let Ok(rev) = parse_nostr_identity_key_revocation_event(event)
            && rev.signer_pubkey == pubkey_hex
        {
            revocations.push(rev);
        }
    }
    let mut grouped: BTreeMap<NostrIdentityId, (i64, Vec<String>)> = BTreeMap::new();
    for event in own_events {
        let Ok(acc) = parse_nostr_identity_facet_acceptance_event(event) else {
            continue;
        };
        if acc.signer_pubkey != pubkey_hex
            || !acc
                .content
                .purposes
                .contains(&NostrIdentityKeyPurpose::SocialProfile)
            || is_acceptance_revoked_for_purpose(
                &acc,
                NostrIdentityKeyPurpose::SocialProfile,
                &revocations,
            )
        {
            continue;
        }
        let entry = grouped
            .entry(acc.content.profile_id)
            .or_insert_with(|| (acc.content.accepted_at, Vec::new()));
        if acc.content.accepted_at > entry.0 {
            entry.0 = acc.content.accepted_at;
        }
        if !entry.1.contains(&acc.acceptance_id) {
            entry.1.push(acc.acceptance_id);
        }
    }
    let mut out: Vec<(NostrIdentityId, i64, Vec<String>)> = grouped
        .into_iter()
        .map(|(id, (ts, ids))| (id, ts, ids))
        .collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out.into_iter().map(|(id, _, ids)| (id, ids)).collect()
}

/// Pure resolution of a share recipient for `pubkey_hex` given all fetched kind
/// `7368` events (roster ops, facet acceptances, and revocations).
///
/// Selects the newest non-revoked profile linked to `pubkey_hex`, resolves its
/// roster component transitively, and returns all active self-accepted `AppKey`s.
#[must_use]
pub fn resolve_share_recipient_from_events(
    pubkey_hex: &str,
    own_events: &[Event],
    profile_events: &[Event],
) -> Option<ResolvedShareRecipient> {
    let candidates = ranked_candidate_profile_ids_for_pubkey(pubkey_hex, own_events);
    for profile_id in candidates {
        if let Some(resolved) = resolve_profile_candidate_from_events(
            profile_id,
            pubkey_hex,
            own_events,
            profile_events,
        ) {
            return Some(resolved);
        }
    }
    None
}

fn resolve_profile_candidate_from_events(
    profile_id: NostrIdentityId,
    pubkey_hex: &str,
    own_events: &[Event],
    profile_events: &[Event],
) -> Option<ResolvedShareRecipient> {
    let mut ops_by_id: BTreeMap<String, SignedNostrIdentityRosterOp> = BTreeMap::new();
    let mut acc_by_id: BTreeMap<String, SignedNostrIdentityFacetAcceptance> = BTreeMap::new();
    let mut rev_by_id: BTreeMap<String, SignedNostrIdentityKeyRevocation> = BTreeMap::new();
    for event in own_events.iter().chain(profile_events.iter()) {
        if let Ok(op) = parse_nostr_identity_roster_op_event(event)
            && op.content.profile_id == profile_id
        {
            ops_by_id.insert(op.op_id.clone(), op);
        } else if let Ok(acc) = parse_nostr_identity_facet_acceptance_event(event)
            && acc.content.profile_id == profile_id
        {
            acc_by_id.insert(event.id.to_hex(), acc);
        } else if let Ok(rev) = parse_nostr_identity_key_revocation_event(event)
            && rev.content.profile_id == profile_id
        {
            rev_by_id.insert(event.id.to_hex(), rev);
        }
    }
    let all_ops: Vec<SignedNostrIdentityRosterOp> = ops_by_id.into_values().collect();
    let all_acceptances: Vec<SignedNostrIdentityFacetAcceptance> =
        acc_by_id.into_values().collect();
    let all_revocations: Vec<SignedNostrIdentityKeyRevocation> = rev_by_id.into_values().collect();
    let mut own_anchors = BTreeSet::new();
    for event in own_events {
        if let Ok(op) = parse_nostr_identity_roster_op_event(event)
            && op.content.profile_id == profile_id
        {
            own_anchors.insert(op.op_id);
        } else if let Ok(acc) = parse_nostr_identity_facet_acceptance_event(event)
            && acc.content.profile_id == profile_id
            && let Some(op_id) = acc.content.roster_op_id.as_ref()
        {
            let revoked = [
                NostrIdentityKeyPurpose::SocialProfile,
                NostrIdentityKeyPurpose::AppKey,
            ]
            .into_iter()
            .filter(|purpose| acc.content.purposes.contains(purpose))
            .all(|purpose| is_acceptance_revoked_for_purpose(&acc, purpose, &all_revocations));
            if !revoked {
                own_anchors.insert(op_id.clone());
            }
        }
    }
    let components = partition_roster_ops_by_bootstrap(&all_ops);
    let ordered: Vec<_> = if own_anchors.is_empty() {
        components
    } else {
        components
            .into_iter()
            .filter(|comp| comp.iter().any(|op| own_anchors.contains(&op.op_id)))
            .collect()
    };
    for component in ordered {
        if let Ok(resolved) = resolve_share_recipient_from_profile_evidence_with_revocations(
            profile_id,
            pubkey_hex,
            &component,
            &all_acceptances,
            &all_revocations,
            None,
        ) {
            return Some(resolved);
        }
    }
    None
}

fn partition_roster_ops_by_bootstrap(
    ops: &[SignedNostrIdentityRosterOp],
) -> Vec<Vec<SignedNostrIdentityRosterOp>> {
    if ops.is_empty() {
        return Vec::new();
    }
    let mut sorted = ops.to_vec();
    sorted.sort_by(|a, b| {
        a.content
            .created_at
            .cmp(&b.content.created_at)
            .then_with(|| a.op_id.cmp(&b.op_id))
    });
    let mut roots: BTreeMap<String, String> = BTreeMap::new();
    for op in &sorted {
        let root = op
            .content
            .parents
            .iter()
            .find_map(|p| roots.get(p.as_str()).cloned())
            .unwrap_or_else(|| op.op_id.clone());
        roots.insert(op.op_id.clone(), root);
    }
    let mut grouped: BTreeMap<String, Vec<SignedNostrIdentityRosterOp>> = BTreeMap::new();
    for op in sorted {
        let key = roots
            .get(op.op_id.as_str())
            .cloned()
            .unwrap_or_else(|| op.op_id.clone());
        grouped.entry(key).or_default().push(op);
    }
    grouped.into_values().collect()
}

/// Look up a Drive user's verified profile and devices on relays by their npub
/// or hex pubkey, matching Iris Drive web (`sharePersonLookup.ts`).
pub async fn find_share_recipient(
    client: &Client,
    pubkey_or_npub: &str,
    timeout: Duration,
) -> Result<Option<ResolvedShareRecipient>> {
    let pubkey_hex = normalize_app_key_pubkey(pubkey_or_npub)?;
    let pubkey = PublicKey::from_hex(&pubkey_hex)?;
    let kinds = vec![
        Kind::from(KIND_NOSTR_IDENTITY_ROSTER_OP),
        Kind::from(KIND_NOSTR_IDENTITY_FACET_ACCEPTANCE),
    ];
    let own_filter = Filter::new()
        .kinds(kinds.clone())
        .author(pubkey)
        .pubkey(pubkey)
        .limit(200);
    let own: Vec<Event> = client
        .fetch_events(own_filter, timeout)
        .await
        .map(|events| events.into_iter().filter(|e| e.verify().is_ok()).collect())
        .unwrap_or_default();
    let profile_ids = ranked_candidate_profile_ids_for_pubkey(&pubkey_hex, &own);
    for profile_id in profile_ids {
        let profile_filter = Filter::new()
            .kinds(kinds.clone())
            .custom_tag(
                SingleLetterTag::lowercase(Alphabet::I),
                profile_id.to_string(),
            )
            .limit(1000);
        let events: Vec<Event> = client
            .fetch_events(profile_filter, timeout)
            .await
            .map(|events| events.into_iter().filter(|e| e.verify().is_ok()).collect())
            .unwrap_or_default();
        if let Some(resolved) =
            resolve_profile_candidate_from_events(profile_id, &pubkey_hex, &own, &events)
        {
            return Ok(Some(resolved));
        }
    }
    Ok(None)
}

/// Fetch active (non-revoked) `social_profile` links authored by `pubkey_or_npub`
/// from relays, ordered newest-first.
pub async fn find_active_social_profile_links(
    client: &Client,
    pubkey_or_npub: &str,
    timeout: Duration,
) -> Result<Vec<(NostrIdentityId, Vec<String>)>> {
    let pubkey_hex = normalize_app_key_pubkey(pubkey_or_npub)?;
    let pubkey = PublicKey::from_hex(&pubkey_hex)?;
    let own_filter = Filter::new()
        .kind(Kind::from(KIND_NOSTR_IDENTITY_FACET_ACCEPTANCE))
        .author(pubkey)
        .pubkey(pubkey)
        .limit(200);
    let own: Vec<Event> = client
        .fetch_events(own_filter, timeout)
        .await
        .map(|events| events.into_iter().filter(|e| e.verify().is_ok()).collect())
        .unwrap_or_default();
    Ok(active_social_profile_acceptances_from_events(
        &pubkey_hex,
        &own,
    ))
}

/// Add a person directly to a shared folder by npub/pubkey: resolves their
/// devices from relays, grants access, publishes the updated access snapshot
/// and share root, and sends encrypted `iris-drive/share-added` notices.
pub async fn add_person_to_share(
    config_dir: &Path,
    share_id: NostrIdentityId,
    pubkey_or_npub: &str,
    role: ShareRole,
    display_name: Option<String>,
    timeout: Duration,
) -> Result<ResolvedShareRecipient> {
    let recipient = normalize_app_key_pubkey(pubkey_or_npub).map_err(|_| {
        anyhow::anyhow!("Select a person from the search results or paste their profile ID.")
    })?;
    let config = AppConfig::load_or_default(config_path_in(config_dir))?;
    let client = crate::relay_sync::connect(&config.relays)
        .await
        .context("connecting to relays to look up person")?;
    let outcome = add_person_to_share_with_client(
        config_dir,
        &client,
        share_id,
        &recipient,
        role,
        display_name,
        timeout,
    )
    .await;
    crate::relay_sync::shutdown_client(&client).await;
    outcome
}

pub async fn add_person_to_share_with_client(
    config_dir: &Path,
    client: &Client,
    share_id: NostrIdentityId,
    pubkey_or_npub: &str,
    role: ShareRole,
    display_name: Option<String>,
    timeout: Duration,
) -> Result<ResolvedShareRecipient> {
    let mut resolved = find_share_recipient(client, pubkey_or_npub, timeout)
        .await?
        .context("No Iris Drive account was found for this person.")?;
    if let Some(name) = display_name
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
    {
        resolved.display_name = Some(name);
    }

    let let_in: Vec<String> = {
        let _lock = crate::config_lock::ConfigMutationLock::acquire(config_dir).await?;
        let daemon = crate::Daemon::open(config_dir)?;
        let mut config = AppConfig::load_or_default(config_path_in(config_dir))?;
        crate::shared_content::seed_shared_roots(daemon.tree(), &mut config).await?;
        let app_key = AppKey::load(key_path_in(config_dir)).context("loading app key")?;
        let admin = app_key.keys().public_key().to_hex();
        let folder = config
            .shared_folders
            .iter_mut()
            .find(|folder| folder.share_id == share_id)
            .context("Share missing")?;
        anyhow::ensure!(
            shared_folder_app_key_can_admin(folder, &admin),
            "Only admins can add people to this folder"
        );
        let already_in = folder.projection().active_facets;
        invite_shared_folder_resolved_recipient(
            folder,
            app_key.keys(),
            &resolved,
            role,
            now_secs(),
        )?;
        config.save(config_path_in(config_dir))?;
        resolved
            .app_pubkeys
            .iter()
            .filter(|pubkey| !already_in.contains_key(*pubkey))
            .cloned()
            .collect()
    };

    if !let_in.is_empty() {
        crate::share_added::outbox::owe_share_added_notices(config_dir, &[(share_id, let_in)])?;
    }
    crate::share_actions::publish_share_content_to(config_dir, share_id, client).await?;
    let _ = crate::share_added::publish_share_added_notices(client, config_dir).await;
    Ok(resolved)
}

/// Listen for `iris-drive/share-added` notices addressed to this device, verify
/// each against the admin's signed access list, and add the folder to Drive.
pub async fn sync_share_added_notices_once(
    config_dir: &Path,
    client: &Client,
    timeout: Duration,
) -> Result<ShareAddedSyncReport> {
    let config = AppConfig::load_or_default(config_path_in(config_dir))?;
    let Some(profile) = config.profile.as_ref() else {
        return Ok(ShareAddedSyncReport::default());
    };
    if !profile.is_authorized() {
        return Ok(ShareAddedSyncReport::default());
    }
    let Some(filter) = share_added_filter(&profile.app_key_pubkey) else {
        return Ok(ShareAddedSyncReport::default());
    };
    let app_key = AppKey::load(key_path_in(config_dir)).context("loading app key")?;
    let events: Vec<Event> = client
        .fetch_events(filter, timeout)
        .await
        .map(|events| events.into_iter().collect())
        .unwrap_or_default();
    let mut report = ShareAddedSyncReport {
        notices_seen: events.len(),
        joined: Vec::new(),
    };
    let mut candidates = Vec::new();
    for event in &events {
        let Some(notice) = read_share_added_notice(event, app_key.keys()) else {
            continue;
        };
        // Shares owned by this profile are synced across its own devices via
        // ShareIndex (which carries `source_path` and leave tombstones).
        if notice.owner_profile_id == profile.profile_id
            || config.shared_folder(notice.share_id).is_some()
        {
            continue;
        }
        candidates.push(ShareAnchor {
            share_id: notice.share_id,
            owner_profile_id: notice.owner_profile_id,
            admin: event.pubkey.to_hex(),
            name: notice.name,
        });
    }
    if candidates.is_empty() {
        return Ok(report);
    }

    let mut joined_folders = Vec::new();
    for anchor in candidates {
        let access_events: Vec<Event> = client
            .fetch_events(share_access_snapshot_filter(anchor.share_id), timeout)
            .await
            .map(|events| events.into_iter().collect())
            .unwrap_or_default();
        if let Some(folder) = access_events
            .iter()
            .filter_map(|event| {
                shared_folder_from_access_event(&anchor, event, &profile.app_key_pubkey)
            })
            .max_by_key(|folder| folder.access.updated_at)
        {
            joined_folders.push(folder);
        }
    }
    if joined_folders.is_empty() {
        return Ok(report);
    }

    let _lock = crate::config_lock::ConfigMutationLock::acquire(config_dir).await?;
    let mut config = AppConfig::load_or_default(config_path_in(config_dir))?;
    let mut index = ShareIndex::load_for(config_dir, &config)?;
    let now = now_secs();
    for folder in joined_folders {
        let share_id = folder.share_id;
        if config.shared_folder(share_id).is_some() {
            continue;
        }
        if index
            .entries
            .get(&share_id.to_string())
            .is_some_and(|entry| entry.removed)
        {
            continue;
        }
        let name = folder.display_name.clone();
        config.upsert_shared_folder(folder);
        match index.entry(share_id).cloned() {
            Some(entry) => {
                crate::share_index::place(&mut config, &entry);
            }
            None => {
                crate::share_actions::ensure_default_share_shortcut(&mut config, share_id, &name)?;
            }
        }
        index.capture_local(&config, now);
        report.joined.push(share_id);
    }
    if !report.joined.is_empty() {
        config.save(config_path_in(config_dir))?;
        index.save(config_dir)?;
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Profile;

    #[test]
    fn partition_roster_ops_keeps_single_bootstrap_together() {
        let dir = tempfile::tempdir().unwrap();
        let profile = Profile::create(dir.path(), Some("Phone".into())).unwrap();
        let parts = partition_roster_ops_by_bootstrap(&profile.state.profile_roster_ops);
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].len(), profile.state.profile_roster_ops.len());
    }
}
