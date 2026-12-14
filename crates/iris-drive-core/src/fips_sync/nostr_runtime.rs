//! Verified Nostr events over the shared FIPS pubsub adapter.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

use fips_core::discovery::nostr::{ADVERT_IDENTIFIER, ADVERT_KIND};
use fips_core::{FipsEndpoint, PeerIdentity};
use nostr_pubsub::{
    EventBus, EventRetentionPolicy, EventSource, FileEventBus, Filter, VerifiedEvent,
};
use nostr_pubsub_fips::{
    FIPS_NOSTR_PUBSUB_DEFAULT_MAX_HOPS, FIPS_NOSTR_PUBSUB_MAX_FRAME_BYTES, FipsPubsubClient,
    FipsPubsubClientOptions, FipsPubsubPolicyOptions,
};
use nostr_sdk::Event;
use tokio::sync::{Mutex, mpsc, watch};
use tokio::task::JoinHandle;

use super::replay_store::{DriveReplaySource, ReleaseHeads};
use super::{FipsBlockSync, FipsSyncError};

const DELIVERY_CAPACITY: usize = 256;
const SUBSCRIPTION_RETRY_INITIAL: Duration = Duration::from_millis(500);
const SUBSCRIPTION_RETRY_MAX: Duration = Duration::from_secs(30);
const RECENT_EVENT_IDS: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SubscriptionRetryBackoff {
    next_delay: Duration,
}

impl SubscriptionRetryBackoff {
    const fn new() -> Self {
        Self {
            next_delay: SUBSCRIPTION_RETRY_INITIAL,
        }
    }

    fn next_delay(&mut self) -> Duration {
        let delay = self.next_delay;
        self.next_delay = self
            .next_delay
            .saturating_mul(2)
            .min(SUBSCRIPTION_RETRY_MAX);
        delay
    }

    const fn reset(&mut self) {
        self.next_delay = SUBSCRIPTION_RETRY_INITIAL;
    }

    fn reset_if_healthy(&mut self, open_duration: Duration) {
        if open_duration >= SUBSCRIPTION_RETRY_MAX {
            self.reset();
        }
    }
}
/// The account's device roster (7368) and Drive's roots, notes and device
/// reports (30078). The account's devices exchange them over the FIPS feed,
/// as the web devices do, so they keep syncing when relays do not answer.
pub const DRIVE_FEED_KINDS: [u16; 2] = [7368, 30078];

#[must_use]
pub fn is_drive_feed_event(event: &Event) -> bool {
    DRIVE_FEED_KINDS.contains(&event.kind.as_u16())
}

fn drive_feed_filter() -> Filter {
    Filter::new().kinds(DRIVE_FEED_KINDS.map(nostr_sdk::Kind::Custom))
}

#[derive(Debug, Clone)]
pub struct FipsNostrPubsubEvent {
    pub origin_peer_id: String,
    pub event: Event,
}

type DrivePubsubRegistry = HashMap<PathBuf, Weak<FipsPubsubClient>>;
static DRIVE_PUBSUB_CLIENTS: OnceLock<std::sync::Mutex<DrivePubsubRegistry>> = OnceLock::new();

fn canonical_registry_dir(config_dir: &Path) -> PathBuf {
    std::fs::canonicalize(config_dir).unwrap_or_else(|_| config_dir.to_path_buf())
}

