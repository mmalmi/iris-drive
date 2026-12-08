//! Direct block replication over hashtree's FIPS transport.
//!
//! Nostr relay events carry Iris Drive metadata: the `AppKey` roster and
//! per-AppKey root CIDs. This module moves the actual hashtree blocks directly
//! between authorized app installs. Blossom remains useful as a public remote,
//! but the local app should first ask peer instances over FIPS.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fips_core::FipsEndpoint;
use hashtree_core::{BlobRoute, Cid, HashTreeError, Store};
use hashtree_fips_transport::{BoundFipsEndpoint, FipsPeerConfig};
use nostr_sdk::PublicKey;
use nostr_sdk::nips::nip19::ToBech32;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::app_key_link_transport::{
    APP_KEY_APPROVAL_APPLIED_ACK_APP_TOPIC, APP_KEY_APPROVAL_RECEIPT_APP_TOPIC,
    APP_KEY_LINK_REQUEST_APP_TOPIC, APP_KEY_LINK_ROSTER_ACK_APP_TOPIC,
    APP_KEY_LINK_ROSTER_APP_TOPIC,
};
use crate::blossom_sync::DownloadReport;
use crate::config::AppConfig;
use crate::fips_bootstrap::{DEFAULT_FIPS_BOOTSTRAP_PEERS, DEFAULT_FIPS_WEBSOCKET_SEED_URLS};
use crate::identity::AppKey;
use crate::paths::config_path_in;

mod blob_runtime;
pub(crate) mod control_runtime;
mod download;
pub(crate) mod endpoint_config;
#[cfg(any(test, target_os = "ios"))]
mod ios_announcement_cache;
pub(crate) mod nostr_runtime;
mod peer_config;
mod peer_refresh;
mod presence;
pub use presence::FipsPeerPresence;
mod recent_peer_cache;
mod replay_store;
pub(crate) mod settings_runtime;
#[cfg(feature = "stack-fixture")]
mod stack_fixture_traffic;
use blob_runtime::{DriveBlobRuntime, configured_shared_lmdb_route};
use control_runtime::DriveControlRuntime;
pub use control_runtime::FipsAppMessage;
use download::download_tree_with_router;
use endpoint_config::bind_drive_fips_endpoint;
use nostr_runtime::DriveNostrPubsubRuntime;
#[cfg(test)]
use nostr_runtime::recv_optional_nostr_pubsub_event;
pub use nostr_runtime::{DRIVE_FEED_KINDS, FipsNostrPubsubEvent, is_drive_feed_event};
use peer_config::{
    FipsPeerConfigSnapshot, authenticated_local_inbound_capability, fips_peer_config_snapshot,
    normalize_fips_peer_npub, peer_ids, set_drive_fips_peer_configs,
};
#[cfg(test)]
use peer_config::{
    LocalInboundCapability, drive_core_peer_configs, local_inbound_capability_from_event,
};
use peer_refresh::PeerConfigRefresh;
use recent_peer_cache::{DriveRecentPeers, recent_peers_file_path, unix_time_ms};
use settings_runtime::fips_endpoint_options;
pub use settings_runtime::{FipsTransportSettings, IRIS_DRIVE_FIPS_DISCOVERY_SCOPE};

const DRIVE_BLOB_SEARCH_TIMEOUT: Duration = Duration::from_secs(10);
const VERIFIED_COMPLETE_ROOT_CACHE_CAP: usize = 128;

#[derive(Default)]
struct VerifiedRootCache {
    entries: std::collections::HashMap<String, usize>,
    order: std::collections::VecDeque<String>,
}

impl VerifiedRootCache {
    fn get(&self, root_cid: &str) -> Option<usize> {
        self.entries.get(root_cid).copied()
    }

