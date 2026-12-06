//! General access by link (`Anyone with the link` / `Public`) and read-only
//! `nhash` snapshot links for files, folders, and documents.
//!
//! Wire-compatible with Iris Drive web (`src/drive/linkShares.ts`,
//! `src/drive/linkShareSync.ts`, `src/drive/itemAccess.ts`, `src/lib/shareUrls.ts`).

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result};
use nostr_sdk::nips::nip19::ToBech32;
use nostr_sdk::nips::nip44::{self, Version as Nip44Version};
use nostr_sdk::{
    Alphabet, Event, EventBuilder, Filter, Keys, Kind, PublicKey, SingleLetterTag, Tag, TagKind,
};
use serde::{Deserialize, Serialize};

use crate::config::AppConfig;
use crate::nostr_events::KIND_DRIVE_ROOT;
use crate::share_added::device_note_d_tag;
use crate::sharing::{ShareMemberStatus, SharedFolder, shared_folder_app_key_can_admin};

pub mod store;
pub mod sync;
#[cfg(test)]
mod tests;

pub use store::{LINK_SHARES_FILE, LinkShareStore, PublishedLinkTree};
pub use sync::{
    LinkShareSyncReport, build_hashtree_link_event, build_unpublish_hashtree_event,
    follow_link_shares_delete, follow_link_shares_rename, publish_read_only_copy_link,
    published_content_for_link, set_link_access, set_link_access_with_client,
    sync_link_shares_once,
};

pub const DRIVE_WEB_ORIGIN: &str = "https://drive.iris.to";
pub const LINK_SHARE_LABEL: &str = "iris-drive/link-share";
pub const SHARE_LINK_LABEL: &str = "iris-drive/share-link";
const MAX_NOTE_CONTENT_BYTES: usize = 8192;

const DOCUMENT_EXTENSIONS: &[(&str, Option<&str>)] = &[
    (".irisdoc", None),
    (".irissheet", Some("sheet")),
    (".irisslides", Some("slides")),
    (".irisform", Some("form")),
];

const TAKEN_TREE_NAMES: &[&str] = &["main", "public", "link", "private"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkAccess {
    Off,
    Link,
    Public,
}

impl LinkAccess {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Link => "link",
            Self::Public => "public",
        }
    }

    pub fn parse(value: &str) -> Result<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "off" | "restricted" | "private" => Ok(Self::Off),
            "link" | "link-visible" | "link_visible" | "anyone" => Ok(Self::Link),
            "public" => Ok(Self::Public),
            other => anyhow::bail!("invalid link access: {other}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkShare {
    pub profile: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub share: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<bool>,
    pub npub: String,
    pub tree: String,
    pub key: String,
    pub access: LinkAccess,
    pub at: i64,
}

impl LinkShare {
    #[must_use]
    pub fn is_valid(&self) -> bool {
        if self.profile.is_empty()
            || !self.npub.starts_with("npub1")
            || self.tree.is_empty()
            || !self
                .key
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        {
            return false;
        }
        match &self.share {
            None if self.path.is_empty() => return false,
            Some(share) if share.is_empty() => return false,
            _ => {}
        }
        if self.access == LinkAccess::Link && self.key.is_empty() && self.share.is_none() {
            return false;
        }
        true
    }

    #[must_use]
    pub fn same_tree(&self, other: &Self) -> bool {
        self.profile == other.profile && self.npub == other.npub && self.tree == other.tree
    }

    #[must_use]
    pub fn tree_key(&self) -> String {
        format!("{}/{}", self.npub, self.tree)
    }

