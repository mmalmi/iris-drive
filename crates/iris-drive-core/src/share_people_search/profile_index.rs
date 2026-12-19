//! Public `profile-search` `hashtree-index` B-tree lookup for native share
//! people search, matching `iris-drive-web`'s `publishedProfiles`.

use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use hashtree_blossom::{BlossomClient, BlossomStore};
use hashtree_core::{Cid, NHashData, Store, nhash_decode, nhash_encode_full};
use hashtree_index::{SearchIndex, SearchIndexOptions, SearchOptions};
use nostr_sdk::{Alphabet, Filter, Keys, Kind, PublicKey, SingleLetterTag};
use serde::Deserialize;

use crate::app_key_summary::pubkey_npub;
use crate::atomic_file::atomic_write;
use crate::link_input::normalize_app_key_pubkey;
use crate::relay_sync;

use super::ShareContactCandidate;

/// Same public directory publisher used by `iris-drive-web` and `iris.to`.
pub const PROFILE_INDEX_NPUB: &str =
    "npub1yscmnnadrmvape0mvgzfx9uyl267klnhzy8znsr6ysl8wtxngpqsnx6dm0";
pub const PROFILE_INDEX_TREE: &str = "profile-search";
/// Pinned `profile-search` snapshot CID used until a fresher signed root is
/// discovered on relays.
pub const PROFILE_INDEX_SNAPSHOT: &str = "nhash1qqs2l0cus9gusd9q7njwhqva5card6vgasr2yahwpswccrtelvlnlcs9yrtr0lv032mslyg375sapxlzjtutvje6veznpj2sp89jzzknxxy96zg93n4";

const PROFILE_PREFIX: &str = "p:";
const PUBLIC_INDEX_BLOSSOM_URL: &str = "https://cdn.iris.to";
const PROFILE_INDEX_ROOT_FILE: &str = "profile-search-root.txt";
const PROFILE_INDEX_SEARCH_TIMEOUT: Duration = Duration::from_secs(4);
const PROFILE_INDEX_ROOT_REFRESH_INTERVAL: Duration = Duration::from_mins(30);
const PROFILE_INDEX_ROOT_FETCH_TIMEOUT: Duration = Duration::from_secs(3);
const PROFILE_INDEX_CACHE_MAX_BYTES: usize = 8 * 1024 * 1024;
const PUBLISHED_ORDER_OFFSET: usize = 1000;

#[derive(Debug, Deserialize)]
struct StoredProfileEntry {
    #[serde(default)]
    pubkey: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    nip05: Option<String>,
    #[serde(default)]
    picture: Option<String>,
}

struct RootCacheState {
    cid: Option<Cid>,
    last_refresh_attempt: Option<Instant>,
}

fn root_cache() -> &'static Mutex<RootCacheState> {
    static CACHE: OnceLock<Mutex<RootCacheState>> = OnceLock::new();
    CACHE.get_or_init(|| {
        Mutex::new(RootCacheState {
            cid: None,
            last_refresh_attempt: None,
        })
    })
}

fn shared_blossom_store(extra_servers: &[String]) -> Arc<BlossomStore> {
    static STORE: OnceLock<Arc<BlossomStore>> = OnceLock::new();
    Arc::clone(STORE.get_or_init(|| {
        let mut servers = vec![PUBLIC_INDEX_BLOSSOM_URL.to_owned()];
        for server in extra_servers {
            let trimmed = server.trim();
            if !trimmed.is_empty() && !servers.iter().any(|existing| existing == trimmed) {
                servers.push(trimmed.to_owned());
            }
        }
        let client = BlossomClient::new_empty(Keys::generate()).with_read_servers(servers);
        Arc::new(BlossomStore::new(client).with_max_cache_bytes(PROFILE_INDEX_CACHE_MAX_BYTES))
    }))
}

/// Decode the pinned `profile-search` snapshot CID.
#[must_use]
pub fn pinned_profile_index_root() -> Option<Cid> {
    decode_nhash_cid(PROFILE_INDEX_SNAPSHOT)
}

fn decode_nhash_cid(value: &str) -> Option<Cid> {
    let data = nhash_decode(value.trim()).ok()?;
    Some(Cid {
        hash: data.hash,
        key: data.decrypt_key,
    })
}

fn load_stored_root(config_dir: &Path) -> Option<Cid> {
    if let Ok(raw) = std::fs::read_to_string(config_dir.join(PROFILE_INDEX_ROOT_FILE))
        && let Some(cid) = decode_nhash_cid(&raw)
    {
        return Some(cid);
    }
    pinned_profile_index_root()
}

fn persist_root(config_dir: &Path, cid: &Cid) {
    let nhash = NHashData {
        hash: cid.hash,
        decrypt_key: cid.key,
    };
    if let Ok(encoded) = nhash_encode_full(&nhash) {
        let _ = atomic_write(
            &config_dir.join(PROFILE_INDEX_ROOT_FILE),
            encoded.as_bytes(),
        );
    }
}

