//! Acting on signed access lists that open a v2 share link or adopt a direct
//! shared folder from another device of the same profile. Both the desktop
//! daemon and mobile sync pass relay events through here.

use std::path::Path;

use anyhow::{Context, Result};
use nostr_sdk::{Alphabet, Client, Event, Filter, Kind, SingleLetterTag};

use super::store::ShareJoinStore;
use super::{
    ShareJoinLink, shared_folder_from_access_event, shared_folder_from_access_event_for_join,
};
use crate::config::AppConfig;
use crate::paths::config_path_in;
use crate::share_index::ShareIndex;
use crate::sharing::{SharedFolder, share_access_snapshot_d_tag};
use crate::{
    KIND_SHARE_ACCESS_SNAPSHOT, NostrIdentityId, SHARE_ACCESS_LABEL,
    is_share_access_snapshot_event_coordinate,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareJoinEventOutcome {
    /// A folder opened via a v2 link or adopted from the profile's other devices.
    Joined(NostrIdentityId),
    Ignored,
}

fn now_seconds() -> i64 {
    i64::try_from(nostr_sdk::Timestamp::now().as_secs()).unwrap_or(i64::MAX)
}

fn access_event_is_for(event: &Event, admin: &str, share_id: NostrIdentityId) -> bool {
    event.pubkey.to_hex() == admin
        && event.tags.identifier() == Some(share_access_snapshot_d_tag(share_id).as_str())
}

/// Keep `folder`, which just opened on this device. A folder the profile's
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

/// Keep a folder once its admin's signed access list authorizes the opened v2
/// link or includes this device directly from the profile's share index.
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
        .find(|link| link.v == 2 && access_event_is_for(event, &link.admin, link.share_id))
        .cloned()
    {
        let share_id = link.share_id;
        let Some(folder) = shared_folder_from_access_event_for_join(&link, event, app_pubkey)
        else {
            return Ok(ShareJoinEventOutcome::Ignored);
        };
        if let Some(existing) = config
            .shared_folders
            .iter_mut()
            .find(|existing| existing.share_id == share_id)
        {
            if folder.access.updated_at < existing.access.updated_at {
                return Ok(ShareJoinEventOutcome::Ignored);
            }
            // Preserve local roots and shortcuts on an existing mount.
            existing.guest_room.links.extend(folder.guest_room.links);
            app_pubkey.clone_into(&mut existing.guest_room.device);
            existing.local_role = folder.local_role;
            existing.access = folder.access;
        } else {
            keep_joined_folder(config, index, folder, Some(&link), now)?;
        }
        if !store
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
    Ok(ShareJoinEventOutcome::Ignored)
}

/// Whether the event is one this module acts on.
#[must_use]
pub fn is_share_join_event(event: &Event, store: &ShareJoinStore, index: &ShareIndex) -> bool {
    is_share_access_snapshot_event_coordinate(event)
        && (store.pending.iter().any(|pending| {
            pending.link.v == 2
                && access_event_is_for(event, &pending.link.admin, pending.link.share_id)
        }) || index
            .wanted()
            .any(|entry| access_event_is_for(event, &entry.admin, entry.share_id)))
}

/// Apply one relay event under the config lock.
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
    let app_pubkey = config
        .profile
        .as_ref()
        .context("Profile required")?
        .app_key_pubkey
        .clone();
    let outcome = complete_share_join(
        &mut config,
        &mut store,
        &mut index,
        &app_pubkey,
        event,
        now_seconds(),
    )?;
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
        if super::super::guest_room::held_role(folder, &app_pubkey).is_none() {
            return Ok(ShareJoinEventOutcome::Ignored);
        }
    }
    // The folder first, then the list that says this device has it: a list
    // saved without the folder would read as the profile removing it.
    if matches!(outcome, ShareJoinEventOutcome::Joined(_)) {
        config.save(config_path_in(config_dir))?;
    }
    store.save(config_dir)?;
    if index != index_before {
        index.save(config_dir)?;
    }
    drop(lock);
    Ok(outcome)
}

/// Relay filters for the signed access lists of folders this device is opening
/// via a v2 link or adopting from the profile's other devices.
#[must_use]
pub fn share_join_filters(
    config: &AppConfig,
    store: &ShareJoinStore,
    index: &ShareIndex,
) -> Vec<Filter> {
    let mut filters = Vec::new();
    let awaited = store
        .pending
        .iter()
        .filter(|pending| pending.link.v == 2)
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

/// Queue a v2 link to open once its admin's signed access list is fetched.
pub fn record_share_join(
    config_dir: &Path,
    _config: &AppConfig,
    link: ShareJoinLink,
    now: i64,
) -> Result<bool> {
    let mut store = ShareJoinStore::load(config_dir)?;
    store.record_pending(link, now);
    store.save(config_dir)?;
    Ok(true)
}

/// What one pass over join events did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShareJoinSyncReport {
    pub joined: Vec<NostrIdentityId>,
}

/// One pass for apps without a long-running daemon (mobile sync): fetch signed
/// access lists for opened v2 links and folders shared with the profile's other devices.
pub async fn sync_share_joins_once(
    config_dir: &Path,
    client: &Client,
    timeout: std::time::Duration,
) -> Result<ShareJoinSyncReport> {
    let mut report = ShareJoinSyncReport::default();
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
    for event in &events {
        if let Ok(ShareJoinEventOutcome::Joined(share_id)) =
            apply_online_share_join_event(client, config_dir, event, timeout).await
        {
            report.joined.push(share_id);
        }
    }
    report.joined.sort();
    report.joined.dedup();
    Ok(report)
}
