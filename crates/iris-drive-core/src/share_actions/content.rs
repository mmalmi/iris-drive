use super::{
    AppConfig, Context, NostrIdentityId, Path, Result, ShareAction, ShareActionResult,
    config_path_in, dispatch_share_action, key_path_in, share_action_state, shared_folder_views,
};
use crate::{AppKeyRootRef, Daemon};

/// Production share actions prepare folder content and return short,
/// remotely retrievable invite links. The synchronous reducer remains usable
/// for pure membership operations and deterministic protocol tests.
#[must_use = "share actions take effect when the returned future is polled"]
pub fn dispatch_share_action_with_content(
    config_dir: &Path,
    action: ShareAction,
    now_seconds: i64,
) -> futures::future::BoxFuture<'_, Result<ShareActionResult>> {
    // Network and storage work may keep several share snapshots alive. Keep
    // this transaction off the limited native provider and gateway stacks.
    Box::pin(run_share_action(config_dir, action, now_seconds))
}

async fn run_share_action(
    config_dir: &Path,
    mut action: ShareAction,
    now_seconds: i64,
) -> Result<ShareActionResult> {
    action = action.normalized();
    if let ShareAction::JoinShareLink { .. } = &action {
        let offline = matches!(&action,ShareAction::JoinShareLink{link} if crate::share_join::ShareJoinLink::parse(link).is_ok_and(|l|l.v==2));
        let result = {
            let _lock = crate::config_lock::ConfigMutationLock::acquire(config_dir).await?;
            dispatch_share_action(config_dir, action, now_seconds)?
        };
        if offline {
            let config = AppConfig::load_or_default(config_path_in(config_dir))?;
            if !config.relays.is_empty() {
                let client = crate::relay_sync::connect(&config.relays).await?;
                let outcome = open_link_content(
                    config_dir,
                    &client,
                    result.share_id.context("Missing share")?,
                )
                .await;
                crate::relay_sync::shutdown_client(&client).await;
                outcome?;
                let mut joined = share_action_state(config_dir)?;
                joined.share_id = result.share_id;
                return Ok(joined);
            }
        } else {
            publish_share_join_requests(config_dir).await;
        }
        return Ok(result);
    }
    if let ShareAction::AcceptShareInvite { invite } = &mut action {
        *invite = crate::share_links::resolve_share_invite(config_dir, invite).await?;
    }
    if let Some((id, role, comment)) = match &action {
        ShareAction::CreateShareJoinLink { share_id, role } => Some((*share_id, *role, false)),
        ShareAction::CreateCommentLink { share_id } => {
            Some((*share_id, crate::ShareRole::Reader, true))
        }
        _ => None,
    } {
        let config = AppConfig::load_or_default(config_path_in(config_dir))?;
        let folder = config.shared_folder(id).context("Share missing")?;
        let admin = &config
            .profile
            .as_ref()
            .context("Profile required")?
            .app_key_pubkey;
        let store = crate::share_join::ShareJoinStore::load(config_dir)?;
        if let Some(url) = store.existing_permission_url(&config, folder, admin, role, comment) {
            let mut result = share_action_state(config_dir)?;
            result.share_id = Some(id);
            result.role = Some(role);
            result.share_join_link = Some(url);
            return Ok(result);
        }
        anyhow::ensure!(
            !config.blossom_servers.is_empty() && !config.relays.is_empty(),
            "Connect storage and a relay before creating a link"
        );
    }
    let checkpoint = match &action {
        ShareAction::CreateShareJoinLink { share_id, .. }
        | ShareAction::CreateCommentLink { share_id }
        | ShareAction::RemoveShareJoinLink { share_id, .. }
        | ShareAction::RemoveCommentLink { share_id }
        | ShareAction::DisableShareJoinLinks { share_id }
        | ShareAction::RevokeShareMember { share_id, .. }
        | ShareAction::SetShareMemberRole { share_id, .. } => Some(*share_id),
        _ => None,
    };
    if let Some(id) = checkpoint {
        let config = AppConfig::load_or_default(config_path_in(config_dir))?;
        let folder = config.shared_folder(id).context("Share missing")?;
        if crate::guest_room::link_grants(&folder.access)
            .any(|(_, r)| r == crate::ShareRole::Editor)
        {
            let client = crate::relay_sync::connect(&config.relays).await?;
            let result = crate::guest_room::sync::refresh_folder(
                &client,
                config_dir,
                id,
                std::time::Duration::from_secs(8),
            )
            .await;
            crate::relay_sync::shutdown_client(&client).await;
            result?;
        }
    }
    let transaction = crate::config_lock::ConfigMutationLock::acquire(config_dir).await?;
    let daemon = Daemon::open(config_dir)?;
    let mut config = AppConfig::load_or_default(config_path_in(config_dir))?;
    if let ShareAction::CreateShare { source_path, .. } = &action {
        let profile_id = config
            .profile
            .as_ref()
            .context("Profile required")?
            .profile_id;
        anyhow::ensure!(
            !config.shared_folders.iter().any(|folder| {
                folder.owner_profile_id == profile_id
                    && (source_path == &folder.source_path
                        || source_path.starts_with(&format!("{}/", folder.source_path))
                        || folder.source_path.starts_with(&format!("{source_path}/")))
            }),
            "This folder overlaps an existing share. Manage that share's members instead."
        );
        let visible = crate::primary_merged_root(daemon.tree(), &config).await?;
        daemon
            .tree()
            .resolve(&visible.root_cid, source_path)
            .await?
            .context("Choose an existing item to share")?;
    }
    let mut changed = crate::shared_content::seed_shared_roots(daemon.tree(), &mut config).await?;
    if let ShareAction::DeleteShare { share_id } = action {
        detach_share(config_dir, daemon.tree(), config, share_id).await?;
        // Leaving is said outright, so the profile's other devices leave too.
        let detached = AppConfig::load_or_default(config_path_in(config_dir))?;
        crate::share_index::record_removed(config_dir, &detached, share_id, now_seconds)?;
        let mut result = share_action_state(config_dir)?;
        result.share_id = Some(share_id);
        return Ok(result);
    }
    if let Some(id) = checkpoint {
        let app_key = config
            .profile
            .as_ref()
            .context("Profile required")?
            .app_key_pubkey
            .clone();
        let folder = config
            .shared_folders
            .iter_mut()
            .find(|folder| folder.share_id == id)
            .context("Share missing")?;
        anyhow::ensure!(
            crate::shared_folder_app_key_can_admin(folder, &app_key),
            "Only admins can change sharing permissions"
        );
        // Re-author the complete merged content before withdrawing another
        // writer. Future projection must not depend on a revoked writer root.
        let visible = crate::projection::shared_folder_merged_root(daemon.tree(), folder).await?;
        let meta = crate::shared_content::share_root_meta(folder, &app_key);
        let previous = folder
            .app_key_roots
            .get(&app_key)
            .map(|r| hashtree_core::Cid::parse(&r.root_cid))
            .transpose()?;
        let root = crate::indexer::layer_history_and_meta_on_root(
            daemon.tree(),
            visible.root_cid,
            previous.as_ref(),
            meta.created_at,
            Some(&meta),
        )
        .await?;
        folder.app_key_roots.insert(
            app_key,
            AppKeyRootRef::from_meta(root.to_string(), meta.created_at, &meta),
        );
        changed = true;
    }
    if changed {
        config.save(config_path_in(config_dir))?;
    }
    let creating_link = matches!(
        action,
        ShareAction::CreateShareJoinLink { .. } | ShareAction::CreateCommentLink { .. }
    );
    let should_publish_access = matches!(
        action,
        ShareAction::RemoveShareJoinLink { .. }
            | ShareAction::RemoveCommentLink { .. }
            | ShareAction::DisableShareJoinLinks { .. }
    ) || checkpoint
        .and_then(|id| config.shared_folder(id))
        .is_some_and(|folder| {
            crate::guest_room::link_grants(&folder.access)
                .next()
                .is_some()
        });
    let previous = checkpoint.and_then(|id| config.shared_folder(id).cloned());
    let mut saved = config;
    let mut result = super::reduce_share_action(config_dir, &mut saved, action, now_seconds)?;
    if let Some(previous) = previous
        && let Some(next) = saved.shared_folder(previous.share_id)
    {
        let device = crate::AppKey::load(key_path_in(config_dir))?;
        crate::guest_room::comments::checkpoint(&previous, next, device.keys(), &saved.relays)
            .await?;
    }
    saved.save(config_path_in(config_dir))?;
    let mut saved_changed =
        crate::shared_content::seed_shared_roots(daemon.tree(), &mut saved).await?;
    saved_changed |= repair_shortcut_collisions(daemon.tree(), &mut saved).await?;
    if saved_changed {
        saved.save(config_path_in(config_dir))?;
        result.shares = shared_folder_views(
            &saved.shared_folders,
            &saved.share_shortcuts,
            &saved
                .profile
                .as_ref()
                .context("Profile required")?
                .app_key_pubkey,
        );
        if let Some(shortcut) = result.shortcut.as_mut()
            && let Some(updated) = saved
                .share_shortcuts
                .iter()
                .find(|item| item.share_id == shortcut.share_id)
        {
            *shortcut = updated.clone();
        }
    }
    drop(transaction);
    if let Some(invite) = &result.last_share_invite {
        publish_share_content(config_dir, result.share_id.context("Share missing")?).await?;
        result.last_share_invite =
            Some(crate::share_links::publish_compact_invite(config_dir, invite).await?);
    } else if creating_link {
        anyhow::ensure!(
            !saved.blossom_servers.is_empty() && !saved.relays.is_empty(),
            "Connect storage and a relay before creating a link"
        );
        publish_share_content(config_dir, result.share_id.context("Share missing")?).await?;
        let _lock = crate::config_lock::ConfigMutationLock::acquire(config_dir).await?;
        let mut store = crate::share_join::ShareJoinStore::load(config_dir)?;
        let link = crate::share_join::ShareJoinLink::parse(
            result.share_join_link.as_deref().context("Missing link")?,
        )?;
        store.ready.insert(link.pubkey()?);
        store.save(config_dir)?;
    } else if should_publish_access
        && let Some(share_id) = result.share_id
        && !saved.relays.is_empty()
    {
        publish_share_content(config_dir, share_id).await?;
    }
    Ok(result)
}

