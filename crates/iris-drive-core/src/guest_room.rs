//! Capabilities advertised by the owner's signed snapshot. A guest device never becomes
//! a public member. Its signed contribution travels inside the current encrypted room.
use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, ensure};
use nostr_sdk::Keys;
use serde::{Deserialize, Serialize};

use crate::share_join::ShareJoinLink;
use crate::sharing::{
    ShareAccessGrant, ShareAccessSnapshot, ShareAccessTarget, ShareMemberStatus, ShareRole,
    SharedFolder,
};

pub(crate) mod comments;
pub mod contributors;
pub mod sync;
pub(crate) mod wire;

pub use contributors::{LinkContributor, active_contributors};

pub const LINK_LABEL: &str = "iris-drive/guest-link/v2";
pub const COMMENT_LABEL: &str = "iris-drive/comment-link/v2";

/// Persisted separately from the share's wire representation and signed ACL.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalRoom {
    #[serde(default)]
    pub(crate) device: String,
    #[serde(default)]
    pub(crate) item: Option<String>,
    #[serde(default)]
    pub(crate) links: BTreeSet<String>,
    /// Private author -> capability signing its enrollment.
    #[serde(default)]
    pub(crate) writers: BTreeMap<String, String>,
    /// Admin-verified profiles that published edits through an active v2 edit link.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) contributors: BTreeMap<crate::NostrIdentityId, LinkContributor>,
    /// Only filled from the private sidecar belonging to this active account.
    #[serde(skip)]
    pub(crate) openers: Vec<nostr_sdk::SecretKey>,
}

pub(crate) fn is_marker(grant: &ShareAccessGrant) -> bool {
    matches!(
        grant.display_name.as_deref(),
        Some(LINK_LABEL | COMMENT_LABEL)
    )
}

pub(crate) fn capability_pubkey(access: &ShareAccessSnapshot, pk: &str) -> bool {
    access.grants.iter().any(|grant| {
        is_marker(grant) && matches!(&grant.target,ShareAccessTarget::Pubkey{pubkey} if pubkey==pk)
    })
}

pub(crate) fn link_grants(access: &ShareAccessSnapshot) -> impl Iterator<Item = (&str, ShareRole)> {
    access.grants.iter().filter_map(|grant| {
        let ShareAccessTarget::Pubkey { pubkey } = &grant.target else {
            return None;
        };
        (is_marker(grant)
            && (grant.display_name.as_deref() != Some(COMMENT_LABEL)
                || grant.role == ShareRole::Reader)
            && grant.role != ShareRole::Admin
            && grant.status == ShareMemberStatus::Active
            && !access.devices.contains_key(pubkey)
            && !access.tombstones.contains_key(pubkey))
        .then_some((pubkey.as_str(), grant.role))
    })
}

pub(crate) fn link_role(access: &ShareAccessSnapshot, pk: &str) -> Option<ShareRole> {
    link_grants(access).find_map(|(key, role)| (key == pk).then_some(role))
}

pub(crate) fn matches_link(access: &ShareAccessSnapshot, link: &ShareJoinLink) -> bool {
    let Ok(pk) = link.pubkey() else {
        return false;
    };
    let label = if link.comment {
        COMMENT_LABEL
    } else {
        LINK_LABEL
    };
    link_role(access, &pk) == Some(link.role)
        && access.grants.iter().any(|grant| {
            matches!(&grant.target, ShareAccessTarget::Pubkey {pubkey} if pubkey == &pk)
                && grant.display_name.as_deref() == Some(label)
                && grant.status == ShareMemberStatus::Active
        })
}

pub(crate) fn enable(
    folder: &mut SharedFolder,
    signer: &Keys,
    link: &ShareJoinLink,
    now: i64,
) -> Result<()> {
    ensure!(
        crate::shared_folder_app_key_can_admin(folder, &signer.public_key().to_hex()),
        "Only an admin can enable a link"
    );
    let pk = link.pubkey()?;
    if matches_link(&folder.access, link) {
        return Ok(());
    }
    ensure!(
        !folder.access.devices.contains_key(&pk)
            && !folder
                .access
                .grants
                .iter()
                .any(|g| matches!(&g.target, ShareAccessTarget::Pubkey {pubkey} if pubkey == &pk)),
        "Invalid link key"
    );
    folder.access.grants.push(ShareAccessGrant {
        target: ShareAccessTarget::Pubkey { pubkey: pk },
        status: ShareMemberStatus::Active,
        role: link.role,
        display_name: Some(
            if link.comment {
                COMMENT_LABEL
            } else {
                LINK_LABEL
            }
            .into(),
        ),
        representative_npub_hint: None,
    });
    let time = now.max(folder.access.updated_at.saturating_add(1));
    crate::sharing::rotate_link_epoch(folder, signer, time)?;
    Ok(())
}

#[must_use]
pub fn held_role(folder: &SharedFolder, device: &str) -> Option<ShareRole> {
    (device == folder.guest_room.device)
        .then(|| {
            folder
                .guest_room
                .links
                .iter()
                .filter_map(|pk| link_role(&folder.access, pk))
                .reduce(ShareRole::strongest)
        })
        .flatten()
}

#[must_use]
pub fn local_can_write(folder: &SharedFolder, device: &str) -> bool {
    crate::shared_folder_app_key_can_write_roots(folder, device)
        || held_role(folder, device) == Some(ShareRole::Editor)
}

#[must_use]
pub fn projection_writers(folder: &SharedFolder) -> Vec<String> {
    let mut keys: BTreeSet<_> = crate::shared_folder_authorized_writer_pubkeys(folder)
        .into_iter()
        .collect();
    keys.extend(
        folder
            .guest_room
            .writers
            .iter()
            .filter_map(|(writer, grant)| {
                (link_role(&folder.access, grant) == Some(ShareRole::Editor))
                    .then_some(writer.clone())
            }),
    );
    if held_role(folder, &folder.guest_room.device) == Some(ShareRole::Editor) {
        keys.insert(folder.guest_room.device.clone());
    }
    keys.into_iter().collect()
}

pub fn open_drive_root(
    config: &crate::AppConfig,
    event: &nostr_sdk::Event,
    device: &Keys,
) -> Result<(String, String, String, crate::AppKeyRootRef), crate::nostr_events::WireError> {
    use crate::nostr_events::{
        WireError, parse_drive_root_event_for_device, parse_drive_root_event_preview,
    };
    match parse_drive_root_event_for_device(event, device) {
        Err(WireError::RootKeyUnavailable) => {
            let header = parse_drive_root_event_preview(event)?;
            let folder = header
                .root_scope_id
                .parse()
                .ok()
                .and_then(|id| config.shared_folder(id))
                .ok_or(WireError::RootKeyUnavailable)?;
            if header.drive_id != crate::PRIMARY_DRIVE_ID
                || !crate::shared_folder_app_key_can_write_roots(folder, &header.app_key_pubkey_hex)
            {
                return Err(WireError::RootKeyUnavailable);
            }
            folder
                .guest_room
                .openers
                .iter()
                .find_map(|s| parse_drive_root_event_for_device(event, &Keys::new(s.clone())).ok())
                .ok_or(WireError::RootKeyUnavailable)
        }
        result => result,
    }
}
