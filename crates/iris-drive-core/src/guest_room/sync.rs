//! Private editor discovery and synchronization over replaceable relay heads.
use std::{collections::BTreeMap, path::Path, time::Duration};

use anyhow::{Context, Result, ensure};
use nostr_sdk::{Client, Event, Filter, Keys, Kind, PublicKey, SecretKey, Timestamp, nips::nip44};
use serde::{Deserialize, Serialize};

use super::{
    link_grants, matches_link,
    wire::{self, Epoch},
};
use crate::{
    AppConfig, AppKey, Daemon, NostrIdentityId, ShareRole, SharedFolder,
    config_lock::ConfigMutationLock,
    paths::{config_path_in, key_path_in},
    share_join::ShareJoinStore,
};

fn epochs(folder: &SharedFolder, device: &Keys) -> Vec<Epoch> {
    if link_grants(&folder.access).next().is_none() {
        return vec![];
    }
    let direct = folder
        .projection()
        .active_facets
        .contains_key(&device.public_key().to_hex());
    let keys = std::iter::once(device.secret_key())
        .filter(|_| direct)
        .chain(folder.guest_room.openers.iter())
        .collect::<Vec<_>>();
    folder
        .access
        .key_epochs
        .values()
        .rev()
        .filter_map(|epoch| {
            let signer = PublicKey::from_hex(&epoch.signed_by_pubkey).ok()?;
            keys.iter().find_map(|k| {
                let pk = Keys::new((*k).clone()).public_key().to_hex();
                let wrap = epoch.wrapped_secrets.get(&pk)?;
                let secret = nip44::decrypt_to_bytes(k, &signer, wrap).ok()?;
                (secret.len() == 32).then(|| Epoch::from_secret(&secret))
            })
        })
        .collect()
}

fn routes(config: &AppConfig, device: &Keys) -> BTreeMap<String, (NostrIdentityId, Epoch)> {
    config
        .shared_folders
        .iter()
        .flat_map(|f| {
            epochs(f, device)
                .into_iter()
                .map(move |e| (e.topic.clone(), (f.share_id, e)))
        })
        .collect()
}

#[must_use]
pub fn filters(config: &AppConfig, device: &Keys) -> Vec<Filter> {
    routes(config, device)
        .into_keys()
        .map(|topic| Filter::new().kind(Kind::Custom(30078)).identifier(topic))
        .collect()
}

/// Apply only enrolled private authors; public raw roots take the direct-member path.
fn apply(
    folder: &mut SharedFolder,
    epoch: &Epoch,
    event: &Event,
    device: &Keys,
) -> Option<(bool, Option<String>)> {
    let head = wire::open(folder, epoch, event, device).ok()?;
    // The device's own pending write is authoritative locally.
    if head.writer == device.public_key().to_hex() {
        return Some((false, None));
    }
    if !folder.guest_room.writers.contains_key(&head.writer)
        && folder.guest_room.writers.len() >= 4096
    {
        return None;
    }
    let before = folder
        .guest_room
        .writers
        .insert(head.writer.clone(), head.grant.clone());
    let mut changed = before.as_ref() != Some(&head.grant);
    let mut cid = None;
    if let Some(root) = head.root
        && folder
            .app_key_roots
            .get(&head.writer)
            .is_none_or(|old| root.is_newer_than(old))
    {
        cid = Some(root.root_cid.clone());
        folder.app_key_roots.insert(head.writer, root);
        changed = true;
    }
    if let Some(contributor) = head.contributor {
        changed |= super::contributors::record(folder, contributor);
    }
    Some((changed, cid))
}

