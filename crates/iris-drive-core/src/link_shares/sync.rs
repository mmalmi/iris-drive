use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use hashtree_core::{
    Cid, DirEntry, HashTree, LinkKeyBytes, LinkType, NHashData, ObjectKey, Store, mask_object_key,
    nhash_encode_full, to_hex,
};
use nostr_sdk::nips::nip19::ToBech32;
use nostr_sdk::nips::nip44::{self, Version as Nip44Version};
use nostr_sdk::{Alphabet, Client, Event, EventBuilder, Keys, Kind, SingleLetterTag, Tag, TagKind};

use super::store::LinkShareStore;
use super::{
    LinkAccess, LinkShare, build_link_share_notes, build_share_link_notes,
    can_set_link_access_at_provider_path, entry_copy_url, is_document_folder_name,
    link_share_notes_filter, link_share_of, link_source, link_subject_for_provider_path,
    link_tree_name, path_segments, profile_active_app_key_pubkeys, read_link_share_note,
    read_share_link_note,
};
use crate::config::AppConfig;
use crate::daemon::Daemon;
use crate::identity::AppKey;
use crate::nostr_events::KIND_HASHTREE_ROOT;
use crate::paths::{config_path_in, key_path_in};

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct LinkShareSyncReport {
    pub notes_seen: usize,
    pub records_changed: usize,
    pub trees_published: usize,
    pub trees_unpublished: usize,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

fn generate_link_key_for_object_key(key: &ObjectKey) -> LinkKeyBytes {
    let mut bytes = [0u8; 33];
    // Combine two fresh Schnorr secret keys (64 random bytes) to derive an opaque link secret.
    let first = Keys::generate().secret_key().to_secret_bytes();
    let second = Keys::generate().secret_key().to_secret_bytes();
    bytes[..32].copy_from_slice(&first);
    bytes[32] = second[0];
    match key.as_bytes().len() {
        32 => LinkKeyBytes::Legacy(first),
        _ => LinkKeyBytes::Versioned(bytes),
    }
}

fn label_tag_kind() -> TagKind<'static> {
    TagKind::SingleLetter(SingleLetterTag::lowercase(Alphabet::L))
}

/// Build a signed kind `30064` hashtree root event matching `@hashtree/nostr`'s
/// `NostrRefResolver.publish` for `public` and `link-visible` trees.
pub fn build_hashtree_link_event(
    signer_keys: &Keys,
    tree_name: &str,
    cid: &Cid,
    access: LinkAccess,
    link_key: Option<&LinkKeyBytes>,
    created_at: i64,
    publish_ms: i64,
) -> Result<(Event, Option<LinkKeyBytes>)> {
    anyhow::ensure!(
        access != LinkAccess::Off,
        "use build_unpublish_hashtree_event to unpublish"
    );
    let mut tags = vec![
        Tag::identifier(tree_name),
        Tag::custom(label_tag_kind(), [hashtree_nostr::HASHTREE_LABEL]),
    ];
    if let Some((prefix, _)) = tree_name.split_once('/')
        && !prefix.is_empty()
    {
        tags.push(Tag::custom(label_tag_kind(), [prefix]));
    }
    tags.push(Tag::parse(["hash", &to_hex(&cid.hash)])?);
    tags.push(Tag::parse(["ms", &publish_ms.to_string()])?);

    let used_link_key = match access {
        LinkAccess::Public => {
            if let Some(key) = &cid.key {
                tags.push(Tag::parse(["key", &to_hex(key.as_bytes())])?);
            }
            None
        }
        LinkAccess::Link => {
            if let Some(key) = &cid.key {
                let secret = link_key
                    .copied()
                    .unwrap_or_else(|| generate_link_key_for_object_key(key));
                let encrypted = mask_object_key(key, secret.as_ref())
                    .map_err(|error| anyhow::anyhow!("masking root key: {error}"))?;
                let self_encrypted_key = nip44::encrypt(
                    signer_keys.secret_key(),
                    &signer_keys.public_key(),
                    to_hex(key.as_bytes()),
                    Nip44Version::V2,
                )?;
                let self_encrypted_link_key = nip44::encrypt(
                    signer_keys.secret_key(),
                    &signer_keys.public_key(),
                    hex::encode(secret.as_ref()),
                    Nip44Version::V2,
                )?;
                tags.push(Tag::parse(["encryptedKey", &hex::encode(encrypted)])?);
                tags.push(Tag::parse(["keyId", &secret.key_id()])?);
                tags.push(Tag::parse(["selfEncryptedKey", &self_encrypted_key])?);
                tags.push(Tag::parse([
                    "selfEncryptedLinkKey",
                    &self_encrypted_link_key,
                ])?);
                Some(secret)
            } else {
                None
            }
        }
        LinkAccess::Off => unreachable!(),
    };

    let event = EventBuilder::new(Kind::from(KIND_HASHTREE_ROOT), "")
        .tags(tags)
        .custom_created_at(nostr_sdk::Timestamp::from(
            u64::try_from(created_at).unwrap_or(0),
        ))
        .sign_with_keys(signer_keys)?;
    Ok((event, used_link_key))
}