pub(crate) fn register_fips_pubsub_client(config_dir: &Path, client: &Arc<FipsPubsubClient>) {
    let key = canonical_registry_dir(config_dir);
    let mut clients = DRIVE_PUBSUB_CLIENTS
        .get_or_init(std::sync::Mutex::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    clients.retain(|_, entry| entry.strong_count() > 0);
    clients.insert(key, Arc::downgrade(client));
}

pub(crate) fn registered_fips_pubsub_client(config_dir: &Path) -> Option<Arc<FipsPubsubClient>> {
    let key = canonical_registry_dir(config_dir);
    let mut clients = DRIVE_PUBSUB_CLIENTS
        .get()?
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    clients.retain(|_, entry| entry.strong_count() > 0);
    clients.get(&key).and_then(Weak::upgrade)
}

fn unregister_fips_pubsub_client(config_dir: &Path, client: &Arc<FipsPubsubClient>) {
    let Some(registry) = DRIVE_PUBSUB_CLIENTS.get() else {
        return;
    };
    let key = canonical_registry_dir(config_dir);
    let mut clients = registry
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if clients
        .get(&key)
        .and_then(Weak::upgrade)
        .is_some_and(|existing| Arc::ptr_eq(&existing, client))
    {
        clients.remove(&key);
    }
    clients.retain(|_, entry| entry.strong_count() > 0);
}

pub(super) struct DriveNostrPubsubRuntime {
    client: Option<Arc<FipsPubsubClient>>,
    registered_config_dir: std::sync::Mutex<Option<PathBuf>>,
    announcement_store: Option<Arc<FileEventBus>>,
    release_heads: Option<Arc<ReleaseHeads>>,
    update_routes: Arc<crate::updater::pubsub::UpdateRoutes>,
    pub(super) received: Mutex<mpsc::Receiver<FipsNostrPubsubEvent>>,
    receiver_task: Option<JoinHandle<()>>,
    feed_peers: watch::Sender<Vec<PeerIdentity>>,
    feed_task: Option<JoinHandle<()>>,
}

impl<L: hashtree_core::Store + Send + Sync + 'static> FipsBlockSync<L> {
    #[must_use]
    pub fn nostr_pubsub_client(&self) -> Option<Arc<FipsPubsubClient>> {
        self.nostr_runtime
            .as_ref()
            .and_then(|runtime| runtime.client.clone())
    }

    /// Authorized peers plus, while awaiting approval, the explicit admin peer
    /// this install requested approval from. Unapproved inbound requesters are
    /// never admitted to the private Drive feed.
    #[must_use]
    pub fn drive_feed_peer_identities(&self) -> Vec<PeerIdentity> {
        self.peer_config_refresh
            .applied()
            .as_ref()
            .map_or_else(Default::default, |snapshot| {
                snapshot.drive_feed_peer_identities()
            })
    }

    #[cfg(test)]
    pub(crate) fn register_drive_pubsub_client(&self, config_dir: &Path) {
        if let Some(runtime) = self.nostr_runtime.as_ref() {
            runtime.register_drive_pubsub(config_dir);
        }
    }
    pub async fn publish_nostr_event(
        &self,
        event: nostr_sdk::Event,
    ) -> Result<usize, FipsSyncError> {
        let Some(runtime) = self.nostr_runtime.as_ref() else {
            return Ok(0);
        };
        runtime.publish(event).await
    }

    pub async fn drain_nostr_pubsub_events(&self) -> Vec<FipsNostrPubsubEvent> {
        let Some(runtime) = self.nostr_runtime.as_ref() else {
            return Vec::new();
        };
        let mut receiver = runtime.received.lock().await;
        std::iter::from_fn(|| receiver.try_recv().ok())
            .take(64)
            .collect()
    }

    /// Pass this device's Drive events into the FIPS feed, then admit the
    /// account's other devices to it. Negentropy then sends each side only the
    /// events it lacks, and later events follow live.
    pub async fn admit_drive_feed_peers(&self, peers: Vec<PeerIdentity>, events: Vec<Event>) {
        if let Some(runtime) = self.nostr_runtime.as_ref() {
            runtime.admit_drive_feed_peers(peers, events).await;
        }
    }

    pub async fn recv_nostr_pubsub_event(&self) -> FipsNostrPubsubEvent {
        recv_optional_nostr_pubsub_event(
            self.nostr_runtime.as_ref().map(|runtime| &runtime.received),
        )
        .await
    }

    pub fn mesh_peer_limit(&self) -> Option<usize> {
        self.nostr_runtime
            .as_ref()
            .and_then(DriveNostrPubsubRuntime::max_connected_peers)
    }

    pub fn mesh_peer_count(&self) -> usize {
        let Some(runtime) = self.nostr_runtime.as_ref() else {
            return 0;
        };
        runtime.connected_peer_count()
    }
}

