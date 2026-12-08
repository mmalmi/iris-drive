use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use hashtree_core::Cid;
use nostr_sdk::{Event, JsonUtil};
use serde::{Deserialize, Serialize};

use crate::paths::{config_path_in, key_path_in};
use crate::{
    AppConfig, AppKey, AppKeyRootRef, FsFipsBlockSync, PRIMARY_DRIVE_ID, ProfileState,
    drive_root_key_recipient_pubkeys,
};

mod cache;
use cache::{CachedLocalDirectRootEvents, direct_root_config_fingerprint};

pub const DIRECT_ROOT_APP_TOPIC: &str = "iris-drive/root-events/v1/direct";

const DIRECT_ROOT_EVENT_CACHE_CAP: usize = 128;
const DIRECT_ROOT_REPUBLISH_INTERVAL_SECS: u64 = 300;
const DIRECT_ROOT_STATE_REQUEST_INTERVAL_SECS: u64 = 10;
const DIRECT_ROOT_STATE_REQUEST_IDLE_INTERVAL_SECS: u64 = 300;
const DIRECT_ROOT_STATE_REQUEST_REPLY_INTERVAL_SECS: u64 = 10;
const DIRECT_ROOT_METADATA_REPUBLISH_INTERVAL_SECS: u64 = 600;
const DIRECT_ROOT_DOWNLOAD_TIMEOUT_SECS: u64 = 8;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectRootFrame {
    pub key: String,
    pub event_id: String,
    pub event_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectRootHintFrame {
    pub key: String,
    pub event_id: String,
    pub hint: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectRootStateRequestFrame {
    pub root_scope_id: String,
    pub request: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DirectRootWireFrame {
    Full(DirectRootFrame),
    Hint(DirectRootHintFrame),
    Request(DirectRootStateRequestFrame),
}

#[derive(Debug, Clone)]
pub struct DirectRootEvent {
    pub key: String,
    pub event_id: String,
    pub event_json: String,
}

#[derive(Debug, Clone)]
struct DirectRootPublishEvent {
    event: DirectRootEvent,
    source: DirectRootPublishSource,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum DirectRootPublishSource {
    LocalCurrent,
    CachedRelay,
    StateRequestReply,
    CachedStateRequestReply,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum DirectRootHintApply {
    Applied,
    AlreadyCurrent,
    NotRootKey,
    SenderMismatch,
    NoAccount,
    UnknownDrive,
    UnauthorizedAppKey,
    Stale,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum DirectRootHintScope {
    Drive,
    Share { share_id: String },
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct DirectRootKeyHint {
    pub scope: DirectRootHintScope,
    pub app_key_pubkey: String,
    pub drive_id: String,
    pub app_key_seq: u64,
    pub root_cid: String,
    pub recipient_count: usize,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct DirectRootHintApplyReport {
    pub outcome: DirectRootHintApply,
    pub root_cid: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, Eq, PartialEq)]
struct DirectRootPeerChanges {
    has_new_publish_peer: bool,
}

#[derive(Default)]
pub struct DirectRootExchange {
    cached_events: BTreeMap<String, DirectRootEvent>,
    published_keys: BTreeMap<String, Instant>,
    seen_keys: BTreeSet<String>,
    seen_hint_keys: BTreeSet<String>,
    known_publish_peers: BTreeSet<String>,
    known_visible_publish_peers: BTreeSet<String>,
    pending_state_request_peers: BTreeSet<String>,
    state_request_times: BTreeMap<String, Instant>,
    state_request_reply_times: BTreeMap<String, Instant>,
    local_events_cache: Option<CachedLocalDirectRootEvents>,
    last_feed_admission: Option<(Vec<[u8; 32]>, Vec<String>)>,
}

impl DirectRootExchange {
    pub async fn announce_current_state(
        &mut self,
        config_dir: &Path,
        sync: &FsFipsBlockSync,
    ) -> Result<(), String> {
        let current = self
            .load_or_build_local_events(config_dir, Some(sync))
            .await?;
        let pending_receipts = self
            .local_events_cache
            .as_ref()
            .map(|cached| cached.pending_approval_receipts.clone())
            .unwrap_or_default();
        // Seed local Drive events (including pending approval receipts) and
        // admit feed peers before checking active connections, so Negentropy
        // sends each side only what it lacks as soon as a peer connects.
        let feed_peers = sync.drive_feed_peer_identities();
        let mut peer_keys = feed_peers
            .iter()
            .map(fips_core::PeerIdentity::pubkey_bytes)
            .collect::<Vec<_>>();
        peer_keys.sort_unstable();
        peer_keys.dedup();
        let mut event_ids = current
            .iter()
            .map(|event| event.event_id.clone())
            .chain(pending_receipts.iter().map(|event| event.id.to_hex()))
            .collect::<Vec<_>>();
        event_ids.sort_unstable();
        event_ids.dedup();
        let feed_key = (peer_keys, event_ids);
        let authorized_peers = sync.authorized_peer_ids();
        let connected_peers = sync.connected_peer_ids().await;
        let peer_changes = self.refresh_known_root_peer_sets_with_connected(
            authorized_peers.clone(),
            connected_peers.clone(),
        );
        if (peer_changes.has_new_publish_peer
            || self.last_feed_admission.as_ref() != Some(&feed_key))
            && (!feed_peers.is_empty() || !current.is_empty() || !pending_receipts.is_empty())
        {
            let mut feed_events: Vec<Event> = current
                .iter()
                .filter_map(|event| Event::from_json(&event.event_json).ok())
                .collect();
            feed_events.extend(pending_receipts);
            sync.admit_drive_feed_peers(feed_peers, feed_events).await;
            self.last_feed_admission = Some(feed_key);
        }
        if !has_connected_authorized_peer(&authorized_peers, &connected_peers)
            || (current.is_empty() && self.cached_events.is_empty())
        {
            return Ok(());
        }
        let events = self.events_for_publish(current);
        let now = Instant::now();
        for publish_event in events {
            self.publish_event(sync, publish_event, None, now).await?;
        }
        self.prune_published_keys();
        Ok(())
    }

    async fn load_or_build_local_events(
        &mut self,
        config_dir: &Path,
        sync_for_refresh: Option<&FsFipsBlockSync>,
    ) -> Result<Vec<DirectRootEvent>, String> {
        let fingerprint = direct_root_config_fingerprint(config_dir);
        if let Some(cached) = self.local_events_cache.as_ref()
            && cached.fingerprint == fingerprint
        {
            return Ok(cached.events.clone());
        }
        let config = crate::shared_content::prepare_shared_folder_roots(config_dir)
            .await
            .map_err(|error| format!("preparing shared folders: {error}"))?;
        if let Some(sync) = sync_for_refresh {
            sync.refresh_authorized_peers_from_config_dir(config_dir)
                .await;
        }
        let post_fingerprint = direct_root_config_fingerprint(config_dir);
        let Some(state) = config.profile.as_ref() else {
            self.local_events_cache = Some(CachedLocalDirectRootEvents {
                fingerprint: post_fingerprint,
                root_scope_id: None,
                events: Vec::new(),
                pending_approval_receipts: Vec::new(),
            });
            return Ok(Vec::new());
        };
        let events = build_current_direct_root_events_async(config_dir, &config, state)
            .await
            .map_err(|error| format!("{error:#}"))?;
        let pending_approval_receipts =
            crate::relay_sync::pending_device_approval_receipt_events(state);
        self.local_events_cache = Some(CachedLocalDirectRootEvents {
            fingerprint: post_fingerprint,
            root_scope_id: Some(state.root_scope_id()),
            events: events.clone(),
            pending_approval_receipts,
        });
        Ok(events)
    }

    async fn announce_state_request_reply(
        &mut self,
        config_dir: &Path,
        sync: &FsFipsBlockSync,
        reply_peer: &str,
    ) -> Result<(), String> {
        let local_events = self.load_or_build_local_events(config_dir, None).await?;
        let events = self.state_request_events_for_publish(local_events);
        let now = Instant::now();
        for publish_event in events {
            self.publish_event(sync, publish_event, Some(reply_peer), now)
                .await?;
        }
        self.prune_published_keys();
        Ok(())
    }

    pub async fn request_current_state_from_peers(
        &mut self,
        config_dir: &Path,
        sync: &FsFipsBlockSync,
    ) -> Result<(), String> {
        let authorized_peers = sync.authorized_peer_ids();
        let connected_peers = sync.connected_peer_ids().await;
        if !has_connected_authorized_peer(&authorized_peers, &connected_peers) {
            return Ok(());
        }
        self.refresh_known_root_peer_sets_with_connected(authorized_peers, connected_peers);
        let fingerprint = direct_root_config_fingerprint(config_dir);
        let root_scope_id = if let Some(cached) = self.local_events_cache.as_ref()
            && cached.fingerprint == fingerprint
        {
            let Some(scope) = cached.root_scope_id.clone() else {
                return Ok(());
            };
            scope
        } else {
            let config = AppConfig::load_or_default_cached_profile(config_path_in(config_dir))
                .map_err(|error| format!("loading config: {error}"))?;
            let Some(state) = config.profile.as_ref() else {
                return Ok(());
            };
            state.root_scope_id()
        };
        let now = Instant::now();
        let has_pending_visible_peer = self
            .pending_state_request_peers
            .iter()
            .any(|peer| self.known_visible_publish_peers.contains(peer));
        let interval_secs = if has_pending_visible_peer {
            DIRECT_ROOT_STATE_REQUEST_INTERVAL_SECS
        } else {
            DIRECT_ROOT_STATE_REQUEST_IDLE_INTERVAL_SECS
        };
        if !self.should_publish_state_request_with_interval(&root_scope_id, interval_secs, now) {
            tracing::debug!(root_scope_id, "native direct-root state request throttled");
            return Ok(());
        }
        self.pending_state_request_peers
            .retain(|peer| !self.known_visible_publish_peers.contains(peer));
        let bytes = encode_direct_root_state_request_frame(&root_scope_id)
            .map_err(|error| format!("encoding direct-root state request: {error}"))?;
        match sync
            .broadcast_app_message(DIRECT_ROOT_APP_TOPIC, bytes.clone())
            .await
        {
            Ok(sent_peers) => tracing::debug!(
                root_scope_id,
                sent_peers,
                "requested current direct-root state over FIPS"
            ),
            Err(error) => tracing::warn!(
                root_scope_id,
                error = %error,
                "requesting current direct-root state over FIPS failed"
            ),
        }
        Ok(())
    }

    async fn publish_event(
        &mut self,
        sync: &FsFipsBlockSync,
        publish_event: DirectRootPublishEvent,
        target_peer: Option<&str>,
        now: Instant,
    ) -> Result<(), String> {
        let DirectRootPublishEvent { event, source } = publish_event;
        if !self.should_publish_candidate_key_for_target(&event.key, source, target_peer, now) {
            return Ok(());
        }
        let frame = DirectRootFrame {
            key: event.key.clone(),
            event_id: event.event_id.clone(),
            event_json: event.event_json.clone(),
        };
        let bytes =
            serde_json::to_vec(&frame).map_err(|error| format!("encoding direct root: {error}"))?;
        let hint_bytes = should_publish_direct_root_hint(&event.key, source)
            .then(|| encode_direct_root_hint_frame(&event.key, &event.event_id))
            .transpose()
            .map_err(|error| format!("encoding direct-root hint: {error}"))?;
        let attempts = direct_root_publish_attempts_for_source(&event.key, source);
        for attempt in 0..attempts {
            let publish_full_frame =
                should_publish_direct_root_full_frame(&event.key, source, attempt);
            if let Some(hint_bytes) = hint_bytes.as_ref() {
                if let Some(target_peer) = target_peer {
                    match sync
                        .send_app_message(target_peer, DIRECT_ROOT_APP_TOPIC, hint_bytes.clone())
                        .await
                    {
                        Ok(()) => tracing::debug!(
                            root_key = event.key.as_str(),
                            target_peer,
                            "sent targeted direct-root hint over FIPS"
                        ),
                        Err(error) => tracing::warn!(
                            root_key = event.key.as_str(),
                            target_peer,
                            error = %error,
                            "sending targeted direct-root hint over FIPS failed"
                        ),
                    }
                } else {
                    match sync
                        .broadcast_app_message(DIRECT_ROOT_APP_TOPIC, hint_bytes.clone())
                        .await
                    {
                        Ok(sent_peers) => tracing::debug!(
                            root_key = event.key.as_str(),
                            sent_peers,
                            "sent direct-root hint over FIPS"
                        ),
                        Err(error) => tracing::warn!(
                            root_key = event.key.as_str(),
                            error = %error,
                            "sending direct-root hint over FIPS failed"
                        ),
                    }
                }
            }
            if publish_full_frame {
                if let Some(target_peer) = target_peer {
                    match sync
                        .send_app_message(target_peer, DIRECT_ROOT_APP_TOPIC, bytes.clone())
                        .await
                    {
                        Ok(()) => tracing::debug!(
                            root_key = event.key.as_str(),
                            target_peer,
                            "sent targeted direct-root event over FIPS"
                        ),
                        Err(error) => tracing::warn!(
                            root_key = event.key.as_str(),
                            target_peer,
                            error = %error,
                            "sending targeted direct-root event over FIPS failed"
                        ),
                    }
                } else {
                    match sync
                        .broadcast_app_message(DIRECT_ROOT_APP_TOPIC, bytes.clone())
                        .await
                    {
                        Ok(sent_peers) => tracing::debug!(
                            root_key = event.key.as_str(),
                            sent_peers,
                            "sent direct-root event over FIPS"
                        ),
                        Err(error) => tracing::warn!(
                            root_key = event.key.as_str(),
                            error = %error,
                            "sending direct-root event over FIPS failed"
                        ),
                    }
                }
            }
        }
        Ok(())
    }

    pub async fn handle_app_message(
        &mut self,
        config_dir: &Path,
        config_mutation: &std::sync::Mutex<()>,
        sync: &FsFipsBlockSync,
        message: &crate::FipsAppMessage,
    ) -> Result<bool, String> {
        if message.topic != DIRECT_ROOT_APP_TOPIC {
            return Ok(false);
        }
        match decode_direct_root_wire_frame(&message.data)
            .map_err(|error| format!("parsing direct-root frame: {error}"))?
        {
            DirectRootWireFrame::Full(frame) => {
                self.apply_frame(config_dir, config_mutation, sync, frame)
                    .await
            }
            DirectRootWireFrame::Hint(frame) => {
                self.apply_hint_frame(config_dir, config_mutation, sync, frame, &message.peer_id)
                    .await
            }
            DirectRootWireFrame::Request(frame) => {
                self.handle_state_request_frame(config_dir, sync, frame, &message.peer_id)
                    .await?;
                Ok(false)
            }
        }
    }

    async fn handle_state_request_frame(
        &mut self,
        config_dir: &Path,
        sync: &FsFipsBlockSync,
        frame: DirectRootStateRequestFrame,
        reply_peer: &str,
    ) -> Result<(), String> {
        if !frame.request {
            return Ok(());
        }
        let now = Instant::now();
        if !self.should_reply_state_request(&frame.root_scope_id, reply_peer, now) {
            return Ok(());
        }
        let fingerprint = direct_root_config_fingerprint(config_dir);
        let root_scope_id = if let Some(cached) = self.local_events_cache.as_ref()
            && cached.fingerprint == fingerprint
        {
            cached.root_scope_id.clone()
        } else {
            AppConfig::load_or_default_cached_profile(config_path_in(config_dir))
                .map_err(|error| format!("loading config: {error}"))?
                .profile
                .map(|state| state.root_scope_id())
        };
        if root_scope_id.as_deref() != Some(frame.root_scope_id.as_str()) {
            return Ok(());
        }
        self.announce_state_request_reply(config_dir, sync, reply_peer)
            .await
    }

    async fn apply_frame(
        &mut self,
        config_dir: &Path,
        config_mutation: &std::sync::Mutex<()>,
        sync: &FsFipsBlockSync,
        frame: DirectRootFrame,
    ) -> Result<bool, String> {
        if self.seen_keys.contains(&frame.key) {
            return Ok(true);
        }
        let event: Event = serde_json::from_str(&frame.event_json)
            .map_err(|error| format!("parsing direct-root event: {error}"))?;
        if event.id.to_hex() != frame.event_id {
            return Err("direct-root event id mismatch".to_owned());
        }
        let direct_event = direct_root_event(frame.key.clone(), &event);
        self.remember_seen_key(frame.key.clone());
        match apply_direct_root_event_serialized(
            config_dir,
            &event,
            Some(sync),
            Some(config_mutation),
        )
        .await
        {
            Ok(changed) => {
                if changed {
                    self.cache_event(direct_event);
                    self.local_events_cache = None;
                }
                Ok(true)
            }
            Err(error) => {
                self.seen_keys.remove(&frame.key);
                Err(format!("{error:#}"))
            }
        }
    }

    async fn apply_hint_frame(
        &mut self,
        config_dir: &Path,
        config_mutation: &std::sync::Mutex<()>,
        sync: &FsFipsBlockSync,
        frame: DirectRootHintFrame,
        source_peer: &str,
    ) -> Result<bool, String> {
        if !frame.hint
            || !self.should_cache_event_as_latest(&frame.key)
            || self.seen_keys.contains(&frame.key)
            || self.seen_hint_keys.contains(&frame.key)
        {
            return Ok(false);
        }
        let changed = apply_direct_root_hint_serialized(
            config_dir,
            sync,
            &frame.key,
            source_peer,
            Some(config_mutation),
        )
        .await
        .map_err(|error| format!("{error:#}"))?;
        self.remember_seen_hint_key(frame.key);
        if changed {
            self.local_events_cache = None;
        }
        Ok(changed)
    }

    #[cfg(test)]
    fn refresh_known_root_peer_sets(
        &mut self,
        authorized_peers: impl IntoIterator<Item = String>,
    ) -> DirectRootPeerChanges {
        self.refresh_known_root_peer_sets_with_connected(authorized_peers, std::iter::empty())
    }

    fn refresh_known_root_peer_sets_with_connected(
        &mut self,
        authorized_peers: impl IntoIterator<Item = String>,
        connected_peers: impl IntoIterator<Item = String>,
    ) -> DirectRootPeerChanges {
        let publish_peers = authorized_peers.into_iter().collect::<BTreeSet<_>>();
        let connected_peers = connected_peers.into_iter().collect::<BTreeSet<_>>();
        let visible_publish_peers = publish_peers
            .iter()
            .filter(|peer| connected_peers.contains(*peer))
            .cloned()
            .collect::<BTreeSet<_>>();
        let has_new_publish_peer = publish_peers
            .iter()
            .any(|peer| !self.known_publish_peers.contains(peer));
        let has_new_visible_publish_peer = visible_publish_peers
            .iter()
            .any(|peer| !self.known_visible_publish_peers.contains(peer));
        self.pending_state_request_peers.extend(
            publish_peers
                .difference(&self.known_publish_peers)
                .chain(visible_publish_peers.difference(&self.known_visible_publish_peers))
                .cloned(),
        );
        self.pending_state_request_peers
            .retain(|peer| publish_peers.contains(peer));
        if has_new_publish_peer || has_new_visible_publish_peer {
            self.published_keys.clear();
        }
        self.known_publish_peers = publish_peers;
        self.known_visible_publish_peers = visible_publish_peers;
        DirectRootPeerChanges {
            has_new_publish_peer: has_new_publish_peer || has_new_visible_publish_peer,
        }
    }

    #[cfg(test)]
    fn should_publish_key(&mut self, key: &str, now: Instant) -> bool {
        self.should_publish_candidate_key(key, DirectRootPublishSource::LocalCurrent, now)
    }

    #[cfg(test)]
    fn should_publish_candidate_key(
        &mut self,
        key: &str,
        source: DirectRootPublishSource,
        now: Instant,
    ) -> bool {
        self.should_publish_candidate_key_for_target(key, source, None, now)
    }

    fn should_publish_candidate_key_for_target(
        &mut self,
        key: &str,
        source: DirectRootPublishSource,
        target_peer: Option<&str>,
        now: Instant,
    ) -> bool {
        let throttle_key = direct_root_publish_throttle_key(key, source, target_peer);
        if self.published_keys.get(&throttle_key).is_some_and(|last| {
            now.duration_since(*last)
                < Duration::from_secs(direct_root_republish_interval_secs_for_source(key, source))
        }) {
            return false;
        }
        self.published_keys.insert(throttle_key, now);
        true
    }

    #[cfg(test)]
    fn should_publish_state_request(&mut self, root_scope_id: &str, now: Instant) -> bool {
        self.should_publish_state_request_with_interval(
            root_scope_id,
            DIRECT_ROOT_STATE_REQUEST_INTERVAL_SECS,
            now,
        )
    }

    fn should_publish_state_request_with_interval(
        &mut self,
        root_scope_id: &str,
        interval_secs: u64,
        now: Instant,
    ) -> bool {
        if self
            .state_request_times
            .get(root_scope_id)
            .is_some_and(|last| now.duration_since(*last) < Duration::from_secs(interval_secs))
        {
            return false;
        }
        self.state_request_times
            .insert(root_scope_id.to_string(), now);
        while self.state_request_times.len() > DIRECT_ROOT_EVENT_CACHE_CAP {
            let Some(oldest) = self.state_request_times.keys().next().cloned() else {
                break;
            };
            self.state_request_times.remove(&oldest);
        }
        true
    }

    fn should_reply_state_request(
        &mut self,
        root_scope_id: &str,
        reply_peer: &str,
        now: Instant,
    ) -> bool {
        let key = format!("reply:{reply_peer}:{root_scope_id}");
        if self
            .state_request_reply_times
            .get(&key)
            .is_some_and(|last| {
                now.duration_since(*last)
                    < Duration::from_secs(DIRECT_ROOT_STATE_REQUEST_REPLY_INTERVAL_SECS)
            })
        {
            return false;
        }
        self.state_request_reply_times.insert(key, now);
        while self.state_request_reply_times.len() > DIRECT_ROOT_EVENT_CACHE_CAP {
            let Some(oldest) = self.state_request_reply_times.keys().next().cloned() else {
                break;
            };
            self.state_request_reply_times.remove(&oldest);
        }
        true
    }

    fn remember_seen_key(&mut self, key: String) {
        self.seen_keys.insert(key);
        while self.seen_keys.len() > DIRECT_ROOT_EVENT_CACHE_CAP {
            let Some(oldest) = self.seen_keys.iter().next().cloned() else {
                break;
            };
            self.seen_keys.remove(&oldest);
        }
    }

    fn remember_seen_hint_key(&mut self, key: String) {
        self.seen_hint_keys.insert(key);
        while self.seen_hint_keys.len() > DIRECT_ROOT_EVENT_CACHE_CAP {
            let Some(oldest) = self.seen_hint_keys.iter().next().cloned() else {
                break;
            };
            self.seen_hint_keys.remove(&oldest);
        }
    }

    fn cache_event(&mut self, event: DirectRootEvent) {
        self.remember_seen_key(event.key.clone());
        if !self.should_cache_event_as_latest(&event.key) {
            return;
        }
        for key in self.superseded_cached_event_keys(&event.key) {
            self.cached_events.remove(&key);
            self.published_keys.remove(&key);
        }
        self.cached_events.insert(event.key.clone(), event);
        while self.cached_events.len() > DIRECT_ROOT_EVENT_CACHE_CAP {
            let Some(key) = self.cached_events.keys().next().cloned() else {
                break;
            };
            self.cached_events.remove(&key);
            self.published_keys.remove(&key);
        }
    }

    fn event_for_publish(&self, event: DirectRootEvent) -> DirectRootEvent {
        self.cached_events.get(&event.key).cloned().unwrap_or(event)
    }

    fn events_for_publish(
        &self,
        local_events: Vec<DirectRootEvent>,
    ) -> Vec<DirectRootPublishEvent> {
        let mut events = Vec::with_capacity(local_events.len() + self.cached_events.len());
        let mut keys = BTreeSet::new();
        let mut local_slots = BTreeMap::new();
        for event in local_events {
            let event = self.event_for_publish(event);
            keys.insert(event.key.clone());
            if let Some(slot) = direct_root_cache_slot(&event.key) {
                local_slots.insert(slot.family.clone(), slot);
            }
            events.push(DirectRootPublishEvent {
                event,
                source: DirectRootPublishSource::LocalCurrent,
            });
        }
        events.extend(
            self.cached_events
                .values()
                .filter(|event| {
                    if keys.contains(&event.key) {
                        return false;
                    }
                    let Some(slot) = direct_root_cache_slot(&event.key) else {
                        return true;
                    };
                    local_slots
                        .get(&slot.family)
                        .is_none_or(|local_slot| direct_root_slot_is_newer(&slot, local_slot))
                })
                .cloned()
                .map(|event| DirectRootPublishEvent {
                    event,
                    source: DirectRootPublishSource::CachedRelay,
                }),
        );
        events
    }

    fn state_request_events_for_publish(
        &self,
        local_events: Vec<DirectRootEvent>,
    ) -> Vec<DirectRootPublishEvent> {
        let mut events = Vec::with_capacity(local_events.len() + self.cached_events.len());
        let mut keys = BTreeSet::new();
        let mut local_slots = BTreeMap::new();
        for event in local_events {
            let event = self.event_for_publish(event);
            keys.insert(event.key.clone());
            if let Some(slot) = direct_root_cache_slot(&event.key) {
                local_slots.insert(slot.family.clone(), slot);
                events.push(DirectRootPublishEvent {
                    event,
                    source: DirectRootPublishSource::StateRequestReply,
                });
            }
        }
        events.extend(
            self.cached_events
                .values()
                .filter(|event| {
                    if keys.contains(&event.key) {
                        return false;
                    }
                    let Some(slot) = direct_root_cache_slot(&event.key) else {
                        return false;
                    };
                    local_slots
                        .get(&slot.family)
                        .is_none_or(|local_slot| direct_root_slot_is_newer(&slot, local_slot))
                })
                .cloned()
                .map(|event| DirectRootPublishEvent {
                    event,
                    source: DirectRootPublishSource::CachedStateRequestReply,
                }),
        );
        events
    }

    fn should_cache_event_as_latest(&self, incoming_key: &str) -> bool {
        let Some(incoming) = direct_root_cache_slot(incoming_key) else {
            return should_cache_unsequenced_direct_root_key(incoming_key);
        };
        !self.cached_events.keys().any(|key| {
            direct_root_cache_slot(key).is_some_and(|cached| {
                cached.family == incoming.family
                    && direct_root_slot_is_strictly_newer(&cached, &incoming)
            })
        })
    }

    fn superseded_cached_event_keys(&self, incoming_key: &str) -> Vec<String> {
        let Some(incoming) = direct_root_cache_slot(incoming_key) else {
            return Vec::new();
        };
        self.cached_events
            .keys()
            .filter(|key| {
                key.as_str() != incoming_key
                    && direct_root_cache_slot(key).is_some_and(|cached| {
                        cached.family == incoming.family
                            && !direct_root_slot_is_strictly_newer(&cached, &incoming)
                    })
            })
            .cloned()
            .collect()
    }

    fn prune_published_keys(&mut self) {
        while self.published_keys.len() > DIRECT_ROOT_EVENT_CACHE_CAP {
            let Some(oldest) = self.published_keys.keys().next().cloned() else {
                break;
            };
            self.published_keys.remove(&oldest);
        }
    }
}

fn has_connected_authorized_peer(authorized: &[String], connected: &[String]) -> bool {
    authorized.iter().any(|peer| connected.contains(peer))
}

#[must_use]
pub fn coalesce_direct_root_app_messages(
    messages: Vec<crate::FipsAppMessage>,
) -> (Vec<crate::FipsAppMessage>, usize) {
    let mut control = Vec::new();
    let mut passthrough = Vec::new();
    let mut latest_roots =
        BTreeMap::<String, (DirectRootCacheSlot, bool, crate::FipsAppMessage)>::new();
    let mut unsequenced_indices = BTreeMap::<String, usize>::new();
    let mut skipped = 0usize;

    for message in messages {
        // Approval handshakes and durable ACKs must precede root application,
        // which can wait on storage or network work in the same receive batch.
        if crate::fips_sync::is_control_bootstrap_topic(&message.topic) {
            control.push(message);
            continue;
        }
        let Some(frame) = direct_root_message_batch_frame(&message) else {
            passthrough.push(message);
            continue;
        };
        let Some(slot) = direct_root_cache_slot(&frame.key) else {
            if let Some(cache_key) = direct_root_unsequenced_batch_key(&frame.key) {
                if let Some(index) = unsequenced_indices.get(&cache_key).copied() {
                    passthrough[index] = message;
                    skipped = skipped.saturating_add(1);
                } else {
                    unsequenced_indices.insert(cache_key, passthrough.len());
                    passthrough.push(message);
                }
            } else {
                passthrough.push(message);
            }
            continue;
        };
        match latest_roots.entry(slot.family.clone()) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert((slot, frame.hint, message));
            }
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                let (current_slot, current_is_hint, _) = entry.get();
                if direct_root_should_replace_batched_frame(
                    &slot,
                    frame.hint,
                    current_slot,
                    *current_is_hint,
                ) {
                    skipped = skipped.saturating_add(1);
                    entry.insert((slot, frame.hint, message));
                } else {
                    skipped = skipped.saturating_add(1);
                }
            }
        }
    }

    control.extend(latest_roots.into_values().map(|(_, _, message)| message));
    control.extend(passthrough);
    (control, skipped)
}

#[derive(Debug, Clone, Eq, PartialEq)]
struct DirectRootBatchFrame {
    key: String,
    hint: bool,
}

fn direct_root_message_batch_frame(
    message: &crate::FipsAppMessage,
) -> Option<DirectRootBatchFrame> {
    if message.topic != DIRECT_ROOT_APP_TOPIC {
        return None;
    }
    direct_root_batch_frame(&message.data)
}

fn direct_root_batch_frame(data: &[u8]) -> Option<DirectRootBatchFrame> {
    match decode_direct_root_wire_frame(data).ok()? {
        DirectRootWireFrame::Full(frame) => Some(DirectRootBatchFrame {
            key: frame.key,
            hint: false,
        }),
        DirectRootWireFrame::Hint(frame) => Some(DirectRootBatchFrame {
            key: frame.key,
            hint: true,
        }),
        DirectRootWireFrame::Request(_) => None,
    }
}

fn direct_root_should_replace_batched_frame(
    candidate: &DirectRootCacheSlot,
    candidate_is_hint: bool,
    current: &DirectRootCacheSlot,
    current_is_hint: bool,
) -> bool {
    direct_root_slot_is_strictly_newer(candidate, current)
        || (candidate.family == current.family
            && candidate.seq == current.seq
            && candidate.recipient_count == current.recipient_count
            && current_is_hint
            && !candidate_is_hint)
}

#[derive(Debug, Clone, Eq, PartialEq)]
struct DirectRootCacheSlot {
    family: String,
    seq: u64,
    recipient_count: usize,
}

fn direct_root_cache_slot(key: &str) -> Option<DirectRootCacheSlot> {
    let (prefix, rest) = key.split_once(':')?;
    match prefix {
        "drive-root" => {
            let mut parts = rest.splitn(4, ':');
            let app_key = parts.next()?;
            let drive_id = parts.next()?;
            let seq = parts.next()?.parse().ok()?;
            let root_and_recipients = parts.next()?;
            let (_root_cid, recipients) = root_and_recipients.rsplit_once(':')?;
            Some(DirectRootCacheSlot {
                family: format!("drive-root:{app_key}:{drive_id}"),
                seq,
                recipient_count: direct_root_recipient_count(recipients),
            })
        }
        "share-root" => {
            let mut parts = rest.splitn(4, ':');
            let share_id = parts.next()?;
            let app_key = parts.next()?;
            let seq = parts.next()?.parse().ok()?;
            let root_and_recipients = parts.next()?;
            let (_root_cid, recipients) = root_and_recipients.rsplit_once(':')?;
            Some(DirectRootCacheSlot {
                family: format!("share-root:{share_id}:{app_key}"),
                seq,
                recipient_count: direct_root_recipient_count(recipients),
            })
        }
        _ => None,
    }
}

fn direct_root_recipient_count(recipients: &str) -> usize {
    recipients
        .split(',')
        .filter(|recipient| !recipient.is_empty())
        .count()
}

fn direct_root_slot_is_newer(
    candidate: &DirectRootCacheSlot,
    current: &DirectRootCacheSlot,
) -> bool {
    candidate.seq > current.seq
        || (candidate.seq == current.seq && candidate.recipient_count > current.recipient_count)
}

fn direct_root_slot_is_strictly_newer(
    candidate: &DirectRootCacheSlot,
    current: &DirectRootCacheSlot,
) -> bool {
    direct_root_slot_is_newer(candidate, current)
}

fn should_cache_unsequenced_direct_root_key(key: &str) -> bool {
    !key.starts_with("drive-root:")
        && !key.starts_with("share-root:")
        && !key.starts_with("files-root:")
}

fn direct_root_unsequenced_batch_key(key: &str) -> Option<String> {
    if should_cache_unsequenced_direct_root_key(key) || key.starts_with("files-root:") {
        return Some(key.to_string());
    }
    None
}

fn direct_root_republish_interval_secs_for_source(
    key: &str,
    source: DirectRootPublishSource,
) -> u64 {
    if matches!(
        source,
        DirectRootPublishSource::StateRequestReply
            | DirectRootPublishSource::CachedStateRequestReply
    ) && direct_root_cache_slot(key).is_some()
    {
        return 2;
    }
    if source == DirectRootPublishSource::CachedRelay && direct_root_cache_slot(key).is_some() {
        return DIRECT_ROOT_REPUBLISH_INTERVAL_SECS;
    }
    if direct_root_cache_slot(key).is_some() {
        DIRECT_ROOT_REPUBLISH_INTERVAL_SECS
    } else {
        DIRECT_ROOT_METADATA_REPUBLISH_INTERVAL_SECS
    }
}

fn direct_root_publish_attempts_for_source(key: &str, source: DirectRootPublishSource) -> usize {
    if source == DirectRootPublishSource::StateRequestReply && direct_root_cache_slot(key).is_some()
    {
        return 4;
    }
    if source == DirectRootPublishSource::StateRequestReply {
        return 1;
    }
    if source == DirectRootPublishSource::CachedStateRequestReply
        && direct_root_cache_slot(key).is_some()
    {
        return 4;
    }
    if source == DirectRootPublishSource::CachedRelay && direct_root_cache_slot(key).is_some() {
        return 2;
    }
    if direct_root_cache_slot(key).is_some() {
        4
    } else if key.starts_with("files-root:") {
        2
    } else {
        1
    }
}

fn direct_root_publish_throttle_key(
    key: &str,
    source: DirectRootPublishSource,
    target_peer: Option<&str>,
) -> String {
    if source == DirectRootPublishSource::StateRequestReply && direct_root_cache_slot(key).is_some()
    {
        return target_peer.map_or_else(
            || format!("state-request:{key}"),
            |peer| format!("state-request:{peer}:{key}"),
        );
    }
    if source == DirectRootPublishSource::CachedStateRequestReply
        && direct_root_cache_slot(key).is_some()
    {
        return target_peer.map_or_else(
            || format!("state-request-cached:{key}"),
            |peer| format!("state-request-cached:{peer}:{key}"),
        );
    }
    if source == DirectRootPublishSource::CachedRelay && direct_root_cache_slot(key).is_some() {
        return format!("cached-relay:{key}");
    }
    key.to_string()
}

fn should_publish_direct_root_hint(key: &str, source: DirectRootPublishSource) -> bool {
    matches!(
        source,
        DirectRootPublishSource::LocalCurrent | DirectRootPublishSource::StateRequestReply
    ) && parse_direct_root_key_hint(key).is_some()
}

fn should_publish_direct_root_full_frame(
    _key: &str,
    _source: DirectRootPublishSource,
    _attempt: usize,
) -> bool {
    true
}

pub fn encode_direct_root_hint_frame(
    key: &str,
    event_id: &str,
) -> Result<Vec<u8>, serde_json::Error> {
    serde_json::to_vec(&DirectRootHintFrame {
        key: key.to_string(),
        event_id: event_id.to_string(),
        hint: true,
    })
}

pub fn encode_direct_root_state_request_frame(
    root_scope_id: &str,
) -> Result<Vec<u8>, serde_json::Error> {
    serde_json::to_vec(&DirectRootStateRequestFrame {
        root_scope_id: root_scope_id.to_string(),
        request: true,
    })
}

pub fn decode_direct_root_wire_frame(
    data: &[u8],
) -> Result<DirectRootWireFrame, serde_json::Error> {
    match serde_json::from_slice::<DirectRootFrame>(data) {
        Ok(frame) => Ok(DirectRootWireFrame::Full(frame)),
        Err(full_error) => match serde_json::from_slice::<DirectRootHintFrame>(data) {
            Ok(frame) if frame.hint => Ok(DirectRootWireFrame::Hint(frame)),
            _ => match serde_json::from_slice::<DirectRootStateRequestFrame>(data) {
                Ok(frame) if frame.request => Ok(DirectRootWireFrame::Request(frame)),
                _ => Err(full_error),
            },
        },
    }
}

pub fn drive_root_transport_key(
    app_key: &str,
    drive_id: &str,
    root: &crate::AppKeyRootRef,
    recipients: &[String],
) -> Result<String> {
    let public_root;
    let reference = if drive_id == crate::private_trash::DRIVE_ID {
        public_root = hashtree_core::to_hex(&Cid::parse(&root.root_cid)?.hash);
        public_root.as_str()
    } else {
        &root.root_cid
    };
    Ok(format!(
        "drive-root:{app_key}:{drive_id}:{}:{reference}:{}",
        root.app_key_seq,
        recipients.join(",")
    ))
}

pub fn build_current_direct_root_events(
    config_dir: &Path,
    config: &AppConfig,
    state: &ProfileState,
) -> Result<Vec<DirectRootEvent>> {
    let mut events = Vec::new();
    let device = AppKey::load(key_path_in(config_dir)).context("loading app key")?;
    for id in [crate::private_trash::DRIVE_ID, PRIMARY_DRIVE_ID] {
        let Some(drive) = config.drive(id).filter(|_| state.can_write_roots()) else {
            continue;
        };
        let Some(root) = drive.app_key_roots.get(&state.app_key_pubkey) else {
            continue;
        };
        if root.local_only {
            continue;
        }
        append_drive_root_direct_event(&mut events, config_dir, &device, state, drive, root)?;
    }
    append_shared_and_profile_direct_root_events(&mut events, config_dir, &device, config, state)?;
    Ok(events)
}

async fn build_current_direct_root_events_async(
    config_dir: &Path,
    config: &AppConfig,
    state: &ProfileState,
) -> Result<Vec<DirectRootEvent>> {
    let mut events = Vec::new();
    let device = AppKey::load(key_path_in(config_dir)).context("loading app key")?;
    for id in [crate::private_trash::DRIVE_ID, PRIMARY_DRIVE_ID] {
        let Some(drive) = config.drive(id).filter(|_| state.can_write_roots()) else {
            continue;
        };
        let Some(root) =
            crate::publishable_root::publishable_app_key_root(config_dir, drive, state).await?
        else {
            continue;
        };
        append_drive_root_direct_event(&mut events, config_dir, &device, state, drive, &root)?;
    }
    append_shared_and_profile_direct_root_events(&mut events, config_dir, &device, config, state)?;
    Ok(events)
}

fn append_drive_root_direct_event(
    events: &mut Vec<DirectRootEvent>,
    config_dir: &Path,
    device: &AppKey,
    state: &ProfileState,
    drive: &crate::Drive,
    root: &AppKeyRootRef,
) -> Result<()> {
    let authorized_app_keys = drive_root_key_recipient_pubkeys(state, drive);
    if !authorized_app_keys.is_empty() {
        let event = crate::nostr_events::build_drive_root_publish_event(
            config_dir,
            device.keys(),
            &state.root_scope_id(),
            &drive.drive_id,
            root,
            &authorized_app_keys,
        )
        .context("building drive-root event")?;
        events.push(direct_root_event(
            drive_root_transport_key(
                &state.app_key_pubkey,
                &drive.drive_id,
                root,
                &authorized_app_keys,
            )?,
            &event,
        ));
    }
    Ok(())
}

fn append_shared_and_profile_direct_root_events(
    events: &mut Vec<DirectRootEvent>,
    config_dir: &Path,
    device: &AppKey,
    config: &AppConfig,
    state: &ProfileState,
) -> Result<()> {
    for folder in &config.shared_folders {
        if crate::shared_folder_app_key_can_write_roots(folder, &state.app_key_pubkey)
            && let Some(root) = folder.app_key_roots.get(&state.app_key_pubkey)
            && !root.local_only
        {
            let recipients = crate::shared_folder_key_recipient_pubkeys(folder);
            let event = crate::nostr_events::build_drive_root_publish_event(
                config_dir,
                device.keys(),
                &folder.share_id.to_string(),
                PRIMARY_DRIVE_ID,
                &crate::shared_content::share_root_for_publish(folder, root),
                &recipients,
            )?;
            events.push(direct_root_event(
                format!(
                    "share-root:{}:{}:{}:{}:{}",
                    folder.share_id,
                    state.app_key_pubkey,
                    root.app_key_seq,
                    root.root_cid,
                    recipients.join(",")
                ),
                &event,
            ));
        }
        if crate::shared_folder_app_key_can_admin(folder, &state.app_key_pubkey) {
            let snapshot =
                crate::sign_share_access_snapshot(device.keys(), folder, folder.access.updated_at)?;
            let event = Event::from_json(&snapshot.event_json)?;
            events.push(direct_root_event(
                format!(
                    "share-access:{}:{}:{}",
                    folder.share_id, snapshot.snapshot_id, snapshot.content.updated_at
                ),
                &event,
            ));
        }
    }
    // The profile's shared folders, so its devices agree on them without relays.
    for (event, _) in crate::share_index::current_share_index_events(config_dir, config)? {
        events.push(direct_root_event(
            format!("share-index:{}:{}", state.app_key_pubkey, event.id.to_hex()),
            &event,
        ));
    }
    for op in &state.profile_roster_ops {
        let event =
            Event::from_json(&op.event_json).context("parsing NostrIdentity roster op event")?;
        events.push(direct_root_event(
            format!("profile-op:{}:{}", state.profile_id, op.op_id),
            &event,
        ));
    }
    Ok(())
}

fn direct_root_event(key: String, event: &Event) -> DirectRootEvent {
    DirectRootEvent {
        key,
        event_id: event.id.to_hex(),
        event_json: event.as_json(),
    }
}

pub async fn apply_direct_root_event(
    config_dir: &Path,
    event: &Event,
    sync: Option<&FsFipsBlockSync>,
) -> Result<bool> {
    apply_direct_root_event_serialized(config_dir, event, sync, None).await
}

fn lock_config(
    config_mutation: Option<&std::sync::Mutex<()>>,
) -> Option<std::sync::MutexGuard<'_, ()>> {
    config_mutation.map(|lock| {
        lock.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    })
}

async fn apply_direct_root_event_serialized(
    config_dir: &Path,
    event: &Event,
    sync: Option<&FsFipsBlockSync>,
    config_mutation_lock: Option<&std::sync::Mutex<()>>,
) -> Result<bool> {
    let config_mutation = lock_config(config_mutation_lock);
    if crate::share_index::is_share_index_event(event) {
        drop(config_mutation);
        let outcome = crate::share_index::apply_share_index_event(config_dir, event).await?;
        return Ok(outcome == crate::share_index::ShareIndexApply::Applied);
    }
    let mut config = AppConfig::load_or_default(config_path_in(config_dir))?;
    if crate::is_nostr_identity_roster_op_event_coordinate(event) {
        let outcome =
            crate::relay_sync::apply_remote_nostr_identity_roster_op_event(&mut config, event)?;
        let changed = matches!(
            outcome,
            crate::relay_sync::NostrIdentityRosterOpApply::Applied
        );
        if changed {
            config.save(config_path_in(config_dir))?;
        }
        drop(config_mutation);
        if changed && let Some(sync) = sync {
            sync.refresh_authorized_peers_from_config_dir(config_dir)
                .await;
        }
        return Ok(changed);
    }
    if crate::is_share_access_snapshot_event_coordinate(event) {
        let outcome =
            crate::relay_sync::apply_remote_share_access_snapshot_event(&mut config, event)?;
        let changed = matches!(
            outcome,
            crate::relay_sync::ShareAccessSnapshotApply::Applied
        );
        if changed {
            config.save(config_path_in(config_dir))?;
        }
        drop(config_mutation);
        if changed && let Some(sync) = sync {
            sync.refresh_authorized_peers_from_config_dir(config_dir)
                .await;
        }
        return Ok(changed);
    }
    if crate::nostr_events::is_drive_root_event_coordinate(event) {
        let device = AppKey::load(key_path_in(config_dir)).context("loading app key")?;
        let parsed =
            crate::nostr_events::parse_drive_root_event_for_device(event, device.keys()).ok();
        let outcome = crate::relay_sync::apply_remote_drive_root_event(
            &mut config,
            event,
            Some(device.keys()),
        )?;
        let applies = matches!(outcome, crate::relay_sync::DriveRootApply::Applied);
        let should_download = matches!(
            outcome,
            crate::relay_sync::DriveRootApply::Applied
                | crate::relay_sync::DriveRootApply::StaleTimestamp
        );
        let root_cid = parsed
            .as_ref()
            .filter(|_| should_download)
            .map(|(_, _, _, root_ref)| root_ref.root_cid.clone());
        let materialize_after_download = root_cid
            .as_deref()
            .is_some_and(|root_cid| root_cid_belongs_to_peer(&config, root_cid));
        let mut changed = applies;
        let mut fetched_blocks = 0usize;
        if let (Some(sync), Some(root_cid)) = (sync, root_cid.as_deref()) {
            // Only the announcing peer holds this root's blocks. Record the root
            // once they are here: a recorded root this device cannot read fails
            // every provider listing until the app runs again.
            drop(config_mutation);
            let report = download_direct_root(sync, root_cid).await?;
            fetched_blocks = report.fetched;
            if applies {
                let _config_mutation = lock_config(config_mutation_lock);
                let mut config = AppConfig::load_or_default(config_path_in(config_dir))?;
                changed = matches!(
                    crate::relay_sync::apply_remote_drive_root_event(
                        &mut config,
                        event,
                        Some(device.keys()),
                    )?,
                    crate::relay_sync::DriveRootApply::Applied
                );
                if changed {
                    config.save(config_path_in(config_dir))?;
                }
            }
        } else {
            if applies {
                config.save(config_path_in(config_dir))?;
            }
            drop(config_mutation);
        }
        if changed && let Some(sync) = sync {
            sync.refresh_authorized_peers_from_config_dir(config_dir)
                .await;
        }
        let materialized =
            if sync.is_some() && materialize_after_download && (changed || fetched_blocks > 0) {
                let mut daemon = crate::Daemon::open(config_dir)
                    .context("opening daemon to materialize merge")?;
                daemon
                    .materialize_primary_merged_root()
                    .await
                    .context("materializing merged root")?
                    .is_some()
            } else {
                false
            };
        return Ok(changed || materialized);
    }
    drop(config_mutation);
    Ok(false)
}

pub async fn apply_direct_root_hint(
    config_dir: &Path,
    sync: &FsFipsBlockSync,
    key: &str,
    source_peer: &str,
) -> Result<bool> {
    apply_direct_root_hint_serialized(config_dir, sync, key, source_peer, None).await
}

async fn apply_direct_root_hint_serialized(
    config_dir: &Path,
    sync: &FsFipsBlockSync,
    key: &str,
    source_peer: &str,
    config_mutation_lock: Option<&std::sync::Mutex<()>>,
) -> Result<bool> {
    let config_mutation = lock_config(config_mutation_lock);
    let mut config = AppConfig::load_or_default(config_path_in(config_dir))?;
    let published_at = current_unix_seconds();
    let report = apply_direct_root_key_hint_to_config(&mut config, key, source_peer, published_at)?;
    let applies = matches!(report.outcome, DirectRootHintApply::Applied);
    let should_pull = matches!(
        report.outcome,
        DirectRootHintApply::Applied | DirectRootHintApply::AlreadyCurrent
    );
    let root_cid = report.root_cid.filter(|_| should_pull);
    let mut changed = false;
    let mut fetched_blocks = 0usize;
    if let Some(root_cid) = root_cid.as_deref() {
        // Like a full frame: record the hinted root once its blocks are here.
        drop(config_mutation);
        let report = download_direct_root(sync, root_cid).await?;
        fetched_blocks = report.fetched;
        if applies {
            let _config_mutation = lock_config(config_mutation_lock);
            let mut current = AppConfig::load_or_default(config_path_in(config_dir))?;
            let report =
                apply_direct_root_key_hint_to_config(&mut current, key, source_peer, published_at)?;
            changed = matches!(report.outcome, DirectRootHintApply::Applied);
            if changed {
                current.save(config_path_in(config_dir))?;
            }
        }
    } else {
        if applies {
            config.save(config_path_in(config_dir))?;
            changed = true;
        }
        drop(config_mutation);
    }
    if changed {
        sync.refresh_authorized_peers_from_config_dir(config_dir)
            .await;
    }
    let materialized = if let Some(root_cid) = root_cid
        && (changed || fetched_blocks > 0)
    {
        if root_cid_belongs_to_peer(&config, &root_cid) {
            let mut daemon =
                crate::Daemon::open(config_dir).context("opening daemon to materialize merge")?;
            daemon
                .materialize_primary_merged_root()
                .await
                .context("materializing merged root")?
                .is_some()
        } else {
            false
        }
    } else {
        false
    };
    Ok(changed || materialized)
}

pub fn apply_direct_root_key_hint_to_config(
    config: &mut AppConfig,
    key: &str,
    source_peer: &str,
    published_at: i64,
) -> Result<DirectRootHintApplyReport> {
    let Some(hint) = parse_direct_root_key_hint(key) else {
        return Ok(direct_root_hint_report(
            DirectRootHintApply::NotRootKey,
            None,
        ));
    };
    Cid::parse(&hint.root_cid)
        .with_context(|| format!("parsing direct-root hint root {}", hint.root_cid))?;
    if !direct_root_hint_sender_matches(&hint.app_key_pubkey, source_peer) {
        return Ok(direct_root_hint_report(
            DirectRootHintApply::SenderMismatch,
            Some(hint.root_cid),
        ));
    }
    let Some(account) = config.profile.as_ref() else {
        return Ok(direct_root_hint_report(
            DirectRootHintApply::NoAccount,
            Some(hint.root_cid),
        ));
    };

    match &hint.scope {
        DirectRootHintScope::Drive => {
            let Some(drive_index) = config
                .drives
                .iter()
                .position(|drive| drive.drive_id == hint.drive_id)
            else {
                return Ok(direct_root_hint_report(
                    DirectRootHintApply::UnknownDrive,
                    Some(hint.root_cid),
                ));
            };
            if !crate::drive_root_app_key_can_write_roots(
                account,
                &config.drives[drive_index],
                &hint.app_key_pubkey,
            ) {
                return Ok(direct_root_hint_report(
                    DirectRootHintApply::UnauthorizedAppKey,
                    Some(hint.root_cid),
                ));
            }
            Ok(apply_direct_root_hint_to_roots(
                &mut config.drives[drive_index].app_key_roots,
                &hint,
                published_at,
            ))
        }
        DirectRootHintScope::Share { share_id } => {
            if hint.drive_id != PRIMARY_DRIVE_ID {
                return Ok(direct_root_hint_report(
                    DirectRootHintApply::UnknownDrive,
                    Some(hint.root_cid),
                ));
            }
            let Ok(share_id) = share_id.parse::<crate::NostrIdentityId>() else {
                return Ok(direct_root_hint_report(
                    DirectRootHintApply::UnknownDrive,
                    Some(hint.root_cid),
                ));
            };
            let Some(folder_index) = config
                .shared_folders
                .iter()
                .position(|folder| folder.share_id == share_id)
            else {
                return Ok(direct_root_hint_report(
                    DirectRootHintApply::UnknownDrive,
                    Some(hint.root_cid),
                ));
            };
            if !crate::shared_folder_app_key_can_write_roots(
                &config.shared_folders[folder_index],
                &hint.app_key_pubkey,
            ) {
                return Ok(direct_root_hint_report(
                    DirectRootHintApply::UnauthorizedAppKey,
                    Some(hint.root_cid),
                ));
            }
            Ok(apply_direct_root_hint_to_roots(
                &mut config.shared_folders[folder_index].app_key_roots,
                &hint,
                published_at,
            ))
        }
    }
}

#[must_use]
pub fn parse_direct_root_key_hint(key: &str) -> Option<DirectRootKeyHint> {
    let (prefix, rest) = key.split_once(':')?;
    match prefix {
        "drive-root" => {
            let mut parts = rest.splitn(4, ':');
            let app_key_pubkey = parts.next()?.to_ascii_lowercase();
            let drive_id = parts.next()?.to_string();
            if drive_id == crate::private_trash::DRIVE_ID {
                return None;
            }
            let app_key_seq = parts.next()?.parse().ok()?;
            let root_and_recipients = parts.next()?;
            let (root_cid, recipients) = root_and_recipients.rsplit_once(':')?;
            Some(DirectRootKeyHint {
                scope: DirectRootHintScope::Drive,
                app_key_pubkey,
                drive_id,
                app_key_seq,
                root_cid: root_cid.to_string(),
                recipient_count: direct_root_recipient_count(recipients),
            })
        }
        "share-root" => {
            let mut parts = rest.splitn(4, ':');
            let share_id = parts.next()?.to_string();
            let app_key_pubkey = parts.next()?.to_ascii_lowercase();
            let app_key_seq = parts.next()?.parse().ok()?;
            let root_and_recipients = parts.next()?;
            let (root_cid, recipients) = root_and_recipients.rsplit_once(':')?;
            Some(DirectRootKeyHint {
                scope: DirectRootHintScope::Share { share_id },
                app_key_pubkey,
                drive_id: PRIMARY_DRIVE_ID.to_string(),
                app_key_seq,
                root_cid: root_cid.to_string(),
                recipient_count: direct_root_recipient_count(recipients),
            })
        }
        _ => None,
    }
}

fn apply_direct_root_hint_to_roots(
    app_key_roots: &mut BTreeMap<String, AppKeyRootRef>,
    hint: &DirectRootKeyHint,
    published_at: i64,
) -> DirectRootHintApplyReport {
    if let Some(existing) = app_key_roots.get(&hint.app_key_pubkey) {
        if existing.root_cid == hint.root_cid {
            return direct_root_hint_report(
                DirectRootHintApply::AlreadyCurrent,
                Some(hint.root_cid.clone()),
            );
        }
        if existing.app_key_seq > 0 || hint.app_key_seq > 0 {
            if existing.app_key_seq >= hint.app_key_seq {
                return direct_root_hint_report(
                    DirectRootHintApply::Stale,
                    Some(hint.root_cid.clone()),
                );
            }
        } else if existing.published_at >= published_at {
            return direct_root_hint_report(
                DirectRootHintApply::Stale,
                Some(hint.root_cid.clone()),
            );
        }
    }

    app_key_roots.insert(
        hint.app_key_pubkey.clone(),
        AppKeyRootRef {
            root_cid: hint.root_cid.clone(),
            published_at,
            dck_generation: 0,
            app_key_seq: hint.app_key_seq,
            parents: Vec::new(),
            observed: BTreeMap::new(),
            local_only: false,
        },
    );
    direct_root_hint_report(DirectRootHintApply::Applied, Some(hint.root_cid.clone()))
}

fn direct_root_hint_report(
    outcome: DirectRootHintApply,
    root_cid: Option<String>,
) -> DirectRootHintApplyReport {
    DirectRootHintApplyReport { outcome, root_cid }
}

fn direct_root_hint_sender_matches(app_key_pubkey: &str, source_peer: &str) -> bool {
    let Ok(app_key_hex) = crate::normalize_app_key_pubkey(app_key_pubkey) else {
        return false;
    };
    if let Ok(source_hex) = crate::normalize_app_key_pubkey(source_peer) {
        return source_hex == app_key_hex;
    }
    crate::app_key_summary::pubkey_npub(&app_key_hex) == source_peer
}

fn current_unix_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            duration.as_secs().try_into().unwrap_or(i64::MAX)
        })
}