    fn insert(&mut self, root_cid: String, total_hashes: usize) {
        if self
            .entries
            .insert(root_cid.clone(), total_hashes)
            .is_none()
        {
            self.order.push_back(root_cid);
            while self.entries.len() > VERIFIED_COMPLETE_ROOT_CACHE_CAP {
                let Some(oldest) = self.order.pop_front() else {
                    break;
                };
                self.entries.remove(&oldest);
            }
        }
    }
}
#[derive(Debug, Error)]
pub enum FipsSyncError {
    #[error("fips endpoint: {0}")]
    Endpoint(String),
    #[error("tree walk: {0}")]
    Tree(#[from] HashTreeError),
    #[error("local store: {0}")]
    LocalStore(String),
    #[error("missing block on fips peers: {0}")]
    MissingOnFips(String),
    #[error("identity: {0}")]
    Identity(String),
    #[error("shared Hashtree LMDB: {0}")]
    SharedStore(String),
}

/// Running FIPS block exchange bound to the Iris Drive block store.
pub struct FipsBlockSync<L: Store + Send + Sync + 'static> {
    endpoint: Arc<FipsEndpoint>,
    blob_router: Arc<hashtree_network::BlobRouter>,
    blob_runtime: Option<DriveBlobRuntime<L>>,
    control_runtime: Option<DriveControlRuntime>,
    nostr_runtime: Option<DriveNostrPubsubRuntime>,
    local_store: Arc<L>,
    endpoint_npub: String,
    discovery_scope: String,
    transport_settings: FipsTransportSettings,
    peer_config_refresh: PeerConfigRefresh,
    recent_peers: Option<Mutex<DriveRecentPeers>>,
    verified_complete_roots: Mutex<VerifiedRootCache>,
    friend_backups: Option<crate::friend_backup::runtime::FriendBackupRuntime>,
}

pub type FsFipsBlockSync = FipsBlockSync<hashtree_fs::FsBlobStore>;