impl DriveNostrPubsubRuntime {
    pub(super) async fn bind(
        endpoint: Arc<FipsEndpoint>,
        routed_peers: Vec<PeerIdentity>,
        trusted_raters: Vec<String>,
        device_directory: Option<&Path>,
        filters: Vec<Filter>,
    ) -> Result<Self, FipsSyncError> {
        #[cfg(feature = "stack-fixture")]
        let max_connected_peers = std::env::var("IRIS_STACK_FIXTURE_PUBSUB_MAX_PEERS")
            .map_or(64, |value| value.parse().unwrap_or(0));
        #[cfg(not(feature = "stack-fixture"))]
        let max_connected_peers = 64;
        let mut reputation = FipsPubsubPolicyOptions::default();
        reputation.reputation.trusted_raters = trusted_raters.into_iter().collect();
        let announcement_store = match device_directory {
            Some(directory) => Some(open_announcement_store(directory, &endpoint).await?),
            None => None,
        };
        let release_heads = ReleaseHeads::for_subscriptions(&filters).map(Arc::new);
        let client = Arc::new(
            FipsPubsubClient::start_with_reputation(
                endpoint.clone(),
                FipsPubsubClientOptions {
                    query_timeout: Duration::from_millis(500),
                    max_frame_bytes: FIPS_NOSTR_PUBSUB_MAX_FRAME_BYTES,
                    max_connected_peers,
                    fanout: nostr_pubsub::DEFAULT_INV_WANT_FANOUT.min(max_connected_peers),
                    max_active_subscriptions: 4,
                    max_filters_per_subscription: 4,
                    max_replay_events: 32,
                    receive_batch_size: 64,
                    max_hops: FIPS_NOSTR_PUBSUB_DEFAULT_MAX_HOPS,
                    routed_peers: bounded_routed_peers(routed_peers, max_connected_peers),
                    ..FipsPubsubClientOptions::default()
                },
                reputation,
            )
            .await
            .map_err(|error| endpoint_error(error.to_string()))?,
        );
        let stores = match &announcement_store {
            Some(store) => {
                client
                    .set_peer_announcement_store(Some(store.clone()))
                    .await
            }
            None => Ok(()),
        }
        .and_then(|()| {
            if announcement_store.is_none() && release_heads.is_none() {
                return Ok(());
            }
            // Peers asking for history get it from these stores once the
            // bounded live cache no longer holds it.
            client.set_replay_source(Some(Arc::new(DriveReplaySource {
                announcements: announcement_store.clone(),
                release_heads: release_heads.clone(),
            })))
        });
        if let Err(error) = stores {
            client.shutdown_shared().await;
            if let Some(store) = &announcement_store {
                store.close().await;
            }
            return Err(endpoint_error(error.to_string()));
        }
        let update_routes = crate::updater::pubsub::UpdateRoutes::new(&client);
        // The daemon and mobile runtime each use one consumer. A burst of replayed
        // heads must wait for that consumer instead of evicting older deliveries.
        let (deliveries, received) = mpsc::channel(DELIVERY_CAPACITY);
        let task_deliveries = deliveries.clone();
        let task_client = client.clone();
        let task_announcement_store = announcement_store.clone();
        let receiver_task = tokio::spawn(async move {
            let mut recent_order = VecDeque::new();
            let mut recent_ids = HashSet::new();
            let mut retry_backoff = SubscriptionRetryBackoff::new();
            loop {
                if task_deliveries.is_closed() {
                    return;
                }
                // The adapter replays this subscription when peers arrive or
                // reconnect. Keep queued deliveries and dedup across link churn.
                let Ok(mut subscription) = task_client.subscribe(filters.clone()).await else {
                    tokio::time::sleep(retry_backoff.next_delay()).await;
                    continue;
                };
                let subscribed_at = tokio::time::Instant::now();
                while let Some(delivery) = subscription.recv().await {
                    retry_backoff.reset();
                    if delivery.event.as_event().kind == nostr_sdk::Kind::Custom(ADVERT_KIND)
                        && let Err(error) = observe_announcement(
                            &endpoint,
                            task_announcement_store.as_deref(),
                            &delivery,
                        )
                        .await
                    {
                        tracing::warn!(%error, "processing Drive peer announcement");
                    }
                    let event = delivery.event.into_event();
                    let event_id = event.id.to_string();
                    if !recent_ids.insert(event_id.clone()) {
                        continue;
                    }
                    recent_order.push_back(event_id);
                    while recent_order.len() > RECENT_EVENT_IDS {
                        if let Some(expired) = recent_order.pop_front() {
                            recent_ids.remove(&expired);
                        }
                    }
                    if task_deliveries
                        .send(FipsNostrPubsubEvent {
                            origin_peer_id: delivery.source.id.0,
                            event,
                        })
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
                retry_backoff.reset_if_healthy(subscribed_at.elapsed());
                if task_deliveries.is_closed() {
                    return;
                }
                tokio::time::sleep(retry_backoff.next_delay()).await;
            }
        });
        // The feed is open before any Drive event is passed into it, so its
        // window holds them when a device is admitted.
        let feed = match client
            .subscribe_feed(drive_feed_filter(), Some(Vec::new()))
            .await
        {
            Ok(feed) => feed,
            Err(error) => {
                receiver_task.abort();
                client.shutdown_shared().await;
                if let Some(store) = &announcement_store {
                    store.close().await;
                }
                return Err(endpoint_error(error.to_string()));
            }
        };
        let (feed_peers, feed_peers_rx) = watch::channel(Vec::new());
        let feed_task = tokio::spawn(run_drive_feed(
            client.clone(),
            feed,
            deliveries,
            feed_peers_rx,
        ));
        Ok(Self {
            client: Some(client),
            registered_config_dir: std::sync::Mutex::new(None),
            announcement_store,
            release_heads,
            update_routes,
            received: Mutex::new(received),
            receiver_task: Some(receiver_task),
            feed_peers,
            feed_task: Some(feed_task),
        })
    }

    #[cfg(any(feature = "stack-fixture", test))]
    pub(super) fn stack_fixture_client(&self) -> Option<&FipsPubsubClient> {
        self.client.as_deref()
    }

    pub(super) fn register_drive_pubsub(&self, config_dir: &std::path::Path) {
        if let Some(client) = &self.client {
            register_fips_pubsub_client(config_dir, client);
            *self
                .registered_config_dir
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                Some(config_dir.to_path_buf());
        }
    }

    pub(super) fn register_updater(&self, config_dir: &std::path::Path) {
        if let Some(client) = &self.client {
            crate::updater::pubsub::register_routed(config_dir, client, &self.update_routes);
            self.register_drive_pubsub(config_dir);
        }
    }

    pub(super) fn max_connected_peers(&self) -> Option<usize> {
        self.client
            .as_ref()
            .map(|client| client.options().max_connected_peers)
    }

    pub(super) fn connected_peer_count(&self) -> usize {
        match self.client.as_ref() {
            Some(client) => client.connected_peer_count().unwrap_or_default(),
            None => 0,
        }
    }

    pub(super) fn set_routed_peers(&self, peers: Vec<PeerIdentity>) -> Result<(), FipsSyncError> {
        if let Some(client) = &self.client {
            self.update_routes
                .set_application_peers(bounded_routed_peers(
                    peers,
                    client.options().max_connected_peers,
                ))
                .map_err(|error| endpoint_error(error.to_string()))?;
        }
        Ok(())
    }

    pub(super) async fn publish(&self, event: Event) -> Result<usize, FipsSyncError> {
        let event =
            VerifiedEvent::try_from(event).map_err(|error| endpoint_error(error.to_string()))?;
        let Some(client) = self.client.as_ref() else {
            return Err(endpoint_error("Drive Nostr pubsub runtime is closed"));
        };
        // The update exchange publishes only release heads it verified.
        if let Some(heads) = &self.release_heads {
            heads.retain(&event);
        }
        let peers = client
            .connected_peer_count()
            .map_err(|error| endpoint_error(error.to_string()))?;
        client
            .publish(event, EventSource::local_index("iris-drive"))
            .await
            .map_err(|error| endpoint_error(error.to_string()))?;
        Ok(peers)
    }

    pub(super) async fn admit_drive_feed_peers(
        &self,
        peers: Vec<PeerIdentity>,
        events: Vec<Event>,
    ) {
        for event in events.into_iter().filter(is_drive_feed_event) {
            if let Err(error) = self.publish(event).await {
                tracing::debug!(%error, "passing a Drive event into the FIPS feed");
            }
        }
        let peers: Vec<PeerIdentity> = peers
            .into_iter()
            .map(|peer| (peer.pubkey_bytes(), peer))
            .collect::<BTreeMap<_, _>>()
            .into_values()
            .collect();
        self.feed_peers.send_if_modified(|current| {
            let changed = *current != peers;
            *current = peers;
            changed
        });
    }

    pub(super) async fn shutdown(&mut self) {
        for task in [self.receiver_task.take(), self.feed_task.take()]
            .into_iter()
            .flatten()
        {
            task.abort();
            let _ = task.await;
        }
        let registered_dir = self
            .registered_config_dir
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(client) = self.client.take() {
            if let Some(config_dir) = registered_dir.as_deref() {
                unregister_fips_pubsub_client(config_dir, &client);
            }
            client.shutdown_shared().await;
        }
        if let Some(store) = self.announcement_store.take() {
            store.close().await;
        }
    }
}

impl Drop for DriveNostrPubsubRuntime {
    fn drop(&mut self) {
        for task in [self.receiver_task.take(), self.feed_task.take()]
            .into_iter()
            .flatten()
        {
            task.abort();
        }
    }
}

/// The Drive feed: only the account's own devices are its peers. Events they
/// send are delivered like any pubsub event, for the daemon to apply as it
/// applies relay events.
async fn run_drive_feed(
    client: Arc<FipsPubsubClient>,
    mut feed: nostr_pubsub_fips::FipsPubsubSubscription,
    deliveries: mpsc::Sender<FipsNostrPubsubEvent>,
    mut peers: watch::Receiver<Vec<PeerIdentity>>,
) {
    let mut recent_order = VecDeque::new();
    let mut recent_ids = HashSet::new();
    let mut retry_backoff = SubscriptionRetryBackoff::new();
    loop {
        let opened_at = tokio::time::Instant::now();
        loop {
            tokio::select! {
                delivery = feed.recv() => {
                    let Some(delivery) = delivery else {
                        break;
                    };
                    retry_backoff.reset();
                    let event = delivery.event.into_event();
                    let event_id = event.id.to_string();
                    if !recent_ids.insert(event_id.clone()) {
                        continue;
                    }
                    recent_order.push_back(event_id);
                    while recent_order.len() > RECENT_EVENT_IDS {
                        if let Some(expired) = recent_order.pop_front() {
                            recent_ids.remove(&expired);
                        }
                    }
                    if deliveries.send(FipsNostrPubsubEvent {
                        origin_peer_id: delivery.source.id.0,
                        event,
                    }).await.is_err() {
                        return;
                    }
                }
                changed = peers.changed() => {
                    if changed.is_err() {
                        return;
                    }
                    let admitted = peers.borrow_and_update().clone();
                    if let Err(error) = feed.set_feed_peers(Some(admitted)).await {
                        tracing::warn!(%error, "admitting devices to the Drive FIPS feed");
                    }
                }
            }
        }
        retry_backoff.reset_if_healthy(opened_at.elapsed());
        // A closed feed reopens with an empty window; the next announcement
        // passes this device's events into it again.
        loop {
            if deliveries.is_closed() || peers.has_changed().is_err() {
                return;
            }
            tokio::time::sleep(retry_backoff.next_delay()).await;
            let admitted = peers.borrow_and_update().clone();
            if let Ok(reopened) = client
                .subscribe_feed(drive_feed_filter(), Some(admitted))
                .await
            {
                feed = reopened;
                break;
            }
        }
    }
}

pub(super) async fn recv_optional_nostr_pubsub_event(
    receiver: Option<&Mutex<mpsc::Receiver<FipsNostrPubsubEvent>>>,
) -> FipsNostrPubsubEvent {
    let Some(receiver) = receiver else {
        return std::future::pending().await;
    };
    if let Some(event) = receiver.lock().await.recv().await {
        return event;
    }
    // A shut-down runtime has no more deliveries to wake the daemon's select loop.
    std::future::pending().await
}

async fn observe_announcement(
    endpoint: &FipsEndpoint,
    store: Option<&FileEventBus>,
    delivery: &nostr_pubsub::QueryEvent,
) -> nostr_pubsub::Result<()> {
    if nostr_pubsub_fips::ingest_fips_discovery_event(endpoint, delivery.event.clone()).await?
        && let Some(store) = store
    {
        store
            .publish(delivery.event.clone(), delivery.source.clone())
            .await?;
    }
    Ok(())
}

async fn open_announcement_store(
    directory: &Path,
    endpoint: &FipsEndpoint,
) -> Result<Arc<FileEventBus>, FipsSyncError> {
    let scope = endpoint
        .discovery_scope()
        .map(str::trim)
        .filter(|scope| !scope.is_empty())
        .unwrap_or(ADVERT_IDENTIFIER);
    let namespace = format!("{}\0{scope}", endpoint.npub());
    let key = hex::encode(hashtree_core::sha256(namespace.as_bytes()));
    let path = directory
        .join("fips-peer-announcements")
        .join(format!("{key}.json"));
    #[cfg(target_os = "ios")]
    let path = tokio::task::spawn_blocking(move || {
        super::ios_announcement_cache::snapshot_path(&path, &std::env::temp_dir())
    })
    .await
    .map_err(|e| endpoint_error(e.to_string()))?
    .map_err(|e| endpoint_error(e.to_string()))?;
    let filter = peer_announcement_filter(scope);
    FileEventBus::open(path, EventRetentionPolicy::new(256, vec![filter]))
        .await
        .map(Arc::new)
        .map_err(|error| endpoint_error(error.to_string()))
}

fn peer_announcement_filter(scope: &str) -> Filter {
    Filter::new()
        .kind(nostr_sdk::Kind::Custom(ADVERT_KIND))
        .identifier(scope)
}

pub(super) fn drive_subscription_filters(
    scope: &str,
    reference: &hashtree_updater::UpdateRef,
) -> Result<Vec<Filter>, FipsSyncError> {
    let updates = hashtree_updater::UpdateEventCache::new(reference)
        .map_err(|error| endpoint_error(error.to_string()))?;
    Ok(vec![
        peer_announcement_filter(scope),
        updates.filter().clone(),
    ])
}

fn endpoint_error(error: impl Into<String>) -> FipsSyncError {
    FipsSyncError::Endpoint(error.into())
}

fn bounded_routed_peers(peers: Vec<PeerIdentity>, max_connected_peers: usize) -> Vec<PeerIdentity> {
    peers
        .into_iter()
        .map(|peer| (peer.pubkey_bytes(), peer))
        .collect::<BTreeMap<_, _>>()
        .into_values()
        .take(max_connected_peers.min(63))
        .collect()
}

#[cfg(test)]
mod backoff_tests {
    use super::*;