    #[must_use]
    pub fn retired_marker(&self) -> String {
        format!("{}@{}", self.tree, self.at)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkSubject {
    pub path: Vec<String>,
    pub share: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkSource {
    pub scope: String,
    pub path: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkOpening {
    pub record: LinkShare,
    pub url: String,
    pub through: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedWithPeople {
    pub people: usize,
    pub invite: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemAccess {
    Private,
    People(SharedWithPeople),
    Link(Option<SharedWithPeople>),
    Public(Option<SharedWithPeople>),
}

impl ItemAccess {
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Private => "private",
            Self::People(_) => "people",
            Self::Link(_) => "link",
            Self::Public(_) => "public",
        }
    }

    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::Private => "Private".to_owned(),
            Self::People(shared) if shared.people > 0 => format!("Shared with {}", shared.people),
            Self::People(_) => "Shared".to_owned(),
            Self::Link(_) => "Anyone with the link".to_owned(),
            Self::Public(_) => "Public".to_owned(),
        }
    }

    #[must_use]
    pub fn detail(&self) -> String {
        let people_phrase = |count: usize| {
            if count == 1 {
                "1 person".to_owned()
            } else {
                format!("{count} people")
            }
        };
        let also = |shared: &Option<SharedWithPeople>| -> Vec<String> {
            let Some(shared) = shared else {
                return Vec::new();
            };
            let mut parts = vec![if shared.people > 0 {
                format!("Shared with {}", people_phrase(shared.people))
            } else {
                "Shared with people, nobody has joined yet".to_owned()
            }];
            if shared.invite {
                parts.push("People with the invite link can join".to_owned());
            }
            parts
        };
        match self {
            Self::Private => "Only you can open this".to_owned(),
            Self::People(shared) => {
                let mut parts = vec![if shared.people > 0 {
                    format!("Shared with {}", people_phrase(shared.people))
                } else {
                    "Shared, nobody has joined yet".to_owned()
                }];
                if shared.invite {
                    parts.push("People with the invite link can join".to_owned());
                }
                parts.join(". ")
            }
            Self::Link(shared) => {
                let mut parts = vec!["Anyone with the link can view this".to_owned()];
                parts.extend(also(shared));
                parts.join(". ")
            }
            Self::Public(shared) => {
                let mut parts = vec!["Anyone can find and open this".to_owned()];
                parts.extend(also(shared));
                parts.join(". ")
            }
        }
    }
}

#[must_use]
pub fn is_document_folder_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    DOCUMENT_EXTENSIONS
        .iter()
        .any(|(ext, _)| lower.ends_with(ext) && name.len() > ext.len())
}

#[must_use]
pub fn document_kind(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    DOCUMENT_EXTENSIONS
        .iter()
        .find(|(ext, _)| lower.ends_with(ext) && name.len() > ext.len())
        .and_then(|(_, kind)| *kind)
}

#[must_use]
pub fn document_title(name: &str) -> &str {
    let lower = name.to_ascii_lowercase();
    for (ext, _) in DOCUMENT_EXTENSIONS {
        if lower.ends_with(ext) && name.len() > ext.len() {
            return &name[..name.len() - ext.len()];
        }
    }
    name
}

/// Exact JavaScript `encodeURIComponent` percent-encoding for URL path/query segments.
#[must_use]
pub fn encode_uri_component(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        let unreserved = matches!(
            byte,
            b'A'..=b'Z'
                | b'a'..=b'z'
                | b'0'..=b'9'
                | b'-'
                | b'_'
                | b'.'
                | b'!'
                | b'~'
                | b'*'
                | b'\''
                | b'('
                | b')'
        );
        if unreserved {
            out.push(char::from(*byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
    }
    out
}

/// The web Drive read-only snapshot copy link (`nhash`) for a file, folder, or document.
#[must_use]
pub fn entry_copy_url(nhash: &str, name: &str, is_dir: bool) -> String {
    entry_copy_url_at(DRIVE_WEB_ORIGIN, nhash, name, is_dir)
}

#[must_use]
pub fn entry_copy_url_at(origin: &str, nhash: &str, name: &str, is_dir: bool) -> String {
    let origin = origin.trim_end_matches('/');
    if !is_dir {
        if name.is_empty() {
            return format!("{origin}/#/{nhash}");
        }
        return format!("{origin}/#/{nhash}/{}", encode_uri_component(name));
    }
    if is_document_folder_name(name) {
        let title = encode_uri_component(document_title(name));
        return match document_kind(name) {
            Some(kind) => format!("{origin}/#/{nhash}?doc={title}&kind={kind}"),
            None => format!("{origin}/#/{nhash}?doc={title}"),
        };
    }
    if name.is_empty() {
        format!("{origin}/#/{nhash}")
    } else {
        format!("{origin}/#/{nhash}?name={}", encode_uri_component(name))
    }
}

/// The address people open, signed in or not. A document or single file opens as
/// itself; `inside` opens an item inside a linked folder.
#[must_use]
pub fn link_share_url(record: &LinkShare, inside: &[String]) -> Option<String> {
    link_share_url_at(record, DRIVE_WEB_ORIGIN, inside)
}

#[must_use]
pub fn link_share_url_at(record: &LinkShare, origin: &str, inside: &[String]) -> Option<String> {
    if record.access == LinkAccess::Off {
        return None;
    }
    if record.access == LinkAccess::Link && record.key.is_empty() {
        return None;
    }
    let name = record.path.rsplit('/').next().unwrap_or("");
    let mut segments = vec![record.tree.as_str()];
    if !name.is_empty() && (record.file == Some(true) || is_document_folder_name(name)) {
        segments.push(name);
    }
    for segment in inside {
        if !segment.is_empty() {
            segments.push(segment.as_str());
        }
    }
    let encoded_path = segments
        .into_iter()
        .map(encode_uri_component)
        .collect::<Vec<_>>()
        .join("/");
    let key = if record.access == LinkAccess::Link {
        format!("?k={}", record.key)
    } else {
        String::new()
    };
    Some(format!(
        "{}/#/{}/{}{}",
        origin.trim_end_matches('/'),
        record.npub,
        encoded_path,
        key
    ))
}

#[must_use]
pub fn link_tree_name(
    subject: &LinkSubject,
    npub: &str,
    records: &[LinkShare],
    fallback: &str,
) -> String {
    let name = subject
        .path
        .last()
        .filter(|segment| !segment.is_empty())
        .map_or(fallback, String::as_str);
    let base = if is_document_folder_name(name) {
        document_title(name)
    } else {
        name
    };
    let at = subject.path.join("/");
    let used: BTreeSet<&str> = records
        .iter()
        .filter(|record| {
            record.npub == npub
                && (record.access == LinkAccess::Off
                    || !(record.path == at && record.share == subject.share))
        })
        .map(|record| record.tree.as_str())
        .collect();
    for n in 1u64.. {
        let candidate = if n == 1 {
            base.to_owned()
        } else {
            format!("{base} ({n})")
        };
        let lower = candidate.to_ascii_lowercase();
        if !used.contains(candidate.as_str()) && !TAKEN_TREE_NAMES.contains(&lower.as_str()) {
            return candidate;
        }
    }
    unreachable!("u64 range never exhausts")
}

#[must_use]
pub fn merge_link_shares(records: &[LinkShare], incoming: &[LinkShare]) -> Vec<LinkShare> {
    let mut merged = records.to_vec();
    for record in incoming {
        if !record.is_valid() {
            continue;
        }
        if let Some(existing) = merged.iter_mut().find(|item| item.same_tree(record)) {
            if record.at > existing.at {
                *existing = record.clone();
            }
        } else {
            merged.push(record.clone());
        }
    }
    merged
}

#[must_use]
pub fn path_segments(path: &str) -> Vec<String> {
    path.trim()
        .trim_matches('/')
        .split('/')
        .filter(|segment| !segment.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn within(path: &str, parent: &str) -> Option<Vec<String>> {
    if path == parent {
        return Some(Vec::new());
    }
    path.strip_prefix(parent)
        .and_then(|rest| rest.strip_prefix('/'))
        .map(path_segments)
}

/// Locate the shared folder covering `provider_path` (either owned at `source_path`
/// or joined via a shortcut in My Drive).
#[must_use]
pub fn share_covering_provider_path<'a>(
    config: &'a AppConfig,
    provider_path: &str,
) -> Option<(&'a SharedFolder, bool, Vec<String>)> {
    let profile = config.profile.as_ref()?;
    let normalized = path_segments(provider_path).join("/");
    if normalized.is_empty() {
        return None;
    }
    for folder in &config.shared_folders {
        if folder.owner_profile_id == profile.profile_id
            && let Some(inner) = within(&normalized, &folder.source_path)
        {
            return Some((folder, true, inner));
        }
    }
    for shortcut in &config.share_shortcuts {
        if let Some(inner) = within(&normalized, &shortcut.path)
            && let Some(folder) = config.shared_folder(shortcut.share_id)
        {
            let mut full_inner = path_segments(&shortcut.target_path);
            full_inner.extend(inner);
            let is_owner = folder.owner_profile_id == profile.profile_id;
            return Some((folder, is_owner, full_inner));
        }
    }
    None
}

/// Subject used to identify a link share for `provider_path` in My Drive.
/// Owned folders (including owned shares) stay keyed by My Drive path so links
/// outlive sharing with people; items in someone else's shared folder are keyed
/// by `{ share: share_id, path: inner }`.
#[must_use]
pub fn link_subject_for_provider_path(
    config: &AppConfig,
    provider_path: &str,
) -> Option<LinkSubject> {
    let _profile = config.profile.as_ref()?;
    let segments = path_segments(provider_path);
    if segments.is_empty() {
        return None;
    }
    if let Some((folder, is_owner, inner)) = share_covering_provider_path(config, provider_path) {
        if !is_owner {
            return Some(LinkSubject {
                path: inner,
                share: Some(folder.share_id.to_string()),
            });
        }
        let mut owned = path_segments(&folder.source_path);
        owned.extend(inner);
        return Some(LinkSubject {
            path: owned,
            share: None,
        });
    }
    Some(LinkSubject {
        path: segments,
        share: None,
    })
}

/// Whether this device can change General access at `provider_path`:
/// anything in its own Drive, or inside a joined share where it is an admin.
#[must_use]
pub fn can_set_link_access_at_provider_path(config: &AppConfig, provider_path: &str) -> bool {
    let Some(profile) = config.profile.as_ref() else {
        return false;
    };
    if path_segments(provider_path).is_empty() {
        return false;
    }
    if let Some((folder, is_owner, _)) = share_covering_provider_path(config, provider_path)
        && !is_owner
    {
        return shared_folder_app_key_can_admin(folder, &profile.app_key_pubkey);
    }
    true
}

/// Where the newest version of a link's item lives: the shared folder it is in,
/// or My Drive (`profile_id`).
#[must_use]
pub fn link_source(record: &LinkShare, config: &AppConfig) -> LinkSource {
    let segs = path_segments(&record.path);
    if let Some(share) = &record.share {
        return LinkSource {
            scope: share.clone(),
            path: segs,
        };
    }
    for folder in &config.shared_folders {
        if folder.owner_profile_id.to_string() == record.profile
            && let Some(inner) = within(&record.path, &folder.source_path)
        {
            return LinkSource {
                scope: folder.share_id.to_string(),
                path: inner,
            };
        }
    }
    LinkSource {
        scope: record.profile.clone(),
        path: segs,
    }
}

fn about(record: &LinkShare, at: &str, profile: &str, share: Option<&str>) -> bool {
    record.path == at
        && match share {
            Some(share_id) => record.share.as_deref() == Some(share_id),
            None => record.share.is_none() && record.profile == profile,
        }
}

#[must_use]
pub fn link_share_of<'a>(
    path: &[String],
    profile: &str,
    records: &'a [LinkShare],
    share: Option<&str>,
) -> Option<&'a LinkShare> {
    let at = path.join("/");
    records
        .iter()
        .filter(|record| about(record, &at, profile, share))
        .max_by_key(|record| record.at)
}

#[must_use]
pub fn link_share_covering<'a>(
    path: &[String],
    profile: &str,
    records: &'a [LinkShare],
    share: Option<&str>,
) -> Option<&'a LinkShare> {
    let min_depth = usize::from(share.is_none());
    for depth in (min_depth..=path.len()).rev() {
        if let Some(record) = link_share_of(&path[..depth], profile, records, share)
            && record.access != LinkAccess::Off
        {
            return Some(record);
        }
    }
    None
}