async fn open_link_content(
    dir: &Path,
    client: &nostr_sdk::Client,
    id: NostrIdentityId,
) -> Result<()> {
    let timeout = std::time::Duration::from_secs(8);
    crate::share_join::sync_share_joins_once(dir, client, timeout).await?;
    let config = AppConfig::load_or_default(config_path_in(dir))?;
    let folder = config
        .shared_folder(id)
        .context("This link is no longer available")?;
    let writers = crate::shared_folder_authorized_writer_pubkeys(folder);
    let events = crate::relay_sync::fetch_drive_roots(
        client,
        &id.to_string(),
        crate::PRIMARY_DRIVE_ID,
        &writers,
        timeout,
    )
    .await?;
    {
        let _lock = crate::config_lock::ConfigMutationLock::acquire(dir).await?;
        let mut current = AppConfig::load_or_default(config_path_in(dir))?;
        let applied = crate::network_sync::apply_drive_root_events(dir, &mut current, &events)?;
        if !applied.root_cids_to_download.is_empty() {
            crate::network_sync::download_roots_over_blossom(
                dir,
                &current,
                &applied.root_cids_to_download,
            )
            .await?;
        }
        if applied.applied != 0 {
            current.save(config_path_in(dir))?;
        }
    }
    crate::guest_room::sync::refresh_folder(client, dir, id, timeout).await?;
    crate::guest_room::sync::publish(client, dir, id).await?;
    Ok(())
}

