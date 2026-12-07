//! Bounded Drive control records over one reliable TCP/FIPS service.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fips_core::FipsEndpoint;
use fips_core::discovery::local::LocalInstanceCapability;
use fips_tcp::{Config as TcpConfig, ConnectionId, MarkerStatus, SendMarker, State};
use fips_tcp_endpoint::FipsTcpEndpoint;
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio::task::JoinHandle;

use super::FipsSyncError;

mod bootstrap;
use bootstrap::BootstrapBudget;
mod queue;
use queue::{PeerQueue, QueuedRecord};
mod selection;
#[cfg(test)]
use selection::reconnect_backoff_delay_ms;
use selection::{
    PeerReconnectState, STABLE_CONNECTION_RESET_MS, StreamCandidate, compute_poll_delay,
    select_preferred_stream,
};
mod wire;
pub(crate) use wire::encode_record;
use wire::{DecodedRecord, MAX_TOPIC_BYTES, RECORD_ID_BYTES, decode_record, same_logical_record};

pub const DRIVE_CONTROL_CAPABILITY: &str = "iris.drive.control/1";
pub const DRIVE_CONTROL_SERVICE_PORT: u16 = 39_019;
pub const DRIVE_CONTROL_MAX_PAYLOAD_BYTES: usize = 256 * 1024;

const MAX_PEERS: usize = 64;
const MAX_BOOTSTRAP_CONNECTIONS: usize = 8;
const MAX_QUEUED_RECORDS_PER_PEER: usize = 32;
const MAX_QUEUED_BYTES_PER_PEER: usize = 512 * 1024;
const MAX_RECORDS_PER_TURN: usize = 64;
const IO_CHUNK_BYTES: usize = 16 * 1024;
const COMMAND_CAPACITY: usize = 256;
const DELIVERY_CAPACITY: usize = 1024;
const SEEN_RECORD_CAPACITY: usize = 1024;
pub(crate) const CONTROL_POLL_INTERVAL: Duration = Duration::from_millis(250);
pub(crate) const BOOTSTRAP_STREAM_LIFETIME_MS: u64 = 5_000;
const QUEUED_RECORD_LIFETIME_MS: u64 = 60_000;
const RECONNECT_DELAY_MS: u64 = 1_000;
const IDLE_POLL_MAX_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FipsAppMessage {
    pub peer_id: String,
    pub topic: String,
    pub data: Vec<u8>,
}

pub(crate) struct DriveControlRuntime {
    commands: mpsc::Sender<Command>,
    deliveries: broadcast::Sender<FipsAppMessage>,
    presence_changes: watch::Sender<Vec<String>>,
    task: Option<JoinHandle<()>>,
}

impl DriveControlRuntime {
    pub(crate) async fn bind(
        endpoint: Arc<FipsEndpoint>,
        authorized_peers: BTreeSet<String>,
        bootstrap_topics: BTreeSet<&'static str>,
    ) -> Result<Self, FipsSyncError> {
        Self::bind_with_lifetime(
            endpoint,
            authorized_peers,
            bootstrap_topics,
            BOOTSTRAP_STREAM_LIFETIME_MS,
        )
        .await
    }

