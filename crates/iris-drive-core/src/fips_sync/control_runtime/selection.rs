use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Duration;

use fips_core::PeerIdentity;
use fips_tcp::ConnectionId;

use super::{
    CONTROL_POLL_INTERVAL, Direction, FipsSyncError, IDLE_POLL_MAX_INTERVAL, MAX_PEERS, PeerQueue,
    TrackedConnection,
};

/// Streams established within this window of each other are treated as a
/// simultaneous open and resolved symmetrically by `local_npub < peer`.
/// An established stream older than this when a brand-new stream arrives from
/// the same authenticated peer is a stale half-open zombie (e.g. after the
/// remote app restarted without delivering RST) and is replaced.
pub(super) const SIMULTANEOUS_OPEN_WINDOW_MS: u64 = 2_000;

/// Only clear exponential reconnect backoff after a stream stays established
/// for this long (or delivers/acknowledges a record), so immediate remote RSTs
/// cannot reset backoff to zero and spin at RTT speed.
pub(super) const STABLE_CONNECTION_RESET_MS: u64 = 5_000;

const RECONNECT_BACKOFF_MS: &[u64] = &[250, 1_000, 2_000, 5_000, 15_000, 30_000];

pub(super) fn reconnect_backoff_delay_ms(attempts: u32) -> u64 {
    let idx = usize::try_from(attempts)
        .unwrap_or(usize::MAX)
        .min(RECONNECT_BACKOFF_MS.len().saturating_sub(1));
    RECONNECT_BACKOFF_MS[idx]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct StreamCandidate {
    pub(super) id: ConnectionId,
    pub(super) direction: Direction,
    pub(super) established_at_ms: u64,
}

pub(super) fn select_preferred_stream(
    local_npub: &str,
    peer: &str,
    mut streams: Vec<StreamCandidate>,
) -> (ConnectionId, Vec<ConnectionId>) {
    let newest_established_ms = streams
        .iter()
        .map(|stream| stream.established_at_ms)
        .max()
        .unwrap_or_default();
    let prefer_outbound = local_npub < peer;
    streams.sort_by_key(|stream| {
        let is_fresh = newest_established_ms.saturating_sub(stream.established_at_ms)
            <= SIMULTANEOUS_OPEN_WINDOW_MS;
        let preferred_direction = (stream.direction == Direction::Outbound) == prefer_outbound;
        (!is_fresh, !preferred_direction, Reverse(stream.id.get()))
    });
    let selected = streams.remove(0).id;
    let extras = streams.into_iter().map(|stream| stream.id).collect();
    (selected, extras)
}

#[derive(Default)]
pub(super) struct PeerReconnectState {
    next_attempt_ms: BTreeMap<String, u64>,
    attempts: BTreeMap<String, u32>,
    identities: HashMap<String, PeerIdentity>,
}

impl PeerReconnectState {
    pub(super) fn resolve_identity(
        &mut self,
        peer_id: &str,
        authorized_peers: &BTreeSet<String>,
    ) -> Result<PeerIdentity, FipsSyncError> {
        if let Some(identity) = self.identities.get(peer_id) {
            return Ok(*identity);
        }
        let identity = PeerIdentity::from_npub(peer_id)
            .map_err(|error| FipsSyncError::Identity(error.to_string()))?;
        if self.identities.len() >= MAX_PEERS * 2 {
            self.identities
                .retain(|peer, _| authorized_peers.contains(peer));
        }
        self.identities.insert(peer_id.to_owned(), identity);
        Ok(identity)
    }

    pub(super) fn is_backing_off(&self, peer: &str) -> bool {
        self.attempts.contains_key(peer)
    }

    pub(super) fn next_attempt_ms(&self, peer: &str) -> u64 {
        self.next_attempt_ms.get(peer).copied().unwrap_or_default()
    }

    pub(super) fn next_attempt_or(&self, peer: &str, default_ms: u64) -> u64 {
        self.next_attempt_ms
            .get(peer)
            .copied()
            .unwrap_or(default_ms)
    }

    pub(super) fn reset(&mut self, peer: &str) {
        self.attempts.remove(peer);
        self.next_attempt_ms.remove(peer);
    }

    pub(super) fn retain_authorized(&mut self, authorized_peers: &BTreeSet<String>) {
        self.next_attempt_ms
            .retain(|peer, _| authorized_peers.contains(peer));
        self.attempts
            .retain(|peer, _| authorized_peers.contains(peer));
    }

    pub(super) fn record_attempt(&mut self, peer: &str, now_ms: u64) -> u64 {
        let attempts = self.attempts.entry(peer.to_owned()).or_insert(0);
        let delay_ms = reconnect_backoff_delay_ms(*attempts);
        *attempts = attempts.saturating_add(1);
        self.next_attempt_ms
            .insert(peer.to_owned(), now_ms.saturating_add(delay_ms));
        delay_ms
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn compute_poll_delay(
    now_ms: u64,
    has_tcp_timer: bool,
    bootstrap_stream_lifetime_ms: u64,
    authorized_peers: &BTreeSet<String>,
    connections: &HashMap<ConnectionId, TrackedConnection>,
    active: &BTreeMap<String, ConnectionId>,
    queues: &BTreeMap<String, PeerQueue>,
    reconnect: &PeerReconnectState,
) -> Duration {
    if has_tcp_timer {
        return CONTROL_POLL_INTERVAL;
    }
    let mut earliest_ms: Option<u64> = None;
    let mut consider = |deadline_ms: u64| {
        earliest_ms = Some(earliest_ms.map_or(deadline_ms, |cur| cur.min(deadline_ms)));
    };
    for connection in connections.values() {
        if !authorized_peers.contains(&connection.peer) {
            consider(
                connection
                    .opened_at_ms
                    .saturating_add(bootstrap_stream_lifetime_ms),
            );
        }
    }
    for (peer, queue) in queues {
        if !active.contains_key(peer) {
            consider(queue.next_attempt_ms);
        }
        if let Some(front) = queue.records.front()
            && front.offset == 0
        {
            consider(front.expires_at_ms);
        }
    }
    for peer in authorized_peers {
        if !active.contains_key(peer) {
            consider(reconnect.next_attempt_or(peer, now_ms));
        }
    }
    match earliest_ms {
        Some(deadline_ms) => Duration::from_millis(deadline_ms.saturating_sub(now_ms))
            .max(CONTROL_POLL_INTERVAL)
            .min(IDLE_POLL_MAX_INTERVAL),
        None => IDLE_POLL_MAX_INTERVAL,
    }
}