pub fn dispatch_share_action_with_content_blocking(
    config_dir: &Path,
    action: ShareAction,
    now_seconds: i64,
) -> Result<ShareActionResult> {
    let config_dir = config_dir.to_path_buf();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(dispatch_share_action_with_content(
                &config_dir,
                action,
                now_seconds,
            ))
    })
    .join()
    .map_err(|_| anyhow::anyhow!("Share action failed"))?
}

/// Send this device's join requests without waiting on any relay's answer:
/// the request is kept, and Drive sends it again until the folder lets it in.
async fn publish_share_join_requests(config_dir: &Path) {
    let Ok(config) = AppConfig::load_or_default(config_path_in(config_dir)) else {
        return;
    };
    let Ok(client) = crate::relay_sync::connect(&config.relays).await else {
        return;
    };
    let _ = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        crate::share_join::publish_pending_share_join_requests(&client, config_dir),
    )
    .await;
    crate::relay_sync::shutdown_client(&client).await;
}

async fn publish_share_content(config_dir: &Path, share_id: NostrIdentityId) -> Result<()> {
    let config = AppConfig::load_or_default(config_path_in(config_dir))?;
    let client = crate::relay_sync::connect(&config.relays).await?;
    let outcome = publish_share_content_to(config_dir, share_id, &client).await;
    crate::relay_sync::shutdown_client(&client).await;
    outcome
}