async fn resolve_latest_root_from_relays(relays: &[String]) -> Option<Cid> {
    if relays.is_empty() {
        return None;
    }
    let publisher = PublicKey::parse(PROFILE_INDEX_NPUB).ok()?;
    let client = relay_sync::connect(relays).await.ok()?;
    let filter = Filter::new()
        .author(publisher)
        .kind(Kind::Custom(30_064))
        .custom_tag(SingleLetterTag::lowercase(Alphabet::D), PROFILE_INDEX_TREE)
        .limit(3);
    let events = relay_sync::fetch_events(&client, vec![filter], PROFILE_INDEX_ROOT_FETCH_TIMEOUT)
        .await
        .ok();
    relay_sync::shutdown_client(&client).await;

    let mut latest = events?
        .into_iter()
        .filter(|event| event.pubkey == publisher && event.verify().is_ok())
        .collect::<Vec<_>>();
    latest.sort_by_key(|event| std::cmp::Reverse(event.created_at));
    for event in latest {
        let mut hash = None;
        let mut key = None;
        for tag in event.tags.iter().map(nostr_sdk::Tag::as_slice) {
            match tag.first().map(String::as_str) {
                Some("hash") if hash.is_none() => {
                    hash = tag
                        .get(1)
                        .and_then(|value| hashtree_core::from_hex(value).ok());
                }
                Some("key") if key.is_none() => {
                    key = tag
                        .get(1)
                        .and_then(|value| hashtree_core::ObjectKey::from_hex(value).ok());
                }
                _ => {}
            }
        }
        if let Some(hash) = hash {
            return Some(Cid { hash, key });
        }
    }
    None
}

fn current_public_index_root(config_dir: &Path, relays: &[String]) -> Option<Cid> {
    let (current, should_refresh) = {
        let mut guard = root_cache()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.cid.is_none() {
            guard.cid = load_stored_root(config_dir);
        }
        let stale = guard
            .last_refresh_attempt
            .is_none_or(|ts| ts.elapsed() >= PROFILE_INDEX_ROOT_REFRESH_INTERVAL);
        if stale {
            guard.last_refresh_attempt = Some(Instant::now());
        }
        (guard.cid.clone(), stale)
    };

    if should_refresh && !relays.is_empty() {
        let dir = config_dir.to_path_buf();
        let relays = relays.to_vec();
        tokio::spawn(async move {
            if let Some(fresh) = resolve_latest_root_from_relays(&relays).await {
                persist_root(&dir, &fresh);
                let mut guard = root_cache()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                guard.cid = Some(fresh);
            }
        });
    }

    current
}

/// Query any `hashtree_core::Store` holding a `profile-search` `SearchIndex`
/// B-tree (used by both public Blossom search and deterministic unit tests).
pub async fn search_profile_index_with_store<S: Store + 'static>(
    store: Arc<S>,
    root: &Cid,
    query: &str,
    limit: usize,
) -> Vec<ShareContactCandidate> {
    if limit == 0 {
        return Vec::new();
    }
    let index = SearchIndex::new(store, SearchIndexOptions::default());
    let Ok(Ok(results)) = tokio::time::timeout(
        PROFILE_INDEX_SEARCH_TIMEOUT,
        index.search(
            Some(root),
            PROFILE_PREFIX,
            query,
            SearchOptions {
                limit: Some(limit),
                full_match: false,
            },
        ),
    )
    .await
    else {
        return Vec::new();
    };

    results
        .into_iter()
        .enumerate()
        .filter_map(|(order, result)| {
            let stored: StoredProfileEntry = serde_json::from_str(&result.value).ok()?;
            let raw_pk = stored.pubkey.as_deref().unwrap_or(&result.id);
            let pubkey = normalize_app_key_pubkey(raw_pk).ok()?;
            Some(ShareContactCandidate {
                npub: Some(pubkey_npub(&pubkey)),
                pubkey,
                display_name: stored.name.filter(|name| !name.trim().is_empty()),
                nip05: stored.nip05.filter(|nip| !nip.trim().is_empty()),
                picture: stored.picture.filter(|url| url.len() <= 2048),
                order: PUBLISHED_ORDER_OFFSET + order,
            })
        })
        .collect()
}

pub(super) async fn search_public_profile_index(
    config_dir: &Path,
    relays: &[String],
    blossom_servers: &[String],
    query: &str,
    limit: usize,
) -> Vec<ShareContactCandidate> {
    let Some(root) = current_public_index_root(config_dir, relays) else {
        return Vec::new();
    };
    let store = shared_blossom_store(blossom_servers);
    search_profile_index_with_store(store, &root, query, limit).await
}
