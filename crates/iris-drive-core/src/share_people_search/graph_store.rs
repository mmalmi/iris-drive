//! Persistent `nostr-social-graph` cache and kind-0 profile cache for native
//! share people search.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use nostr_sdk::{Event, Filter, Kind, PublicKey};
use nostr_social_graph::{BinaryBudget, MOBILE_MIN_USERS, NostrEvent, SocialGraph};
use serde::{Deserialize, Serialize};

use crate::atomic_file::atomic_write;
use crate::relay_sync;

pub const SOCIAL_GRAPH_FILE: &str = "social-graph.bin";
pub const SOCIAL_PROFILES_CACHE_FILE: &str = "social-profiles-cache.json";

const GRAPH_REFRESH_INTERVAL: Duration = Duration::from_mins(5);
const GRAPH_BOOTSTRAP_TIMEOUT: Duration = Duration::from_secs(5);
const RELAY_FETCH_TIMEOUT: Duration = Duration::from_secs(2);
const PROFILE_REFRESH_INTERVAL: Duration = Duration::from_mins(10);
const MAX_FOLLOW_GRAPH_FETCH_AUTHORS: usize = 64;
const MAX_PROFILE_FETCH_AUTHORS: usize = 250;
const OVERMUTE_THRESHOLD: f64 = 1.0;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedSocialProfile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nip05: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
    // Older cache files omitted pictures even when the profile had one.
    #[serde(default)]
    pub picture_checked: bool,
    #[serde(default)]
    pub created_at: u64,
}