/// Publish a folder's access list and this device's files in it through a
/// relay client the caller keeps open.
pub(crate) async fn publish_share_content_to(
    config_dir: &Path,
    share_id: NostrIdentityId,
    client: &nostr_sdk::Client,
) -> Result<()> {
    let config = AppConfig::load_or_default(config_path_in(config_dir))?;
    let folder = config.shared_folder(share_id).context("Share missing")?;
    let app_key = crate::AppKey::load(key_path_in(config_dir))?;
    let pubkey = app_key.keys().public_key().to_hex();
    let daemon = Daemon::open(config_dir)?;
    let blossom = crate::blossom_sync_client(app_key.keys().clone(), &config.blossom_servers);
    // Another device of the owner's profile manages the folder without
    // having put files of its own in it: its access list is all it sends.
    let root = folder.app_key_roots.get(&pubkey);
    anyhow::ensure!(
        root.is_some() || !crate::sharing::shared_folder_created_by(folder, &pubkey),
        "Shared folder is not ready"
    );
    if let Some(root) = root {
        crate::blossom_sync::upload_tree(
            daemon.tree(),
            &hashtree_core::Cid::parse(&root.root_cid)?,
            &blossom,
        )
        .await?;
    }
    let outcome = tokio::time::timeout(std::time::Duration::from_secs(20), async {
        let snapshot =
            crate::sign_share_access_snapshot(app_key.keys(), folder, folder.access.updated_at)?;
        crate::relay_sync::publish_share_access_snapshot(client, &snapshot).await?;
        if let Some(root) = root {
            crate::relay_sync::publish_drive_root(
                config_dir,
                client,
                app_key.keys(),
                &share_id.to_string(),
                crate::PRIMARY_DRIVE_ID,
                &crate::shared_content::share_root_for_publish(folder, root),
                &crate::shared_folder_key_recipient_pubkeys(folder),
            )
            .await?;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await;
    outcome.context("Publishing shared folder timed out")?
}

async fn repair_shortcut_collisions<S: hashtree_core::Store>(
    tree: &hashtree_core::HashTree<S>,
    config: &mut AppConfig,
) -> Result<bool> {
    if config.share_shortcuts.is_empty() {
        return Ok(false);
    }
    let mut personal = config.clone();
    personal.shared_folders.clear();
    personal.share_shortcuts.clear();
    let root = crate::primary_merged_root(tree, &personal).await?.root_cid;
    let profile = config
        .profile
        .as_ref()
        .context("Profile required")?
        .profile_id;
    let mut changed = false;
    for index in 0..config.share_shortcuts.len() {
        let shortcut = &config.share_shortcuts[index];
        let Some(folder) = config.shared_folder(shortcut.share_id) else {
            continue;
        };
        if folder.owner_profile_id == profile && shortcut.path == folder.source_path {
            continue;
        }
        if tree.resolve(&root, &shortcut.path).await?.is_none() {
            continue;
        }
        let stem = format!("{} (shared)", shortcut.path);
        let mut candidate = stem.clone();
        for suffix in 2.. {
            if tree.resolve(&root, &candidate).await?.is_none()
                && !config
                    .share_shortcuts
                    .iter()
                    .any(|item| item.path == candidate)
            {
                break;
            }
            candidate = format!("{stem} {suffix}");
        }
        config.share_shortcuts[index].path = candidate;
        changed = true;
    }
    Ok(changed)
}

async fn detach_share<S: hashtree_core::Store>(
    config_dir: &Path,
    tree: &hashtree_core::HashTree<S>,
    mut config: AppConfig,
    share_id: NostrIdentityId,
) -> Result<()> {
    let folder = config
        .shared_folder(share_id)
        .context("Share missing")?
        .clone();
    let owner = config
        .profile
        .as_ref()
        .context("Profile required")?
        .profile_id
        == folder.owner_profile_id;
    let projection = crate::primary_merged_view(tree, &config).await?;
    let mut root = crate::primary_merged_root_from_view(tree, &config, &projection)
        .await?
        .root_cid;
    for mount in projection
        .shared_mounts
        .iter()
        .filter(|mount| mount.share_id == share_id)
    {
        if owner && mount.path == folder.source_path {
            continue;
        }
        let parts: Vec<_> = mount.path.split('/').collect();
        let (name, parent) = parts.split_last().context("Invalid shared folder path")?;
        root = tree.remove_entry(&root, parent, name).await?;
    }
    config.remove_shared_folder(share_id);
    config.remove_share_shortcuts_for_share(share_id);
    // Import with the share detached so its last merged content becomes an
    // ordinary owner folder. No previously accepted editor work disappears.
    Daemon::open_with_config(config_dir.to_path_buf(), config)?
        .import_visible_root(root)
        .await?;
    Ok(())
}