    pub(crate) async fn bind_with_lifetime(
        endpoint: Arc<FipsEndpoint>,
        authorized_peers: BTreeSet<String>,
        bootstrap_topics: BTreeSet<&'static str>,
        bootstrap_stream_lifetime_ms: u64,
    ) -> Result<Self, FipsSyncError> {
        validate_peer_count(&authorized_peers)?;
        let tcp = FipsTcpEndpoint::bind_with_capability(
            endpoint.clone(),
            LocalInstanceCapability::service(DRIVE_CONTROL_CAPABILITY, DRIVE_CONTROL_SERVICE_PORT),
            TcpConfig {
                receive_buffer: u16::MAX as usize,
                send_buffer: MAX_QUEUED_BYTES_PER_PEER,
                max_connections: MAX_PEERS * 2,
                max_connections_per_peer: 2,
                ..TcpConfig::default()
            },
            unix_millis(),
        )
        .await
        .map_err(|error| FipsSyncError::Endpoint(error.to_string()))?;
        let (commands, command_rx) = mpsc::channel(COMMAND_CAPACITY);
        let (deliveries, _) = broadcast::channel(DELIVERY_CAPACITY);
        let (presence_changes, _) = watch::channel(Vec::new());
        let actor = ControlActor {
            local_npub: endpoint.npub().to_string(),
            tcp,
            authorized_peers,
            bootstrap_topics,
            bootstrap_stream_lifetime_ms,
            connections: HashMap::new(),
            active: BTreeMap::new(),
            inputs: HashMap::new(),
            queues: BTreeMap::new(),
            reconnect: PeerReconnectState::default(),
            seen_records: HashSet::new(),
            seen_record_order: VecDeque::new(),
            deliveries: deliveries.clone(),
            presence_changes: presence_changes.clone(),
        };
        let task = tokio::spawn(actor.run(command_rx));
        Ok(Self {
            commands,
            deliveries,
            presence_changes,
            task: Some(task),
        })
    }

    pub(crate) fn subscribe(&self) -> broadcast::Receiver<FipsAppMessage> {
        self.deliveries.subscribe()
    }

    pub(crate) fn subscribe_presence_changes(&self) -> watch::Receiver<Vec<String>> {
        self.presence_changes.subscribe()
    }

    pub(crate) async fn set_policy(
        &self,
        authorized_peers: BTreeSet<String>,
        bootstrap_topics: BTreeSet<&'static str>,
    ) -> Result<(), FipsSyncError> {
        validate_peer_count(&authorized_peers)?;
        self.request(|reply| Command::SetPolicy {
            authorized_peers,
            bootstrap_topics,
            reply,
        })
        .await
    }

    pub(crate) async fn send(
        &self,
        peer_id: String,
        topic: String,
        data: Vec<u8>,
    ) -> Result<(), FipsSyncError> {
        self.request(|reply| Command::Send {
            peer_id,
            topic,
            data,
            reply,
        })
        .await
    }

    pub(crate) async fn broadcast(
        &self,
        topic: String,
        data: Vec<u8>,
    ) -> Result<usize, FipsSyncError> {
        let (reply, response) = oneshot::channel();
        self.commands
            .send(Command::Broadcast { topic, data, reply })
            .await
            .map_err(|_| closed())?;
        response.await.map_err(|_| closed())?
    }

    pub(crate) async fn connected_peer_ids(&self) -> Result<Vec<String>, FipsSyncError> {
        let (reply, response) = oneshot::channel();
        self.commands
            .send(Command::ConnectedPeers { reply })
            .await
            .map_err(|_| closed())?;
        response.await.map_err(|_| closed())
    }

    pub(crate) async fn shutdown(&mut self) -> Result<(), FipsSyncError> {
        let (reply, response) = oneshot::channel();
        if self
            .commands
            .send(Command::Shutdown { reply })
            .await
            .is_ok()
        {
            let _ = response.await;
        }
        if let Some(task) = self.task.take() {
            task.await
                .map_err(|error| FipsSyncError::Endpoint(error.to_string()))?;
        }
        Ok(())
    }

    async fn request(
        &self,
        command: impl FnOnce(oneshot::Sender<Result<(), FipsSyncError>>) -> Command,
    ) -> Result<(), FipsSyncError> {
        let (reply, response) = oneshot::channel();
        self.commands
            .send(command(reply))
            .await
            .map_err(|_| closed())?;
        response.await.map_err(|_| closed())?
    }
}

