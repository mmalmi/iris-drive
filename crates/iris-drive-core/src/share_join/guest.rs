//! Removing v2 guest links and optionally promoting verified link contributors
//! into permanent direct editors in the same ACL epoch rotation.
use std::collections::BTreeSet;

use anyhow::{Context, Result};

use crate::sharing::ShareRole;
use crate::{AppConfig, NostrIdentityId};

/// Remove active v2 link grant(s) for `id`, promoting any requested verified
/// contributors from `keep_contributors` into permanent direct `Editor`s before
/// rotating the key epoch. Returns newly added app-key pubkeys to notify.
pub(crate) fn remove_links(
    config: &mut AppConfig,
    dir: &std::path::Path,
    id: NostrIdentityId,
    role: Option<(ShareRole, bool)>,
    keep_contributors: &[NostrIdentityId],
    now: i64,
) -> Result<Vec<String>> {
    let key = crate::AppKey::load(crate::paths::key_path_in(dir))?;
    let folder = config
        .shared_folders
        .iter_mut()
        .find(|folder| folder.share_id == id)
        .context("Share missing")?;
    anyhow::ensure!(
        crate::shared_folder_app_key_can_admin(folder, &key.keys().public_key().to_hex()),
        "Only an administrator can remove links"
    );
    let removed: BTreeSet<_> = crate::guest_room::link_grants(&folder.access)
        .filter_map(|(pk, granted)| {
            let comment = folder.access.grants.iter().any(|g| {
                g.display_name.as_deref() == Some(crate::guest_room::COMMENT_LABEL)
                    && matches!(&g.target, crate::sharing::ShareAccessTarget::Pubkey { pubkey } if pubkey == pk)
            });
            role.is_none_or(|selected| selected == (granted, comment))
                .then(|| pk.to_owned())
        })
        .collect();
    if removed.is_empty() {
        return Ok(Vec::new());
    }
    let let_in = crate::guest_room::contributors::stage_promotions(
        folder,
        key.keys(),
        keep_contributors,
        Some(&removed),
        now,
    )?;
    folder.access.grants.retain(|g| {
        !matches!(&g.target, crate::sharing::ShareAccessTarget::Pubkey { pubkey } if removed.contains(pubkey))
    });
    crate::guest_room::contributors::prune_for_removed_grants(folder, &removed);
    crate::sharing::rotate_link_epoch(
        folder,
        key.keys(),
        now.max(folder.access.updated_at.saturating_add(1)),
    )?;
    // Retired v2 credentials are inert under the new ACL. Keeping the old
    // sidecar until commit lets a failed comment checkpoint leave access intact.
    Ok(let_in)
}