pub async fn receive(dir: &Path, event: &Event) -> Result<Option<bool>> {
    if event.kind != Kind::Custom(30078) || event.tags.identifier().is_none_or(|s| s.len() != 64) {
        return Ok(None);
    }
    let _lock = ConfigMutationLock::acquire(dir).await?;
    let mut config = AppConfig::load_or_default(config_path_in(dir))?;
    let device = AppKey::load(key_path_in(dir))?;
    let Some((id, epoch)) =
        routes(&config, device.keys()).remove(event.tags.identifier().unwrap_or_default())
    else {
        return Ok(None);
    };
    let folder = config
        .shared_folders
        .iter_mut()
        .find(|f| f.share_id == id)
        .context("Folder disappeared")?;
    let (changed, cid) = apply(folder, &epoch, event, device.keys()).unwrap_or_default();
    if let Some(cid) = cid {
        crate::network_sync::download_roots_over_blossom(dir, &config, &[cid]).await?;
    }
    if changed {
        config.save(config_path_in(dir))?;
    }
    Ok(Some(changed))
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stream {
    pub key: String,
    #[serde(default)]
    pub confirmed: String,
    #[serde(default)]
    pub at: u64,
}

/// Upload and publish at most one head per changed root/epoch. The device signer is only inside the ciphertext.
pub async fn publish(client: &Client, dir: &Path, id: NostrIdentityId) -> Result<bool> {
    let device = AppKey::load(key_path_in(dir))?;
    let device = device.keys();
    let device_pk = device.public_key().to_hex();
    let (folder, epoch, link, stream, marker, at, blossom, evidence) = {
        let _lock = ConfigMutationLock::acquire(dir).await?;
        let config = AppConfig::load_or_default(config_path_in(dir))?;
        let f = config.shared_folder(id).context("Share missing")?;
        if crate::shared_folder_app_key_can_write_roots(f, &device_pk)
            || super::held_role(f, &device_pk) != Some(ShareRole::Editor)
        {
            return Ok(false);
        }
        let mut store = ShareJoinStore::load(dir)?;
        let link = store
            .received
            .iter()
            .find(|l| l.share_id == id && l.role == ShareRole::Editor && matches_link(&f.access, l))
            .context("Edit link missing")?
            .clone();
        let epoch = epochs(f, device)
            .into_iter()
            .next()
            .context("Current share key is unavailable")?;
        let has_root = f.app_key_roots.contains_key(&device_pk);
        let admins_tag = if has_root {
            super::contributors::admin_pubkeys(f).join(",")
        } else {
            String::new()
        };
        let display_name = if has_root {
            crate::share_actions::name_to_share(&config)
        } else {
            None
        };
        let marker = format!(
            "{}:{}:{}:{}:{}",
            epoch.topic,
            link.pubkey()?,
            f.app_key_roots
                .get(&device_pk)
                .map_or("", |r| r.root_cid.as_str()),
            admins_tag,
            display_name.as_deref().unwrap_or("")
        );
        let stream = store
            .streams
            .entry(format!("{id}/{device_pk}"))
            .or_insert_with(|| Stream {
                key: Keys::generate().secret_key().to_secret_hex(),
                ..Default::default()
            });
        if stream.confirmed == marker {
            return Ok(false);
        }
        stream.at = Timestamp::now().as_secs().max(stream.at.saturating_add(1));
        let at = stream.at;
        let signer = Keys::new(SecretKey::from_hex(&stream.key)?);
        let evidence = if has_root {
            config.profile.as_ref().and_then(|state| {
                crate::sharing::share_recipient_profile_evidence_for_app_key(
                    state.profile_id,
                    &state.profile_roster_ops,
                    device,
                    display_name,
                    i64::try_from(at).unwrap_or(i64::MAX),
                )
                .ok()
            })
        } else {
            None
        };
        store.save(dir)?;
        (
            f.clone(),
            epoch,
            Keys::new(SecretKey::from_hex(&link.key)?),
            signer,
            marker,
            at,
            config.blossom_servers.clone(),
            evidence,
        )
    };
    if let Some(root) = folder.app_key_roots.get(&device_pk) {
        ensure!(
            !blossom.is_empty(),
            "A storage server is required to share files while Drive is closed"
        );
        let daemon = Daemon::open(dir)?;
        let blossom = crate::blossom_sync_client(device.clone(), &blossom);
        crate::blossom_sync::upload_tree(
            daemon.tree(),
            &hashtree_core::Cid::parse(&root.root_cid)?,
            &blossom,
        )
        .await?;
    }
    let event = wire::create(
        &folder,
        &epoch,
        device,
        &stream,
        &link,
        Timestamp::from(at),
        evidence.as_ref(),
    )?;
    let _lock = ConfigMutationLock::acquire(dir).await?;
    let config = AppConfig::load_or_default(config_path_in(dir))?;
    let current = config.shared_folder(id).context("Share missing")?;
    ensure!(
        current.access == folder.access,
        "Sharing permissions changed during publication"
    );
    let result = tokio::time::timeout(Duration::from_secs(15), client.send_event(&event)).await??;
    ensure!(
        !result.success.is_empty(),
        "No relay accepted the private edit"
    );
    let mut store = ShareJoinStore::load(dir)?;
    if let Some(s) = store
        .streams
        .get_mut(&format!("{id}/{device_pk}"))
        && s.at == at
    {
        s.confirmed = marker;
        store.save(dir)?;
    }
    Ok(true)
}

pub(crate) async fn refresh_folder(
    client: &Client,
    dir: &Path,
    id: NostrIdentityId,
    timeout: Duration,
) -> Result<()> {
    let _lock = ConfigMutationLock::acquire(dir).await?;
    let mut config = AppConfig::load_or_default(config_path_in(dir))?;
    let keys = AppKey::load(key_path_in(dir))?;
    let folder = config
        .shared_folders
        .iter_mut()
        .find(|f| f.share_id == id)
        .context("Share missing")?;
    let mut changed = false;
    let mut roots = Vec::new();
    for epoch in epochs(folder, keys.keys()) {
        let filter = Filter::new()
            .kind(Kind::Custom(30078))
            .identifier(epoch.topic.clone());
        for event in crate::relay_sync::fetch_events(client, vec![filter], timeout).await? {
            if let Some((updated, cid)) = apply(folder, &epoch, &event, keys.keys()) {
                changed |= updated;
                roots.extend(cid);
            }
        }
    }
    if !roots.is_empty() {
        crate::network_sync::download_roots_over_blossom(dir, &config, &roots).await?;
    }
    if changed {
        config.save(config_path_in(dir))?;
    }
    Ok(())
}

pub(crate) async fn sync_once(client: &Client, dir: &Path, timeout: Duration) -> Result<()> {
    let config = AppConfig::load_or_default(config_path_in(dir))?;
    let Some(profile) = config.profile.as_ref() else {
        return Ok(());
    };
    for folder in &config.shared_folders {
        if link_grants(&folder.access).next().is_none() {
            continue;
        }
        refresh_folder(client, dir, folder.share_id, timeout).await?;
        if !crate::shared_folder_app_key_can_write_roots(folder, &profile.app_key_pubkey)
            && super::held_role(folder, &profile.app_key_pubkey) == Some(ShareRole::Editor)
        {
            publish(client, dir, folder.share_id).await?;
        }
    }
    Ok(())
}