#[must_use]
pub fn link_opening_for_provider_path(
    config: &AppConfig,
    records: &[LinkShare],
    provider_path: &str,
) -> Option<LinkOpening> {
    let profile = config.profile.as_ref()?.profile_id.to_string();
    let subject = link_subject_for_provider_path(config, provider_path)?;
    let record = link_share_covering(&subject.path, &profile, records, subject.share.as_deref())?;
    let record_depth = path_segments(&record.path).len();
    let inside = if subject.path.len() > record_depth {
        &subject.path[record_depth..]
    } else {
        &[]
    };
    let url = link_share_url(record, inside)?;
    Some(LinkOpening {
        through: !inside.is_empty(),
        record: record.clone(),
        url,
    })
}

fn people_access_for_share(
    folder: &SharedFolder,
    active_join_link_shares: &BTreeSet<crate::NostrIdentityId>,
) -> SharedWithPeople {
    let active_count = crate::project_share_access(&folder.access)
        .members
        .values()
        .filter(|member| member.status == ShareMemberStatus::Active)
        .count();
    SharedWithPeople {
        people: active_count.saturating_sub(1),
        invite: active_join_link_shares.contains(&folder.share_id),
    }
}

#[must_use]
pub fn item_access_for_provider_path(
    config: &AppConfig,
    records: &[LinkShare],
    active_join_link_shares: &BTreeSet<crate::NostrIdentityId>,
    provider_path: &str,
) -> ItemAccess {
    let Some(profile) = config.profile.as_ref() else {
        return ItemAccess::Private;
    };
    let profile_id = profile.profile_id.to_string();
    let segments = path_segments(provider_path);
    if segments.is_empty() {
        return ItemAccess::Private;
    }
    if let Some((folder, is_owner, inner)) = share_covering_provider_path(config, provider_path) {
        let shared = people_access_for_share(folder, active_join_link_shares);
        let own_link = if is_owner {
            let mut own = path_segments(&folder.source_path);
            own.extend(inner.iter().cloned());
            link_share_covering(&own, &profile_id, records, None)
        } else {
            None
        };
        let share_id = folder.share_id.to_string();
        let link = own_link
            .or_else(|| link_share_covering(&inner, &profile_id, records, Some(share_id.as_str())));
        return match link {
            Some(record) if record.access == LinkAccess::Public => ItemAccess::Public(Some(shared)),
            Some(_) => ItemAccess::Link(Some(shared)),
            None => ItemAccess::People(shared),
        };
    }
    match link_share_covering(&segments, &profile_id, records, None) {
        Some(record) if record.access == LinkAccess::Public => ItemAccess::Public(None),
        Some(_) => ItemAccess::Link(None),
        None => ItemAccess::Private,
    }
}

