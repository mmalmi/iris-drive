use super::{NetworkSyncReport, reload_sync_config};
use crate::config::AppConfig;
use crate::paths::config_path_in;
use crate::profile::ProfileState;
use crate::relay_sync;
use anyhow::{Context, Result};
use std::path::Path;
use std::time::Duration;

pub(super) async fn sync_shared_folders(
    config_dir: &Path,
    client: &nostr_sdk::Client,
    initial_state: &ProfileState,
    approval_still_pending: bool,
    timeout: Duration,
    report: &mut NetworkSyncReport,
) -> Result<AppConfig> {
    // The profile's other devices first: what they shared, joined, moved or
    // left decides which folders this device waits to be let into.
    if !approval_still_pending {
        let _ = Box::pin(crate::share_person::publish_own_share_acceptance_once(
            config_dir, client, timeout,
        ))
        .await;
        Box::pin(crate::share_index::sync_share_index_once(
            config_dir, client, timeout,
        ))
        .await
        .context("syncing the profile's shared folders")?;
    }
    let joins = Box::pin(crate::share_join::sync_share_joins_once(
        config_dir, client, timeout,
    ))
    .await
    .context("syncing share links")?;
    let added = if approval_still_pending {
        crate::share_person::ShareAddedSyncReport::default()
    } else {
        Box::pin(crate::share_person::sync_share_added_notices_once(
            config_dir, client, timeout,
        ))
        .await
        .unwrap_or_default()
    };
    if !joins.joined.is_empty() || !added.joined.is_empty() {
        // A folder joined just now belongs on the profile's other devices.
        Box::pin(crate::share_index::publish_share_index(
            client, config_dir, false,
        ))
        .await
        .context("sending the profile's shared folders")?;
    }
    let mut config = reload_sync_config(config_dir, initial_state)?;
    let share_ids = config
        .shared_folders
        .iter()
        .map(|folder| folder.share_id)
        .collect::<Vec<_>>();
    for share_id in share_ids {
        let share_events = Box::pin(relay_sync::fetch_share_access_snapshots(
            client, share_id, timeout,
        ))
        .await
        .with_context(|| format!("fetching share access snapshots for {share_id}"))?;
        let mutation = crate::config_lock::ConfigMutationLock::acquire(config_dir).await?;
        config = reload_sync_config(config_dir, initial_state)?;
        let previously_applied = report.share_access_snapshots_applied;
        report.share_access_snapshots_seen += share_events.len();
        for event in &share_events {
            if matches!(
                relay_sync::apply_remote_share_access_snapshot_event(&mut config, event)
                    .with_context(|| format!("applying share access snapshot for {share_id}"))?,
                relay_sync::ShareAccessSnapshotApply::Applied
            ) {
                report.share_access_snapshots_applied += 1;
            }
        }
        if report.share_access_snapshots_applied > previously_applied {
            config.save(config_path_in(config_dir))?;
        }
        drop(mutation);
    }
    crate::guest_room::sync::sync_once(client, config_dir, timeout).await?;
    reload_sync_config(config_dir, initial_state)
}