    #[test]
    fn subscription_retry_backoff_doubles_and_caps_at_max() {
        let mut backoff = SubscriptionRetryBackoff::new();
        let sequence: Vec<Duration> = (0..8).map(|_| backoff.next_delay()).collect();
        assert_eq!(
            sequence,
            vec![
                Duration::from_millis(500),
                Duration::from_secs(1),
                Duration::from_secs(2),
                Duration::from_secs(4),
                Duration::from_secs(8),
                Duration::from_secs(16),
                Duration::from_secs(30),
                Duration::from_secs(30),
            ]
        );
    }

    #[test]
    fn subscription_retry_backoff_resets_on_delivery_or_healthy_window_only() {
        let mut backoff = SubscriptionRetryBackoff::new();
        assert_eq!(backoff.next_delay(), Duration::from_millis(500));
        assert_eq!(backoff.next_delay(), Duration::from_secs(1));

        // Immediate close after subscribe must not reset backoff.
        backoff.reset_if_healthy(Duration::from_millis(100));
        assert_eq!(backoff.next_delay(), Duration::from_secs(2));

        // Delivery resets immediately.
        backoff.reset();
        assert_eq!(backoff.next_delay(), Duration::from_millis(500));
        assert_eq!(backoff.next_delay(), Duration::from_secs(1));

        // Sustained healthy subscription window resets backoff too.
        backoff.reset_if_healthy(SUBSCRIPTION_RETRY_MAX);
        assert_eq!(backoff.next_delay(), Duration::from_millis(500));
    }
}
