use std::collections::BTreeMap;
use std::sync::Arc;

use hashtree_core::MemoryStore;
use hashtree_index::{SearchIndex, SearchIndexOptions};
use nostr_sdk::{Keys, ToBech32};
use nostr_social_graph::{NostrEvent, SocialGraph};
use tempfile::TempDir;

use super::{
    CachedSocialProfile, ShareContactCandidate, SharePeopleSearchOptions,
    followed_by_friends_count, load_cached_social_graph, pinned_profile_index_root,
    rank_share_contacts, resolve_social_graph_root, save_cached_social_graph,
    save_cached_social_profiles, search_share_people_with_options,
};
use crate::config::AppConfig;
use crate::paths::config_path_in;
use crate::profile::Profile;

#[test]
fn share_suggestions_keep_keys_for_invites_and_show_names_instead() {
    let pubkey = "12".repeat(32);
    let npub = crate::app_key_summary::pubkey_npub(&pubkey);
    for name in [
        None,
        Some(npub.clone()),
        Some(pubkey.clone()),
        Some("npub1abc…def".into()),
    ] {
        let contact = ShareContactCandidate {
            pubkey: pubkey.clone(),
            npub: None,
            display_name: name,
            nip05: None,
            picture: None,
            order: 0,
        };
        let result = rank_share_contacts(&npub, &[contact], None, 1);
        assert_eq!(result[0].npub, npub);
        assert_eq!(result[0].display_name, "Spiral Rain");
        let row = serde_json::to_value(&result[0]).unwrap();
        assert_eq!(row["subtitle"], "Generated name");
    }
}

#[test]
fn same_name_search_results_remain_distinguishable() {
    let people = ["12", "34"].map(|byte| ShareContactCandidate {
        pubkey: byte.repeat(32),
        npub: None,
        display_name: Some("Alex".into()),
        nip05: None,
        picture: None,
        order: 0,
    });
    let rows = rank_share_contacts("Alex", &people, None, 2);
    assert_eq!(rows.len(), 2);
    assert_ne!(rows[0].subtitle, rows[1].subtitle);
    assert!(
        rows.iter()
            .all(|row| row.display_name == "Alex" && !row.subtitle.contains("npub"))
    );
}

fn make_follow_event(
    author: &str,
    targets: &[&str],
    created_at: u64,
    id_suffix: &str,
) -> NostrEvent {
    NostrEvent {
        created_at,
        content: String::new(),
        tags: targets
            .iter()
            .map(|pk| vec!["p".to_owned(), (*pk).to_owned()])
            .collect(),
        kind: 3,
        pubkey: author.to_owned(),
        id: format!("ev-{id_suffix}"),
        sig: "00".repeat(64),
    }
}

#[test]
fn resolve_root_prefers_newest_active_social_profile_and_falls_back_to_app_key() {
    let dir = TempDir::new().expect("tempdir");
    let mut profile = Profile::create(dir.path(), Some("Mac".into())).expect("create profile");
    let app_pubkey = profile.state.app_key_pubkey.clone();

    let mut config = AppConfig {
        profile: Some(profile.state.clone()),
        ..AppConfig::default()
    };
    assert_eq!(resolve_social_graph_root(&config), Some(app_pubkey.clone()));

    let social_1 = Keys::generate().public_key().to_hex();
    let social_2 = Keys::generate().public_key().to_hex();
    profile
        .add_social_profile(&social_1, Some("First".into()))
        .expect("add social 1");
    config.profile = Some(profile.state.clone());
    assert_eq!(resolve_social_graph_root(&config), Some(social_1.clone()));

    // Second linked social_profile with a later or same timestamp (if tie,
    // deterministic ordering; here we bump added_at by 1s in the op to be
    // unambiguous without sleeping).
    let mut add_2 = profile
        .add_social_profile(&social_2, Some("Second".into()))
        .expect("add social 2");
    add_2.content.created_at += 5;
    if let crate::NostrIdentityRosterOp::AddFacet { ref mut facet } = add_2.content.op {
        facet.added_at += 5;
    }
    if let Some(last) = profile.state.profile_roster_ops.last_mut() {
        *last = add_2;
    }
    profile.state.profile_roster_projection = None;
    config.profile = Some(profile.state.clone());
    assert_eq!(resolve_social_graph_root(&config), Some(social_2.clone()));

    profile
        .remove_social_profile(&social_2)
        .expect("unlink social 2");
    config.profile = Some(profile.state.clone());
    assert_eq!(resolve_social_graph_root(&config), Some(social_1));

    profile
        .remove_social_profile(&social_1_ref(&config))
        .expect("unlink social 1");
    config.profile = Some(profile.state.clone());
    assert_eq!(resolve_social_graph_root(&config), Some(app_pubkey));
}