/// Publish an empty directory under an unkept random link key so any visitor
/// with the old link gets a `keyId` mismatch ("This link no longer works").
pub async fn build_unpublish_hashtree_event<S: Store>(
    tree: &HashTree<S>,
    signer_keys: &Keys,
    tree_name: &str,
    last_created_at: i64,
) -> Result<(Event, i64)> {
    let empty_cid = tree.put_directory(Vec::new()).await?;
    let created_at = now_secs().max(last_created_at.saturating_add(1));
    let ms = now_ms().max(created_at.saturating_mul(1000));
    let (event, _) = build_hashtree_link_event(
        signer_keys,
        tree_name,
        &empty_cid,
        LinkAccess::Link,
        None,
        created_at,
        ms,
    )?;
    Ok((event, created_at))
}

/// Resolve the content CID to publish for a link at `path` inside `root_cid`:
/// - ordinary folder: folder CID directly (`is_file = false`)
/// - document folder (`*.irisdoc`, etc.): wrapped in a single-entry directory (`is_file = false`)
/// - single file: wrapped in a single-entry directory (`is_file = true`)
pub async fn published_content_for_link<S: Store>(
    tree: &HashTree<S>,
    root_cid: &Cid,
    path: &[String],
) -> Result<Option<(Cid, bool)>> {
    let Some(name) = path.last() else {
        return Ok(Some((root_cid.clone(), false)));
    };
    let joined = path.join("/");
    let Some(entry_cid) = tree.resolve(root_cid, &joined).await? else {
        return Ok(None);
    };
    if tree.is_dir(&entry_cid).await? {
        if !is_document_folder_name(name) {
            return Ok(Some((entry_cid, false)));
        }
        let wrapped = tree
            .put_directory(vec![
                DirEntry::from_cid(name.clone(), &entry_cid).with_link_type(LinkType::Dir),
            ])
            .await?;
        return Ok(Some((wrapped, false)));
    }
    let parent_cid = if path.len() > 1 {
        let parent_path = path[..path.len() - 1].join("/");
        tree.resolve(root_cid, &parent_path).await?
    } else {
        Some(root_cid.clone())
    };
    let listed = match parent_cid {
        Some(parent) => tree
            .list_directory(&parent)
            .await?
            .into_iter()
            .find(|item| item.name == *name),
        None => None,
    };
    let mut dir_entry = DirEntry::from_cid(name.clone(), &entry_cid);
    if let Some(item) = listed {
        dir_entry = dir_entry
            .with_size(item.size)
            .with_link_type(item.link_type);
        if let Some(meta) = item.meta {
            dir_entry = dir_entry.with_meta(meta);
        }
    } else {
        let size = tree.get_size(&entry_cid.hash).await?;
        dir_entry = dir_entry.with_size(size).with_link_type(LinkType::File);
    }
    let wrapped = tree.put_directory(vec![dir_entry]).await?;
    Ok(Some((wrapped, true)))
}

