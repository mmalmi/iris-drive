//! Acting on join requests (as the folder's admin) and on the access lists
//! that answer them (as the person who asked). Both the desktop daemon and
//! the mobile sync pass relay events through here.

use std::path::Path;

use anyhow::{Context, Result};
use nostr_sdk::{Alphabet, Client, Event, Filter, Kind, SingleLetterTag};

use super::store::ShareJoinStore;
use super::{
    ShareJoinLink, build_share_join_request, is_share_join_request_event,
    join_request_needs_approval, share_join_request_filter, shared_folder_from_access_event,
    shared_folder_from_access_event_for_join, verified_join_request,
};
use crate::config::AppConfig;
use crate::paths::{config_path_in, key_path_in};
use crate::share_index::ShareIndex;
use crate::sharing::SharedFolder;
use crate::sharing::{
    invite_shared_folder_resolved_recipient, share_access_snapshot_d_tag,
    share_recipient_profile_evidence_for_app_key, shared_folder_app_key_can_admin,
};
use crate::{
    AppKey, KIND_SHARE_ACCESS_SNAPSHOT, NostrIdentityId, Profile, SHARE_ACCESS_LABEL,
    is_share_access_snapshot_event_coordinate,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareJoinEventOutcome {
    /// Someone who asked with one of this device's links was let in.
    Approved(NostrIdentityId),
    /// A folder this device asked to join, or one the profile's other
    /// devices have, let it in.
    Joined(NostrIdentityId),
    /// A folder the profile's other devices have does not list this device
    /// yet, so it asks with the profile's link.
    Asked(NostrIdentityId),
    Ignored,
}

fn now_seconds() -> i64 {
    i64::try_from(nostr_sdk::Timestamp::now().as_secs()).unwrap_or(i64::MAX)
}

/// Let in the person behind a request made with one of this device's links.
/// Returns the folder and the devices let into it.
pub fn approve_share_join_request(
    config_dir: &Path,
    config: &mut AppConfig,
    store: &ShareJoinStore,
    event: &Event,
    now: i64,
) -> Result<Option<(NostrIdentityId, Vec<String>)>> {
    let Some(link) = store.link_signed_by(&event.pubkey.to_hex()) else {
        return Ok(None);
    };
    let app_key = AppKey::load(key_path_in(config_dir)).context("loading app key")?;
    let admin = app_key.keys().public_key().to_hex();
    let Some(folder) = config
        .shared_folders
        .iter_mut()
        .find(|folder| folder.share_id == link.share_id)
    else {
        return Ok(None);
    };
    if link.admin != admin || !shared_folder_app_key_can_admin(folder, &admin) {
        return Ok(None);
    }
    let request = verified_join_request(link, event)?;
    let resolved = request.recipient;
    let member = folder
        .access_projection()
        .members
        .remove(&resolved.profile_id.to_string());
    if resolved.profile_id == folder.owner_profile_id
        || resolved.app_pubkeys.iter().any(|key| {
            folder
                .access
                .devices
                .get(key)
                .is_some_and(|device| device.profile_id != Some(resolved.profile_id))
        })
        || member
            .as_ref()
            .is_some_and(|m| m.status == crate::sharing::ShareMemberStatus::Revoked)
        || resolved
            .app_pubkeys
            .iter()
            .any(|key| folder.access.tombstones.contains_key(key))
    {
        return Ok(None);
    }
    let needs_device = join_request_needs_approval(folder, resolved.profile_id, &request.requester);
    let was_role = member.map(|member| member.role);
    let bound: std::collections::BTreeSet<_> = folder
        .access
        .devices
        .values()
        .filter(|device| device.profile_id == Some(resolved.profile_id))
        .map(|device| device.pubkey.as_str())
        .collect();
    let known_genesis = config
        .guest_access
        .get(&link.share_id)
        .and_then(|access| access.roster_genesis.get(&resolved.profile_id));
    let trusted_genesis = match known_genesis {
        Some(id) if id != &request.genesis_id => return Ok(None),
        Some(_) => true,
        None => bound.is_empty() || bound.contains(request.genesis_signer.as_str()),
    };
    if !trusted_genesis
        && !resolved
            .app_pubkeys
            .iter()
            .all(|key| bound.contains(key.as_str()))
    {
        return Ok(None);
    }
    if needs_device
        && was_role.is_some_and(|prior| {
            crate::sharing::ShareRole::strongest(prior, link.role) != link.role
        })
    {
        return Ok(None);
    }
    let (role, added_link) = if link.guest {
        let Some(access) = config.guest_access.get_mut(&link.share_id) else {
            return Ok(None);
        };
        let Some(role) = access.admit(&event.pubkey.to_hex(), resolved.profile_id, was_role) else {
            return Ok(None);
        };
        if trusted_genesis {
            access
                .roster_genesis
                .entry(resolved.profile_id)
                .or_insert(request.genesis_id);
        }
        role
    } else {
        if !needs_device {
            return Ok(None);
        }
        if let Some(access) = config.guest_access.get_mut(&link.share_id) {
            access.set_direct(resolved.profile_id, Some(link.role), false);
        }
        (link.role, false)
    };
    if !needs_device && was_role == Some(role) {
        // An existing member can open a second link with the same role.
        if added_link {
            config.save(config_path_in(config_dir))?;
        }
        return Ok(None);
    }
    let already_in = folder.projection().active_facets;
    invite_shared_folder_resolved_recipient(folder, app_key.keys(), &resolved, role, now)?;
    let let_in = resolved
        .app_pubkeys
        .into_iter()
        .filter(|pubkey| !already_in.contains_key(pubkey))
        .collect();
    Ok(Some((folder.share_id, let_in)))
}

fn access_event_is_for(event: &Event, admin: &str, share_id: NostrIdentityId) -> bool {
    event.pubkey.to_hex() == admin
        && event.tags.identifier() == Some(share_access_snapshot_d_tag(share_id).as_str())
}

/// Keep `folder`, which just let this device in. A folder the profile's
/// other devices already have sits where it sits on them; a folder new to
/// the profile gets a shortcut in My Drive.
fn keep_joined_folder(
    config: &mut AppConfig,
    index: &mut ShareIndex,
    folder: SharedFolder,
    link: Option<&ShareJoinLink>,
    now: i64,
) -> Result<()> {
    let share_id = folder.share_id;
    let name = folder.display_name.clone();
    let device = config
        .profile
        .as_ref()
        .context("Profile required")?
        .app_key_pubkey
        .clone();
    config.upsert_shared_folder(folder);
    match index.entry(share_id).cloned() {
        Some(entry) => {
            crate::share_index::place(config, &entry);
        }
        None => {
            crate::share_actions::ensure_default_share_shortcut(config, share_id, &name)?;
        }
    }
    if let Some(link) = link {
        index.note_link(link, &device, now);
    }
    index.capture_local(config, now);
    Ok(())
}

/// Keep a folder once its admin's access list includes this device: one this
/// device asked to join, or one the profile's other devices have. If the
/// list of such a folder leaves this device out, ask with the profile's link.
pub fn complete_share_join(
    config: &mut AppConfig,
    store: &mut ShareJoinStore,
    index: &mut ShareIndex,
    app_pubkey: &str,
    event: &Event,
    now: i64,
) -> Result<ShareJoinEventOutcome> {
    if let Some(link) = store
        .pending
        .iter()
        .map(|pending| &pending.link)
        .find(|link| access_event_is_for(event, &link.admin, link.share_id))
        .cloned()
    {
        let share_id = link.share_id;
        if !link.guest && config.shared_folder(share_id).is_some() {
            store.finish_pending(share_id);
            return Ok(ShareJoinEventOutcome::Ignored);
        }
        let Some(folder) = shared_folder_from_access_event_for_join(&link, event, app_pubkey)
        else {
            return Ok(ShareJoinEventOutcome::Ignored);
        };
        if link.v == 1
            && link.guest
            && folder
                .active_member_for_app_key(app_pubkey)
                .is_none_or(|member| {
                    crate::sharing::ShareRole::strongest(member.role, link.role) != member.role
                })
        {
            return Ok(ShareJoinEventOutcome::Ignored);
        }
        if let Some(existing) = config
            .shared_folders
            .iter_mut()
            .find(|existing| existing.share_id == share_id)
        {
            if folder.access.updated_at < existing.access.updated_at {
                return Ok(ShareJoinEventOutcome::Ignored);
            }
            // Preserve local roots and shortcuts on an existing mount.
            if link.v == 2 {
                existing.guest_room.links.extend(folder.guest_room.links);
                app_pubkey.clone_into(&mut existing.guest_room.device);
            }
            existing.local_role = folder.local_role;
            existing.access = folder.access;
        } else {
            keep_joined_folder(config, index, folder, Some(&link), now)?;
        }
        if link.v == 2
            && !store
                .received
                .iter()
                .any(|old| old.share_id == share_id && old.key == link.key)
        {
            store.received.push(link);
        }
        store.finish_pending(share_id);
        return Ok(ShareJoinEventOutcome::Joined(share_id));
    }
    let Some(entry) = index
        .wanted()
        .find(|entry| access_event_is_for(event, &entry.admin, entry.share_id))
        .cloned()
    else {
        return Ok(ShareJoinEventOutcome::Ignored);
    };
    let share_id = entry.share_id;
    if config.shared_folder(share_id).is_some() {
        return Ok(ShareJoinEventOutcome::Ignored);
    }
    if let Some(link) = entry.link()
        && link.v == 2
    {
        if let Some(folder) = shared_folder_from_access_event_for_join(&link, event, app_pubkey) {
            keep_joined_folder(config, index, folder, Some(&link), now)?;
            if !store
                .received
                .iter()
                .any(|l| l.key == link.key && l.share_id == share_id)
            {
                store.received.push(link);
            }
            return Ok(ShareJoinEventOutcome::Joined(share_id));
        }
        return Ok(ShareJoinEventOutcome::Ignored);
    }
    let anchor = entry.anchor();
    if let Some(folder) = shared_folder_from_access_event(&anchor, event, app_pubkey) {
        keep_joined_folder(config, index, folder, None, now)?;
        return Ok(ShareJoinEventOutcome::Joined(share_id));
    }
    if let Some(link) = entry.link()
        && anchor.signed(event)
    {
        store.record_pending(link, now);
        return Ok(ShareJoinEventOutcome::Asked(share_id));
    }
    Ok(ShareJoinEventOutcome::Ignored)
}

/// Whether the event is one this module acts on.
#[must_use]
pub fn is_share_join_event(event: &Event, store: &ShareJoinStore, index: &ShareIndex) -> bool {
    if is_share_join_request_event(event) {
        return store.link_signed_by(&event.pubkey.to_hex()).is_some();
    }
    is_share_access_snapshot_event_coordinate(event)
        && (store
            .pending
            .iter()
            .any(|pending| access_event_is_for(event, &pending.link.admin, pending.link.share_id))
            || index
                .wanted()
                .any(|entry| access_event_is_for(event, &entry.admin, entry.share_id)))
}

/// Apply one relay event under the config lock. After `Approved`, the caller
/// publishes the folder with [`publish_approved_share`].
pub async fn apply_share_join_event(
    config_dir: &Path,
    event: &Event,
) -> Result<ShareJoinEventOutcome> {
    apply_share_join_with_snapshots(config_dir, event, &[]).await
}

/// Validate a new mount against the latest ACLs available across its admins.
pub async fn apply_online_share_join_event(
    client: &Client,
    dir: &Path,
    event: &Event,
    timeout: std::time::Duration,
) -> Result<ShareJoinEventOutcome> {
    let store = ShareJoinStore::load(dir)?;
    let config = AppConfig::load_or_default_cached_profile(config_path_in(dir))?;
    let index = ShareIndex::load_for(dir, &config)?;
    let requested = store
        .pending
        .iter()
        .map(|p| p.link.clone())
        .chain(
            index
                .wanted()
                .filter(|e| config.shared_folder(e.share_id).is_none())
                .filter_map(crate::share_index::ShareIndexEntry::link),
        )
        .find(|l| l.v == 2 && access_event_is_for(event, &l.admin, l.share_id));
    let Some(link) = requested else {
        return apply_share_join_event(dir, event).await;
    };
    let mut snapshots =
        crate::relay_sync::fetch_share_access_snapshots(client, link.share_id, timeout).await?;
    snapshots.sort_by_key(|e| (e.created_at, e.id));
    let Some(anchor) = snapshots
        .iter()
        .rev()
        .find(|e| access_event_is_for(e, &link.admin, link.share_id))
    else {
        return Ok(ShareJoinEventOutcome::Ignored);
    };
    apply_share_join_with_snapshots(dir, anchor, &snapshots).await
}

async fn apply_share_join_with_snapshots(
    config_dir: &Path,
    event: &Event,
    snapshots: &[Event],
) -> Result<ShareJoinEventOutcome> {
    let lock = crate::config_lock::ConfigMutationLock::acquire(config_dir).await?;
    let mut store = ShareJoinStore::load(config_dir)?;
    let mut config = AppConfig::load_or_default(config_path_in(config_dir))?;
    let mut index = ShareIndex::load_for(config_dir, &config)?;
    if !is_share_join_event(event, &store, &index) {
        return Ok(ShareJoinEventOutcome::Ignored);
    }
    let index_before = index.clone();
    let answers_a_join = !is_share_join_request_event(event);
    let outcome = if answers_a_join {
        let app_pubkey = config
            .profile
            .as_ref()
            .context("Profile required")?
            .app_key_pubkey
            .clone();
        complete_share_join(
            &mut config,
            &mut store,
            &mut index,
            &app_pubkey,
            event,
            now_seconds(),
        )?
    } else {
        match approve_share_join_request(config_dir, &mut config, &store, event, now_seconds())? {
            Some((share_id, let_in)) => {
                crate::share_added::outbox::owe_share_added_notices(
                    config_dir,
                    &[(share_id, let_in)],
                )?;
                ShareJoinEventOutcome::Approved(share_id)
            }
            None => ShareJoinEventOutcome::Ignored,
        }
    };
    if let ShareJoinEventOutcome::Joined(id) = outcome
        && !snapshots.is_empty()
    {
        for snapshot in snapshots {
            if snapshot.id != event.id {
                let _ = crate::relay_sync::apply_remote_share_access_snapshot_event(
                    &mut config,
                    snapshot,
                );
            }
        }
        let folder = config.shared_folder(id).context("Share missing")?;
        if super::super::guest_room::held_role(
            folder,
            &config
                .profile
                .as_ref()
                .context("Profile required")?
                .app_key_pubkey,
        )
        .is_none()
        {
            return Ok(ShareJoinEventOutcome::Ignored);
        }
    }
    // The folder first, then the list that says this device has it: a list
    // saved without the folder would read as the profile removing it.
    if matches!(
        outcome,
        ShareJoinEventOutcome::Approved(_) | ShareJoinEventOutcome::Joined(_)
    ) {
        config.save(config_path_in(config_dir))?;
    }
    if answers_a_join {
        store.save(config_dir)?;
    }
    if index != index_before {
        index.save(config_dir)?;
    }
    drop(lock);
    Ok(outcome)
}

/// Publish a folder's new access list and its files, wrapped for everyone
/// now in it, so the person just let in can open it, and tell the devices
/// let in: Iris Drive web learns of the folder from that note.
pub async fn publish_approved_share(config_dir: &Path, share_id: NostrIdentityId) -> Result<()> {
    let config = AppConfig::load_or_default(config_path_in(config_dir))?;
    let client = crate::relay_sync::connect(&config.relays).await?;
    let outcome = async {
        crate::share_actions::publish_share_content_to(config_dir, share_id, &client).await?;
        crate::share_added::publish_share_added_notices(&client, config_dir).await
    }
    .await;
    crate::relay_sync::shutdown_client(&client).await;
    outcome.map(|_| ())
}

/// Relay filters for requests made with this device's links and for the
/// access lists of folders it is waiting to be let into: those it asked to
/// join, and those the profile's other devices have.
#[must_use]
pub fn share_join_filters(
    config: &AppConfig,
    store: &ShareJoinStore,
    index: &ShareIndex,
) -> Vec<Filter> {
    let mut filters = Vec::new();
    if let Some(profile) = config.profile.as_ref() {
        let link_pubkeys = store
            .links
            .iter()
            .filter(|link| link.v == 1 && link.admin == profile.app_key_pubkey)
            .filter(|link| config.shared_folder(link.share_id).is_some())
            .filter_map(|link| link.pubkey().ok())
            .collect::<Vec<_>>();
        filters.extend(share_join_request_filter(&link_pubkeys));
    }
    let awaited = store
        .pending
        .iter()
        .map(|pending| (pending.link.admin.clone(), pending.link.share_id))
        .chain(
            index
                .wanted()
                .filter(|entry| config.shared_folder(entry.share_id).is_none())
                .map(|entry| (entry.admin.clone(), entry.share_id)),
        )
        .collect::<std::collections::BTreeSet<_>>();
    if !awaited.is_empty() {
        let admins = awaited
            .iter()
            .filter_map(|(admin, _)| nostr_sdk::PublicKey::from_hex(admin).ok())
            .collect::<std::collections::BTreeSet<_>>();
        let d_tags = awaited
            .iter()
            .map(|(_, share_id)| share_access_snapshot_d_tag(*share_id))
            .collect::<std::collections::BTreeSet<_>>();
        filters.push(
            Filter::new()
                .kind(Kind::from(KIND_SHARE_ACCESS_SNAPSHOT))
                .authors(admins)
                .custom_tag(SingleLetterTag::lowercase(Alphabet::L), SHARE_ACCESS_LABEL)
                .custom_tags(SingleLetterTag::lowercase(Alphabet::D), d_tags),
        );
    }
    filters
}

/// Ask to join with `link`, or note that this device is already in.
pub fn record_share_join(
    config_dir: &Path,
    config: &AppConfig,
    link: ShareJoinLink,
    now: i64,
) -> Result<bool> {
    if config.shared_folder(link.share_id).is_some() && !link.guest {
        return Ok(false);
    }
    let mut store = ShareJoinStore::load(config_dir)?;
    store.record_pending(link, now);
    store.save(config_dir)?;
    Ok(true)
}

/// Signed requests for every folder this device is still waiting to join.
/// Sending one again replaces the earlier copy on relays.
pub fn pending_share_join_requests(config_dir: &Path) -> Result<Vec<Event>> {
    let store = ShareJoinStore::load(config_dir)?;
    if store.pending.is_empty() {
        return Ok(Vec::new());
    }
    let config = AppConfig::load_or_default(config_path_in(config_dir))?;
    let state = config.profile.clone().context("Profile required")?;
    let display_name = crate::share_actions::name_to_share(&config);
    let profile = Profile::load(state, config_dir)?;
    let mut events = Vec::new();
    for pending in &store.pending {
        if pending.link.v == 2 {
            continue;
        }
        if !pending.link.guest && config.shared_folder(pending.link.share_id).is_some() {
            continue;
        }
        let evidence = share_recipient_profile_evidence_for_app_key(
            profile.state.profile_id,
            &profile.state.profile_roster_ops,
            profile.app_key.keys(),
            display_name.clone(),
            pending.requested_at,
        )?;
        events.push(build_share_join_request(
            &pending.link,
            &evidence,
            pending.requested_at,
        )?);
    }
    Ok(events)
}

/// Send the pending requests. Relays keep them, so an admin who is away sees
/// them when their Drive comes back.
pub async fn publish_pending_share_join_requests(
    client: &Client,
    config_dir: &Path,
) -> Result<usize> {
    let events = pending_share_join_requests(config_dir)?;
    for event in &events {
        client
            .send_event(event)
            .await
            .map_err(|error| anyhow::anyhow!("sending join request: {error}"))?;
    }
    Ok(events.len())
}

/// What one pass over join events did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShareJoinSyncReport {
    pub requests_sent: usize,
    pub approved: Vec<NostrIdentityId>,
    pub joined: Vec<NostrIdentityId>,
}

