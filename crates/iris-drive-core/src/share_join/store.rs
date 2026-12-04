//! Join links this device answers, and links it asked to join, kept in a
//! private file beside the config. Links carry secret keys, so they never go
//! into `config.toml` or onto relays.

use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::ShareJoinLink;
use crate::NostrIdentityId;
use crate::sharing::{ShareRole, SharedFolder};

pub const SHARE_JOINS_FILE: &str = "share-joins.json";

/// A link this device opened and asked to join with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingShareJoin {
    pub link: ShareJoinLink,
    pub requested_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareJoinStore {
    /// Links made on this device; it lets in whoever asks with one.
    #[serde(default)]
    pub links: Vec<ShareJoinLink>,
    /// Folders this device asked to join and is waiting to be let into.
    #[serde(default)]
    pub pending: Vec<PendingShareJoin>,
    #[serde(default)]
    pub received: Vec<ShareJoinLink>,
    #[serde(default)]
    pub ready: std::collections::BTreeSet<String>,
    #[serde(default)]
    pub streams: std::collections::BTreeMap<String, crate::guest_room::sync::Stream>,
}

impl ShareJoinStore {
    pub fn load(config_dir: &Path) -> Result<Self> {
        let path = config_dir.join(SHARE_JOINS_FILE);
        match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .with_context(|| format!("reading {}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error).with_context(|| format!("reading {}", path.display())),
        }
    }

    pub fn save(&self, config_dir: &Path) -> Result<()> {
        let path = config_dir.join(SHARE_JOINS_FILE);
        let bytes = serde_json::to_vec_pretty(self)?;
        crate::atomic_file::atomic_write_private(&path, &bytes)
            .with_context(|| format!("writing {}", path.display()))
    }

    /// The link for `role`, made on first use and the same one every time after.
    pub fn link_for(
        &mut self,
        folder: &SharedFolder,
        admin: &str,
        role: ShareRole,
        comment: bool,
    ) -> Result<(ShareJoinLink, bool)> {
        if let Some(link) = self.links.iter().find(|link| {
            link.v == 2
                && link.comment == comment
                && link.share_id == folder.share_id
                && link.role == role
                && link.admin == admin
        }) {
            return Ok((link.clone(), false));
        }
        let mut link = ShareJoinLink::new(folder, admin, role)?;
        link.comment = comment;
        self.links.push(link.clone());
        Ok((link, true))
    }

    /// Look up a usable link without creating or reactivating a credential.
    #[must_use]
    pub fn existing_url(
        &self,
        config: &crate::AppConfig,
        folder: &SharedFolder,
        admin: &str,
        role: ShareRole,
    ) -> Option<String> {
        self.existing_permission_url(config, folder, admin, role, false)
    }

    pub fn existing_permission_url(
        &self,
        _config: &crate::AppConfig,
        folder: &SharedFolder,
        admin: &str,
        role: ShareRole,
        comment: bool,
    ) -> Option<String> {
        if !crate::shared_folder_app_key_can_admin(folder, admin) {
            return None;
        }
        self.links
            .iter()
            .find(|l| {
                l.v == 2
                    && l.admin == admin
                    && l.share_id == folder.share_id
                    && l.role == role
                    && l.comment == comment
                    && crate::guest_room::matches_link(&folder.access, l)
                    && l.pubkey().is_ok_and(|pk| self.ready.contains(&pk))
            })
            .map(ShareJoinLink::url)
    }

    /// Forget this device’s link credentials after the share is removed.
    pub fn disable_links(&mut self, share_id: NostrIdentityId) -> bool {
        let before = self.links.len();
        self.links.retain(|link| link.share_id != share_id);
        before != self.links.len()
    }

    #[must_use]
    pub fn links_for(&self, share_id: NostrIdentityId) -> Vec<&ShareJoinLink> {
        self.links
            .iter()
            .filter(|link| link.share_id == share_id)
            .collect()
    }

    #[must_use]
    pub fn link_signed_by(&self, pubkey: &str) -> Option<&ShareJoinLink> {
        self.links
            .iter()
            .find(|link| link.v == 1 && link.pubkey().is_ok_and(|key| key == pubkey))
    }

    #[must_use]
    pub fn link_pubkeys(&self, admin: &str) -> Vec<String> {
        let mut keys = self
            .links
            .iter()
            .filter(|link| link.v == 1 && link.admin == admin)
            .filter_map(|link| link.pubkey().ok())
            .collect::<Vec<_>>();
        keys.sort();
        keys.dedup();
        keys
    }

    pub fn record_pending(&mut self, link: ShareJoinLink, requested_at: i64) {
        self.pending
            .retain(|item| item.link.share_id != link.share_id);
        self.pending.push(PendingShareJoin { link, requested_at });
    }

    pub fn finish_pending(&mut self, share_id: NostrIdentityId) -> bool {
        let before = self.pending.len();
        self.pending.retain(|item| item.link.share_id != share_id);
        before != self.pending.len()
    }
}