fn label_tag_kind() -> TagKind<'static> {
    TagKind::SingleLetter(SingleLetterTag::lowercase(Alphabet::L))
}

fn build_device_notes_json<T: Serialize>(
    signer_keys: &Keys,
    label: &str,
    about: &[&str],
    payload: &T,
    device_pubkeys: &[String],
    created_at: i64,
) -> Result<Vec<Event>> {
    let text = serde_json::to_string(payload)?;
    let mut told = BTreeSet::new();
    let mut events = Vec::new();
    for device_pubkey in device_pubkeys {
        let normalized = device_pubkey.trim().to_ascii_lowercase();
        if normalized.is_empty() || !told.insert(normalized.clone()) {
            continue;
        }
        let device =
            PublicKey::from_hex(&normalized).with_context(|| format!("device key {normalized}"))?;
        let content = nip44::encrypt(
            signer_keys.secret_key(),
            &device,
            text.as_str(),
            Nip44Version::V2,
        )?;
        events.push(
            EventBuilder::new(Kind::from(KIND_DRIVE_ROOT), content)
                .tags([
                    Tag::identifier(device_note_d_tag(label, about, &normalized)),
                    Tag::custom(label_tag_kind(), [label]),
                    Tag::public_key(device),
                ])
                .custom_created_at(nostr_sdk::Timestamp::from(
                    u64::try_from(created_at).unwrap_or(0),
                ))
                .sign_with_keys(signer_keys)?,
        );
    }
    Ok(events)
}