fn root_cid_belongs_to_peer(config: &AppConfig, root_cid: &str) -> bool {
    let Some(account) = config.profile.as_ref() else {
        return false;
    };
    config.drive(PRIMARY_DRIVE_ID).is_some_and(|drive| {
        drive
            .app_key_roots
            .iter()
            .any(|(device, root)| device != &account.app_key_pubkey && root.root_cid == root_cid)
    })
}

fn direct_root_download_timeout() -> Duration {
    #[cfg(test)]
    if let Some(ms) = std::env::var("IRIS_DRIVE_TEST_DIRECT_ROOT_DOWNLOAD_TIMEOUT_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
    {
        return Duration::from_millis(ms);
    }
    Duration::from_secs(DIRECT_ROOT_DOWNLOAD_TIMEOUT_SECS)
}

async fn download_direct_root(
    sync: &FsFipsBlockSync,
    root_cid: &str,
) -> Result<crate::blossom_sync::DownloadReport> {
    let cid = Cid::parse(root_cid).with_context(|| format!("parsing root cid {root_cid}"))?;
    tokio::time::timeout(direct_root_download_timeout(), sync.download_tree(&cid))
        .await
        .context("direct-root FIPS download timed out")?
        .with_context(|| format!("downloading direct root {root_cid} over FIPS"))
}

#[cfg(test)]
mod download_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AppKeyRootRef, Drive, Profile};

    #[test]
    fn direct_root_periodic_exchange_requires_a_connected_authorized_peer() {
        let authorized = vec!["authorized".to_string()];

        assert!(!has_connected_authorized_peer(&authorized, &[]));
        assert!(!has_connected_authorized_peer(
            &authorized,
            &["gateway".to_string()]
        ));
        assert!(has_connected_authorized_peer(
            &authorized,
            &["authorized".to_string()]
        ));
    }

    #[test]
    fn private_trash_transport_requires_a_signed_envelope_for_the_key() {
        let dir = tempfile::tempdir().unwrap();
        let profile = Profile::create(dir.path(), None).unwrap();
        let state = &profile.state;
        let cid = Cid::encrypted([12; 32], [13; 32]);
        let mut drive = crate::private_trash::owner_drive(state.root_scope_id());
        drive.app_key_roots.insert(
            state.app_key_pubkey.clone(),
            AppKeyRootRef::legacy(cid.to_string(), 1_700_000_000, 1),
        );
        let mut config = AppConfig {
            profile: Some(state.clone()),
            drives: vec![drive],
            ..AppConfig::default()
        };
        let events = build_current_direct_root_events(dir.path(), &config, state).unwrap();
        let mut trash_events = events
            .iter()
            .filter(|event| event.key.starts_with("drive-root:"));
        let event = trash_events.next().unwrap();
        assert!(trash_events.next().is_none());
        assert!(event.key.contains(&hashtree_core::to_hex(&cid.hash)));
        assert!(!event.key.contains(&hex::encode(cid.key.unwrap())));
        assert!(!should_publish_direct_root_hint(
            &event.key,
            DirectRootPublishSource::LocalCurrent
        ));
        let illegitimate_hint = format!(
            "drive-root:{}:trash:3:{}:{}",
            state.app_key_pubkey, cid, state.app_key_pubkey
        );
        let report = apply_direct_root_key_hint_to_config(
            &mut config,
            &illegitimate_hint,
            &state.app_key_pubkey,
            1_700_000_001,
        )
        .unwrap();
        assert_eq!(report.outcome, DirectRootHintApply::NotRootKey);
    }

    #[test]
    fn direct_root_events_fall_back_to_known_drive_roots_without_roster_cache() {
        let dir = tempfile::tempdir().unwrap();
        let owner = Profile::create(dir.path(), Some("Windows".to_string())).unwrap();
        let mut state = owner.state.clone();
        state.profile_roster_ops.clear();
        state.app_keys = None;

        let mut drive = Drive::primary(state.root_scope_id());
        let other_app_key = "08de265ef1945219e2a23a9243f63b2698aa71e8cf0a72ecc6456030363ce282";
        let third_app_key = "e543d0df262839a24d6ca2b400ce50a285adb3a89219d3d702ff4c23e05a1dc4";
        drive.app_key_roots.insert(
            other_app_key.to_string(),
            AppKeyRootRef::legacy(
                "082c410c74dd61929c37875ca2d8f79f31e1d64b0aaeabf66672cf933cf37922:1e7814a66a87918eced61de58be46e8bc8e9790fbb554f62b096f82832aeed04",
                10,
                1,
            ),
        );
        drive.app_key_roots.insert(
            state.app_key_pubkey.clone(),
            AppKeyRootRef::legacy(
                "63c49f803c85645412e6fd431633b21f8ede15dd39150e709a087bc1b7cd960c:3e9a2656d97761cc705a80c405827bbd204e34fb83cb80ef59bcbad30bfec5e4",
                11,
                2,
            ),
        );
        drive.app_key_roots.insert(
            third_app_key.to_string(),
            AppKeyRootRef::legacy(
                "a04b615515eaa15ab861094d1d5cdfaf1e90b525017d6d9181b916a3d6327fad:20cd54a52f030a27ae1f3e1d730c281b13d89093c8959585b6ba78b19647b51b",
                12,
                1,
            ),
        );
        let config = AppConfig {
            profile: Some(state.clone()),
            drives: vec![drive],
            ..AppConfig::default()
        };

        let events = build_current_direct_root_events(dir.path(), &config, &state).unwrap();
        let drive_root = events
            .iter()
            .find(|event| event.key.starts_with("drive-root:"))
            .expect("drive root event");

        let mut expected = [
            other_app_key.to_string(),
            state.app_key_pubkey.clone(),
            third_app_key.to_string(),
        ];
        expected.sort();

        assert!(
            drive_root
                .key
                .ends_with(&format!(":{}", expected.join(",")))
        );
    }

    #[test]
    fn current_direct_root_events_advance_publish_timestamp_for_same_root() {
        let dir = tempfile::tempdir().unwrap();
        let owner = Profile::create(dir.path(), Some("Windows".to_string())).unwrap();
        let state = owner.state.clone();
        let mut drive = Drive::primary(state.root_scope_id());
        let root = AppKeyRootRef::legacy(
            "63c49f803c85645412e6fd431633b21f8ede15dd39150e709a087bc1b7cd960c:3e9a2656d97761cc705a80c405827bbd204e34fb83cb80ef59bcbad30bfec5e4",
            1_700_000_000,
            2,
        );
        drive
            .app_key_roots
            .insert(state.app_key_pubkey.clone(), root.clone());
        let config = AppConfig {
            profile: Some(state.clone()),
            drives: vec![drive],
            ..AppConfig::default()
        };

        let events = build_current_direct_root_events(dir.path(), &config, &state).unwrap();
        let drive_root = events
            .iter()
            .find(|event| event.key.starts_with("drive-root:"))
            .expect("drive root event");
        let event = Event::from_json(&drive_root.event_json).unwrap();
        let (_, _, _, parsed_root) =
            crate::nostr_events::parse_drive_root_event_for_device(&event, owner.app_key.keys())
                .unwrap();

        assert!(parsed_root.published_at > root.published_at);
    }

    #[test]
    fn current_direct_root_events_prioritize_roots_before_profile_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let owner = Profile::create(dir.path(), Some("Windows".to_string())).unwrap();
        let state = owner.state.clone();
        let mut drive = Drive::primary(state.root_scope_id());
        drive.app_key_roots.insert(
            state.app_key_pubkey.clone(),
            AppKeyRootRef::legacy(
                "63c49f803c85645412e6fd431633b21f8ede15dd39150e709a087bc1b7cd960c:3e9a2656d97761cc705a80c405827bbd204e34fb83cb80ef59bcbad30bfec5e4",
                11,
                2,
            ),
        );
        let config = AppConfig {
            profile: Some(state.clone()),
            drives: vec![drive],
            ..AppConfig::default()
        };

        let events = build_current_direct_root_events(dir.path(), &config, &state).unwrap();
        let root_index = events
            .iter()
            .position(|event| event.key.starts_with("drive-root:"))
            .expect("drive root event");
        let profile_index = events
            .iter()
            .position(|event| event.key.starts_with("profile-op:"))
            .expect("profile metadata event");

        assert!(
            root_index < profile_index,
            "drive roots should be published before profile metadata"
        );
    }

    #[test]
    fn direct_root_republish_keeps_latest_sequence_per_root_family() {
        let mut exchange = DirectRootExchange::default();
        let older = DirectRootEvent {
            key: "drive-root:remote:main:7:old-hash:old-key:local,remote".to_string(),
            event_id: "old-event".to_string(),
            event_json: "{\"id\":\"old\"}".to_string(),
        };
        let newer = DirectRootEvent {
            key: "drive-root:remote:main:8:new-hash:new-key:local,remote".to_string(),
            event_id: "new-event".to_string(),
            event_json: "{\"id\":\"new\"}".to_string(),
        };

        exchange.cache_event(older.clone());
        exchange.cache_event(newer.clone());
        exchange.cache_event(older);
        let events = exchange.events_for_publish(Vec::new());

        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event.event_id, newer.event_id);
    }

    #[test]
    fn direct_root_republish_filters_cached_roots_superseded_by_local_root() {
        let mut exchange = DirectRootExchange::default();
        let older = DirectRootEvent {
            key: "drive-root:local:main:7:old-hash:old-key:local,remote".to_string(),
            event_id: "old-event".to_string(),
            event_json: "{\"id\":\"old\"}".to_string(),
        };
        let newer = DirectRootEvent {
            key: "drive-root:local:main:8:new-hash:new-key:local,remote".to_string(),
            event_id: "new-event".to_string(),
            event_json: "{\"id\":\"new\"}".to_string(),
        };

        exchange.cache_event(older);
        let events = exchange.events_for_publish(vec![newer.clone()]);

        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event.event_id, newer.event_id);
    }

    #[test]
    fn direct_root_app_message_coalescing_keeps_latest_root_per_family() {
        let older_drive =
            direct_root_app_message("drive-root:remote:main:7:old-hash:old-key:local,remote");
        let newer_drive =
            direct_root_app_message("drive-root:remote:main:8:new-hash:new-key:local,remote");
        let duplicate_newer =
            direct_root_app_message("drive-root:remote:main:8:new-hash:new-key:local,remote");
        let share_root =
            direct_root_app_message("share-root:share:remote:2:share-hash:share-key:local,remote");

        let (messages, skipped) = coalesce_direct_root_app_messages(vec![
            older_drive,
            share_root,
            newer_drive,
            duplicate_newer,
        ]);

        assert_eq!(skipped, 2);
        assert_eq!(
            direct_root_app_message_keys(&messages),
            vec![
                "drive-root:remote:main:8:new-hash:new-key:local,remote".to_string(),
                "share-root:share:remote:2:share-hash:share-key:local,remote".to_string(),
            ]
        );
    }

    #[test]
    fn direct_root_batch_keeps_approval_exchange_ahead_of_root_work() {
        use crate::app_key_link_transport::{
            APP_KEY_APPROVAL_APPLIED_ACK_APP_TOPIC, APP_KEY_APPROVAL_RECEIPT_APP_TOPIC,
            APP_KEY_LINK_ROSTER_APP_TOPIC,
        };

        let control = [
            APP_KEY_APPROVAL_RECEIPT_APP_TOPIC,
            APP_KEY_LINK_ROSTER_APP_TOPIC,
            APP_KEY_APPROVAL_APPLIED_ACK_APP_TOPIC,
        ]
        .map(|topic| crate::FipsAppMessage {
            peer_id: "peer".to_string(),
            topic: topic.to_string(),
            data: topic.as_bytes().to_vec(),
        });
        let profile = direct_root_app_message("profile-op:profile:event");
        let older =
            direct_root_app_message("drive-root:remote:main:7:old-hash:old-key:local,remote");
        let newer =
            direct_root_app_message("drive-root:remote:main:8:new-hash:new-key:local,remote");
        let mut batch = vec![profile.clone(), older];
        batch.extend(control.clone());
        batch.push(newer.clone());

        let (messages, skipped) = coalesce_direct_root_app_messages(batch);

        assert_eq!(skipped, 1);
        assert_eq!(&messages[..control.len()], &control);
        assert_eq!(messages[control.len()], newer);
        assert_eq!(messages[control.len() + 1], profile);
    }

    #[test]
    fn direct_root_app_message_coalescing_preserves_unsequenced_messages() {
        let profile = direct_root_app_message("profile-op:profile:event");
        let broken = crate::FipsAppMessage {
            peer_id: "peer".to_string(),
            topic: DIRECT_ROOT_APP_TOPIC.to_string(),
            data: b"not json".to_vec(),
        };
        let other_topic = crate::FipsAppMessage {
            peer_id: "peer".to_string(),
            topic: "iris-drive/device-link/v1/request".to_string(),
            data: b"link".to_vec(),
        };
        let older_drive =
            direct_root_app_message("drive-root:remote:main:7:old-hash:old-key:local,remote");
        let newer_drive =
            direct_root_app_message("drive-root:remote:main:8:new-hash:new-key:local,remote");

        let (messages, skipped) = coalesce_direct_root_app_messages(vec![
            profile.clone(),
            broken.clone(),
            older_drive,
            other_topic.clone(),
            newer_drive,
        ]);

        assert_eq!(skipped, 1);
        assert_eq!(
            direct_root_app_message_keys(&messages[..1]),
            vec!["drive-root:remote:main:8:new-hash:new-key:local,remote".to_string()]
        );
        assert_eq!(messages[1], profile);
        assert_eq!(messages[2], broken);
        assert_eq!(messages[3], other_topic);
    }

    #[test]
    fn direct_root_app_message_coalescing_dedupes_unsequenced_direct_frames() {
        let first_profile =
            direct_root_app_message_with_event_json("profile-op:profile:event", "old");
        let latest_profile =
            direct_root_app_message_with_event_json("profile-op:profile:event", "latest");
        let other_profile =
            direct_root_app_message_with_event_json("profile-op:profile:other-event", "other");

        let (messages, skipped) = coalesce_direct_root_app_messages(vec![
            first_profile,
            other_profile.clone(),
            latest_profile,
        ]);

        assert_eq!(skipped, 1);
        assert_eq!(messages.len(), 2);
        assert_eq!(direct_root_app_message_event_json(&messages[0]), "latest");
        assert_eq!(messages[1], other_profile);
    }

    #[test]
    fn direct_root_app_message_coalescing_dedupes_files_root_frames() {
        let first_files_root = direct_root_app_message_with_event_json(
            "files-root:remote:main:root-hash:root-key",
            "old",
        );
        let latest_files_root = direct_root_app_message_with_event_json(
            "files-root:remote:main:root-hash:root-key",
            "latest",
        );
        let other_files_root = direct_root_app_message_with_event_json(
            "files-root:remote:main:other-root:other-key",
            "other",
        );

        let (messages, skipped) = coalesce_direct_root_app_messages(vec![
            first_files_root,
            other_files_root.clone(),
            latest_files_root,
        ]);

        assert_eq!(skipped, 1);
        assert_eq!(messages.len(), 2);
        assert_eq!(direct_root_app_message_event_json(&messages[0]), "latest");
        assert_eq!(messages[1], other_files_root);
    }

    #[test]
    fn direct_root_hint_applies_authorized_drive_root_from_source_app_key() {
        let dir = tempfile::tempdir().unwrap();
        let owner = Profile::create(dir.path(), Some("Mac".to_string())).unwrap();
        let mut state = owner.state.clone();
        state.profile_roster_ops.clear();
        state.profile_roster_projection = None;
        state.app_keys = None;
        let remote = AppKey::generate(dir.path().join("remote-key"));
        let remote_pubkey = remote.pubkey_hex();
        let old_root = sample_root_cid('1', '2');
        let new_root = sample_root_cid('3', '4');
        let mut drive = Drive::primary(state.root_scope_id());
        drive.app_key_roots.insert(
            remote_pubkey.clone(),
            AppKeyRootRef::legacy(old_root, 10, 1),
        );
        let mut config = AppConfig {
            profile: Some(state),
            drives: vec![drive],
            ..AppConfig::default()
        };
        let key = format!("drive-root:{remote_pubkey}:main:2:{new_root}:{remote_pubkey}");

        let report =
            apply_direct_root_key_hint_to_config(&mut config, &key, &remote.pubkey_bech32(), 20)
                .unwrap();
        let stored = config.drives[0].app_key_roots.get(&remote_pubkey).unwrap();

        assert_eq!(report.outcome, DirectRootHintApply::Applied);
        assert_eq!(stored.root_cid, new_root);
        assert_eq!(stored.app_key_seq, 2);
        assert_eq!(stored.published_at, 20);
    }

    #[test]
    fn direct_root_hint_rejects_sender_mismatch() {
        let dir = tempfile::tempdir().unwrap();
        let owner = Profile::create(dir.path(), Some("Mac".to_string())).unwrap();
        let mut state = owner.state.clone();
        state.profile_roster_ops.clear();
        state.profile_roster_projection = None;
        state.app_keys = None;
        let remote = AppKey::generate(dir.path().join("remote-key"));
        let impostor = AppKey::generate(dir.path().join("impostor-key"));
        let remote_pubkey = remote.pubkey_hex();
        let old_root = sample_root_cid('1', '2');
        let new_root = sample_root_cid('3', '4');
        let mut drive = Drive::primary(state.root_scope_id());
        drive.app_key_roots.insert(
            remote_pubkey.clone(),
            AppKeyRootRef::legacy(old_root.clone(), 10, 1),
        );
        let mut config = AppConfig {
            profile: Some(state),
            drives: vec![drive],
            ..AppConfig::default()
        };
        let key = format!("drive-root:{remote_pubkey}:main:2:{new_root}:{remote_pubkey}");

        let report =
            apply_direct_root_key_hint_to_config(&mut config, &key, &impostor.pubkey_bech32(), 20)
                .unwrap();
        let stored = config.drives[0].app_key_roots.get(&remote_pubkey).unwrap();

        assert_eq!(report.outcome, DirectRootHintApply::SenderMismatch);
        assert_eq!(stored.root_cid, old_root);
    }

    #[test]
    fn direct_root_app_message_coalescing_prefers_full_frame_over_hint_for_same_root() {
        let key = "drive-root:remote:main:8:new-hash:new-key:local,remote";
        let hint = direct_root_app_hint_message(key);
        let full = direct_root_app_message_with_event_json(key, "full");

        let (messages, skipped) = coalesce_direct_root_app_messages(vec![hint, full]);

        assert_eq!(skipped, 1);
        assert_eq!(messages.len(), 1);
        assert_eq!(direct_root_app_message_event_json(&messages[0]), "full");
    }

    #[test]
    fn direct_root_state_request_frame_decodes() {
        let bytes = encode_direct_root_state_request_frame("profile-scope").unwrap();
        let frame = decode_direct_root_wire_frame(&bytes).unwrap();

        assert_eq!(
            frame,
            DirectRootWireFrame::Request(DirectRootStateRequestFrame {
                root_scope_id: "profile-scope".to_string(),
                request: true,
            })
        );
    }

    #[test]
    fn direct_root_state_request_app_messages_are_not_coalesced() {
        let request = crate::FipsAppMessage {
            peer_id: "peer".to_string(),
            topic: DIRECT_ROOT_APP_TOPIC.to_string(),
            data: encode_direct_root_state_request_frame("profile-scope").unwrap(),
        };
        let root =
            direct_root_app_message("drive-root:remote:main:7:old-hash:old-key:local,remote");

        let (messages, skipped) = coalesce_direct_root_app_messages(vec![request.clone(), root]);

        assert_eq!(skipped, 0);
        assert_eq!(messages.len(), 2);
        assert!(messages.contains(&request));
    }

    #[test]
    fn direct_root_cache_slot_parses_real_cid_shape() {
        assert_eq!(
            direct_root_cache_slot("drive-root:device:main:8:root-hash:root-key:device,remote"),
            Some(DirectRootCacheSlot {
                family: "drive-root:device:main".to_string(),
                seq: 8,
                recipient_count: 2,
            })
        );
        assert_eq!(
            direct_root_cache_slot("share-root:share:device:9:root-hash:root-key:device,remote"),
            Some(DirectRootCacheSlot {
                family: "share-root:share:device".to_string(),
                seq: 9,
                recipient_count: 2,
            })
        );
    }

    #[test]
    fn direct_root_republish_collapses_recipient_list_variants() {
        let mut exchange = DirectRootExchange::default();
        let narrow = DirectRootEvent {
            key: "drive-root:remote:main:8:same-hash:same-key:local".to_string(),
            event_id: "narrow-event".to_string(),
            event_json: "{\"id\":\"narrow\"}".to_string(),
        };
        let wide = DirectRootEvent {
            key: "drive-root:remote:main:8:same-hash:same-key:local,remote".to_string(),
            event_id: "wide-event".to_string(),
            event_json: "{\"id\":\"wide\"}".to_string(),
        };

        exchange.cache_event(narrow);
        exchange.cache_event(wide.clone());
        let events = exchange.events_for_publish(Vec::new());

        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event.event_id, wide.event_id);
    }

    #[test]
    fn direct_root_republish_skips_cached_files_root_events() {
        let mut exchange = DirectRootExchange::default();
        let remote = DirectRootEvent {
            key: "files-root:remote:main:root-hash:root-key".to_string(),
            event_id: "remote-files-root".to_string(),
            event_json: "{\"id\":\"remote\"}".to_string(),
        };

        exchange.cache_event(remote.clone());
        let events = exchange.events_for_publish(Vec::new());

        assert!(events.is_empty());
        assert!(exchange.seen_keys.contains(&remote.key));
    }

    #[test]
    fn direct_root_state_request_reply_includes_cached_remote_roots() {
        let mut exchange = DirectRootExchange::default();
        let local = DirectRootEvent {
            key: "drive-root:local:main:8:local-hash:local-key:local,remote".to_string(),
            event_id: "local-event".to_string(),
            event_json: "{\"id\":\"local\"}".to_string(),
        };
        let remote = DirectRootEvent {
            key: "drive-root:remote:main:9:remote-hash:remote-key:local,remote".to_string(),
            event_id: "remote-event".to_string(),
            event_json: "{\"id\":\"remote\"}".to_string(),
        };

        exchange.cache_event(remote.clone());
        let events = exchange.state_request_events_for_publish(vec![local.clone()]);

        assert_eq!(events.len(), 2);
        let local_reply = events
            .iter()
            .find(|event| event.event.event_id == local.event_id)
            .unwrap();
        assert_eq!(
            local_reply.source,
            DirectRootPublishSource::StateRequestReply
        );
        assert_eq!(
            direct_root_publish_attempts_for_source(
                &local.key,
                DirectRootPublishSource::StateRequestReply,
            ),
            4
        );
        assert!(should_publish_direct_root_full_frame(
            &local.key,
            DirectRootPublishSource::StateRequestReply,
            0
        ));
        assert!(should_publish_direct_root_full_frame(
            &local.key,
            DirectRootPublishSource::StateRequestReply,
            1
        ));
        let cached_reply = events
            .iter()
            .find(|event| event.event.event_id == remote.event_id)
            .unwrap();
        assert_eq!(
            cached_reply.source,
            DirectRootPublishSource::CachedStateRequestReply
        );
        assert_eq!(
            direct_root_publish_attempts_for_source(
                &remote.key,
                DirectRootPublishSource::CachedStateRequestReply,
            ),
            4
        );
        assert!(!should_publish_direct_root_hint(
            &remote.key,
            DirectRootPublishSource::CachedStateRequestReply,
        ));
        assert!(should_publish_direct_root_full_frame(
            &remote.key,
            DirectRootPublishSource::CachedStateRequestReply,
            3
        ));
    }

    #[test]
    fn direct_root_cached_relay_roots_publish_newer_sequence_immediately() {
        let mut exchange = DirectRootExchange::default();
        let key = "drive-root:device:main:8:root-hash:root-key:device,remote";
        let newer_key = "drive-root:device:main:9:new-root-hash:new-root-key:device,remote";
        let now = Instant::now();

        assert!(exchange.should_publish_candidate_key(
            key,
            DirectRootPublishSource::CachedRelay,
            now
        ));
        assert!(!exchange.should_publish_candidate_key(
            key,
            DirectRootPublishSource::CachedRelay,
            now + Duration::from_secs(DIRECT_ROOT_REPUBLISH_INTERVAL_SECS - 1)
        ));
        assert!(exchange.should_publish_candidate_key(
            newer_key,
            DirectRootPublishSource::CachedRelay,
            now + Duration::from_millis(1)
        ));
    }

    #[test]
    fn direct_root_state_request_replies_use_separate_throttle() {
        let mut exchange = DirectRootExchange::default();
        let key = "drive-root:device:main:8:root-hash:root-key:device,remote";
        let now = Instant::now();

        assert!(exchange.should_publish_candidate_key(
            key,
            DirectRootPublishSource::LocalCurrent,
            now
        ));
        assert!(!exchange.should_publish_candidate_key(
            key,
            DirectRootPublishSource::LocalCurrent,
            now + Duration::from_millis(500)
        ));
        assert!(exchange.should_publish_candidate_key(
            key,
            DirectRootPublishSource::StateRequestReply,
            now + Duration::from_millis(500)
        ));
        assert!(!exchange.should_publish_candidate_key(
            key,
            DirectRootPublishSource::StateRequestReply,
            now + Duration::from_secs(1)
        ));
        assert!(exchange.should_publish_candidate_key(
            key,
            DirectRootPublishSource::StateRequestReply,
            now + Duration::from_secs(3)
        ));
        assert!(exchange.should_publish_candidate_key(
            key,
            DirectRootPublishSource::CachedStateRequestReply,
            now + Duration::from_millis(500)
        ));
        assert!(!exchange.should_publish_candidate_key(
            key,
            DirectRootPublishSource::CachedStateRequestReply,
            now + Duration::from_secs(1)
        ));
        assert!(exchange.should_publish_candidate_key(
            key,
            DirectRootPublishSource::CachedStateRequestReply,
            now + Duration::from_secs(3)
        ));
    }

    #[test]
    fn direct_root_state_request_reply_throttle_is_per_target_peer() {
        let mut exchange = DirectRootExchange::default();
        let key = "drive-root:device:main:8:root-hash:root-key:device,remote";
        let now = Instant::now();

        assert!(exchange.should_publish_candidate_key_for_target(
            key,
            DirectRootPublishSource::CachedStateRequestReply,
            Some("peer-a"),
            now
        ));
        assert!(!exchange.should_publish_candidate_key_for_target(
            key,
            DirectRootPublishSource::CachedStateRequestReply,
            Some("peer-a"),
            now + Duration::from_millis(500)
        ));
        assert!(exchange.should_publish_candidate_key_for_target(
            key,
            DirectRootPublishSource::CachedStateRequestReply,
            Some("peer-b"),
            now + Duration::from_millis(500)
        ));
        assert!(exchange.should_publish_candidate_key_for_target(
            key,
            DirectRootPublishSource::StateRequestReply,
            Some("peer-a"),
            now + Duration::from_millis(500)
        ));
    }

    #[test]
    fn direct_root_periodic_state_requests_are_throttled() {
        let mut exchange = DirectRootExchange::default();
        let now = Instant::now();

        assert!(exchange.should_publish_state_request("scope", now));
        assert!(!exchange.should_publish_state_request(
            "scope",
            now + Duration::from_secs(DIRECT_ROOT_STATE_REQUEST_INTERVAL_SECS - 1),
        ));
        assert!(exchange.should_publish_state_request(
            "scope",
            now + Duration::from_secs(DIRECT_ROOT_STATE_REQUEST_INTERVAL_SECS),
        ));
    }

    #[test]
    fn direct_root_cache_event_preserves_same_key_republish_throttle() {
        let mut exchange = DirectRootExchange::default();
        let key = "drive-root:device:main:8:root-hash:root-key:device,remote";
        let now = Instant::now();
        let event = DirectRootEvent {
            key: key.to_string(),
            event_id: "event".to_string(),
            event_json: "{\"id\":\"event\"}".to_string(),
        };

        assert!(exchange.should_publish_key(key, now));
        exchange.cache_event(event.clone());

        assert!(!exchange.should_publish_key(key, now + Duration::from_millis(500)));
        exchange.cache_event(event);
        assert!(!exchange.should_publish_key(
            key,
            now + Duration::from_secs(DIRECT_ROOT_REPUBLISH_INTERVAL_SECS - 1)
        ));
    }

    #[test]
    fn direct_root_authorized_peer_loss_does_not_clear_republish_throttle() {
        let mut exchange = DirectRootExchange::default();
        let key = "drive-root:device:main:7:root-hash:root-key:device,remote";
        let now = Instant::now();

        let changes = exchange
            .refresh_known_root_peer_sets(["authorized-a".to_string(), "authorized-b".to_string()]);
        assert!(changes.has_new_publish_peer);
        assert!(exchange.should_publish_candidate_key(
            key,
            DirectRootPublishSource::CachedRelay,
            now
        ));

        let changes = exchange.refresh_known_root_peer_sets(["authorized-a".to_string()]);
        assert_eq!(
            changes,
            DirectRootPeerChanges {
                has_new_publish_peer: false,
            }
        );
        assert!(!exchange.should_publish_candidate_key(
            key,
            DirectRootPublishSource::CachedRelay,
            now + Duration::from_millis(500)
        ));
    }

    #[test]
    fn direct_root_new_authorized_peer_clears_republish_throttle() {
        let mut exchange = DirectRootExchange::default();
        let key = "drive-root:device:main:7:root-hash:root-key:device,remote";
        let now = Instant::now();

        let changes = exchange
            .refresh_known_root_peer_sets(["authorized-a".to_string(), "authorized-b".to_string()]);
        assert!(changes.has_new_publish_peer);
        assert!(exchange.should_publish_candidate_key(
            key,
            DirectRootPublishSource::CachedRelay,
            now
        ));

        let changes = exchange.refresh_known_root_peer_sets([
            "authorized-a".to_string(),
            "authorized-b".to_string(),
            "authorized-c".to_string(),
        ]);
        assert_eq!(
            changes,
            DirectRootPeerChanges {
                has_new_publish_peer: true,
            }
        );
        assert!(exchange.should_publish_candidate_key(
            key,
            DirectRootPublishSource::CachedRelay,
            now + Duration::from_secs(1)
        ));
    }

    #[test]
    fn direct_root_returning_authorized_peer_clears_republish_throttle() {
        let mut exchange = DirectRootExchange::default();
        let key = "drive-root:device:main:7:root-hash:root-key:device,remote";
        let now = Instant::now();

        let changes = exchange
            .refresh_known_root_peer_sets(["authorized-a".to_string(), "authorized-b".to_string()]);
        assert!(changes.has_new_publish_peer);
        assert!(exchange.should_publish_candidate_key(
            key,
            DirectRootPublishSource::CachedRelay,
            now
        ));

        let changes = exchange.refresh_known_root_peer_sets(["authorized-a".to_string()]);
        assert!(!changes.has_new_publish_peer);
        assert!(!exchange.should_publish_candidate_key(
            key,
            DirectRootPublishSource::CachedRelay,
            now + Duration::from_millis(500)
        ));

        let changes = exchange
            .refresh_known_root_peer_sets(["authorized-a".to_string(), "authorized-b".to_string()]);
        assert!(changes.has_new_publish_peer);
        assert!(exchange.should_publish_candidate_key(
            key,
            DirectRootPublishSource::CachedRelay,
            now + Duration::from_secs(1)
        ));
    }

    #[test]
    fn direct_root_metadata_republishes_on_longer_cadence() {
        let mut exchange = DirectRootExchange::default();
        let key = "profile-op:profile:op";
        let now = Instant::now();

        assert!(exchange.should_publish_key(key, now));
        assert!(!exchange.should_publish_key(
            key,
            now + Duration::from_secs(DIRECT_ROOT_REPUBLISH_INTERVAL_SECS)
        ));
        assert!(exchange.should_publish_key(
            key,
            now + Duration::from_secs(DIRECT_ROOT_METADATA_REPUBLISH_INTERVAL_SECS)
        ));
    }

    fn direct_root_app_message(key: &str) -> crate::FipsAppMessage {
        direct_root_app_message_with_event_json(key, "{}")
    }

    fn direct_root_app_hint_message(key: &str) -> crate::FipsAppMessage {
        crate::FipsAppMessage {
            peer_id: "peer".to_string(),
            topic: DIRECT_ROOT_APP_TOPIC.to_string(),
            data: encode_direct_root_hint_frame(key, &format!("{key}:event")).unwrap(),
        }
    }

    fn direct_root_app_message_with_event_json(
        key: &str,
        event_json: &str,
    ) -> crate::FipsAppMessage {
        let frame = DirectRootFrame {
            key: key.to_string(),
            event_id: format!("{key}:event"),
            event_json: event_json.to_string(),
        };
        crate::FipsAppMessage {
            peer_id: "peer".to_string(),
            topic: DIRECT_ROOT_APP_TOPIC.to_string(),
            data: serde_json::to_vec(&frame).unwrap(),
        }
    }

    fn direct_root_app_message_keys(messages: &[crate::FipsAppMessage]) -> Vec<String> {
        messages
            .iter()
            .filter_map(|message| serde_json::from_slice::<DirectRootFrame>(&message.data).ok())
            .map(|frame| frame.key)
            .collect()
    }

    fn direct_root_app_message_event_json(message: &crate::FipsAppMessage) -> String {
        serde_json::from_slice::<DirectRootFrame>(&message.data)
            .unwrap()
            .event_json
    }

    fn sample_root_cid(hash_char: char, key_char: char) -> String {
        format!(
            "{}:{}",
            hash_char.to_string().repeat(64),
            key_char.to_string().repeat(64)
        )
    }
}