async fn source_root_cid<S: Store>(
    tree: &HashTree<S>,
    config: &AppConfig,
    scope: &str,
) -> Result<Option<Cid>> {
    let Some(profile) = config.profile.as_ref() else {
        return Ok(None);
    };
    if scope == profile.profile_id.to_string() {
        return Ok(Some(
            crate::primary_merged_root(tree, config).await?.root_cid,
        ));
    }
    let Some(folder) = config
        .shared_folders
        .iter()
        .find(|folder| folder.share_id.to_string() == scope)
    else {
        return Ok(None);
    };
    if folder.app_key_roots.is_empty() {
        if folder.owner_profile_id == profile.profile_id {
            let personal = crate::primary_merged_root(tree, config).await?.root_cid;
            return Ok(tree.resolve(&personal, &folder.source_path).await?);
        }
        return Ok(None);
    }
    let root = crate::projection::shared_folder_merged_root(tree, folder)
        .await?
        .root_cid;
    if is_document_folder_name(folder.source_path.rsplit('/').next().unwrap_or("")) {
        let doc_name = folder.source_path.rsplit('/').next().unwrap_or("");
        if let Some(doc_cid) = tree.resolve(&root, doc_name).await? {
            return Ok(Some(doc_cid));
        }
    }
    Ok(Some(root))
}

async fn resolved_content_for_record<S: Store>(
    tree: &HashTree<S>,
    config: &AppConfig,
    record: &LinkShare,
) -> Result<Option<(Cid, bool)>> {
    let source = link_source(record, config);
    let Some(root) = source_root_cid(tree, config, &source.scope).await? else {
        return Ok(None);
    };
    published_content_for_link(tree, &root, &source.path).await
}

async fn publish_events_best_effort(client: &Client, events: &[Event]) {
    for event in events {
        let _ = tokio::time::timeout(Duration::from_secs(10), client.send_event(event)).await;
    }
}

async fn tell_devices_and_members(
    client: &Client,
    config: &AppConfig,
    signer_keys: &Keys,
    record: &LinkShare,
    created_at: i64,
) {
    let my_pubkey = signer_keys.public_key().to_hex();
    let my_npub = signer_keys.public_key().to_bech32().unwrap_or_default();
    let active_devices = profile_active_app_key_pubkeys(config);
    let others: Vec<String> = active_devices
        .iter()
        .filter(|pubkey| pubkey.as_str() != my_pubkey)
        .cloned()
        .collect();
    if !others.is_empty()
        && let Ok(notes) = build_link_share_notes(signer_keys, record, &others, created_at)
    {
        publish_events_best_effort(client, &notes).await;
    }
    if record.npub != my_npub {
        return;
    }
    let source = link_source(record, config);
    let Some(folder) = config
        .shared_folders
        .iter()
        .find(|folder| folder.share_id.to_string() == source.scope)
    else {
        return;
    };
    let member_devices: Vec<String> = crate::shared_folder_key_recipient_pubkeys(folder)
        .into_iter()
        .filter(|pubkey| !active_devices.contains(pubkey))
        .collect();
    if !member_devices.is_empty()
        && let Ok(notes) = build_share_link_notes(
            signer_keys,
            record,
            &folder.share_id.to_string(),
            &source.path,
            &member_devices,
            created_at,
        )
    {
        publish_events_best_effort(client, &notes).await;
    }
}

/// Set General access (`off`, `link`, `public`) on a file, folder, or document
/// in My Drive (or an administered shared folder), publishing blocks to Blossom,
/// the kind `30064` hashtree event to relays, and encrypted notes to other
/// profile devices and shared-folder members.
pub async fn set_link_access(
    config_dir: &Path,
    provider_path: &str,
    access: LinkAccess,
) -> Result<Option<LinkShare>> {
    let config = AppConfig::load_or_default(config_path_in(config_dir))?;
    let client = if config.relays.is_empty() {
        None
    } else {
        Some(
            crate::relay_sync::connect(&config.relays)
                .await
                .context("connecting to relays for link access")?,
        )
    };
    let result =
        set_link_access_with_client(config_dir, provider_path, access, client.as_ref()).await;
    if let Some(client) = &client {
        crate::relay_sync::shutdown_client(client).await;
    }
    result
}