impl Drop for DriveControlRuntime {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

enum Command {
    SetPolicy {
        authorized_peers: BTreeSet<String>,
        bootstrap_topics: BTreeSet<&'static str>,
        reply: oneshot::Sender<Result<(), FipsSyncError>>,
    },
    Send {
        peer_id: String,
        topic: String,
        data: Vec<u8>,
        reply: oneshot::Sender<Result<(), FipsSyncError>>,
    },
    Broadcast {
        topic: String,
        data: Vec<u8>,
        reply: oneshot::Sender<Result<usize, FipsSyncError>>,
    },
    ConnectedPeers {
        reply: oneshot::Sender<Vec<String>>,
    },
    Shutdown {
        reply: oneshot::Sender<()>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Direction {
    Inbound,
    Outbound,
}

pub(super) struct TrackedConnection {
    pub(super) peer: String,
    direction: Direction,
    pub(super) opened_at_ms: u64,
    established_at_ms: Option<u64>,
    bootstrap_budget: BootstrapBudget,
}

#[derive(Default)]
struct RecordDecoder {
    bytes: Vec<u8>,
}

struct ControlActor {
    local_npub: String,
    tcp: FipsTcpEndpoint,
    authorized_peers: BTreeSet<String>,
    bootstrap_topics: BTreeSet<&'static str>,
    bootstrap_stream_lifetime_ms: u64,
    connections: HashMap<ConnectionId, TrackedConnection>,
    active: BTreeMap<String, ConnectionId>,
    inputs: HashMap<String, RecordDecoder>,
    queues: BTreeMap<String, PeerQueue>,
    reconnect: PeerReconnectState,
    seen_records: HashSet<(String, [u8; RECORD_ID_BYTES])>,
    seen_record_order: VecDeque<(String, [u8; RECORD_ID_BYTES])>,
    deliveries: broadcast::Sender<FipsAppMessage>,
    presence_changes: watch::Sender<Vec<String>>,
}

impl ControlActor {
    fn next_poll_delay(&self, now_ms: u64) -> Duration {
        compute_poll_delay(
            now_ms,
            self.tcp.next_poll_at(now_ms).is_some(),
            self.bootstrap_stream_lifetime_ms,
            &self.authorized_peers,
            &self.connections,
            &self.active,
            &self.queues,
            &self.reconnect,
        )
    }

    fn has_in_flight_connection(&self, peer_id: &str) -> bool {
        self.connections.iter().any(|(id, connection)| {
            connection.peer == peer_id
                && matches!(
                    self.tcp.state(*id),
                    Some(State::SynSent | State::SynReceived | State::Established)
                )
        })
    }

    async fn run(mut self, mut commands: mpsc::Receiver<Command>) {
        loop {
            let now_ms = unix_millis();
            let poll_delay = self.next_poll_delay(now_ms);
            tokio::select! {
                command = commands.recv() => {
                    let Some(command) = command else { break };
                    if self.handle_command(command, now_ms).await { break; }
                }
                received = self.tcp.receive_report(now_ms) => {
                    if let Err(error) = received {
                        tracing::warn!(%error, "Drive control TCP/FIPS receiver stopped");
                        break;
                    }
                }
                () = tokio::time::sleep(poll_delay) => {
                    let poll_now = unix_millis();
                    if let Err(error) = self.tcp.poll(poll_now).await {
                        tracing::warn!(%error, "Drive control TCP/FIPS poll failed");
                    }
                }
            }
            let turn_now = unix_millis();
            if let Err(error) = self.drive(turn_now).await {
                tracing::warn!(%error, "Drive control TCP/FIPS turn failed");
            }
            self.publish_presence_if_changed();
        }
    }

    async fn handle_command(&mut self, command: Command, now_ms: u64) -> bool {
        match command {
            Command::SetPolicy {
                authorized_peers,
                bootstrap_topics,
                reply,
            } => {
                for added in authorized_peers.difference(&self.authorized_peers) {
                    self.reconnect.reset(added);
                }
                self.authorized_peers = authorized_peers;
                self.bootstrap_topics = bootstrap_topics;
                self.drop_disallowed_queues();
                let result = self.close_disallowed_connections().await;
                let _ = reply.send(result);
            }
            Command::Send {
                peer_id,
                topic,
                data,
                reply,
            } => {
                let result = self.queue(&peer_id, &topic, &data, now_ms);
                let _ = reply.send(result);
            }
            Command::Broadcast { topic, data, reply } => {
                let peers = self.authorized_peers.iter().cloned().collect::<Vec<_>>();
                let mut sent = 0;
                let mut first_error = None;
                for peer in peers {
                    match self.queue(&peer, &topic, &data, now_ms) {
                        Ok(()) => sent += 1,
                        Err(error) if first_error.is_none() => first_error = Some(error),
                        Err(_) => {}
                    }
                }
                let result = if sent == 0 {
                    first_error.map_or(Ok(0), Err)
                } else {
                    Ok(sent)
                };
                let _ = reply.send(result);
            }
            Command::ConnectedPeers { reply } => {
                let _ = reply.send(self.connected_peer_snapshot());
            }
            Command::Shutdown { reply } => {
                let ids = self.connections.keys().copied().collect::<Vec<_>>();
                for id in ids {
                    // A control service shutdown must invalidate the peer's
                    // stream immediately. A graceful half-close can leave the
                    // remote side writing into an acknowledged but unobserved
                    // socket while this actor is already gone.
                    let _ = self.tcp.abort(id).await;
                }
                let _ = self.tcp.poll(now_ms).await;
                let _ = reply.send(());
                return true;
            }
        }
        false
    }

    fn connected_peer_snapshot(&self) -> Vec<String> {
        self.active
            .keys()
            .filter(|peer| self.authorized_peers.contains(*peer))
            .cloned()
            .collect()
    }

    fn publish_presence_if_changed(&self) {
        let next = self.connected_peer_snapshot();
        self.presence_changes.send_if_modified(|current| {
            if *current == next {
                return false;
            }
            current.clone_from(&next);
            true
        });
    }

    fn queue(
        &mut self,
        peer_id: &str,
        topic: &str,
        data: &[u8],
        now_ms: u64,
    ) -> Result<(), FipsSyncError> {
        if !self.authorized_peers.contains(peer_id) && !self.bootstrap_topics.contains(topic) {
            return Err(endpoint_error("Drive control peer/topic is not authorized"));
        }
        self.reconnect
            .resolve_identity(peer_id, &self.authorized_peers)?;
        let record = encode_record(topic, data)?;
        if !self.queues.contains_key(peer_id) && self.queues.len() >= MAX_PEERS {
            return Err(endpoint_error("Drive control queue peer limit reached"));
        }
        let bootstrap = super::CONTROL_BOOTSTRAP_TOPICS.contains(&topic);
        let in_backoff = self.reconnect.is_backing_off(peer_id);
        let queue = self.queues.entry(peer_id.to_string()).or_default();
        if queue
            .records
            .iter()
            .any(|queued| same_logical_record(&queued.bytes, &record))
        {
            if !in_backoff || bootstrap {
                queue.next_attempt_ms = queue.next_attempt_ms.min(now_ms);
            }
            return Ok(());
        }
        if queue.records.len() >= MAX_QUEUED_RECORDS_PER_PEER
            || queue.bytes.saturating_add(record.len()) > MAX_QUEUED_BYTES_PER_PEER
        {
            return Err(endpoint_error("Drive control peer queue is full"));
        }
        queue.push(QueuedRecord {
            bytes: record,
            offset: 0,
            ack_marker: None,
            expires_at_ms: now_ms.saturating_add(QUEUED_RECORD_LIFETIME_MS),
            bootstrap,
        });
        if !in_backoff || bootstrap {
            queue.next_attempt_ms = queue.next_attempt_ms.min(now_ms);
            self.reconnect.reset(peer_id);
        }
        Ok(())
    }

    async fn ensure_connection(&mut self, peer_id: &str, now_ms: u64) -> Result<(), FipsSyncError> {
        if self.has_in_flight_connection(peer_id) {
            return Ok(());
        }
        let peer = self
            .reconnect
            .resolve_identity(peer_id, &self.authorized_peers)?;
        let id = self
            .tcp
            .connect(peer, now_ms)
            .await
            .map_err(|error| endpoint_error(error.to_string()))?;
        self.connections.insert(
            id,
            TrackedConnection {
                peer: peer_id.to_string(),
                direction: Direction::Outbound,
                opened_at_ms: now_ms,
                established_at_ms: None,
                bootstrap_budget: BootstrapBudget::default(),
            },
        );
        Ok(())
    }

    async fn drive(&mut self, now_ms: u64) -> Result<(), FipsSyncError> {
        self.accept(now_ms).await?;
        self.select_streams(now_ms).await?;
        self.expire_bootstrap_connections(now_ms).await?;
        self.expire_queues(now_ms);
        self.connect_authorized(now_ms).await;
        self.reconnect_queued(now_ms).await;
        self.read(now_ms).await?;
        self.flush(now_ms).await?;
        Ok(())
    }

    async fn reconnect_queued(&mut self, now_ms: u64) {
        let peers = self
            .queues
            .iter()
            .filter(|(peer, queue)| {
                !self.active.contains_key(*peer) && now_ms >= queue.next_attempt_ms
            })
            .map(|(peer, _)| peer.clone())
            .collect::<Vec<_>>();
        for peer in peers {
            if self.has_in_flight_connection(&peer) {
                continue;
            }
            if let Err(error) = self.ensure_connection(&peer, now_ms).await {
                tracing::debug!(%peer, %error, "Drive control reconnect deferred");
                let delay_ms = self.reconnect.record_attempt(&peer, now_ms);
                if let Some(queue) = self.queues.get_mut(&peer) {
                    queue.next_attempt_ms = now_ms.saturating_add(delay_ms);
                }
            }
        }
    }

    async fn connect_authorized(&mut self, now_ms: u64) {
        self.reconnect.retain_authorized(&self.authorized_peers);
        let peers = self
            .authorized_peers
            .iter()
            .filter(|peer| {
                !self.active.contains_key(*peer) && now_ms >= self.reconnect.next_attempt_ms(peer)
            })
            .cloned()
            .collect::<Vec<_>>();
        for peer in peers {
            if self.has_in_flight_connection(&peer) {
                continue;
            }
            if let Err(error) = self.ensure_connection(&peer, now_ms).await {
                tracing::debug!(%peer, %error, "Drive control presence connection deferred");
                let delay_ms = self.reconnect.record_attempt(&peer, now_ms);
                if let Some(queue) = self.queues.get_mut(&peer) {
                    queue.next_attempt_ms =
                        queue.next_attempt_ms.max(now_ms.saturating_add(delay_ms));
                }
            }
        }
    }

    async fn accept(&mut self, now_ms: u64) -> Result<(), FipsSyncError> {
        while let Some(id) = self.tcp.accept() {
            let Some(peer) = self.tcp.peer(id).map(|peer| peer.npub()) else {
                self.tcp
                    .abort(id)
                    .await
                    .map_err(|error| endpoint_error(error.to_string()))?;
                continue;
            };
            let is_authorized = self.authorized_peers.contains(&peer);
            let bootstrap_connections = self
                .connections
                .values()
                .filter(|connection| !self.authorized_peers.contains(&connection.peer))
                .count();
            if !is_authorized
                && (self.bootstrap_topics.is_empty()
                    || bootstrap_connections >= MAX_BOOTSTRAP_CONNECTIONS)
            {
                self.tcp
                    .abort(id)
                    .await
                    .map_err(|error| endpoint_error(error.to_string()))?;
                continue;
            }
            let distinct = self
                .connections
                .values()
                .map(|connection| connection.peer.as_str())
                .collect::<BTreeSet<_>>();
            if !distinct.contains(peer.as_str()) && distinct.len() >= MAX_PEERS {
                self.tcp
                    .abort(id)
                    .await
                    .map_err(|error| endpoint_error(error.to_string()))?;
                continue;
            }
            self.connections.entry(id).or_insert(TrackedConnection {
                peer,
                direction: Direction::Inbound,
                opened_at_ms: now_ms,
                established_at_ms: None,
                bootstrap_budget: BootstrapBudget::default(),
            });
        }
        Ok(())
    }

    async fn select_streams(&mut self, now_ms: u64) -> Result<(), FipsSyncError> {
        let had_connections = self
            .connections
            .values()
            .map(|connection| connection.peer.clone())
            .collect::<BTreeSet<_>>();
        self.connections
            .retain(|id, _| self.tcp.state(*id).is_some());
        let still_connected = self
            .connections
            .values()
            .map(|connection| connection.peer.as_str())
            .collect::<BTreeSet<_>>();
        let failed_or_dropped = had_connections
            .into_iter()
            .filter(|peer| !still_connected.contains(peer.as_str()))
            .collect::<Vec<_>>();
        let mut candidates = BTreeMap::<String, Vec<StreamCandidate>>::new();
        for (&id, connection) in &mut self.connections {
            if matches!(
                self.tcp.state(id),
                Some(State::Established | State::CloseWait)
            ) {
                let established_at_ms = *connection.established_at_ms.get_or_insert(now_ms);
                candidates
                    .entry(connection.peer.clone())
                    .or_default()
                    .push(StreamCandidate {
                        id,
                        direction: connection.direction,
                        established_at_ms,
                    });
            }
        }
        let mut next = BTreeMap::new();
        let mut extras = Vec::new();
        for (peer, streams) in candidates {
            let (selected, peer_extras) = select_preferred_stream(&self.local_npub, &peer, streams);
            next.insert(peer, selected);
            extras.extend(peer_extras);
        }
        for id in extras {
            self.tcp
                .abort(id)
                .await
                .map_err(|error| endpoint_error(error.to_string()))?;
            self.connections.remove(&id);
        }
        let changed = self
            .active
            .keys()
            .chain(next.keys())
            .filter(|peer| self.active.get(*peer) != next.get(*peer))
            .cloned()
            .collect::<BTreeSet<_>>();
        self.active = next;
        let stable_peers = self
            .active
            .iter()
            .filter(|(_, id)| {
                self.connections.get(*id).is_some_and(|connection| {
                    connection
                        .established_at_ms
                        .is_some_and(|at| now_ms.saturating_sub(at) >= STABLE_CONNECTION_RESET_MS)
                })
            })
            .map(|(peer, _)| peer.clone())
            .collect::<Vec<_>>();
        for peer in stable_peers {
            self.reconnect.reset(&peer);
        }
        for peer in failed_or_dropped {
            let delay_ms = self.reconnect.record_attempt(&peer, now_ms);
            if let Some(queue) = self.queues.get_mut(&peer)
                && !queue.restart_stream
            {
                queue.next_attempt_ms = queue.next_attempt_ms.max(now_ms.saturating_add(delay_ms));
            }
        }
        for peer in changed {
            self.inputs.remove(&peer);
            self.rewind_queue(&peer);
        }
        Ok(())
    }

    async fn read(&mut self, now_ms: u64) -> Result<(), FipsSyncError> {
        // Binding starts the actor before its owner can obtain a receiver.
        // Leave bytes in the bounded TCP receive buffers until at least one
        // subscriber exists so messages arriving during startup/restart are
        // never acknowledged and then discarded by an empty broadcast.
        if self.deliveries.receiver_count() == 0 {
            return Ok(());
        }
        let streams = self
            .active
            .iter()
            .map(|(peer, id)| (peer.clone(), *id))
            .collect::<Vec<_>>();
        for (peer, id) in streams {
            let mut drained_closed_stream = false;
            for _ in 0..MAX_RECORDS_PER_TURN {
                let decoded = match self.decode_next(&peer) {
                    Ok(decoded) => decoded,
                    Err(error) => {
                        self.tcp
                            .abort(id)
                            .await
                            .map_err(|error| endpoint_error(error.to_string()))?;
                        self.inputs.remove(&peer);
                        tracing::debug!(%peer, %error, "rejected malformed Drive control record");
                        break;
                    }
                };
                if let Some(record) = decoded {
                    let authorized = self.authorized_peers.contains(&peer);
                    let admitted = authorized
                        || (self.bootstrap_topics.contains(record.topic.as_str())
                            && self.connections.get_mut(&id).is_some_and(|connection| {
                                connection.bootstrap_budget.admit(&record)
                            }));
                    if !admitted {
                        self.abort_connection(id, &peer).await?;
                        break;
                    }
                    self.reconnect.reset(&peer);
                    if self.mark_record_seen(&peer, record.id) {
                        let _ = self.deliveries.send(FipsAppMessage {
                            peer_id: peer.clone(),
                            topic: record.topic,
                            data: record.data,
                        });
                    }
                    // Keep the bounded bootstrap exchange open: an immediate
                    // reset invalidates the sender's ACK marker and replays the
                    // receipt forever, starving the roster queued behind it.
                    continue;
                }
                let bytes = self
                    .tcp
                    .read(id, IO_CHUNK_BYTES, now_ms)
                    .await
                    .map_err(|error| endpoint_error(error.to_string()))?;
                if bytes.is_empty() {
                    drained_closed_stream = self.tcp.state(id) == Some(State::CloseWait);
                    break;
                }
                let input = self.inputs.entry(peer.clone()).or_default();
                if input.bytes.len().saturating_add(bytes.len())
                    > DRIVE_CONTROL_MAX_PAYLOAD_BYTES + MAX_TOPIC_BYTES + 32
                {
                    self.tcp
                        .abort(id)
                        .await
                        .map_err(|error| endpoint_error(error.to_string()))?;
                    self.inputs.remove(&peer);
                    break;
                }
                input.bytes.extend_from_slice(&bytes);
            }
            if drained_closed_stream {
                self.abort_connection(id, &peer).await?;
            }
        }
        Ok(())
    }

    fn decode_next(&mut self, peer: &str) -> Result<Option<DecodedRecord>, FipsSyncError> {
        let Some(input) = self.inputs.get_mut(peer) else {
            return Ok(None);
        };
        decode_record(&mut input.bytes)
    }

    async fn flush(&mut self, now_ms: u64) -> Result<(), FipsSyncError> {
        let streams = self
            .active
            .iter()
            .map(|(peer, id)| (peer.clone(), *id))
            .collect::<Vec<_>>();
        for (peer, id) in streams {
            // Bootstrap records must overtake queued roots while the remote
            // peer is awaiting approval. Restart before writing a new header
            // if an ordinary record was already partially sent.
            if self
                .queues
                .get(&peer)
                .is_some_and(|queue| queue.restart_stream)
            {
                self.abort_connection(id, &peer).await?;
                self.reconnect.reset(&peer);
                if let Some(queue) = self.queues.get_mut(&peer) {
                    queue.next_attempt_ms = now_ms;
                }
                continue;
            }
            loop {
                let ack_status = self
                    .queues
                    .get(&peer)
                    .and_then(|queue| queue.records.front())
                    .filter(|record| record.offset == record.bytes.len())
                    .and_then(|record| record.ack_marker.as_ref())
                    .map(|marker| self.tcp.marker_status(marker));
                match ack_status {
                    Some(MarkerStatus::Acked) => {
                        self.pop_front_record(&peer);
                        self.reconnect.reset(&peer);
                        continue;
                    }
                    Some(MarkerStatus::Pending) => break,
                    Some(MarkerStatus::ConnectionGone) => self.rewind_queue(&peer),
                    None => {}
                }

                let Some(bytes) = self.queues.get(&peer).and_then(|queue| {
                    queue.records.front().map(|record| {
                        let end = record
                            .offset
                            .saturating_add(IO_CHUNK_BYTES)
                            .min(record.bytes.len());
                        record.bytes[record.offset..end].to_vec()
                    })
                }) else {
                    break;
                };
                let (accepted, marker) = self
                    .tcp
                    .write_with_marker(id, &bytes, now_ms)
                    .await
                    .map_err(|error| endpoint_error(error.to_string()))?;
                if accepted == 0 {
                    break;
                }
                let queue = self
                    .queues
                    .get_mut(&peer)
                    .expect("Drive control queue exists");
                let record = queue
                    .records
                    .front_mut()
                    .expect("Drive control record exists");
                record.offset += accepted;
                if record.offset == record.bytes.len() {
                    record.ack_marker = Some(marker);
                }
            }
            if self
                .queues
                .get(&peer)
                .is_some_and(|queue| queue.records.is_empty())
            {
                self.queues.remove(&peer);
            }
        }
        Ok(())
    }

    fn drop_disallowed_queues(&mut self) {
        self.queues
            .retain(|peer, _| self.authorized_peers.contains(peer));
    }

    async fn close_disallowed_connections(&mut self) -> Result<(), FipsSyncError> {
        let disallowed = self
            .connections
            .iter()
            .filter(|(_, connection)| !self.authorized_peers.contains(&connection.peer))
            .map(|(id, connection)| (*id, connection.peer.clone()))
            .collect::<Vec<_>>();
        for (id, peer) in disallowed {
            self.abort_connection(id, &peer).await?;
        }
        Ok(())
    }

    async fn expire_bootstrap_connections(&mut self, now_ms: u64) -> Result<(), FipsSyncError> {
        let expired = self
            .connections
            .iter()
            .filter(|(_, connection)| {
                !self.authorized_peers.contains(&connection.peer)
                    && now_ms.saturating_sub(connection.opened_at_ms)
                        >= self.bootstrap_stream_lifetime_ms
            })
            .map(|(id, connection)| (*id, connection.peer.clone()))
            .collect::<Vec<_>>();
        for (id, peer) in expired {
            self.abort_connection(id, &peer).await?;
            if let Some(queue) = self.queues.get_mut(&peer) {
                queue.next_attempt_ms = now_ms.saturating_add(RECONNECT_DELAY_MS);
            }
        }
        Ok(())
    }

    async fn abort_connection(
        &mut self,
        id: ConnectionId,
        peer: &str,
    ) -> Result<(), FipsSyncError> {
        if self.tcp.state(id).is_some() {
            self.tcp
                .abort(id)
                .await
                .map_err(|error| endpoint_error(error.to_string()))?;
        }
        self.connections.remove(&id);
        if self.active.get(peer) == Some(&id) {
            self.active.remove(peer);
            self.inputs.remove(peer);
            self.rewind_queue(peer);
        }
        Ok(())
    }

    fn expire_queues(&mut self, now_ms: u64) {
        self.queues.retain(|_, queue| {
            queue.expire_unstarted(now_ms);
            !queue.records.is_empty()
        });
    }

    fn rewind_queue(&mut self, peer: &str) {
        if let Some(queue) = self.queues.get_mut(peer) {
            queue.rewind_after_stream_change();
        }
    }

    fn pop_front_record(&mut self, peer: &str) {
        let Some(queue) = self.queues.get_mut(peer) else {
            return;
        };
        queue.pop_front();
    }

    fn mark_record_seen(&mut self, peer: &str, id: [u8; RECORD_ID_BYTES]) -> bool {
        let key = (peer.to_string(), id);
        if !self.seen_records.insert(key.clone()) {
            return false;
        }
        self.seen_record_order.push_back(key);
        while self.seen_record_order.len() > SEEN_RECORD_CAPACITY {
            if let Some(expired) = self.seen_record_order.pop_front() {
                self.seen_records.remove(&expired);
            }
        }
        true
    }
}

fn unix_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

fn closed() -> FipsSyncError {
    endpoint_error("Drive control runtime is closed")
}

fn validate_peer_count(peers: &BTreeSet<String>) -> Result<(), FipsSyncError> {
    if peers.len() > MAX_PEERS {
        return Err(endpoint_error(
            "Drive control authorized peer limit reached",
        ));
    }
    Ok(())
}

fn endpoint_error(error: impl Into<String>) -> FipsSyncError {
    FipsSyncError::Endpoint(error.into())
}

#[cfg(test)]
#[path = "control_runtime/tests.rs"]
mod tests;
