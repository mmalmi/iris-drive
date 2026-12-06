use std::path::Path;

use anyhow::{Context, Result};

use super::ShareActionMetadata;
use crate::config::AppConfig;
use crate::nostr_identity::NostrIdentityId;
use crate::paths::key_path_in;
use crate::sharing::ShareRole;

pub(super) fn create_share_join_link(
    config_dir: &Path,
    config: &mut AppConfig,
    share_id: NostrIdentityId,
    role: ShareRole,
    comment: bool,
    now: i64,
) -> Result<ShareActionMetadata> {
    let admin = config
        .profile
        .as_ref()
        .context("profile is required before sharing")?
        .app_key_pubkey
        .clone();
    let folder = config.shared_folder(share_id).context("Share missing")?;
    anyhow::ensure!(
        crate::shared_folder_app_key_can_admin(folder, &admin),
        "Only people who manage this folder can make links to it"
    );
    let mut store = crate::share_join::ShareJoinStore::load(config_dir)?;
    // A crash after disabling a link can leave the retired secret in the
    // sidecar. Never reuse it on explicit re-creation.
    store.links.retain(|link| {
        link.v == 2
            && (link.share_id != share_id || crate::guest_room::matches_link(&folder.access, link))
    });
    if comment {
        let item = folder
            .guest_room
            .item
            .as_deref()
            .or_else(|| folder.source_path.rsplit('/').next())
            .unwrap_or_default();
        anyhow::ensure!(
            crate::link_shares::is_document_folder_name(item)
                && !item.to_ascii_lowercase().ends_with(".irisform"),
            "Comment links are available for documents, sheets and slides"
        );
    }
    let (link, created) = store.link_for(folder, &admin, role, comment)?;
    let signer = crate::AppKey::load(key_path_in(config_dir))?;
    let folder = config
        .shared_folders
        .iter_mut()
        .find(|f| f.share_id == share_id)
        .context("Share missing")?;
    crate::guest_room::enable(folder, signer.keys(), &link, now)?;
    if created {
        store.save(config_dir)?;
    }
    Ok(ShareActionMetadata {
        share_id: Some(share_id),
        role: Some(role),
        share_join_link: Some(link.url()),
        ..ShareActionMetadata::default()
    })
}

pub(super) fn remove_share_join_link(
    config_dir: &Path,
    config: &mut AppConfig,
    share_id: NostrIdentityId,
    role: Option<(ShareRole, bool)>,
    keep_contributors: &[NostrIdentityId],
    now: i64,
) -> Result<ShareActionMetadata> {
    let let_in = crate::share_join::guest::remove_links(
        config,
        config_dir,
        share_id,
        role,
        keep_contributors,
        now,
    )?;
    if !let_in.is_empty() {
        crate::share_added::outbox::owe_share_added_notices(config_dir, &[(share_id, let_in)])?;
    }
    Ok(ShareActionMetadata {
        share_id: Some(share_id),
        ..ShareActionMetadata::default()
    })
}

pub(super) fn promote_link_contributor(
    config_dir: &Path,
    config: &mut AppConfig,
    share_id: NostrIdentityId,
    profile_id: NostrIdentityId,
    now: i64,
) -> Result<ShareActionMetadata> {
    let signer = crate::AppKey::load(key_path_in(config_dir))?;
    let folder = config
        .shared_folders
        .iter_mut()
        .find(|f| f.share_id == share_id)
        .context("Share missing")?;
    let let_in =
        crate::guest_room::contributors::promote_one(folder, signer.keys(), profile_id, now)?;
    if !let_in.is_empty() {
        crate::share_added::outbox::owe_share_added_notices(config_dir, &[(share_id, let_in)])?;
    }
    Ok(ShareActionMetadata {
        share_id: Some(share_id),
        profile_id: Some(profile_id),
        role: Some(ShareRole::Editor),
        ..ShareActionMetadata::default()
    })
}