pub async fn set_link_access_with_client(
    config_dir: &Path,
    provider_path: &str,
    access: LinkAccess,
    client: Option<&Client>,
) -> Result<Option<LinkShare>> {
    let _lock = crate::config_lock::ConfigMutationLock::acquire(config_dir).await?;
    let config = AppConfig::load_or_default(config_path_in(config_dir))?;
    let profile = config
        .profile
        .as_ref()
        .context("Sign in to share by link")?;
    let profile_id = profile.profile_id.to_string();
    anyhow::ensure!(
        can_set_link_access_at_provider_path(&config, provider_path),
        "You do not have permission to change link access here"
    );
    let subject = link_subject_for_provider_path(&config, provider_path)
        .context("Choose a file or folder to share by link")?;
    let app_key = AppKey::load(key_path_in(config_dir)).context("loading app key")?;
    let my_npub = app_key.keys().public_key().to_bech32()?;
    let daemon = Daemon::open(config_dir)?;
    let mut store = LinkShareStore::load(config_dir)?;

    let own_records: Vec<LinkShare> = store
        .records
        .iter()
        .filter(|record| record.profile == profile_id)
        .cloned()
        .collect();
    let current = link_share_of(
        &subject.path,
        &profile_id,
        &own_records,
        subject.share.as_deref(),
    )
    .cloned();

    if access == LinkAccess::Off {
        let Some(current) = current else {
            return Ok(None);
        };
        if current.access == LinkAccess::Off {
            return Ok(Some(current));
        }
        let at = now_ms().max(current.at.saturating_add(1));
        let updated = LinkShare {
            access: LinkAccess::Off,
            at,
            ..current
        };
        if updated.npub == my_npub {
            let last = store.last_created_at(&updated.tree_key());
            let (event, created_at) =
                build_unpublish_hashtree_event(daemon.tree(), app_key.keys(), &updated.tree, last)
                    .await?;
            if let Some(client) = client {
                tokio::time::timeout(Duration::from_secs(15), client.send_event(&event))
                    .await
                    .context("unpublishing link timed out")?
                    .map_err(|error| anyhow::anyhow!("unpublishing link: {error}"))?;
            }
            store.record_retired(&updated, created_at);
        }
        store.merge(std::slice::from_ref(&updated));
        store.save(config_dir)?;
        if let Some(client) = client {
            tell_devices_and_members(client, &config, app_key.keys(), &updated, now_secs()).await;
        }
        return Ok(Some(updated));
    }

    let mine = current
        .as_ref()
        .filter(|record| record.npub == my_npub && record.access != LinkAccess::Off);
    let fallback_name = subject
        .share
        .as_deref()
        .and_then(|share_id| {
            config
                .shared_folders
                .iter()
                .find(|folder| folder.share_id.to_string() == share_id)
                .map(|folder| folder.display_name.as_str())
        })
        .unwrap_or("Shared");
    let tree_name = mine.map_or_else(
        || link_tree_name(&subject, &my_npub, &store.records, fallback_name),
        |record| record.tree.clone(),
    );
    let draft = LinkShare {
        profile: profile_id,
        path: subject.path.join("/"),
        share: subject.share.clone(),
        file: None,
        npub: my_npub,
        tree: tree_name,
        key: if access == LinkAccess::Link {
            mine.map(|record| record.key.clone()).unwrap_or_default()
        } else {
            String::new()
        },
        access,
        at: now_ms().max(current.as_ref().map_or(0, |r| r.at.saturating_add(1))),
    };
    let Some((content_cid, is_file)) =
        resolved_content_for_record(daemon.tree(), &config, &draft).await?
    else {
        bail!("Item is no longer in Drive");
    };
    let mut record = LinkShare {
        file: is_file.then_some(true),
        ..draft
    };

    if !config.blossom_servers.is_empty() {
        let blossom = crate::blossom_sync_client(app_key.keys().clone(), &config.blossom_servers);
        crate::blossom_sync::upload_tree(daemon.tree(), &content_cid, &blossom)
            .await
            .context("uploading linked item to Blossom")?;
    }

    let existing_link_key = if access == LinkAccess::Link && !record.key.is_empty() {
        LinkKeyBytes::from_hex(&record.key).ok()
    } else {
        None
    };
    let last = store.last_created_at(&record.tree_key());
    let created_at = now_secs().max(last.saturating_add(1));
    let ms = now_ms().max(created_at.saturating_mul(1000));
    let (event, used_link_key) = build_hashtree_link_event(
        app_key.keys(),
        &record.tree,
        &content_cid,
        access,
        existing_link_key.as_ref(),
        created_at,
        ms,
    )?;
    if let Some(client) = client {
        tokio::time::timeout(Duration::from_secs(15), client.send_event(&event))
            .await
            .context("publishing link timed out")?
            .map_err(|error| anyhow::anyhow!("publishing link: {error}"))?;
    }
    record.key = match (access, used_link_key) {
        (LinkAccess::Link, Some(secret)) => hex::encode(secret.as_ref()),
        _ => String::new(),
    };
    store.record_published(&record, to_hex(&content_cid.hash), created_at);
    store.merge(std::slice::from_ref(&record));
    store.save(config_dir)?;
    if let Some(client) = client {
        tell_devices_and_members(client, &config, app_key.keys(), &record, created_at).await;
    }
    Ok(Some(record))
}

