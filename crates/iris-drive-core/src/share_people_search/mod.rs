//! `nostr-social-graph`-backed people search for sharing folders and files on
//! native shells (macOS, iOS, Android, Linux, Windows, CLI, and local control
//! panel).
//!
//! Mirrors `iris-drive-web`'s `sharePeopleSearch` + `shareContacts` pipeline:
//! - Roots the social graph on the newest active linked `social_profile` pubkey
//!   when present, falling back to the Drive `AppKey` pubkey.
//! - Combines known share members, followed Nostr contacts (with kind-0 names),
//!   the public `profile-search` `hashtree-index` B-tree, and direct
//!   `npub1...`/`nprofile1...`/hex pubkey inputs.
//! - Ranks matches by follow distance first, then query + graph proximity +
//!   mutual-friend follower count, then source order and display name.

mod graph_store;
mod profile_index;

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use hashtree_core::{Cid, Store};
pub use nostr_social_graph::{NostrEvent, SocialGraph};
use serde::{Deserialize, Serialize};

use crate::app_key_summary::pubkey_npub;
use crate::config::AppConfig;
use crate::display_names::{generated_name, readable_name};
use crate::link_input::normalize_app_key_pubkey;
use crate::paths::config_path_in;
use crate::sharing::ShareMemberStatus;

pub use graph_store::{
    CachedSocialProfile, SOCIAL_GRAPH_FILE, SOCIAL_PROFILES_CACHE_FILE, cached_person,
    load_cached_social_graph, load_cached_social_profiles, save_cached_social_graph,
    save_cached_social_profiles,
};
pub use profile_index::{
    PROFILE_INDEX_NPUB, PROFILE_INDEX_SNAPSHOT, PROFILE_INDEX_TREE, pinned_profile_index_root,
    search_profile_index_with_store,
};

/// Distances at or above this threshold mean the graph has no path to the user.
pub const UNKNOWN_FOLLOW_DISTANCE: u32 = 100;
const DEFAULT_SEARCH_LIMIT: usize = 8;

/// Unranked person candidate collected from local shares, followed profiles,
/// public `profile-search` index, or direct key input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareContactCandidate {
    pub pubkey: String,
    pub npub: Option<String>,
    pub display_name: Option<String>,
    pub nip05: Option<String>,
    pub picture: Option<String>,
    pub order: usize,
}

/// Ranked contact returned to native shells for share-invite suggestions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RankedShareContact {
    pub pubkey: String,
    pub npub: String,
    pub display_name: String,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nip05: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow_distance: Option<u32>,
    #[serde(skip)]
    pub picture: Option<String>,
    pub followed_by_friends: usize,
    pub score: f64,
    #[serde(skip)]
    pub order: usize,
}

/// Options controlling network fetches during [`search_share_people_with_options`].
#[derive(Debug, Clone)]
pub struct SharePeopleSearchOptions {
    pub limit: usize,
    pub allow_network: bool,
}

impl Default for SharePeopleSearchOptions {
    fn default() -> Self {
        Self {
            limit: DEFAULT_SEARCH_LIMIT,
            allow_network: true,
        }
    }
}

#[must_use]
pub fn known_follow_distance(distance: u32) -> Option<u32> {
    (distance < UNKNOWN_FOLLOW_DISTANCE).then_some(distance)
}

#[must_use]
pub fn followed_by_friends_count(graph: &SocialGraph, pubkey: &str) -> usize {
    graph
        .get_followers_by_user(pubkey)
        .into_iter()
        .filter(|follower| graph.get_follow_distance(follower) == 1)
        .count()
}

/// Effective `nostr-social-graph` root pubkey for `config`: newest active
/// linked `social_profile` pubkey when present, falling back to the Drive
/// `AppKey` pubkey.
#[must_use]
pub fn resolve_social_graph_root(config: &AppConfig) -> Option<String> {
    let profile = config.profile.as_ref()?;
    let mut linked = profile.active_social_profile_facets();
    linked.sort_by(|left, right| {
        right
            .added_at
            .cmp(&left.added_at)
            .then_with(|| left.pubkey.cmp(&right.pubkey))
    });
    if let Some(facet) = linked
        .into_iter()
        .find(|facet| is_hex_pubkey(&facet.pubkey))
    {
        return Some(facet.pubkey.to_ascii_lowercase());
    }
    let own = profile.app_key_pubkey.trim().to_ascii_lowercase();
    is_hex_pubkey(&own).then_some(own)
}

