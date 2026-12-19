//! Native opening, browsing, and saving of remote Iris Drive links (`nhash`
//! snapshot links and `npub/tree[/path][?k=...]` mutable link/public shares).

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use hashtree_core::{
    Cid, HashTree, HashTreeConfig, LinkKeyBytes, NHashData, ObjectKey, from_hex, nhash_decode,
    nhash_encode_full,
};
use nostr_sdk::nips::nip19::{FromBech32, ToBech32};
use nostr_sdk::nips::nip44;
use nostr_sdk::{Alphabet, Client, Event, Filter, Kind, PublicKey, SingleLetterTag, Tag};
use serde::{Deserialize, Serialize};

use crate::blossom_sync::WriteBackBlossomStore;
use crate::config::AppConfig;
use crate::daemon::Daemon;
use crate::identity::AppKey;
use crate::link_shares::{
    DRIVE_WEB_ORIGIN, document_kind, document_title, encode_uri_component, is_document_folder_name,
    path_segments,
};
use crate::nostr_events::KIND_HASHTREE_ROOT;
use crate::paths::{config_path_in, key_path_in};

#[derive(Debug, Clone, PartialEq)]
pub enum RemoteLinkKind {
    Nhash {
        nhash: String,
        cid: Cid,
        doc_kind: Option<String>,
    },
    Mutable {
        npub: String,
        pubkey_hex: String,
        tree_name: String,
        link_key: Option<LinkKeyBytes>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct RemoteLinkTarget {
    pub kind: RemoteLinkKind,
    pub initial_path: Vec<String>,
    pub display_name: String,
    /// Canonical `https://drive.iris.to/...` URL so mobile shells can always
    /// offer an "Open in browser" option without guessing or losing `?k=`.
    pub web_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteLinkEntry {
    pub name: String,
    pub subpath: String,
    pub kind: String,
    pub size: u64,
    pub is_document: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_kind: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteLinkView {
    pub kind: String,
    pub title: String,
    pub root_title: String,
    pub web_url: String,
    pub current_subpath: String,
    pub size: u64,
    pub is_document: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_kind: Option<String>,
    pub entries: Vec<RemoteLinkEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteLinkFileOutput {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub mime_type: String,
}

fn percent_decode(raw: &str) -> Result<String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                bail!("invalid percent-encoding");
            }
            let hi = (bytes[i + 1] as char)
                .to_digit(16)
                .ok_or_else(|| anyhow!("invalid percent-encoding"))?;
            let lo = (bytes[i + 2] as char)
                .to_digit(16)
                .ok_or_else(|| anyhow!("invalid percent-encoding"))?;
            #[allow(clippy::cast_possible_truncation)]
            out.push(((hi << 4) | lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).context("invalid UTF-8 in URL")
}

fn query_value(query: &str, name: &str) -> Option<String> {
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if k == name {
            return percent_decode(v).ok();
        }
    }
    None
}

fn validate_segments(segments: &[String]) -> Result<()> {
    for segment in segments {
        if segment.is_empty()
            || segment == "."
            || segment == ".."
            || segment.contains('\0')
            || segment.contains('/')
            || segment.contains('\\')
        {
            bail!("invalid content path");
        }
    }
    Ok(())
}

fn extract_route_from_input(input: &str) -> Option<&str> {
    let trimmed = input.trim();
    let lower = trimmed.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("https://drive.iris.to/") {
        let after = &trimmed[trimmed.len() - rest.len()..];
        return Some(after.strip_prefix("#/").unwrap_or(after));
    }
    if let Some(rest) = lower.strip_prefix("htree://") {
        return Some(&trimmed[trimmed.len() - rest.len()..]);
    }
    if let Some(rest) = lower.strip_prefix("iris-drive://") {
        let after = &trimmed[trimmed.len() - rest.len()..];
        let after = after.trim_start_matches('/');
        if after.to_ascii_lowercase().starts_with("nhash")
            || after.to_ascii_lowercase().starts_with("npub1")
        {
            return Some(after);
        }
    }
    if lower.starts_with("nhash1") {
        return Some(trimmed);
    }
    None
}

/// Parse a `drive.iris.to`, `htree://`, `iris-drive://`, or bare `nhash1...`
/// link into a [`RemoteLinkTarget`], preserving `?k=`, `?name=`, `?doc=`, and `?kind=`.
pub fn parse_remote_link(input: &str) -> Result<RemoteLinkTarget> {
    let trimmed = input.trim();
    let route =
        extract_route_from_input(trimmed).ok_or_else(|| anyhow!("unsupported Iris Drive link"))?;
    let (raw_path, query) = route.split_once('?').unwrap_or((route, ""));
    let mut raw_segments = raw_path.split('/').filter(|segment| !segment.is_empty());
    let first = raw_segments
        .next()
        .ok_or_else(|| anyhow!("missing link target"))?;

    if first.eq_ignore_ascii_case("nhash") || first.to_ascii_lowercase().starts_with("nhash1") {
        let raw_nhash = if first.eq_ignore_ascii_case("nhash") {
            raw_segments
                .next()
                .ok_or_else(|| anyhow!("missing nhash"))?
        } else {
            first
        };
        let nhash = percent_decode(raw_nhash)?.trim().to_ascii_lowercase();
        let NHashData { hash, decrypt_key } =
            nhash_decode(&nhash).map_err(|error| anyhow!("invalid nhash: {error}"))?;
        let cid = Cid {
            hash,
            key: decrypt_key,
        };
        let initial_path: Vec<String> = raw_segments
            .map(percent_decode)
            .collect::<Result<Vec<_>>>()?;
        validate_segments(&initial_path)?;
        let doc_title = query_value(query, "doc").filter(|s| !s.trim().is_empty());
        let doc_kind = query_value(query, "kind").filter(|s| !s.trim().is_empty());
        let name_hint = query_value(query, "name").filter(|s| !s.trim().is_empty());
        let display_name = initial_path
            .last()
            .cloned()
            .or(doc_title)
            .or(name_hint)
            .unwrap_or_else(|| nhash.clone());
        let web_url = if trimmed
            .to_ascii_lowercase()
            .starts_with("https://drive.iris.to/")
        {
            trimmed.to_owned()
        } else {
            let mut encoded_tail = String::new();
            for seg in &initial_path {
                encoded_tail.push('/');
                encoded_tail.push_str(&encode_uri_component(seg));
            }
            let query_suffix = if query.is_empty() {
                String::new()
            } else {
                format!("?{query}")
            };
            format!("{DRIVE_WEB_ORIGIN}/#/{nhash}{encoded_tail}{query_suffix}")
        };
        return Ok(RemoteLinkTarget {
            kind: RemoteLinkKind::Nhash {
                nhash,
                cid,
                doc_kind,
            },
            initial_path,
            display_name,
            web_url,
        });
    }

    if first.to_ascii_lowercase().starts_with("npub1") {
        let decoded_npub = percent_decode(first)?.trim().to_ascii_lowercase();
        let pubkey = PublicKey::from_bech32(&decoded_npub).context("Invalid profile ID")?;
        let npub = pubkey.to_bech32()?;
        let pubkey_hex = pubkey.to_hex();
        let tree_name = percent_decode(
            raw_segments
                .next()
                .ok_or_else(|| anyhow!("missing hashtree name"))?,
        )?
        .trim()
        .to_owned();
        if tree_name.is_empty() {
            bail!("missing hashtree name");
        }
        validate_segments(std::slice::from_ref(&tree_name))?;
        let initial_path: Vec<String> = raw_segments
            .map(percent_decode)
            .collect::<Result<Vec<_>>>()?;
        validate_segments(&initial_path)?;
        let link_key = match query_value(query, "k") {
            Some(hex) if !hex.is_empty() => {
                Some(LinkKeyBytes::from_hex(&hex).map_err(|_| anyhow!("invalid link key in URL"))?)
            }
            _ => None,
        };
        let display_name = initial_path.last().map_or_else(
            || tree_name.clone(),
            |name| {
                if is_document_folder_name(name) {
                    document_title(name).to_owned()
                } else {
                    name.clone()
                }
            },
        );
        let web_url = if trimmed
            .to_ascii_lowercase()
            .starts_with("https://drive.iris.to/")
        {
            trimmed.to_owned()
        } else {
            let mut segs = vec![encode_uri_component(&tree_name)];
            segs.extend(initial_path.iter().map(|seg| encode_uri_component(seg)));
            let key_q = link_key
                .as_ref()
                .map(|k| format!("?k={}", hex::encode(k.as_ref())))
                .unwrap_or_default();
            format!("{DRIVE_WEB_ORIGIN}/#/{npub}/{}{key_q}", segs.join("/"))
        };
        return Ok(RemoteLinkTarget {
            kind: RemoteLinkKind::Mutable {
                npub,
                pubkey_hex,
                tree_name,
                link_key,
            },
            initial_path,
            display_name,
            web_url,
        });
    }

    bail!("unsupported Iris Drive link")
}

fn tag_value(event: &Event, name: &str) -> Option<String> {
    event
        .tags
        .iter()
        .map(Tag::as_slice)
        .find(|slice| slice.first().map(String::as_str) == Some(name))
        .and_then(|slice| slice.get(1).cloned())
}

fn event_sort_key(event: &Event) -> (u64, u64) {
    let created = event.created_at.as_secs();
    let ms = tag_value(event, "ms")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(created.saturating_mul(1000));
    (created, ms)
}

fn cid_from_hashtree_event(
    event: &Event,
    link_key: Option<&LinkKeyBytes>,
    own_keys: Option<&nostr_sdk::Keys>,
) -> Result<Cid> {
    let hash_hex = tag_value(event, "hash").context("hashtree event is missing hash")?;
    let hash = from_hex(&hash_hex).map_err(|_| anyhow!("invalid hashtree hash"))?;
    if let Some(key_hex) = tag_value(event, "key") {
        let key = ObjectKey::from_hex(&key_hex).map_err(|_| anyhow!("invalid public tree key"))?;
        return Ok(Cid {
            hash,
            key: Some(key),
        });
    }
    if let Some(encrypted_hex) = tag_value(event, "encryptedKey") {
        let key_id = tag_value(event, "keyId");
        if let Some(secret) = link_key {
            let encrypted_bytes =
                hex::decode(&encrypted_hex).map_err(|_| anyhow!("invalid encryptedKey"))?;
            let key = secret
                .unmask(&encrypted_bytes, key_id.as_deref())
                .map_err(|_| anyhow!("This link no longer works"))?;
            return Ok(Cid {
                hash,
                key: Some(key),
            });
        }
        if let Some(keys) = own_keys
            && keys.public_key() == event.pubkey
            && let Some(self_enc) = tag_value(event, "selfEncryptedKey")
            && let Ok(plain_hex) = nip44::decrypt(keys.secret_key(), &event.pubkey, &self_enc)
            && let Ok(key) = ObjectKey::from_hex(plain_hex.trim())
        {
            return Ok(Cid {
                hash,
                key: Some(key),
            });
        }
        bail!("This link requires its secret key to open");
    }
    if let Some(self_enc) = tag_value(event, "selfEncryptedKey") {
        if let Some(keys) = own_keys
            && keys.public_key() == event.pubkey
            && let Ok(plain_hex) = nip44::decrypt(keys.secret_key(), &event.pubkey, &self_enc)
            && let Ok(key) = ObjectKey::from_hex(plain_hex.trim())
        {
            return Ok(Cid {
                hash,
                key: Some(key),
            });
        }
        bail!("This folder is private");
    }
    Ok(Cid { hash, key: None })
}

async fn resolve_mutable_root_with_client(
    client: &Client,
    pubkey_hex: &str,
    tree_name: &str,
    link_key: Option<&LinkKeyBytes>,
    own_keys: Option<&nostr_sdk::Keys>,
    timeout: Duration,
) -> Result<Cid> {
    let author = PublicKey::from_hex(pubkey_hex)?;
    let filter = Filter::new()
        .author(author)
        .kinds([
            Kind::from(KIND_HASHTREE_ROOT),
            Kind::from(crate::nostr_events::KIND_DRIVE_ROOT),
        ])
        .identifier(tree_name)
        .custom_tag(
            SingleLetterTag::lowercase(Alphabet::L),
            hashtree_nostr::HASHTREE_LABEL,
        )
        .limit(16);
    let events = client
        .fetch_events(filter, timeout)
        .await
        .map_err(|error| anyhow!("fetching shared tree: {error}"))?;
    let latest = events
        .into_iter()
        .filter(|event| event.verify().is_ok())
        .max_by_key(event_sort_key)
        .context("Shared link was not found on configured relays")?;
    cid_from_hashtree_event(&latest, link_key, own_keys)
}

async fn resolve_target_root(
    config_dir: &Path,
    config: &AppConfig,
    target: &RemoteLinkTarget,
    timeout: Duration,
) -> Result<Cid> {
    match &target.kind {
        RemoteLinkKind::Nhash { cid, .. } => Ok(cid.clone()),
        RemoteLinkKind::Mutable {
            pubkey_hex,
            tree_name,
            link_key,
            ..
        } => {
            let own_keys = AppKey::load(key_path_in(config_dir))
                .ok()
                .map(|app_key| app_key.keys().clone());
            if config.relays.is_empty() {
                bail!("Shared link cannot be resolved: no relays configured");
            }
            let client = crate::relay_sync::connect(&config.relays)
                .await
                .context("connecting to relays to open link")?;
            let result = resolve_mutable_root_with_client(
                &client,
                pubkey_hex,
                tree_name,
                link_key.as_ref(),
                own_keys.as_ref(),
                timeout,
            )
            .await;
            crate::relay_sync::shutdown_client(&client).await;
            result
        }
    }
}

fn remote_blossom_client(
    config_dir: &Path,
    config: &AppConfig,
) -> hashtree_blossom::BlossomClient {
    let keys = AppKey::load(key_path_in(config_dir)).map_or_else(
        |_| nostr_sdk::Keys::generate(),
        |app_key| app_key.keys().clone(),
    );
    crate::blossom_sync_client(keys, &config.blossom_servers)
}

fn remote_tree(
    config_dir: &Path,
    config: &AppConfig,
    daemon: &Daemon,
) -> HashTree<WriteBackBlossomStore<hashtree_fs::FsBlobStore>> {
    let blossom = remote_blossom_client(config_dir, config);
    let store = Arc::new(WriteBackBlossomStore::new(
        daemon.tree().get_store(),
        blossom,
    ));
    HashTree::new(HashTreeConfig::new(store))
}

fn combine_subpath(initial: &[String], subpath: &str) -> Result<(Vec<String>, String)> {
    let extra = path_segments(subpath);
    validate_segments(&extra)?;
    let mut full = initial.to_vec();
    full.extend(extra.iter().cloned());
    Ok((full, extra.join("/")))
}

fn web_url_for_subpath(target: &RemoteLinkTarget, extra_subpath: &str) -> String {
    let extra = path_segments(extra_subpath);
    if extra.is_empty() {
        return target.web_url.clone();
    }
    match &target.kind {
        RemoteLinkKind::Nhash { nhash, .. } => {
            let mut segs = target.initial_path.clone();
            segs.extend(extra);
            let encoded = segs
                .iter()
                .map(|seg| encode_uri_component(seg))
                .collect::<Vec<_>>()
                .join("/");
            format!("{DRIVE_WEB_ORIGIN}/#/{nhash}/{encoded}")
        }
        RemoteLinkKind::Mutable {
            npub,
            tree_name,
            link_key,
            ..
        } => {
            let mut segs = vec![tree_name.clone()];
            segs.extend(target.initial_path.iter().cloned());
            segs.extend(extra);
            let encoded = segs
                .iter()
                .map(|seg| encode_uri_component(seg))
                .collect::<Vec<_>>()
                .join("/");
            let key_q = link_key
                .as_ref()
                .map(|k| format!("?k={}", hex::encode(k.as_ref())))
                .unwrap_or_default();
            format!("{DRIVE_WEB_ORIGIN}/#/{npub}/{encoded}{key_q}")
        }
    }
}

/// Inspect a remote `drive.iris.to` link (directory or file) at `subpath`
/// natively using local storage + relays + Blossom.
pub async fn inspect_remote_link(
    config_dir: &Path,
    link: &str,
    subpath: &str,
    timeout: Duration,
) -> Result<RemoteLinkView> {
    let target = parse_remote_link(link)?;
    let config = AppConfig::load_or_default(config_path_in(config_dir))?;
    let daemon = Daemon::open(config_dir)?;
    let root_cid = resolve_target_root(config_dir, &config, &target, timeout).await?;
    let tree = remote_tree(config_dir, &config, &daemon);

    let (full_path, normalized_subpath) = combine_subpath(&target.initial_path, subpath)?;
    let resolved_cid = if full_path.is_empty() {
        root_cid.clone()
    } else {
        tree.resolve(&root_cid, &full_path.join("/"))
            .await?
            .with_context(|| format!("Path not found in shared link: {}", full_path.join("/")))?
    };

    let current_name = full_path
        .last()
        .cloned()
        .unwrap_or_else(|| target.display_name.clone());
    let current_is_doc = is_document_folder_name(&current_name)
        || matches!(&target.kind, RemoteLinkKind::Nhash { doc_kind: Some(_), .. } if normalized_subpath.is_empty());
    let current_doc_kind = document_kind(&current_name)
        .map(ToOwned::to_owned)
        .or_else(|| {
            if normalized_subpath.is_empty()
                && let RemoteLinkKind::Nhash { doc_kind, .. } = &target.kind
            {
                doc_kind.clone()
            } else {
                None
            }
        });
    let title = if current_is_doc {
        document_title(&current_name).to_owned()
    } else {
        current_name
    };

    let web_url = web_url_for_subpath(&target, &normalized_subpath);
    if tree.is_dir(&resolved_cid).await? {
        let mut raw_entries = tree.list_directory(&resolved_cid).await?;
        raw_entries.retain(|entry| !entry.name.starts_with(".hashtree"));
        raw_entries.sort_by(|a, b| {
            let a_dir = a.link_type == hashtree_core::LinkType::Dir;
            let b_dir = b.link_type == hashtree_core::LinkType::Dir;
            b_dir
                .cmp(&a_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        let entries = raw_entries
            .into_iter()
            .map(|entry| {
                let is_dir = entry.link_type == hashtree_core::LinkType::Dir;
                let entry_subpath = if normalized_subpath.is_empty() {
                    entry.name.clone()
                } else {
                    format!("{normalized_subpath}/{}", entry.name)
                };
                RemoteLinkEntry {
                    is_document: is_dir && is_document_folder_name(&entry.name),
                    document_kind: if is_dir {
                        document_kind(&entry.name).map(ToOwned::to_owned)
                    } else {
                        None
                    },
                    name: entry.name,
                    subpath: entry_subpath,
                    kind: if is_dir { "directory" } else { "file" }.to_owned(),
                    size: entry.size,
                }
            })
            .collect();
        return Ok(RemoteLinkView {
            kind: "directory".to_owned(),
            title,
            root_title: target.display_name,
            web_url,
            current_subpath: normalized_subpath,
            size: 0,
            is_document: current_is_doc,
            document_kind: current_doc_kind,
            entries,
        });
    }

    let size = tree.get_size(&resolved_cid.hash).await?;
    Ok(RemoteLinkView {
        kind: "file".to_owned(),
        title,
        root_title: target.display_name,
        web_url,
        current_subpath: normalized_subpath,
        size,
        is_document: false,
        document_kind: None,
        entries: Vec::new(),
    })
}

/// Download a file inside a remote link directly to `output_path` for native
/// preview (iOS `QuickLook` / Android viewer).
pub async fn materialize_remote_link_file(
    config_dir: &Path,
    link: &str,
    subpath: &str,
    output_path: &Path,
    timeout: Duration,
) -> Result<RemoteLinkFileOutput> {
    let target = parse_remote_link(link)?;
    let config = AppConfig::load_or_default(config_path_in(config_dir))?;
    let daemon = Daemon::open(config_dir)?;
    let root_cid = resolve_target_root(config_dir, &config, &target, timeout).await?;
    let tree = remote_tree(config_dir, &config, &daemon);

    let (full_path, _) = combine_subpath(&target.initial_path, subpath)?;
    let resolved_cid = if full_path.is_empty() {
        root_cid
    } else {
        tree.resolve(&root_cid, &full_path.join("/"))
            .await?
            .with_context(|| format!("File not found in shared link: {}", full_path.join("/")))?
    };
    anyhow::ensure!(
        !tree.is_dir(&resolved_cid).await?,
        "Target is a folder, not a file"
    );
    let bytes = tree
        .get(&resolved_cid, None)
        .await?
        .context("File content could not be downloaded")?;
    if let Some(parent) = output_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    crate::atomic_write(output_path, &bytes)?;
    let name = full_path
        .last()
        .cloned()
        .unwrap_or_else(|| target.display_name.clone());
    let mime_type = mime_guess::from_path(&name)
        .first_or_octet_stream()
        .essence_str()
        .to_owned();
    Ok(RemoteLinkFileOutput {
        path: output_path.to_string_lossy().into_owned(),
        name,
        size: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
        mime_type,
    })
}

/// Download the remote link target (file OR entire directory tree) into a
/// local temp folder or return its resolved `(name, is_dir, nhash, files)` so
/// `iris-drive-app-core` can commit it cleanly through the Drive provider.
pub async fn collect_remote_link_files(
    config_dir: &Path,
    link: &str,
    subpath: &str,
    timeout: Duration,
) -> Result<(String, bool, Vec<(String, Vec<u8>)>)> {
    let target = parse_remote_link(link)?;
    let config = AppConfig::load_or_default(config_path_in(config_dir))?;
    let daemon = Daemon::open(config_dir)?;
    let root_cid = resolve_target_root(config_dir, &config, &target, timeout).await?;
    let tree = remote_tree(config_dir, &config, &daemon);

    let (full_path, _) = combine_subpath(&target.initial_path, subpath)?;
    let resolved_cid = if full_path.is_empty() {
        root_cid
    } else {
        tree.resolve(&root_cid, &full_path.join("/"))
            .await?
            .with_context(|| format!("Not found in shared link: {}", full_path.join("/")))?
    };
    let name = full_path
        .last()
        .cloned()
        .unwrap_or_else(|| target.display_name.clone());
    if !tree.is_dir(&resolved_cid).await? {
        let bytes = tree
            .get(&resolved_cid, None)
            .await?
            .context("File content could not be downloaded")?;
        return Ok((name, false, vec![(String::new(), bytes)]));
    }
    let walked = tree.walk(&resolved_cid, "").await?;
    let mut files = Vec::new();
    for entry in walked {
        if entry.link_type == hashtree_core::LinkType::Dir || entry.path.is_empty() {
            continue;
        }
        if entry
            .path
            .split('/')
            .any(|seg| seg.starts_with(".hashtree"))
        {
            continue;
        }
        let cid = Cid {
            hash: entry.hash,
            key: entry.key,
        };
        let bytes = tree
            .get(&cid, None)
            .await?
            .with_context(|| format!("Missing file content: {}", entry.path))?;
        files.push((entry.path, bytes));
    }
    let _ = nhash_encode_full(&NHashData {
        hash: resolved_cid.hash,
        decrypt_key: resolved_cid.key,
    });
    Ok((name, true, files))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_remote_link_handles_dir_link_with_secret_and_nhash_dir_query() {
        let npub = crate::gateway::IRIS_SITES_PORTAL_NPUB;
        let key = "ab".repeat(33);
        let dir_url = format!("https://drive.iris.to/#/{npub}/My%20Trip?k={key}");
        let parsed = parse_remote_link(&dir_url).expect("parse mutable dir link");
        assert_eq!(parsed.display_name, "My Trip");
        assert_eq!(parsed.initial_path, Vec::<String>::new());
        assert_eq!(parsed.web_url, dir_url);
        match parsed.kind {
            RemoteLinkKind::Mutable {
                tree_name,
                link_key,
                ..
            } => {
                assert_eq!(tree_name, "My Trip");
                assert_eq!(link_key.map(|k| hex::encode(k.as_ref())), Some(key));
            }
            RemoteLinkKind::Nhash { .. } => panic!("expected mutable"),
        }

        let nhash = "nhash1qqsyktrn6c5r444rhjt2qfv6a6uu5hcsrlcvk202whqhxyk3fwkl83s9yr8ngvg5489t2sqnpzqyk7um2ug688j42y57375qex7vgpc384vdv9mr60t";
        let nhash_dir = format!("https://drive.iris.to/#/{nhash}?name=Photos%202026");
        let parsed_dir = parse_remote_link(&nhash_dir).expect("parse nhash dir link");
        assert_eq!(parsed_dir.display_name, "Photos 2026");
        assert_eq!(parsed_dir.initial_path, Vec::<String>::new());

        let nhash_doc = format!("https://drive.iris.to/#/{nhash}?doc=Budget&kind=sheet");
        let parsed_doc = parse_remote_link(&nhash_doc).expect("parse nhash doc link");
        assert_eq!(parsed_doc.display_name, "Budget");
        match parsed_doc.kind {
            RemoteLinkKind::Nhash { doc_kind, .. } => {
                assert_eq!(doc_kind.as_deref(), Some("sheet"));
            }
            RemoteLinkKind::Mutable { .. } => panic!("expected nhash"),
        }
    }

    #[tokio::test]
    async fn explicit_empty_relays_do_not_fall_back_to_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let default_cfg = AppConfig::load_or_default(config_path_in(dir.path())).unwrap();
        assert!(
            !default_cfg.relays.is_empty(),
            "missing config file should still use default relays"
        );

        let profile = crate::Profile::create(dir.path(), Some("Test".to_owned())).unwrap();
        let mut cfg = AppConfig {
            profile: Some(profile.state),
            ..AppConfig::default()
        };
        cfg.relays.clear();
        cfg.blossom_servers.clear();
        cfg.save(config_path_in(dir.path())).unwrap();

        let npub = crate::gateway::IRIS_SITES_PORTAL_NPUB;
        let url = format!("https://drive.iris.to/#/{npub}/My%20Trip");
        let err = inspect_remote_link(dir.path(), &url, "", Duration::from_secs(5))
            .await
            .expect_err("explicit empty relays must not fall back to public relays");
        assert!(
            err.to_string().contains("no relays configured"),
            "unexpected error for empty relays: {err:#}"
        );
    }

    #[tokio::test]
    async fn explicit_empty_blossom_servers_do_not_fall_back_to_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let default_cfg = AppConfig::load_or_default(config_path_in(dir.path())).unwrap();
        let default_client = remote_blossom_client(dir.path(), &default_cfg);
        assert!(
            !default_client.read_servers().is_empty(),
            "missing config file should still use default Blossom servers"
        );

        let profile = crate::Profile::create(dir.path(), Some("Test".to_owned())).unwrap();
        let mut cfg = AppConfig {
            profile: Some(profile.state),
            ..AppConfig::default()
        };
        cfg.relays.clear();
        cfg.blossom_servers.clear();
        cfg.save(config_path_in(dir.path())).unwrap();

        let loaded = AppConfig::load_or_default(config_path_in(dir.path())).unwrap();
        let empty_client = remote_blossom_client(dir.path(), &loaded);
        assert!(
            empty_client.read_servers().is_empty() && empty_client.write_servers().is_empty(),
            "explicit empty Blossom servers must stay empty"
        );

        // Local nhash still resolves without Blossom servers.
        let daemon = Daemon::open(dir.path()).unwrap();
        let (local_cid, _) = daemon.tree().put(b"local-only").await.unwrap();
        let local_nhash = nhash_encode_full(&NHashData {
            hash: local_cid.hash,
            decrypt_key: local_cid.key,
        })
        .unwrap();
        let view = inspect_remote_link(dir.path(), &local_nhash, "", Duration::from_secs(5))
            .await
            .expect("local nhash should open with zero Blossom servers");
        assert_eq!(view.kind, "file");
        assert!(view.size >= 10);
        let local_out = dir.path().join("local.bin");
        let materialized = materialize_remote_link_file(
            dir.path(),
            &local_nhash,
            "",
            &local_out,
            Duration::from_secs(5),
        )
        .await
        .expect("local nhash should materialize with zero Blossom servers");
        assert_eq!(materialized.size, 10);
        assert_eq!(std::fs::read(&local_out).unwrap(), b"local-only");

        // Missing nhash fails cleanly without hitting public Blossom defaults.
        let missing_nhash = nhash_encode_full(&NHashData {
            hash: [0x5a; 32],
            decrypt_key: None,
        })
        .unwrap();
        let out = dir.path().join("missing.bin");
        let err = materialize_remote_link_file(
            dir.path(),
            &missing_nhash,
            "",
            &out,
            Duration::from_secs(5),
        )
        .await
        .expect_err("missing nhash should fail locally with zero Blossom servers");
        assert!(
            err.to_string().contains("could not be downloaded"),
            "unexpected error for missing nhash: {err:#}"
        );
    }
}