impl<L: Store + Send + Sync + 'static> FipsBlockSync<L> {
    /// Start a general-purpose endpoint that receives arbitrary Nostr events.
    pub async fn start(
        device: &AppKey,
        local_store: Arc<L>,
        config: &AppConfig,
    ) -> Result<Self, FipsSyncError> {
        Self::start_with_nostr_filters(
            device,
            local_store,
            config,
            vec![nostr_pubsub::Filter::new()],
        )
        .await
    }

    /// Subscribe the Drive app to its discovery scope and trusted release tree.
    pub async fn start_for_drive(
        device: &AppKey,
        local_store: Arc<L>,
        config: &AppConfig,
    ) -> Result<Self, FipsSyncError> {
        let reference = crate::updater::product_update_reference(None)
            .map_err(|error| FipsSyncError::Endpoint(error.to_string()))?;
        let filters =
            nostr_runtime::drive_subscription_filters(&discovery_scope(config), &reference)?;
        Self::start_with_nostr_filters(device, local_store, config, filters).await
    }

    async fn start_with_nostr_filters(
        device: &AppKey,
        local_store: Arc<L>,
        config: &AppConfig,
        filters: Vec<nostr_pubsub::Filter>,
    ) -> Result<Self, FipsSyncError> {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let Ok(identity_nsec) = device.keys().secret_key().to_bech32();
        let discovery_scope = discovery_scope(config);
        let transport_settings = FipsTransportSettings::from_env();
        let shared_store = configured_shared_lmdb_route().unwrap_or_else(|error| {
            tracing::warn!(%error, "continuing without optional shared blob route");
            None
        });
        let recent_peers_path = recent_peers_file_path(device.path());
        let endpoint = Box::pin(bind_drive_fips_endpoint(fips_endpoint_options(
            identity_nsec,
            discovery_scope.clone(),
            config.relays.clone(),
            config,
            &transport_settings,
        )))
        .await
        .map_err(|error| FipsSyncError::Endpoint(error.to_string()))?;

        let mut sync = Self::start_with_bound_endpoint_and_recent_peers(
            endpoint,
            local_store,
            config,
            transport_settings,
            shared_store,
            Some(recent_peers_path),
            filters,
        )
        .await?;
        let friends = crate::friend_backup::runtime::FriendBackupRuntime::spawn(device)
            .map_err(|error| FipsSyncError::Endpoint(error.to_string()))?;
        if let Some(runtime) = sync.blob_runtime.as_ref() {
            runtime.set_friend_route(friends.read_route.clone()).await?;
        }
        sync.friend_backups = Some(friends);
        if let Some(directory) = device.path().parent() {
            crate::updater::pubsub::register_storage(
                directory,
                &sync.local_store,
                &sync.blob_router,
            );
        }
        if let (Some(runtime), Some(directory)) =
            (sync.nostr_runtime.as_ref(), device.path().parent())
        {
            runtime.register_updater(directory);
        }
        Ok(sync)
    }

    #[cfg(test)]
    async fn start_with_bound_endpoint(
        endpoint: BoundFipsEndpoint,
        local_store: Arc<L>,
        config: &AppConfig,
        transport_settings: FipsTransportSettings,
        shared_store: Option<Arc<dyn BlobRoute>>,
    ) -> Result<Self, FipsSyncError> {
        Self::start_with_bound_endpoint_and_recent_peers(
            endpoint,
            local_store,
            config,
            transport_settings,
            shared_store,
            None,
            vec![nostr_pubsub::Filter::new()],
        )
        .await
    }

    async fn start_with_bound_endpoint_and_recent_peers(
        endpoint: BoundFipsEndpoint,
        local_store: Arc<L>,
        config: &AppConfig,
        transport_settings: FipsTransportSettings,
        shared_store: Option<Arc<dyn BlobRoute>>,
        recent_peers_path: Option<PathBuf>,
        filters: Vec<nostr_pubsub::Filter>,
    ) -> Result<Self, FipsSyncError> {
        let BoundFipsEndpoint {
            native_endpoint,
            local_peer_id,
            discovery_scope,
            ..
        } = endpoint;

        #[cfg(feature = "stack-fixture")]
        if crate::stack_fixture_control::is_installed() {
            stack_fixture_traffic::enable_services(&native_endpoint).map_err(|_| {
                FipsSyncError::Endpoint("fixture diagnostics unavailable".to_string())
            })?;
        }

        let application_peers = authorized_device_fips_peers(config, &transport_settings);
        let outbound_connect_peers = pending_app_key_link_fips_peers(config, &transport_settings);
        let routing_peers = routing_fips_peers(config, &transport_settings);
        let blob_peers = authorized_blob_fips_peers(config, &transport_settings);
        let recent_peers = recent_peers_path.as_deref().and_then(|path| {
            DriveRecentPeers::load(path, &local_peer_id, &discovery_scope, unix_time_ms())
        });
        let mut endpoint_peers =
            merged_endpoint_peers(&application_peers, &routing_peers, &blob_peers);
        if let Some(recent_peers) = recent_peers.as_ref() {
            recent_peers.merge_into_peer_configs(&mut endpoint_peers);
        }
        set_drive_fips_peer_configs(
            native_endpoint.as_ref(),
            &local_peer_id,
            &application_peers,
            &outbound_connect_peers,
            endpoint_peers,
        )
        .await
        .map_err(|error| FipsSyncError::Endpoint(error.to_string()))?;
        let blob_runtime = DriveBlobRuntime::bind(
            native_endpoint.clone(),
            local_store.clone(),
            &blob_peers,
            shared_store,
        )
        .await?;
        let blob_router = blob_runtime.router.clone();
        let control_runtime = DriveControlRuntime::bind(
            native_endpoint.clone(),
            peer_ids(&blob_peers),
            control_bootstrap_topics(),
        )
        .await?;
        let local_inbound_capability =
            authenticated_local_inbound_capability(native_endpoint.as_ref(), &local_peer_id).await;
        let peer_snapshot = fips_peer_config_snapshot(
            Some(local_peer_id.as_str()),
            local_inbound_capability,
            &application_peers,
            &routing_peers,
            &blob_peers,
        )
        .with_pending_link_peers(Some(local_peer_id.as_str()), &outbound_connect_peers);
        let nostr_runtime = if transport_settings.enable_mesh_pubsub {
            Some(
                DriveNostrPubsubRuntime::bind(
                    native_endpoint.clone(),
                    peer_snapshot.drive_feed_peer_identities(),
                    transport_settings.trusted_raters.clone(),
                    recent_peers_path
                        .as_deref()
                        .and_then(std::path::Path::parent),
                    filters,
                )
                .await?,
            )
        } else {
            None
        };

        Ok(Self {
            endpoint: native_endpoint,
            blob_router,
            blob_runtime: Some(blob_runtime),
            control_runtime: Some(control_runtime),
            nostr_runtime,
            local_store,
            endpoint_npub: local_peer_id,
            discovery_scope,
            transport_settings,
            peer_config_refresh: PeerConfigRefresh::new(Some(peer_snapshot)),
            recent_peers: recent_peers.map(Mutex::new),
            verified_complete_roots: Mutex::new(VerifiedRootCache::default()),
            friend_backups: None,
        })
    }

    #[must_use]
    pub fn endpoint_npub(&self) -> &str {
        &self.endpoint_npub
    }

    #[must_use]
    pub fn discovery_scope(&self) -> &str {
        &self.discovery_scope
    }

    #[must_use]
    pub fn nostr_discovery_app(&self) -> &str {
        self.discovery_scope()
    }

    #[must_use]
    pub fn transport_settings(&self) -> &FipsTransportSettings {
        &self.transport_settings
    }

    /// Refresh the live peer ACL from the newest config persisted on disk.
    /// Loading happens after refresh serialization so a delayed caller cannot
    /// apply an older in-memory config after a newer mutation has completed.
    pub async fn refresh_authorized_peers_from_config_dir(&self, config_dir: &Path) {
        let config_path = config_path_in(config_dir);
        let (refresh, config) = self
            .peer_config_refresh
            .load_serialized(|| {
                if !config_path.is_file() {
                    return Err("persisted config is missing".to_string());
                }
                AppConfig::load_or_default(&config_path).map_err(|error| error.to_string())
            })
            .await;
        let config = match config {
            Ok(config) => config,
            Err(error) => {
                tracing::warn!(%error, path = %config_path.display(), "failed to load Drive config for FIPS peer refresh");
                return;
            }
        };
        self.refresh_authorized_peers_locked(&config, refresh).await;
    }

    #[cfg(test)]
    async fn refresh_authorized_peers(&self, config: &AppConfig) {
        let (refresh, ()) = self.peer_config_refresh.load_serialized(|| ()).await;
        self.refresh_authorized_peers_locked(config, refresh).await;
    }

    async fn refresh_authorized_peers_locked(
        &self,
        config: &AppConfig,
        refresh: peer_refresh::PeerConfigRefreshGuard<'_>,
    ) {
        let application_peers = authorized_device_fips_peers(config, &self.transport_settings);
        let outbound_connect_peers =
            pending_app_key_link_fips_peers(config, &self.transport_settings);
        let routing_peers = routing_fips_peers(config, &self.transport_settings);
        let blob_peers = authorized_blob_fips_peers(config, &self.transport_settings);
        let local_inbound_capability =
            authenticated_local_inbound_capability(self.endpoint.as_ref(), &self.endpoint_npub)
                .await;
        let snapshot = fips_peer_config_snapshot(
            Some(self.endpoint_npub.as_str()),
            local_inbound_capability,
            &application_peers,
            &routing_peers,
            &blob_peers,
        )
        .with_pending_link_peers(Some(self.endpoint_npub.as_str()), &outbound_connect_peers);
        if refresh.is_current(&snapshot) {
            return;
        }
        let mut endpoint_peers =
            merged_endpoint_peers(&application_peers, &routing_peers, &blob_peers);
        self.merge_recent_peer_routes(&mut endpoint_peers);
        if let Err(error) = set_drive_fips_peer_configs(
            self.endpoint.as_ref(),
            &self.endpoint_npub,
            &application_peers,
            &outbound_connect_peers,
            endpoint_peers,
        )
        .await
        {
            tracing::warn!(%error, "failed to refresh Drive FIPS peers");
            return;
        }
        if let Some(runtime) = self.control_runtime.as_ref()
            && let Err(error) = runtime
                .set_policy(peer_ids(&blob_peers), control_bootstrap_topics())
                .await
        {
            tracing::warn!(%error, "failed to refresh Drive control policy");
            return;
        }
        if let Some(runtime) = self.nostr_runtime.as_ref()
            && let Err(error) = runtime.set_routed_peers(snapshot.drive_feed_peer_identities())
        {
            tracing::warn!(%error, "failed to refresh Drive pubsub peers");
            return;
        }
        if let Some(runtime) = self.blob_runtime.as_ref() {
            runtime.set_authorized_peers(&blob_peers);
        }
        refresh.commit(snapshot);
    }

    pub async fn peer_ids(&self) -> Vec<String> {
        self.endpoint_peers(false)
            .await
            .into_iter()
            .map(|peer| peer.npub)
            .collect()
    }

    pub fn authorized_peer_ids(&self) -> Vec<String> {
        self.peer_config_refresh
            .applied()
            .as_ref()
            .map_or_else(Default::default, |snapshot| {
                snapshot.blob.iter().map(|peer| peer.npub.clone()).collect()
            })
    }

    #[must_use]
    pub fn authorized_peer_identities(&self) -> Vec<fips_core::PeerIdentity> {
        self.peer_config_refresh
            .applied()
            .as_ref()
            .map_or_else(Default::default, |snapshot| {
                snapshot.blob_identities.iter().map(|(_, id)| *id).collect()
            })
    }

    pub async fn connected_peer_ids(&self) -> Vec<String> {
        self.endpoint_peers(false)
            .await
            .into_iter()
            .filter(|peer| peer.connected)
            .map(|peer| peer.npub)
            .collect()
    }

    #[must_use]
    pub fn same_host_blob_provider_ids(&self) -> Vec<String> {
        self.blob_runtime
            .as_ref()
            .map_or_else(Default::default, DriveBlobRuntime::same_host_provider_ids)
    }

    pub async fn fips_relay_statuses(&self) -> Vec<FipsRelayStatus> {
        self.endpoint
            .relay_statuses()
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|relay| FipsRelayStatus {
                url: relay.url,
                status: relay.status,
            })
            .collect()
    }

    #[must_use]
    pub fn subscribe_app_messages(&self) -> tokio::sync::broadcast::Receiver<FipsAppMessage> {
        self.control_runtime
            .as_ref()
            .expect("Drive control runtime is stopped")
            .subscribe()
    }

    #[must_use]
    pub fn subscribe_presence_changes(&self) -> tokio::sync::watch::Receiver<Vec<String>> {
        self.control_runtime
            .as_ref()
            .expect("Drive control runtime is stopped")
            .subscribe_presence_changes()
    }

    #[must_use]
    pub fn mesh_pubsub_enabled(&self) -> bool {
        self.nostr_runtime.is_some()
    }

    pub async fn send_app_message(
        &self,
        peer_id: &str,
        topic: &str,
        data: Vec<u8>,
    ) -> Result<(), FipsSyncError> {
        self.control_runtime
            .as_ref()
            .ok_or_else(|| FipsSyncError::Endpoint("Drive control runtime is stopped".into()))?
            .send(peer_id.to_string(), topic.to_string(), data)
            .await
    }

    pub async fn broadcast_app_message(
        &self,
        topic: &str,
        data: Vec<u8>,
    ) -> Result<usize, FipsSyncError> {
        self.control_runtime
            .as_ref()
            .ok_or_else(|| FipsSyncError::Endpoint("Drive control runtime is stopped".into()))?
            .broadcast(topic.to_string(), data)
            .await
    }

    pub async fn has_verified_complete_root(&self, root: &Cid) -> bool {
        let key = root.to_string();
        let cached = self
            .verified_complete_roots
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&key)
            .is_some();
        cached && self.local_store.has(&root.hash).await.unwrap_or(false)
    }

    pub async fn download_tree(&self, root: &Cid) -> Result<DownloadReport, FipsSyncError> {
        let key = root.to_string();
        let cached_total = self
            .verified_complete_roots
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&key);
        if let Some(total_hashes) = cached_total
            && self.local_store.has(&root.hash).await.unwrap_or(false)
        {
            return Ok(DownloadReport {
                total_hashes,
                fetched: 0,
                already_local: total_hashes,
            });
        }
        let report =
            download_tree_with_router(self.local_store.clone(), root, self.blob_router.clone())
                .await?;
        self.verified_complete_roots
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key, report.total_hashes);
        Ok(report)
    }

    pub async fn shutdown(mut self) -> Result<(), FipsSyncError> {
        if let Some(mut friends) = self.friend_backups.take() {
            friends.shutdown().await;
        }
        if let Some(mut runtime) = self.control_runtime.take() {
            runtime.shutdown().await?;
        }
        if let Some(mut runtime) = self.nostr_runtime.take() {
            runtime.shutdown().await;
        }
        self.blob_runtime.take();
        self.shutdown_endpoint().await
    }

    pub async fn shutdown_endpoint(&self) -> Result<(), FipsSyncError> {
        self.endpoint_peers(true).await;
        self.endpoint
            .shutdown()
            .await
            .map_err(|error| FipsSyncError::Endpoint(error.to_string()))
    }

    fn merge_recent_peer_routes(&self, peer_configs: &mut [FipsPeerConfig]) {
        let Some(recent_peers) = self.recent_peers.as_ref() else {
            return;
        };
        recent_peers
            .lock()
            .expect("Drive recent-peer cache lock poisoned")
            .merge_into_peer_configs(peer_configs);
    }

    async fn endpoint_peers(
        &self,
        save_even_if_unchanged: bool,
    ) -> Vec<fips_core::endpoint::FipsEndpointPeer> {
        let peers = self.endpoint.peers().await.unwrap_or_else(|error| {
            tracing::warn!(%error, "failed to snapshot Drive FIPS peers");
            Vec::new()
        });
        if let Some(recent_peers) = self.recent_peers.as_ref() {
            let mut recent_peers = recent_peers
                .lock()
                .expect("Drive recent-peer cache lock poisoned");
            let changed = recent_peers.observe(&peers, unix_time_ms());
            if changed || save_even_if_unchanged {
                recent_peers.save();
            }
        }
        peers
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FipsRelayStatus {
    pub url: String,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FipsPeerStatus {
    pub npub: String,
    pub connected: bool,
    pub transport_addr: Option<String>,
    pub transport_type: Option<String>,
    pub srtt_ms: Option<u64>,
    pub packets_sent: u64,
    pub packets_recv: u64,
    pub bytes_sent: u64,
    pub bytes_recv: u64,
}

fn merged_endpoint_peers(
    groups: &[FipsPeerConfig],
    routing: &[FipsPeerConfig],
    blob: &[FipsPeerConfig],
) -> Vec<FipsPeerConfig> {
    let mut peers = std::collections::BTreeMap::<String, BTreeSet<String>>::new();
    for peer in groups.iter().chain(routing).chain(blob) {
        let npub = peer.npub.trim();
        if npub.is_empty() {
            continue;
        }
        let addresses = peers.entry(npub.to_string()).or_default();
        addresses.extend(
            peer.udp_addresses
                .iter()
                .map(|address| address.trim())
                .filter(|address| !address.is_empty())
                .map(str::to_string),
        );
    }
    peers
        .into_iter()
        .map(|(npub, udp_addresses)| FipsPeerConfig {
            npub,
            udp_addresses: udp_addresses.into_iter().collect(),
        })
        .collect()
}

const CONTROL_BOOTSTRAP_TOPICS: [&str; 5] = [
    APP_KEY_LINK_REQUEST_APP_TOPIC,
    APP_KEY_APPROVAL_RECEIPT_APP_TOPIC,
    APP_KEY_APPROVAL_APPLIED_ACK_APP_TOPIC,
    APP_KEY_LINK_ROSTER_APP_TOPIC,
    APP_KEY_LINK_ROSTER_ACK_APP_TOPIC,
];

pub(crate) fn is_control_bootstrap_topic(topic: &str) -> bool {
    CONTROL_BOOTSTRAP_TOPICS.contains(&topic)
}

fn control_bootstrap_topics() -> BTreeSet<&'static str> {
    BTreeSet::from(CONTROL_BOOTSTRAP_TOPICS)
}

#[must_use]
pub fn discovery_scope(config: &AppConfig) -> String {
    if let Some(profile) = &config.profile {
        return format!("iris-drive:{}", profile.profile_id);
    }
    IRIS_DRIVE_FIPS_DISCOVERY_SCOPE.to_string()
}

fn authorized_device_fips_peers(
    config: &AppConfig,
    settings: &FipsTransportSettings,
) -> Vec<FipsPeerConfig> {
    let Some(account) = config.profile.as_ref() else {
        return Vec::new();
    };
    let mut peers = authorized_blob_fips_peers(config, settings);
    if let Some(pending) = pending_app_key_link_fips_peer(config, settings)
        && !peers.iter().any(|peer| peer.npub == pending.npub)
    {
        peers.push(pending);
    }
    if account.can_admin_profile() {
        for request in &account.inbound_app_key_link_requests {
            if let Some(pending) = fips_peer_config_for_pubkey(&request.app_key_pubkey, settings)
                && !peers.iter().any(|peer| peer.npub == pending.npub)
            {
                peers.push(pending);
            }
        }
    }
    peers
}

fn authorized_blob_fips_peers(
    config: &AppConfig,
    settings: &FipsTransportSettings,
) -> Vec<FipsPeerConfig> {
    let Some(account) = config.profile.as_ref() else {
        return Vec::new();
    };
    let mut peers = Vec::new();
    let local_device = &account.app_key_pubkey;
    let devices = account.current_app_keys_projection().map_or_else(
        || legacy_drive_root_app_actors(config, account),
        |projection| projection.app_actors,
    );
    peers.extend(
        devices
            .iter()
            .filter(|device| device.pubkey != *local_device)
            .filter_map(|device| {
                PublicKey::from_hex(&device.pubkey)
                    .ok()
                    .and_then(|pubkey| pubkey.to_bech32().ok())
                    .map(|npub| FipsPeerConfig {
                        udp_addresses: static_peer_addresses_for_device(
                            &settings.static_peer_hints,
                            device,
                            &npub,
                        ),
                        npub,
                    })
            }),
    );
    peers
}

fn legacy_drive_root_app_actors(
    config: &AppConfig,
    account: &crate::ProfileState,
) -> Vec<crate::AppActorEntry> {
    let Some(drive) = config.drive(crate::PRIMARY_DRIVE_ID) else {
        return Vec::new();
    };
    crate::drive_root_writer_app_key_pubkeys(account, drive)
        .into_iter()
        .map(|pubkey| {
            if pubkey == account.app_key_pubkey {
                crate::AppActorEntry::admin(pubkey, 0, account.app_key_label.clone())
            } else {
                crate::AppActorEntry::member(pubkey, 0, None)
            }
        })
        .collect()
}

fn routing_fips_peers(config: &AppConfig, settings: &FipsTransportSettings) -> Vec<FipsPeerConfig> {
    let pending = pending_app_key_link_fips_peers(config, settings);
    let mut peers = if should_use_bootstrap_fips_peers(config, !pending.is_empty()) {
        bootstrap_fips_peers(settings)
    } else {
        Vec::new()
    };
    peers.extend(pending);
    peers
}

fn should_use_bootstrap_fips_peers(config: &AppConfig, has_pending_link_peer: bool) -> bool {
    has_remote_authorized_app_key(config)
        || has_pending_link_peer
        || config.profile.as_ref().is_some_and(|account| {
            !account.inbound_app_key_link_requests.is_empty()
                || account.authorization_state == crate::AppKeyAuthorizationState::AwaitingApproval
        })
}

fn has_remote_authorized_app_key(config: &AppConfig) -> bool {
    let Some(account) = config.profile.as_ref() else {
        return false;
    };
    account.current_app_keys_projection().map_or_else(
        || {
            legacy_drive_root_app_actors(config, account)
                .iter()
                .any(|device| device.pubkey != account.app_key_pubkey)
        },
        |app_keys| {
            app_keys
                .app_actors
                .iter()
                .any(|device| device.pubkey != account.app_key_pubkey)
        },
    )
}

fn pending_app_key_link_fips_peers(
    config: &AppConfig,
    settings: &FipsTransportSettings,
) -> Vec<FipsPeerConfig> {
    pending_app_key_link_fips_peer(config, settings)
        .into_iter()
        .collect()
}

fn pending_app_key_link_fips_peer(
    config: &AppConfig,
    settings: &FipsTransportSettings,
) -> Option<FipsPeerConfig> {
    let account = config.profile.as_ref()?;
    let request = account.outbound_app_key_link_request.as_ref()?;
    let request_can_still_receive_full_roster = matches!(
        account.authorization_state,
        crate::AppKeyAuthorizationState::AwaitingApproval
    )
        || crate::app_key_link_transport::pending_app_key_approval_receipt_authorizes_app_key(
            request,
            &account.app_key_pubkey,
        );
    if account.can_admin_profile() || !request_can_still_receive_full_roster {
        return None;
    }
    fips_peer_config_for_pubkey(&request.admin_app_key_pubkey, settings)
}

fn fips_peer_config_for_pubkey(
    pubkey_hex: &str,
    settings: &FipsTransportSettings,
) -> Option<FipsPeerConfig> {
    PublicKey::from_hex(pubkey_hex)
        .ok()
        .and_then(|pubkey| pubkey.to_bech32().ok())
        .map(|npub| FipsPeerConfig {
            udp_addresses: static_peer_addresses_for_keys(
                &settings.static_peer_hints,
                &[pubkey_hex, &npub],
            ),
            npub,
        })
}

fn bootstrap_fips_peers(settings: &FipsTransportSettings) -> Vec<FipsPeerConfig> {
    settings
        .bootstrap_peer_hints
        .iter()
        .filter_map(|(npub, addresses)| {
            let npub = normalize_fips_peer_npub(npub)?;
            let udp_addresses = addresses
                .iter()
                .map(|address| address.trim().to_string())
                .filter(|address| !address.is_empty())
                .collect::<Vec<_>>();
            (!udp_addresses.is_empty()).then_some(FipsPeerConfig {
                npub,
                udp_addresses,
            })
        })
        .collect()
}

fn default_fips_bootstrap_peer_hints() -> Vec<(String, Vec<String>)> {
    DEFAULT_FIPS_BOOTSTRAP_PEERS
        .iter()
        .map(|(npub, addresses)| {
            (
                (*npub).to_string(),
                addresses
                    .iter()
                    .map(|address| (*address).to_string())
                    .collect(),
            )
        })
        .collect()
}

fn static_peer_addresses_for_device(
    hints: &[(String, Vec<String>)],
    device: &crate::app_keys::AppActorEntry,
    npub: &str,
) -> Vec<String> {
    let mut keys = vec![device.pubkey.as_str(), npub];
    if let Some(label) = device.label.as_deref() {
        keys.push(label);
    }
    static_peer_addresses_for_keys(hints, &keys)
}

fn static_peer_addresses_for_keys(hints: &[(String, Vec<String>)], keys: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (key, addresses) in hints {
        if !static_peer_key_matches_any(key, keys) {
            continue;
        }
        for address in addresses {
            let address = address.trim().to_string();
            if !address.is_empty() && seen.insert(address.clone()) {
                out.push(address);
            }
        }
    }
    out
}

fn static_peer_key_matches_any(key: &str, values: &[&str]) -> bool {
    let key = key.trim();
    if key.is_empty() {
        return false;
    }
    values
        .iter()
        .any(|value| key.eq_ignore_ascii_case(value.trim()))
}

#[cfg(test)]
mod tests;