fn read_device_note_json<T: for<'de> Deserialize<'de>>(
    event: &Event,
    label: &str,
    device_keys: &Keys,
) -> Option<T> {
    let device_pubkey = device_keys.public_key().to_hex();
    let values = |name: &str| {
        event
            .tags
            .iter()
            .map(Tag::as_slice)
            .filter(|tag| tag.first().map(String::as_str) == Some(name))
            .filter_map(|tag| tag.get(1).map(String::as_str))
            .collect::<Vec<_>>()
    };
    if event.kind.as_u16() != KIND_DRIVE_ROOT
        || event.content.len() > MAX_NOTE_CONTENT_BYTES
        || !values("l").contains(&label)
        || values("p") != [device_pubkey.as_str()]
        || event.verify().is_err()
    {
        return None;
    }
    let payload = nip44::decrypt(device_keys.secret_key(), &event.pubkey, &event.content).ok()?;
    serde_json::from_str(&payload).ok()
}

pub fn build_link_share_notes(
    signer_keys: &Keys,
    record: &LinkShare,
    device_pubkeys: &[String],
    created_at: i64,
) -> Result<Vec<Event>> {
    build_device_notes_json(
        signer_keys,
        LINK_SHARE_LABEL,
        &[&record.profile, &record.npub, &record.tree],
        record,
        device_pubkeys,
        created_at,
    )
}