/// All pubkeys whose follow lists belong to this user (root plus any linked
/// `social_profile` facets and Drive `AppKey`).
#[must_use]
pub fn social_graph_follow_owner_pubkeys(config: &AppConfig) -> Vec<String> {
    let mut owners = Vec::new();
    let mut seen = HashSet::new();
    if let Some(root) = resolve_social_graph_root(config)
        && seen.insert(root.clone())
    {
        owners.push(root);
    }
    if let Some(profile) = config.profile.as_ref() {
        for facet in profile.active_social_profile_facets() {
            let pk = facet.pubkey.trim().to_ascii_lowercase();
            if is_hex_pubkey(&pk) && seen.insert(pk.clone()) {
                owners.push(pk);
            }
        }
        let own = profile.app_key_pubkey.trim().to_ascii_lowercase();
        if is_hex_pubkey(&own) && seen.insert(own.clone()) {
            owners.push(own);
        }
    }
    owners
}

/// Rank `candidates` against `query` using `graph` follow distances and mutual
/// friend follower counts, matching `iris-drive-web`'s `rankShareContacts`.
#[must_use]
pub fn rank_share_contacts(
    query: &str,
    candidates: &[ShareContactCandidate],
    graph: Option<&SocialGraph>,
    limit: usize,
) -> Vec<RankedShareContact> {
    if limit == 0 {
        return Vec::new();
    }
    let normalized_query = query.trim().to_ascii_lowercase();
    let mut best_by_pubkey: BTreeMap<String, RankedShareContact> = BTreeMap::new();

    for candidate in candidates {
        let Some(ranked) = score_candidate(candidate, &normalized_query, graph) else {
            continue;
        };
        let replace = match best_by_pubkey.get(&ranked.pubkey) {
            None => true,
            Some(existing) => compare_ranked(&ranked, existing) == Ordering::Less,
        };
        if replace {
            best_by_pubkey.insert(ranked.pubkey.clone(), ranked);
        }
    }

    let mut ranked: Vec<RankedShareContact> = best_by_pubkey.into_values().collect();
    ranked.sort_by(compare_ranked);
    ranked.truncate(limit);
    distinguish_namesakes(&mut ranked);
    ranked
}

// Only distinguish rows whose visible text would otherwise be identical.
fn distinguish_namesakes(rows: &mut [RankedShareContact]) {
    let mut groups = BTreeMap::new();
    for (index, row) in rows.iter().enumerate() {
        let visible = (row.display_name.to_lowercase(), row.subtitle.to_lowercase());
        groups.entry(visible).or_insert_with(Vec::new).push(index);
    }
    for group in groups.values().filter(|group| group.len() > 1) {
        for &index in group {
            let row = &mut rows[index];
            let alias = generated_name(&row.pubkey);
            let label = row
                .nip05
                .as_deref()
                .filter(|address| *address != row.display_name && *address != row.subtitle)
                .unwrap_or(&alias);
            if !row.subtitle.is_empty() {
                row.subtitle.push_str(" · ");
            }
            row.subtitle.push_str(label);
        }
    }
}

/// Search people to invite to a shared folder for the profile stored in
/// `config_dir`.
pub async fn search_share_people(
    config_dir: &Path,
    query: &str,
    limit: usize,
) -> Vec<RankedShareContact> {
    search_share_people_with_options::<hashtree_core::MemoryStore>(
        config_dir,
        query,
        SharePeopleSearchOptions {
            limit: if limit == 0 {
                DEFAULT_SEARCH_LIMIT
            } else {
                limit
            },
            allow_network: true,
        },
        None,
    )
    .await
}