fn social_1_ref(config: &AppConfig) -> String {
    resolve_social_graph_root(config).expect("active social_1")
}

#[test]
fn rank_share_contacts_orders_by_real_social_graph_distance_and_friend_followers() {
    let root = Keys::generate().public_key().to_hex();
    let direct_friend = Keys::generate().public_key().to_hex();
    let helper_friend_a = Keys::generate().public_key().to_hex();
    let helper_friend_b = Keys::generate().public_key().to_hex();
    let fof_popular = Keys::generate().public_key().to_hex();
    let fof_single = Keys::generate().public_key().to_hex();
    let stranger = Keys::generate().public_key().to_hex();

    let mut graph = SocialGraph::new(&root);
    graph.handle_event(
        &make_follow_event(
            &root,
            &[&direct_friend, &helper_friend_a, &helper_friend_b],
            100,
            "root",
        ),
        true,
        1.0,
    );
    graph.handle_event(
        &make_follow_event(&helper_friend_a, &[&fof_popular, &fof_single], 101, "a"),
        true,
        1.0,
    );
    graph.handle_event(
        &make_follow_event(&helper_friend_b, &[&fof_popular], 102, "b"),
        true,
        1.0,
    );
    graph.recalculate_follow_distances();

    assert_eq!(graph.get_follow_distance(&direct_friend), 1);
    assert_eq!(graph.get_follow_distance(&fof_popular), 2);
    assert_eq!(followed_by_friends_count(&graph, &fof_popular), 2);
    assert_eq!(followed_by_friends_count(&graph, &fof_single), 1);

    let candidates = vec![
        ShareContactCandidate {
            pubkey: stranger.clone(),
            npub: None,
            display_name: Some("Alice Stranger".into()),
            nip05: None,
            picture: None,
            order: 0,
        },
        ShareContactCandidate {
            pubkey: fof_single.clone(),
            npub: None,
            display_name: Some("Alice Second".into()),
            nip05: None,
            picture: None,
            order: 1,
        },
        ShareContactCandidate {
            pubkey: fof_popular.clone(),
            npub: None,
            display_name: Some("Alice Mutual".into()),
            nip05: None,
            picture: None,
            order: 2,
        },
        ShareContactCandidate {
            pubkey: direct_friend.clone(),
            npub: None,
            display_name: Some("Alice Direct".into()),
            nip05: None,
            picture: None,
            order: 3,
        },
    ];

    let ranked = rank_share_contacts("alice", &candidates, Some(&graph), 8);
    let ordered_pubkeys: Vec<&str> = ranked.iter().map(|entry| entry.pubkey.as_str()).collect();
    assert_eq!(
        ordered_pubkeys,
        vec![
            direct_friend.as_str(),
            fof_popular.as_str(),
            fof_single.as_str(),
            stranger.as_str(),
        ]
    );
    assert_eq!(ranked[0].follow_distance, Some(1));
    assert_eq!(ranked[1].follow_distance, Some(2));
    assert_eq!(ranked[1].followed_by_friends, 2);
    assert_eq!(ranked[2].follow_distance, Some(2));
    assert_eq!(ranked[2].followed_by_friends, 1);
    assert_eq!(ranked[3].follow_distance, None);
    let rows = serde_json::to_value(&ranked).unwrap();
    assert_eq!(rows[0]["subtitle"], "You follow them");
    assert_eq!(rows[1]["subtitle"], "Followed by 2 friends");
    assert_eq!(rows[2]["subtitle"], "Followed by 1 friend");
}