/// One pass for apps without a long-running daemon (mobile sync): send
/// pending requests, let in whoever asked with this device's links, and keep
/// folders whose admin let this device in.
pub async fn sync_share_joins_once(
    config_dir: &Path,
    client: &Client,
    timeout: std::time::Duration,
) -> Result<ShareJoinSyncReport> {
    let mut report = ShareJoinSyncReport {
        requests_sent: publish_pending_share_join_requests(client, config_dir).await?,
        ..ShareJoinSyncReport::default()
    };
    let config = AppConfig::load_or_default(config_path_in(config_dir))?;
    let filters = share_join_filters(
        &config,
        &ShareJoinStore::load(config_dir)?,
        &ShareIndex::load_for(config_dir, &config)?,
    );
    if filters.is_empty() {
        return Ok(report);
    }
    let events = crate::relay_sync::fetch_events(client, filters, timeout).await?;
    let mut asked = false;
    for event in &events {
        // A request that does not check out is skipped, never fatal to sync.
        match apply_online_share_join_event(client, config_dir, event, timeout).await {
            Ok(ShareJoinEventOutcome::Approved(share_id)) => report.approved.push(share_id),
            Ok(ShareJoinEventOutcome::Joined(share_id)) => report.joined.push(share_id),
            Ok(ShareJoinEventOutcome::Asked(_)) => asked = true,
            Ok(ShareJoinEventOutcome::Ignored) | Err(_) => {}
        }
    }
    if asked {
        report.requests_sent += publish_pending_share_join_requests(client, config_dir).await?;
    }
    report.approved.sort();
    report.approved.dedup();
    for share_id in &report.approved {
        publish_approved_share(config_dir, *share_id).await?;
    }
    Ok(report)
}
