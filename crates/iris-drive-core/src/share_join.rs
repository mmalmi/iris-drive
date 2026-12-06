//! Join links: the link-first way to share a folder.
//!
//! Links are v2 bearer capabilities granted through the administrator's signed
//! snapshot. Private writer heads sync edits while the owner is offline.
//!
//! The wire format matches Iris Drive web (`src/drive/shareJoinLink.ts`), so a
//! link made in either opens in the other.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use nostr_sdk::{Event, Keys, SecretKey};
use serde::{Deserialize, Serialize};

use crate::NostrIdentityId;
use crate::sharing::{
    ShareRole, SharedFolder, SharingError, parse_share_access_snapshot_event,
    shared_folder_app_key_can_admin,
};

pub mod apply;
pub mod guest;
pub mod store;
pub mod subscriptions;
pub use apply::{
    ShareJoinEventOutcome, ShareJoinSyncReport, apply_online_share_join_event,
    apply_share_join_event, complete_share_join, is_share_join_event, record_share_join,
    share_join_filters, sync_share_joins_once,
};
pub use store::{PendingShareJoin, ShareJoinStore};
pub use subscriptions::{
    ShareRelaySubscriptionState, refresh_share_relay_subscriptions, share_relay_filters,
};

pub const SHARE_JOIN_ROUTE: &str = "/share-join/";
pub const SHARE_JOIN_WEB_ORIGIN: &str = "https://drive.iris.to";
const MAX_NAME_CHARS: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareJoinLink {
    pub v: u8,
    pub share_id: NostrIdentityId,
    pub owner_profile_id: NostrIdentityId,
    /// The admin device whose signed access list the visitor trusts.
    pub admin: String,
    pub name: String,
    pub role: ShareRole,
    /// Guest capability marker (`true` for v2 links).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub guest: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub comment: bool,
    /// The link's own secret key, hex.
    pub key: String,
    /// A document to open inside the folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc: Option<String>,
}

impl ShareJoinLink {
    /// A new v2 link for `role` on `folder`, anchored to the admin device `admin`.
    pub fn new(folder: &SharedFolder, admin: &str, role: ShareRole) -> Result<Self, SharingError> {
        if role == ShareRole::Admin {
            return Err(SharingError::Invite(
                "links can only add viewers or editors".into(),
            ));
        }
        let source_name = folder.source_path.rsplit('/').next().unwrap_or("");
        let doc = folder.guest_room.item.clone().or_else(|| {
            crate::link_shares::is_document_folder_name(source_name).then(|| source_name.to_owned())
        });
        Ok(Self {
            v: 2,
            share_id: folder.share_id,
            owner_profile_id: folder.owner_profile_id,
            admin: admin.to_ascii_lowercase(),
            name: folder.display_name.clone(),
            role,
            guest: true,
            comment: false,
            key: Keys::generate().secret_key().to_secret_hex(),
            doc,
        })
    }

    /// The public key of this capability link.
    pub fn pubkey(&self) -> Result<String, SharingError> {
        Ok(self.keys()?.public_key().to_hex())
    }

    fn keys(&self) -> Result<Keys, SharingError> {
        SecretKey::from_hex(&self.key)
            .map(Keys::new)
            .map_err(|error| SharingError::Invite(error.to_string()))
    }

    #[must_use]
    pub fn url(&self) -> String {
        self.url_at(SHARE_JOIN_WEB_ORIGIN)
    }

    #[must_use]
    pub fn url_at(&self, origin: &str) -> String {
        let json = serde_json::to_vec(self).unwrap_or_default();
        format!(
            "{}/#{SHARE_JOIN_ROUTE}{}",
            origin.trim_end_matches('/'),
            URL_SAFE_NO_PAD.encode(json)
        )
    }

    pub fn parse(input: &str) -> Result<Self, SharingError> {
        let input = input.trim();
        let payload = input
            .split_once(SHARE_JOIN_ROUTE)
            .map_or(input, |(_, payload)| payload);
        let payload = payload
            .split(['?', '#'])
            .next()
            .unwrap_or_default()
            .trim_end_matches('=');
        let invalid = || SharingError::Invite("This link is not valid".into());
        let bytes = URL_SAFE_NO_PAD.decode(payload).map_err(|_| invalid())?;
        let link: Self = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        if link.v == 1 {
            return Err(SharingError::Invite(
                "This older invite link is no longer supported. Ask for a new link.".into(),
            ));
        }
        if link.v != 2
            || !link.guest
            || link.share_id == link.owner_profile_id
            || (link.comment && link.role != ShareRole::Reader)
            || link.role == ShareRole::Admin
            || !is_hex32(&link.admin)
            || !is_hex32(&link.key)
            || link.doc.as_deref().is_some_and(|doc| {
                doc.is_empty()
                    || doc.len() > 255
                    || matches!(doc, "." | "..")
                    || doc.contains(['/', '\\', '\0'])
            })
        {
            return Err(invalid());
        }
        link.pubkey().map_err(|_| invalid())?;
        Ok(link)
    }

