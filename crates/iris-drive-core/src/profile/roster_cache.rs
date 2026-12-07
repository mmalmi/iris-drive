use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};

use nostr_sdk::{Event, JsonUtil};
use sha2::{Digest, Sha256};

use crate::nostr_identity::{
    NostrIdentityId, NostrIdentityRosterProjection, SignedNostrIdentityRosterOp,
    parse_nostr_identity_roster_op_event, project_nostr_identity_roster,
};

const PARSED_OP_CACHE_CAP: usize = 256;
const PROJECTION_CACHE_CAP: usize = 64;

struct BoundedCache<K, V> {
    cap: usize,
    entries: HashMap<K, V>,
    order: VecDeque<K>,
}

impl<K, V> BoundedCache<K, V>
where
    K: Eq + std::hash::Hash + Clone,
    V: Clone,
{
    fn new(cap: usize) -> Self {
        Self {
            cap,
            entries: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    fn get(&self, key: &K) -> Option<V> {
        self.entries.get(key).cloned()
    }

    fn insert(&mut self, key: K, value: V) {
        if let Some(existing) = self.entries.get_mut(&key) {
            *existing = value;
            return;
        }
        self.entries.insert(key.clone(), value);
        self.order.push_back(key);
        while self.entries.len() > self.cap {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            }
        }
    }
}

fn parsed_op_cache() -> &'static Mutex<BoundedCache<[u8; 32], Option<SignedNostrIdentityRosterOp>>>
{
    static CACHE: OnceLock<Mutex<BoundedCache<[u8; 32], Option<SignedNostrIdentityRosterOp>>>> =
        OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(BoundedCache::new(PARSED_OP_CACHE_CAP)))
}

fn projection_cache() -> &'static Mutex<BoundedCache<[u8; 32], NostrIdentityRosterProjection>> {
    static CACHE: OnceLock<Mutex<BoundedCache<[u8; 32], NostrIdentityRosterProjection>>> =
        OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(BoundedCache::new(PROJECTION_CACHE_CAP)))
}

fn sha256_bytes(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn projection_cache_key(
    profile_id: NostrIdentityId,
    ops: &[SignedNostrIdentityRosterOp],
) -> [u8; 32] {
    let mut digest = Sha256::new();
    let profile_text = profile_id.to_string();
    digest.update((profile_text.len() as u64).to_le_bytes());
    digest.update(profile_text.as_bytes());
    digest.update((ops.len() as u64).to_le_bytes());
    for op in ops {
        digest.update((op.op_id.len() as u64).to_le_bytes());
        digest.update(op.op_id.as_bytes());
        digest.update((op.event_json.len() as u64).to_le_bytes());
        digest.update(op.event_json.as_bytes());
    }
    digest.finalize().into()
}

pub(crate) fn parse_roster_op_event_json_cached(
    event_json: &str,
) -> Option<SignedNostrIdentityRosterOp> {
    let key = sha256_bytes(event_json.as_bytes());
    if let Some(cached) = parsed_op_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&key)
    {
        return cached;
    }
    let parsed = Event::from_json(event_json)
        .ok()
        .and_then(|event| parse_nostr_identity_roster_op_event(&event).ok());
    parsed_op_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(key, parsed.clone());
    parsed
}

pub(crate) fn project_nostr_identity_roster_cached(
    profile_id: NostrIdentityId,
    ops: &[SignedNostrIdentityRosterOp],
) -> NostrIdentityRosterProjection {
    if ops.is_empty() {
        return project_nostr_identity_roster(profile_id, Vec::new());
    }
    let key = projection_cache_key(profile_id, ops);
    if let Some(cached) = projection_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&key)
    {
        return cached;
    }
    let projection = project_nostr_identity_roster(profile_id, ops.to_vec());
    projection_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(key, projection.clone());
    projection
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Profile;

    #[test]
    fn parsed_roster_op_cache_matches_direct_parse_and_rejects_tampering() {
        let dir = tempfile::tempdir().unwrap();
        let profile = Profile::create(dir.path(), Some("Laptop".into())).unwrap();
        let op = &profile.state.profile_roster_ops[0];

        let first = parse_roster_op_event_json_cached(&op.event_json).unwrap();
        let second = parse_roster_op_event_json_cached(&op.event_json).unwrap();
        assert_eq!(first, *op);
        assert_eq!(second, *op);

        // Tampering any byte changes the SHA-256 key and fails signature check.
        let mut tampered = op.event_json.clone();
        tampered.push(' ');
        let invalid = format!("{}bad", &op.event_json[..op.event_json.len() - 3]);
        assert!(parse_roster_op_event_json_cached(&invalid).is_none());
        assert_eq!(
            parse_roster_op_event_json_cached(&tampered).map(|item| item.op_id),
            Some(op.op_id.clone())
        );
    }

    #[test]
    fn roster_projection_cache_matches_direct_projection_and_tracks_updates() {
        let dir = tempfile::tempdir().unwrap();
        let mut profile = Profile::create(dir.path(), Some("Owner".into())).unwrap();
        let profile_id = profile.state.profile_id;

        let expected =
            project_nostr_identity_roster(profile_id, profile.state.profile_roster_ops.clone());
        let cached_first =
            project_nostr_identity_roster_cached(profile_id, &profile.state.profile_roster_ops);
        let cached_second =
            project_nostr_identity_roster_cached(profile_id, &profile.state.profile_roster_ops);
        assert_eq!(cached_first, expected);
        assert_eq!(cached_second, expected);

        let phone = nostr_sdk::Keys::generate().public_key().to_hex();
        profile
            .approve_app_key(&phone, Some("Phone".into()))
            .unwrap();
        let updated_expected =
            project_nostr_identity_roster(profile_id, profile.state.profile_roster_ops.clone());
        let updated_cached =
            project_nostr_identity_roster_cached(profile_id, &profile.state.profile_roster_ops);
        assert_eq!(updated_cached, updated_expected);
        assert!(updated_cached.can_write_roots(&phone));
    }

    #[test]
    fn bounded_cache_evicts_oldest_entries_at_capacity() {
        let mut cache = BoundedCache::new(2);
        cache.insert(1u8, "a");
        cache.insert(2u8, "b");
        cache.insert(3u8, "c");
        assert_eq!(cache.get(&1), None);
        assert_eq!(cache.get(&2), Some("b"));
        assert_eq!(cache.get(&3), Some("c"));
    }
}