/// Build a read-only `nhash` snapshot link for `provider_path` and upload its
/// blocks to configured Blossom servers so recipients can open it immediately.
pub async fn publish_read_only_copy_link(config_dir: &Path, provider_path: &str) -> Result<String> {
    let config = AppConfig::load_or_default(config_path_in(config_dir))?;
    let daemon = Daemon::open(config_dir)?;
    let visible = crate::primary_merged_root(daemon.tree(), &config).await?;
    let segments = path_segments(provider_path);
    let name = segments
        .last()
        .cloned()
        .context("Choose a file or folder to share")?;
    let joined = segments.join("/");
    let entry_cid = daemon
        .tree()
        .resolve(&visible.root_cid, &joined)
        .await?
        .with_context(|| format!("Not found: {joined}"))?;
    let is_dir = daemon.tree().is_dir(&entry_cid).await?;
    if !config.blossom_servers.is_empty()
        && let Ok(app_key) = AppKey::load(key_path_in(config_dir))
    {
        let blossom = crate::blossom_sync_client(app_key.keys().clone(), &config.blossom_servers);
        crate::blossom_sync::upload_tree(daemon.tree(), &entry_cid, &blossom)
            .await
            .context("uploading read-only copy to Blossom")?;
    }
    let nhash = nhash_encode_full(&NHashData {
        hash: entry_cid.hash,
        decrypt_key: entry_cid.key,
    })
    .map_err(|error| anyhow::anyhow!("encoding nhash: {error}"))?;
    Ok(entry_copy_url(&nhash, &name, is_dir))
}