    /// Whether `input` looks like a join link rather than another kind of invite.
    #[must_use]
    pub fn is_link(input: &str) -> bool {
        input.contains(SHARE_JOIN_ROUTE)
    }

    #[must_use]
    pub fn display_name(&self) -> String {
        let name = self.name.trim();
        if name.is_empty() {
            "Shared folder".to_owned()
        } else {
            name.chars().take(MAX_NAME_CHARS).collect()
        }
    }
}

fn is_hex32(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// What a device already trusts about a folder it does not have yet: which
/// folder it is, and the admin device whose signed access list to start
/// from. A join link carries one; so does the profile's list of its shared
/// folders, for the profile's other devices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareAnchor {
    pub share_id: NostrIdentityId,
    pub owner_profile_id: NostrIdentityId,
    pub admin: String,
    pub name: String,
}

impl ShareAnchor {
    /// Whether `event` is the access list of this folder as signed by its
    /// trusted admin, whoever it lets in.
    #[must_use]
    pub fn signed(&self, event: &Event) -> bool {
        event.pubkey.to_hex() == self.admin
            && parse_share_access_snapshot_event(event)
                .is_ok_and(|snapshot| snapshot.content.resource_id == self.share_id)
    }
}

impl ShareJoinLink {
    #[must_use]
    pub fn anchor(&self) -> ShareAnchor {
        ShareAnchor {
            share_id: self.share_id,
            owner_profile_id: self.owner_profile_id,
            admin: self.admin.clone(),
            name: self.display_name(),
        }
    }
}

/// The visitor's side: turn the admin's signed access list into a folder this
/// device can open with a v2 link. Only a list signed by the admin named in
/// the link is trusted as the starting point.
#[must_use]
pub fn shared_folder_from_access_event_for_join(
    link: &ShareJoinLink,
    event: &Event,
    app_pubkey: &str,
) -> Option<SharedFolder> {
    if link.v != 2 || !link.guest {
        return None;
    }
    let mut folder = anchored_folder(&link.anchor(), event)?;
    let pubkey = link.pubkey().ok()?;
    if !crate::guest_room::matches_link(&folder.access, link)
        || !folder
            .access_projection()
            .members
            .get(&link.owner_profile_id.to_string())
            .is_some_and(|m| m.role == ShareRole::Admin && m.is_active())
    {
        return None;
    }
    folder.guest_room.item.clone_from(&link.doc);
    folder.local_role = link.role;
    app_pubkey.clone_into(&mut folder.guest_room.device);
    folder.guest_room.links.insert(pubkey);
    Some(folder)
}

/// The trusted admin's signed access list as a folder this device can open,
/// once the list includes this device as a direct member.
#[must_use]
pub fn shared_folder_from_access_event(
    anchor: &ShareAnchor,
    event: &Event,
    app_pubkey: &str,
) -> Option<SharedFolder> {
    authorize_direct(anchored_folder(anchor, event)?, app_pubkey)
}

fn anchored_folder(anchor: &ShareAnchor, event: &Event) -> Option<SharedFolder> {
    if event.pubkey.to_hex() != anchor.admin {
        return None;
    }
    let snapshot = parse_share_access_snapshot_event(event).ok()?;
    if snapshot.content.resource_id != anchor.share_id {
        return None;
    }
    let folder = SharedFolder {
        guest_room: crate::guest_room::LocalRoom::default(),
        share_id: anchor.share_id,
        owner_profile_id: anchor.owner_profile_id,
        source_path: String::new(),
        display_name: anchor.name.clone(),
        // Replaced below by the role the access list gives this device.
        local_role: ShareRole::Reader,
        access: snapshot.content,
        pending_invites: std::collections::BTreeMap::default(),
        app_key_roots: std::collections::BTreeMap::default(),
    };
    if !shared_folder_app_key_can_admin(&folder, &anchor.admin) {
        return None;
    }
    Some(folder)
}

fn authorize_direct(mut folder: SharedFolder, app_pubkey: &str) -> Option<SharedFolder> {
    let member = folder.active_member_for_app_key(app_pubkey)?;
    if !folder.projection().active_facets.contains_key(app_pubkey) {
        return None;
    }
    folder.local_role = member.role;
    Some(folder)
}

#[cfg(test)]
#[path = "share_join/tests.rs"]
mod tests;