/// Search people with configurable network access and optional pre-configured
/// `profile-search` store/root (used by deterministic tests).
pub async fn search_share_people_with_options<S: Store + 'static>(
    config_dir: &Path,
    query: &str,
    options: SharePeopleSearchOptions,
    override_index: Option<(Arc<S>, Cid)>,
) -> Vec<RankedShareContact> {
    let trimmed = query.trim();
    if trimmed.is_empty() || options.limit == 0 {
        return Vec::new();
    }

    let config = AppConfig::load_or_default(config_path_in(config_dir)).unwrap_or_default();
    let network_enabled =
        options.allow_network && (!config.relays.is_empty() || !config.blossom_servers.is_empty());
    let root = resolve_social_graph_root(&config);
    let owners = social_graph_follow_owner_pubkeys(&config);

    let (graph, profiles) = match root.as_deref() {
        Some(root_pubkey) => {
            let graph = graph_store::load_or_refresh_graph(
                config_dir,
                root_pubkey,
                &owners,
                &config.relays,
                network_enabled,
            )
            .await;
            let followed = followed_pubkeys(&graph, &owners);
            let profiles = graph_store::load_or_refresh_profiles(
                config_dir,
                &followed,
                &config.relays,
                network_enabled,
            )
            .await;
            (Some(graph), profiles)
        }
        None => (None, BTreeMap::new()),
    };

    let own_pubkey = config
        .profile
        .as_ref()
        .map(|profile| profile.app_key_pubkey.to_ascii_lowercase());
    let mut candidates = known_share_member_candidates(&config, own_pubkey.as_deref());

    if let Some(graph_ref) = graph.as_ref() {
        candidates.extend(followed_profile_candidates(
            graph_ref,
            &owners,
            &profiles,
            own_pubkey.as_deref(),
        ));
    }

    if let Some(direct) = direct_pubkey_candidate(trimmed, &profiles) {
        candidates.push(direct);
    }

    let is_direct_key = normalize_app_key_pubkey(trimmed).is_ok();
    let query_non_ws_len = trimmed.chars().filter(|ch| !ch.is_whitespace()).count();
    if !is_direct_key && query_non_ws_len >= 2 {
        let index_limit = options.limit.saturating_mul(2).max(16);
        let published = if let Some((store, root_cid)) = override_index {
            search_profile_index_with_store(store, &root_cid, trimmed, index_limit).await
        } else if network_enabled {
            profile_index::search_public_profile_index(
                config_dir,
                &config.relays,
                &config.blossom_servers,
                trimmed,
                index_limit,
            )
            .await
        } else {
            Vec::new()
        };
        candidates.extend(published);
    }

    let mut results = rank_share_contacts(trimmed, &candidates, graph.as_ref(), options.limit);
    for result in &mut results {
        result.picture = network_enabled
            .then(|| {
                profiles
                    .get(&result.pubkey)
                    .and_then(|p| p.picture.clone())
                    .or_else(|| result.picture.take())
            })
            .flatten();
    }
    results
}