/// Sync incoming `iris-drive/link-share` & `iris-drive/share-link` notes and
/// republish / unpublish any active links owned by this device.
pub async fn sync_link_shares_once(
    config_dir: &Path,
    client: &Client,
    timeout: Duration,
) -> Result<LinkShareSyncReport> {
    let config = AppConfig::load_or_default(config_path_in(config_dir))?;
    let Some(profile) = config.profile.as_ref() else {
        return Ok(LinkShareSyncReport::default());
    };
    if !profile.is_authorized() {
        return Ok(LinkShareSyncReport::default());
    }
    let app_key = AppKey::load(key_path_in(config_dir)).context("loading app key")?;
    let mut report = LinkShareSyncReport::default();

    let incoming_events = if let Some(filter) = link_share_notes_filter(&profile.app_key_pubkey) {
        client
            .fetch_events(filter, timeout)
            .await
            .map(|events| events.into_iter().collect::<Vec<_>>())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    report.notes_seen = incoming_events.len();

    let _lock = crate::config_lock::ConfigMutationLock::acquire(config_dir).await?;
    let config = AppConfig::load_or_default(config_path_in(config_dir))?;
    let Some(profile) = config.profile.as_ref() else {
        return Ok(report);
    };
    let profile_id = profile.profile_id.to_string();
    let active_devices = profile_active_app_key_pubkeys(&config);
    let my_npub = app_key.keys().public_key().to_bech32()?;

    let mut store = LinkShareStore::load(config_dir)?;
    let mut incoming = Vec::new();
    for event in &incoming_events {
        if let Some(record) =
            read_link_share_note(event, app_key.keys(), &profile_id, &active_devices)
        {
            incoming.push(record);
        } else if let Some(record) =
            read_share_link_note(event, app_key.keys(), &profile_id, &config.shared_folders)
        {
            incoming.push(record);
        }
    }
    if store.merge(&incoming) {
        report.records_changed += incoming.len();
    }

    let daemon = Daemon::open(config_dir)?;
    let own_records: Vec<LinkShare> = store
        .records
        .iter()
        .filter(|record| record.profile == profile_id && record.npub == my_npub)
        .cloned()
        .collect();
    let mut dirty = report.records_changed > 0;

    for record in own_records {
        if record.access == LinkAccess::Off {
            if !store.retired.contains(&record.retired_marker()) {
                let last = store.last_created_at(&record.tree_key());
                let (event, created_at) = build_unpublish_hashtree_event(
                    daemon.tree(),
                    app_key.keys(),
                    &record.tree,
                    last,
                )
                .await?;
                if tokio::time::timeout(timeout, client.send_event(&event))
                    .await
                    .is_ok_and(|res| res.is_ok())
                {
                    store.record_retired(&record, created_at);
                    report.trees_unpublished += 1;
                    dirty = true;
                }
            }
            continue;
        }
        let Some((content_cid, _)) =
            resolved_content_for_record(daemon.tree(), &config, &record).await?
        else {
            continue;
        };
        let hash_hex = to_hex(&content_cid.hash);
        let unchanged = store
            .published
            .get(&record.tree_key())
            .is_some_and(|pub_tree| {
                pub_tree.hash_hex == hash_hex && pub_tree.access == record.access
            });
        if unchanged {
            continue;
        }
        if !config.blossom_servers.is_empty() {
            let blossom =
                crate::blossom_sync_client(app_key.keys().clone(), &config.blossom_servers);
            let _ = crate::blossom_sync::upload_tree(daemon.tree(), &content_cid, &blossom).await;
        }
        let link_key = if record.access == LinkAccess::Link && !record.key.is_empty() {
            LinkKeyBytes::from_hex(&record.key).ok()
        } else {
            None
        };
        let last = store.last_created_at(&record.tree_key());
        let created_at = now_secs().max(last.saturating_add(1));
        let ms = now_ms().max(created_at.saturating_mul(1000));
        let (event, _) = build_hashtree_link_event(
            app_key.keys(),
            &record.tree,
            &content_cid,
            record.access,
            link_key.as_ref(),
            created_at,
            ms,
        )?;
        if tokio::time::timeout(timeout, client.send_event(&event))
            .await
            .is_ok_and(|res| res.is_ok())
        {
            store.record_published(&record, hash_hex, created_at);
            report.trees_published += 1;
            dirty = true;
        }
    }

    if dirty {
        store.save(config_dir)?;
    }
    Ok(report)
}

/// Update stored link shares when an item is renamed/moved in My Drive.
pub fn follow_link_shares_rename(
    config_dir: &Path,
    config: &AppConfig,
    from_path: &str,
    to_path: &str,
) -> Result<bool> {
    let Some(profile) = config.profile.as_ref() else {
        return Ok(false);
    };
    let Some(from_sub) = link_subject_for_provider_path(config, from_path) else {
        return Ok(false);
    };
    let Some(to_sub) = link_subject_for_provider_path(config, to_path) else {
        return Ok(false);
    };
    if from_sub.share != to_sub.share {
        return Ok(false);
    }
    let from_at = from_sub.path.join("/");
    let to_at = to_sub.path.join("/");
    let profile_id = profile.profile_id.to_string();
    let mut store = LinkShareStore::load(config_dir)?;
    let now = now_ms();
    let mut changed = false;
    for record in &mut store.records {
        if record.profile == profile_id
            && record.share == from_sub.share
            && record.access != LinkAccess::Off
            && (record.path == from_at || record.path.starts_with(&format!("{from_at}/")))
        {
            record.path = format!("{to_at}{}", &record.path[from_at.len()..]);
            record.at = now.max(record.at.saturating_add(1));
            changed = true;
        }
    }
    if changed {
        store.save(config_dir)?;
    }
    Ok(changed)
}

/// Mark stored link shares off when an item is deleted in My Drive (and let sync
/// unpublish them on relays).
pub fn follow_link_shares_delete(
    config_dir: &Path,
    config: &AppConfig,
    deleted_path: &str,
) -> Result<bool> {
    let Some(profile) = config.profile.as_ref() else {
        return Ok(false);
    };
    let Some(subject) = link_subject_for_provider_path(config, deleted_path) else {
        return Ok(false);
    };
    let at = subject.path.join("/");
    let profile_id = profile.profile_id.to_string();
    let mut store = LinkShareStore::load(config_dir)?;
    let now = now_ms();
    let mut changed = false;
    for record in &mut store.records {
        if record.profile == profile_id
            && record.share == subject.share
            && record.access != LinkAccess::Off
            && (record.path == at || record.path.starts_with(&format!("{at}/")))
        {
            record.access = LinkAccess::Off;
            record.at = now.max(record.at.saturating_add(1));
            changed = true;
        }
    }
    if changed {
        store.save(config_dir)?;
    }
    Ok(changed)
}