#[must_use]
pub fn read_link_share_note(
    event: &Event,
    device_keys: &Keys,
    profile_id: &str,
    active_devices: &BTreeSet<String>,
) -> Option<LinkShare> {
    let sender = event.pubkey.to_hex();
    if !active_devices.contains(&sender) {
        return None;
    }
    let record: LinkShare = read_device_note_json(event, LINK_SHARE_LABEL, device_keys)?;
    if !record.is_valid() || record.profile != profile_id {
        return None;
    }
    let expected_d = device_note_d_tag(
        LINK_SHARE_LABEL,
        &[&record.profile, &record.npub, &record.tree],
        &device_keys.public_key().to_hex(),
    );
    if event.tags.identifier() != Some(expected_d.as_str()) {
        return None;
    }
    Some(record)
}

pub fn build_share_link_notes(
    signer_keys: &Keys,
    record: &LinkShare,
    share_id: &str,
    inner_path: &[String],
    device_pubkeys: &[String],
    created_at: i64,
) -> Result<Vec<Event>> {
    let told = LinkShare {
        profile: record.profile.clone(),
        path: inner_path.join("/"),
        share: Some(share_id.to_owned()),
        file: record.file,
        npub: record.npub.clone(),
        tree: record.tree.clone(),
        key: String::new(),
        access: record.access,
        at: record.at,
    };
    build_device_notes_json(
        signer_keys,
        SHARE_LINK_LABEL,
        &[share_id, &record.npub, &record.tree],
        &told,
        device_pubkeys,
        created_at,
    )
}