impl CachedSocialProfile {
    #[must_use]
    pub fn preferred_name(&self) -> Option<String> {
        [self.display_name.as_deref(), self.name.as_deref()]
            .into_iter()
            .flatten()
            .find_map(crate::display_names::readable_name)
            .map(str::to_owned)
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct ProfileCacheFile {
    #[serde(default)]
    updated_at: u64,
    #[serde(default)]
    profiles: BTreeMap<String, CachedSocialProfile>,
}

struct InMemoryGraphEntry {
    root: String,
    graph: SocialGraph,
    last_refreshed: Option<Instant>,
}

struct InMemoryProfileEntry {
    profiles: BTreeMap<String, CachedSocialProfile>,
    last_refreshed: Option<Instant>,
}

fn graph_cache() -> &'static Mutex<HashMap<PathBuf, InMemoryGraphEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, InMemoryGraphEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn profile_cache() -> &'static Mutex<HashMap<PathBuf, InMemoryProfileEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, InMemoryProfileEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

/// Load a cached `SocialGraph` from `<config_dir>/social-graph.bin`, rooted at
/// `root_pubkey`. Returns an empty graph if absent or unreadable.
#[must_use]
pub fn load_cached_social_graph(config_dir: &Path, root_pubkey: &str) -> SocialGraph {
    let path = config_dir.join(SOCIAL_GRAPH_FILE);
    let Ok(bytes) = std::fs::read(&path) else {
        return SocialGraph::new(root_pubkey);
    };
    match SocialGraph::from_binary(root_pubkey, &bytes) {
        Ok(mut graph) => {
            let _ = graph.set_root(root_pubkey);
            graph
        }
        Err(_) => SocialGraph::new(root_pubkey),
    }
}

/// Persist `graph` to `<config_dir>/social-graph.bin` with a bounded binary
/// budget so native storage stays compact.
pub fn save_cached_social_graph(config_dir: &Path, graph: &SocialGraph) -> std::io::Result<()> {
    let budget = BinaryBudget {
        max_nodes: Some(50_000),
        max_edges: Some(250_000),
        max_distance: Some(3),
        max_edges_per_node: Some(2_000),
    };
    let bytes = graph
        .to_binary_with_budget(budget)
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    atomic_write(&config_dir.join(SOCIAL_GRAPH_FILE), &bytes)
}

#[must_use]
pub fn load_cached_social_profiles(config_dir: &Path) -> BTreeMap<String, CachedSocialProfile> {
    let path = config_dir.join(SOCIAL_PROFILES_CACHE_FILE);
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<ProfileCacheFile>(&bytes).ok())
        .map(|file| file.profiles)
        .unwrap_or_default()
}

pub fn save_cached_social_profiles(
    config_dir: &Path,
    profiles: &BTreeMap<String, CachedSocialProfile>,
) -> std::io::Result<()> {
    let file = ProfileCacheFile {
        updated_at: now_unix_secs(),
        profiles: profiles.clone(),
    };
    let bytes = serde_json::to_vec(&file).map_err(std::io::Error::other)?;
    atomic_write(&config_dir.join(SOCIAL_PROFILES_CACHE_FILE), &bytes)
}

/// Read only local data when opening an existing share. Reuse the search
/// caches without cloning or re-rooting the entire graph for every row.
#[must_use]
pub fn cached_person(
    dir: &Path,
    root: &str,
    key: &str,
) -> (Option<u32>, Option<CachedSocialProfile>) {
    let distance = {
        let mut graphs = graph_cache()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = graphs
            .entry(dir.to_owned())
            .or_insert_with(|| InMemoryGraphEntry {
                root: root.to_owned(),
                graph: load_cached_social_graph(dir, root),
                last_refreshed: None,
            });
        if entry.root != root {
            let _ = entry.graph.set_root(root);
            root.clone_into(&mut entry.root);
            entry.last_refreshed = None;
        }
        super::known_follow_distance(entry.graph.get_follow_distance(key))
    };
    let mut profiles = profile_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let entry = profiles
        .entry(dir.to_owned())
        .or_insert_with(|| InMemoryProfileEntry {
            profiles: load_cached_social_profiles(dir),
            last_refreshed: None,
        });
    (distance, entry.profiles.get(key).cloned())
}

pub(super) async fn load_or_refresh_graph(
    config_dir: &Path,
    root_pubkey: &str,
    owners: &[String],
    relays: &[String],
    allow_network: bool,
) -> SocialGraph {
    let cache_key = config_dir.to_path_buf();
    let (mut graph, needs_refresh) = {
        let mut guard = graph_cache()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(entry) = guard.get_mut(&cache_key) {
            let root_changed = entry.root != root_pubkey;
            if root_changed {
                let _ = entry.graph.set_root(root_pubkey);
                root_pubkey.clone_into(&mut entry.root);
                entry.last_refreshed = None;
            }
            let stale = entry
                .last_refreshed
                .is_none_or(|ts| ts.elapsed() >= GRAPH_REFRESH_INTERVAL);
            (
                entry.graph.clone(),
                allow_network && (root_changed || stale),
            )
        } else {
            let loaded = load_cached_social_graph(config_dir, root_pubkey);
            guard.insert(
                cache_key.clone(),
                InMemoryGraphEntry {
                    root: root_pubkey.to_owned(),
                    graph: loaded.clone(),
                    last_refreshed: None,
                },
            );
            (loaded, allow_network)
        }
    };

    if !needs_refresh {
        return graph;
    }

    let mut dirty = false;
    if graph.size().users <= 1
        && let Ok(Ok(snapshot)) = tokio::time::timeout(
            GRAPH_BOOTSTRAP_TIMEOUT,
            nostr_social_graph::public_snapshot::fetch(root_pubkey, MOBILE_MIN_USERS),
        )
        .await
    {
        graph = snapshot.graph;
        let _ = graph.set_root(root_pubkey);
        dirty = true;
    }

    if !relays.is_empty() && refresh_contact_lists_from_relays(&mut graph, owners, relays).await {
        dirty = true;
    }

    if dirty {
        let _ = save_cached_social_graph(config_dir, &graph);
    }

    let mut guard = graph_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.insert(
        cache_key,
        InMemoryGraphEntry {
            root: root_pubkey.to_owned(),
            graph: graph.clone(),
            last_refreshed: Some(Instant::now()),
        },
    );
    graph
}

async fn refresh_contact_lists_from_relays(
    graph: &mut SocialGraph,
    owners: &[String],
    relays: &[String],
) -> bool {
    let Ok(client) = relay_sync::connect(relays).await else {
        return false;
    };
    let mut changed = false;

    let owner_keys: Vec<PublicKey> = owners
        .iter()
        .filter_map(|pk| PublicKey::from_hex(pk).ok())
        .collect();
    if !owner_keys.is_empty() {
        let filter = Filter::new()
            .authors(owner_keys)
            .kinds([Kind::ContactList, Kind::MuteList]);
        if let Ok(events) =
            relay_sync::fetch_events(&client, vec![filter], RELAY_FETCH_TIMEOUT).await
        {
            for event in &events {
                if ingest_sdk_event(graph, event) {
                    changed = true;
                }
            }
        }
    }

    // Also pull 2nd-hop follow lists for up to 64 direct follows so
    // `followed_by_friends` and follow distance 2 work accurately.
    let second_hop: Vec<PublicKey> = owners
        .iter()
        .flat_map(|owner| graph.get_followed_by_user(owner))
        .filter(|pk| graph.get_follow_list_created_at(pk).is_none())
        .take(MAX_FOLLOW_GRAPH_FETCH_AUTHORS)
        .filter_map(|pk| PublicKey::from_hex(&pk).ok())
        .collect();
    if !second_hop.is_empty() {
        let filter = Filter::new()
            .authors(second_hop)
            .kinds([Kind::ContactList, Kind::MuteList]);
        if let Ok(events) =
            relay_sync::fetch_events(&client, vec![filter], RELAY_FETCH_TIMEOUT).await
        {
            for event in &events {
                if ingest_sdk_event(graph, event) {
                    changed = true;
                }
            }
        }
    }

    if changed {
        graph.recalculate_follow_distances();
    }
    relay_sync::shutdown_client(&client).await;
    changed
}

fn ingest_sdk_event(graph: &mut SocialGraph, event: &Event) -> bool {
    let kind = u32::from(event.kind.as_u16());
    if !matches!(kind, 3 | 10_000) {
        return false;
    }
    let converted = NostrEvent {
        created_at: event.created_at.as_secs(),
        content: event.content.clone(),
        tags: event
            .tags
            .iter()
            .map(|tag| tag.as_slice().to_vec())
            .collect(),
        kind,
        pubkey: event.pubkey.to_hex(),
        id: event.id.to_hex(),
        sig: event.sig.to_string(),
    };
    graph.handle_event(&converted, true, OVERMUTE_THRESHOLD);
    true
}

pub(super) async fn load_or_refresh_profiles(
    config_dir: &Path,
    followed: &[String],
    relays: &[String],
    allow_network: bool,
) -> BTreeMap<String, CachedSocialProfile> {
    let cache_key = config_dir.to_path_buf();
    let (mut profiles, needs_refresh) = {
        let mut guard = profile_cache()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(entry) = guard.get(&cache_key) {
            let stale = entry
                .last_refreshed
                .is_none_or(|ts| ts.elapsed() >= PROFILE_REFRESH_INTERVAL);
            let missing_some = followed
                .iter()
                .take(MAX_PROFILE_FETCH_AUTHORS)
                .any(|pk| !entry.profiles.contains_key(pk));
            (
                entry.profiles.clone(),
                allow_network && !relays.is_empty() && (stale || missing_some),
            )
        } else {
            let loaded = load_cached_social_profiles(config_dir);
            guard.insert(
                cache_key.clone(),
                InMemoryProfileEntry {
                    profiles: loaded.clone(),
                    last_refreshed: None,
                },
            );
            (loaded, allow_network && !relays.is_empty())
        }
    };

    if !needs_refresh || followed.is_empty() {
        return profiles;
    }

    let missing: Vec<PublicKey> = followed
        .iter()
        .filter(|pk| profiles.get(*pk).is_none_or(|p| !p.picture_checked))
        .take(MAX_PROFILE_FETCH_AUTHORS)
        .filter_map(|pk| PublicKey::from_hex(pk).ok())
        .collect();
    if missing.is_empty() {
        return profiles;
    }

    if let Ok(client) = relay_sync::connect(relays).await {
        let filter = Filter::new().authors(missing).kind(Kind::Metadata);
        if let Ok(events) =
            relay_sync::fetch_events(&client, vec![filter], RELAY_FETCH_TIMEOUT).await
        {
            let mut updated = false;
            for event in events {
                if let Some((pk, entry)) = parse_kind0_profile(&event) {
                    let replace = profiles
                        .get(&pk)
                        .is_none_or(|prev| entry.created_at >= prev.created_at);
                    if replace {
                        profiles.insert(pk, entry);
                        updated = true;
                    }
                }
            }
            if updated {
                let _ = save_cached_social_profiles(config_dir, &profiles);
            }
        }
        relay_sync::shutdown_client(&client).await;
    }

    let mut guard = profile_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.insert(
        cache_key,
        InMemoryProfileEntry {
            profiles: profiles.clone(),
            last_refreshed: Some(Instant::now()),
        },
    );
    profiles
}

fn parse_kind0_profile(event: &Event) -> Option<(String, CachedSocialProfile)> {
    let parsed: serde_json::Value = serde_json::from_str(&event.content).ok()?;
    let map = parsed.as_object()?;
    let read_str = |key: &str| {
        map.get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    let name = read_str("name");
    let display_name = read_str("display_name").or_else(|| read_str("displayName"));
    let nip05 = read_str("nip05");
    let picture = read_str("picture").filter(|src| src.len() <= 2048);
    if name.is_none() && display_name.is_none() && nip05.is_none() && picture.is_none() {
        return None;
    }
    Some((
        event.pubkey.to_hex(),
        CachedSocialProfile {
            name,
            display_name,
            nip05,
            picture,
            picture_checked: true,
            created_at: event.created_at.as_secs(),
        },
    ))
}