#[tokio::test]
async fn search_share_people_uses_linked_social_root_cached_graph_and_profile_index() {
    let dir = TempDir::new().expect("tempdir");
    let mut profile = Profile::create(dir.path(), Some("Mac".into())).expect("create profile");
    let social_root = Keys::generate().public_key().to_hex();
    let followed_bob = Keys::generate().public_key().to_hex();
    let index_bob_fof = Keys::generate().public_key().to_hex();
    let index_bob_stranger = Keys::generate().public_key().to_hex();

    profile
        .add_social_profile(&social_root, Some("Nostr".into()))
        .expect("link social profile");
    let config = AppConfig {
        profile: Some(profile.state),
        relays: Vec::new(),
        ..AppConfig::default()
    };
    config
        .save(config_path_in(dir.path()))
        .expect("save config");

    // Persist a real binary SocialGraph rooted on `social_root`.
    let mut graph = SocialGraph::new(&social_root);
    graph.handle_event(
        &make_follow_event(&social_root, &[&followed_bob], 200, "social"),
        true,
        1.0,
    );
    graph.handle_event(
        &make_follow_event(&followed_bob, &[&index_bob_fof], 201, "bob"),
        true,
        1.0,
    );
    graph.recalculate_follow_distances();
    save_cached_social_graph(dir.path(), &graph).expect("save graph bin");

    // Verify binary round-trip preserves follow distances.
    let reloaded = load_cached_social_graph(dir.path(), &social_root);
    assert_eq!(reloaded.get_follow_distance(&followed_bob), 1);
    assert_eq!(reloaded.get_follow_distance(&index_bob_fof), 2);

    let mut profiles = BTreeMap::new();
    profiles.insert(
        followed_bob.clone(),
        CachedSocialProfile {
            name: Some("bob".into()),
            display_name: Some("Bob Followed".into()),
            nip05: Some("bob@example.com".into()),
            picture: None,
            picture_checked: true,
            created_at: 300,
        },
    );
    save_cached_social_profiles(dir.path(), &profiles).expect("save profiles");

    // Populate a real in-memory hashtree-index `profile-search` B-tree.
    let store = Arc::new(MemoryStore::new());
    let index = SearchIndex::new(Arc::clone(&store), SearchIndexOptions::default());
    let terms = index.parse_keywords("Bob Stranger");
    let root = index
        .index(
            None,
            "p:",
            &terms,
            &index_bob_stranger,
            &serde_json::json!({
                "pubkey": index_bob_stranger,
                "name": "Bob Stranger",
            })
            .to_string(),
        )
        .await
        .expect("index stranger");
    let fof_terms = index.parse_keywords("Bob FriendOfFriend");
    let root = index
        .index(
            Some(&root),
            "p:",
            &fof_terms,
            &index_bob_fof,
            &serde_json::json!({
                "pubkey": index_bob_fof,
                "name": "Bob FriendOfFriend",
            })
            .to_string(),
        )
        .await
        .expect("index fof");

    let results = search_share_people_with_options(
        dir.path(),
        "bob",
        SharePeopleSearchOptions {
            limit: 8,
            allow_network: false,
        },
        Some((Arc::clone(&store), root.clone())),
    )
    .await;

    let pubkeys: Vec<&str> = results.iter().map(|entry| entry.pubkey.as_str()).collect();
    assert_eq!(
        pubkeys,
        vec![
            followed_bob.as_str(),
            index_bob_fof.as_str(),
            index_bob_stranger.as_str(),
        ]
    );
    assert_eq!(results[0].display_name, "Bob Followed");
    assert_eq!(results[0].follow_distance, Some(1));
    assert_eq!(results[1].display_name, "Bob FriendOfFriend");
    assert_eq!(results[1].follow_distance, Some(2));
    assert_eq!(results[1].followed_by_friends, 1);
    assert_eq!(results[2].display_name, "Bob Stranger");
    assert_eq!(results[2].follow_distance, None);

    // Direct npub input always resolves even offline.
    let direct_keys = Keys::generate();
    let direct_npub = direct_keys.public_key().to_bech32().expect("npub");
    let direct_results = search_share_people_with_options(
        dir.path(),
        &direct_npub,
        SharePeopleSearchOptions {
            limit: 8,
            allow_network: false,
        },
        Some((store, root)),
    )
    .await;
    assert_eq!(direct_results.len(), 1);
    assert_eq!(direct_results[0].pubkey, direct_keys.public_key().to_hex());
    assert_eq!(direct_results[0].npub, direct_npub);
}

#[test]
fn pinned_profile_index_snapshot_decodes_cleanly() {
    assert!(pinned_profile_index_root().is_some());
}
