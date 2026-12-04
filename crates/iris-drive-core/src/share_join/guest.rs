//! Access acquired through removable links is local to the device that issues
//! them. The effective role goes into the ordinary native/web access snapshot.
use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result};
use nostr_sdk::Keys;
use serde::{Deserialize, Serialize};

use crate::sharing::{ShareMemberStatus, ShareRole, SharedFolder, set_shared_folder_member_role};
use crate::{AppConfig, NostrIdentityId};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestAccess {
    /// The signed initial roster known for each previously admitted profile.
    #[serde(default)]
    pub(super) roster_genesis: BTreeMap<NostrIdentityId, String>,
    /// Public keys only. Credentials remain in the private join store.
    pub active: BTreeMap<String, ShareRole>,
    #[serde(default)]
    members: BTreeMap<NostrIdentityId, MemberAccess>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct MemberAccess {
    direct: Option<ShareRole>,
    links: BTreeSet<String>,
    #[serde(default)]
    blocked: BTreeSet<String>,
}

impl MemberAccess {
    fn role(&self, active: &BTreeMap<String, ShareRole>) -> Option<ShareRole> {
        self.links
            .iter()
            .filter_map(|key| active.get(key).copied())
            .chain(self.direct)
            .reduce(ShareRole::strongest)
    }
}

impl GuestAccess {
    pub(super) fn admit(
        &mut self,
        key: &str,
        profile: NostrIdentityId,
        current: Option<ShareRole>,
    ) -> Option<(ShareRole, bool)> {
        let role = *self.active.get(key)?;
        let member = self.members.entry(profile).or_insert_with(|| MemberAccess {
            direct: current,
            ..Default::default()
        });
        let changed_externally = member.role(&self.active) != current;
        if changed_externally {
            // Another administrator explicitly changed this person's access.
            member.direct = current;
            member.blocked.extend(member.links.iter().cloned());
            member.links.clear();
        }
        if member.blocked.contains(key) {
            return current.map(|role| (role, changed_externally));
        }
        let new_link = member.links.insert(key.to_owned());
        Some((
            current.map_or(role, |direct| ShareRole::strongest(direct, role)),
            new_link || changed_externally,
        ))
    }

    pub fn set_direct(
        &mut self,
        profile: NostrIdentityId,
        role: Option<ShareRole>,
        override_links: bool,
    ) {
        if let Some(member) = self.members.get_mut(&profile) {
            member.direct = role;
            if override_links {
                member.blocked.extend(self.active.keys().cloned());
                member.links.clear();
            }
        }
    }

    pub fn remove(
        &mut self,
        folder: &mut SharedFolder,
        keys: &Keys,
        selected: Option<ShareRole>,
        now: i64,
    ) -> Result<()> {
        let remaining = self
            .active
            .iter()
            .filter(|(_, role)| selected.is_some_and(|removed| removed != **role))
            .map(|(key, role)| (key.clone(), *role))
            .collect::<BTreeMap<_, _>>();
        let mut lost = BTreeSet::new();
        let members = folder.access_projection().members;
        for (profile, member) in &mut self.members {
            let before = member.role(&self.active);
            member.links.retain(|key| remaining.contains_key(key));
            member.blocked.retain(|key| remaining.contains_key(key));
            let current = members
                .get(&profile.to_string())
                .filter(|m| m.status == ShareMemberStatus::Active)
                .map(|m| m.role);
            if current != before {
                member.direct = current;
                member.links.clear();
                continue;
            }
            let after = member.role(&remaining);
            if before == after {
                continue;
            }
            if let Some(role) = after {
                set_shared_folder_member_role(folder, keys, *profile, role, now)?;
            } else {
                lost.insert(*profile);
            }
        }
        crate::sharing::expire_guest_grants(folder, keys, &lost, now)?;
        self.active = remaining;
        self.members
            .retain(|_, member| !member.links.is_empty() || !member.blocked.is_empty());
        Ok(())
    }
}

pub(crate) fn remove_links(
    config: &mut AppConfig,
    dir: &std::path::Path,
    id: NostrIdentityId,
    role: Option<(ShareRole, bool)>,
    now: i64,
) -> Result<()> {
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
    let mut store = super::ShareJoinStore::load(dir)?;
    let removed: BTreeSet<_> = crate::guest_room::link_grants(&folder.access)
        .filter_map(|(pk,granted)| {
            let comment=folder.access.grants.iter().any(|g| g.display_name.as_deref()==Some(crate::guest_room::COMMENT_LABEL) && matches!(&g.target,crate::sharing::ShareAccessTarget::Pubkey{pubkey} if pubkey==pk));
            role.is_none_or(|selected| selected==(granted,comment)).then(||pk.to_owned())
        }).collect();
    if !removed.is_empty() {
        folder.access.grants.retain(|g| !matches!(&g.target,crate::sharing::ShareAccessTarget::Pubkey{pubkey} if removed.contains(pubkey)));
        crate::sharing::rotate_link_epoch(
            folder,
            key.keys(),
            now.max(folder.access.updated_at.saturating_add(1)),
        )?;
    }
    let legacy_role = role.map(|(r, _)| r);
    let removing_legacy =
        role.is_none() || (removed.is_empty() && role.is_some_and(|(_, comment)| !comment));
    if removing_legacy && let Some(access) = config.guest_access.get_mut(&id) {
        access.remove(folder, key.keys(), legacy_role, now)?;
    }
    // Retired v2 credentials are inert under the new ACL. Keeping the old
    // sidecar until commit lets a failed comment checkpoint leave access intact.
    if removing_legacy {
        store
            .links
            .retain(|l| l.share_id != id || l.v == 2 || legacy_role.is_some_and(|r| r != l.role));
        store.save(dir)?;
    }
    Ok(())
}