#[must_use]
pub fn read_share_link_note(
    event: &Event,
    device_keys: &Keys,
    profile_id: &str,
    shared_folders: &[SharedFolder],
) -> Option<LinkShare> {
    let mut record: LinkShare = read_device_note_json(event, SHARE_LINK_LABEL, device_keys)?;
    if !record.is_valid() {
        return None;
    }
    let share_id = record.share.as_deref()?;
    let sender_hex = event.pubkey.to_hex();
    let sender_npub = event.pubkey.to_bech32().ok()?;
    if record.npub != sender_npub {
        return None;
    }
    let expected_d = device_note_d_tag(
        SHARE_LINK_LABEL,
        &[share_id, &record.npub, &record.tree],
        &device_keys.public_key().to_hex(),
    );
    if event.tags.identifier() != Some(expected_d.as_str()) {
        return None;
    }
    let folder = shared_folders
        .iter()
        .find(|folder| folder.share_id.to_string() == share_id)?;
    if !shared_folder_app_key_can_admin(folder, &sender_hex) {
        return None;
    }
    let signer_profile = folder
        .access
        .devices
        .get(&sender_hex)?
        .profile_id?
        .to_string();
    if record.profile != signer_profile || record.profile == profile_id {
        return None;
    }
    record.key.clear();
    Some(record)
}

#[must_use]
pub fn link_share_notes_filter(device_pubkey: &str) -> Option<Filter> {
    let device = PublicKey::from_hex(device_pubkey).ok()?;
    Some(
        Filter::new()
            .kind(Kind::from(KIND_DRIVE_ROOT))
            .custom_tags(
                SingleLetterTag::lowercase(Alphabet::L),
                [LINK_SHARE_LABEL, SHARE_LINK_LABEL],
            )
            .pubkey(device),
    )
}

/// Active app-key pubkeys in the current profile (for sending/verifying `link-share` notes).
#[must_use]
pub fn profile_active_app_key_pubkeys(config: &AppConfig) -> BTreeSet<String> {
    let Some(profile) = config.profile.as_ref() else {
        return BTreeSet::new();
    };
    let mut devices: BTreeSet<String> = crate::authorized_app_key_pubkeys(profile)
        .into_iter()
        .collect();
    devices.insert(profile.app_key_pubkey.clone());
    devices
}

/// Active join-link share IDs currently enabled on this device (for `ItemAccess` badge detail).
#[must_use]
pub fn active_join_link_share_ids(
    config_dir: &std::path::Path,
) -> BTreeSet<crate::NostrIdentityId> {
    let Ok(store) = crate::share_join::ShareJoinStore::load(config_dir) else {
        return BTreeSet::new();
    };
    let Ok(config) =
        crate::AppConfig::load_or_default_cached_profile(crate::paths::config_path_in(config_dir))
    else {
        return BTreeSet::new();
    };
    store
        .links
        .iter()
        .filter(|l| {
            l.v == 2
                && config
                    .shared_folder(l.share_id)
                    .is_some_and(|f| crate::guest_room::matches_link(&f.access, l))
        })
        .map(|l| l.share_id)
        .collect()
}

/// Convenience helper for mapping `provider_path` -> `ItemAccess` across a whole directory listing.
#[must_use]
pub fn provider_paths_access(
    config_dir: &std::path::Path,
    config: &AppConfig,
    paths: &[String],
) -> BTreeMap<String, ItemAccess> {
    let records = LinkShareStore::load(config_dir)
        .map(|store| store.records)
        .unwrap_or_default();
    let active_links = active_join_link_share_ids(config_dir);
    paths
        .iter()
        .map(|path| {
            (
                path.clone(),
                item_access_for_provider_path(config, &records, &active_links, path),
            )
        })
        .collect()
}