fn is_hex_pubkey(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn followed_pubkeys(graph: &SocialGraph, owners: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for owner in owners {
        for pk in graph.get_followed_by_user(owner) {
            let normalized = pk.to_ascii_lowercase();
            if is_hex_pubkey(&normalized) && seen.insert(normalized.clone()) {
                result.push(normalized);
            }
        }
    }
    result
}

fn known_share_member_candidates(
    config: &AppConfig,
    own_pubkey: Option<&str>,
) -> Vec<ShareContactCandidate> {
    let mut seen = HashSet::new();
    let mut candidates = Vec::new();
    for folder in &config.shared_folders {
        for member in folder.access_projection().members.into_values() {
            if member.status != ShareMemberStatus::Active {
                continue;
            }
            let Some(hint) = member.representative_npub_hint.as_deref() else {
                continue;
            };
            let Ok(pubkey) = normalize_app_key_pubkey(hint) else {
                continue;
            };
            if own_pubkey == Some(pubkey.as_str()) || !seen.insert(pubkey.clone()) {
                continue;
            }
            candidates.push(ShareContactCandidate {
                npub: Some(pubkey_npub(&pubkey)),
                pubkey,
                display_name: member.display_name.filter(|name| !name.trim().is_empty()),
                nip05: None,
                picture: None,
                order: candidates.len(),
            });
        }
    }
    candidates
}

fn followed_profile_candidates(
    graph: &SocialGraph,
    owners: &[String],
    profiles: &BTreeMap<String, CachedSocialProfile>,
    own_pubkey: Option<&str>,
) -> Vec<ShareContactCandidate> {
    let mut candidates = Vec::new();
    for (idx, pubkey) in followed_pubkeys(graph, owners).into_iter().enumerate() {
        if own_pubkey == Some(pubkey.as_str()) {
            continue;
        }
        let profile = profiles.get(&pubkey);
        let display_name = profile.and_then(CachedSocialProfile::preferred_name);
        let nip05 = profile.and_then(|entry| entry.nip05.clone());
        candidates.push(ShareContactCandidate {
            npub: Some(pubkey_npub(&pubkey)),
            pubkey,
            display_name,
            nip05,
            picture: profile.and_then(|entry| entry.picture.clone()),
            order: 100 + idx,
        });
    }
    candidates
}

fn direct_pubkey_candidate(
    input: &str,
    profiles: &BTreeMap<String, CachedSocialProfile>,
) -> Option<ShareContactCandidate> {
    let pubkey = normalize_app_key_pubkey(input).ok()?;
    let profile = profiles.get(&pubkey);
    Some(ShareContactCandidate {
        npub: Some(pubkey_npub(&pubkey)),
        display_name: profile.and_then(CachedSocialProfile::preferred_name),
        nip05: profile.and_then(|entry| entry.nip05.clone()),
        picture: profile.and_then(|entry| entry.picture.clone()),
        pubkey,
        order: 50,
    })
}

fn score_candidate(
    candidate: &ShareContactCandidate,
    normalized_query: &str,
    graph: Option<&SocialGraph>,
) -> Option<RankedShareContact> {
    let pubkey =
        normalize_app_key_pubkey(candidate.npub.as_deref().unwrap_or(&candidate.pubkey)).ok()?;
    let npub = pubkey_npub(&pubkey);
    let nip05 = candidate
        .nip05
        .as_deref()
        .and_then(readable_name)
        .map(str::to_owned);
    let name = candidate
        .display_name
        .as_deref()
        .and_then(readable_name)
        .or(nip05.as_deref());
    let display_name = name.map_or_else(|| generated_name(&pubkey), str::to_owned);

    if !normalized_query.is_empty() {
        let query_pubkey = normalize_app_key_pubkey(normalized_query).ok();
        let exact_key_match = query_pubkey.as_deref() == Some(pubkey.as_str());
        if !exact_key_match {
            let haystack = format!(
                "{} {} {} {}",
                display_name.to_ascii_lowercase(),
                nip05.as_deref().unwrap_or("").to_ascii_lowercase(),
                npub.to_ascii_lowercase(),
                pubkey
            );
            if !haystack.contains(normalized_query) {
                return None;
            }
        }
    }

    let raw_distance = graph.map(|social| social.get_follow_distance(&pubkey));
    let follow_distance = raw_distance.and_then(known_follow_distance);
    let followed_by_friends = graph.map_or(0, |social| followed_by_friends_count(social, &pubkey));

    let graph_score = follow_distance.map_or(0.0, |dist| (1.0 - f64::from(dist) / 8.0).max(0.0));
    let query_score = if normalized_query.is_empty() {
        0.4
    } else if display_name
        .to_ascii_lowercase()
        .starts_with(normalized_query)
    {
        1.0
    } else {
        0.6
    };
    let capped_friends = u32::try_from(followed_by_friends.min(20)).unwrap_or(20);
    let social_score = graph_score + f64::from(capped_friends) / 100.0;

    let subtitle = match (follow_distance, followed_by_friends) {
        (Some(1), _) => "You follow them".to_owned(),
        (_, 1) => "Followed by 1 friend".to_owned(),
        (_, count) if count > 1 => format!("Followed by {count} friends"),
        _ if name.is_none() => "Generated name".to_owned(),
        _ => nip05
            .as_deref()
            .filter(|address| **address != display_name)
            .unwrap_or_default()
            .to_owned(),
    };

    Some(RankedShareContact {
        subtitle,
        pubkey,
        npub,
        display_name,
        nip05,
        picture: candidate.picture.clone(),
        follow_distance,
        followed_by_friends,
        score: query_score + social_score,
        order: candidate.order,
    })
}

fn compare_ranked(left: &RankedShareContact, right: &RankedShareContact) -> Ordering {
    let left_dist = left.follow_distance.unwrap_or(u32::MAX);
    let right_dist = right.follow_distance.unwrap_or(u32::MAX);
    left_dist
        .cmp(&right_dist)
        .then_with(|| right.score.total_cmp(&left.score))
        .then_with(|| left.order.cmp(&right.order))
        .then_with(|| {
            left.display_name
                .to_ascii_lowercase()
                .cmp(&right.display_name.to_ascii_lowercase())
        })
        .then_with(|| left.pubkey.cmp(&right.pubkey))
}

#[cfg(test)]
mod tests;
