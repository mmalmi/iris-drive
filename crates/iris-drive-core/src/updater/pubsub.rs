//! Reuse the running app's pubsub client, or bootstrap a temporary FIPS client.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use fips_core::FipsEndpoint;
use hashtree_fips_transport::{FipsEndpointOptions, FipsPeerConfig, set_fips_peer_configs};
use nostr_pubsub::{NostrEventHandler, NostrEventSubscriber, NostrEventSubscription};
use nostr_pubsub_fips::{FipsPubsubClient, FipsPubsubClientOptions, FipsPubsubPolicyOptions};
use nostr_pubsub_relay::RelayEventBus;
use nostr_sdk::{Filter, Keys, PublicKey, ToBech32};

use super::{ProductUpdateConfig, UPDATE_MANIFEST_TIMEOUT_SECS};
use crate::AppConfig;
use crate::fips_sync::FipsTransportSettings;
use crate::fips_sync::endpoint_config::bind_drive_fips_endpoint;
use crate::fips_sync::settings_runtime::fips_endpoint_options;

mod update_routes;
use update_routes::UpdateRouteLease;
pub(crate) use update_routes::UpdateRoutes;

struct SharedClient {
    client: Weak<FipsPubsubClient>,
    routes: Arc<UpdateRoutes>,
}

type SharedClients = HashMap<PathBuf, SharedClient>;
static SHARED_CLIENTS: OnceLock<Mutex<SharedClients>> = OnceLock::new();

type SharedStorage = (
    Weak<dyn hashtree_core::Store>,
    Weak<dyn hashtree_core::BlobRoute>,
);
static SHARED_STORAGE: OnceLock<Mutex<HashMap<PathBuf, SharedStorage>>> = OnceLock::new();

pub(crate) fn register_storage<
    S: hashtree_core::Store + 'static,
    R: hashtree_core::BlobRoute + 'static,
>(
    config_dir: &Path,
    store: &Arc<S>,
    route: &Arc<R>,
) {
    let mut stores = SHARED_STORAGE
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    stores.retain(|_, (store, route)| store.strong_count() > 0 && route.strong_count() > 0);
    stores.insert(
        config_dir.to_path_buf(),
        (Arc::<S>::downgrade(store), Arc::<R>::downgrade(route)),
    );
}

pub(super) fn storage(
    config_dir: Option<&Path>,
) -> Option<(
    Arc<dyn hashtree_core::Store>,
    Arc<dyn hashtree_core::BlobRoute>,
)> {
    let stores = SHARED_STORAGE.get()?.lock().ok()?;
    let (store, route) = stores.get(config_dir?)?;
    Some((store.upgrade()?, route.upgrade()?))
}

#[cfg(test)]
pub(crate) fn register(config_dir: &Path, client: &Arc<FipsPubsubClient>) -> Arc<UpdateRoutes> {
    let routes = UpdateRoutes::new(client);
    register_routed(config_dir, client, &routes);
    routes
}

pub(crate) fn register_routed(
    config_dir: &Path,
    client: &Arc<FipsPubsubClient>,
    routes: &Arc<UpdateRoutes>,
) {
    let mut clients = SHARED_CLIENTS
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    clients.retain(|_, entry| entry.client.strong_count() > 0);
    clients.insert(
        config_dir.to_path_buf(),
        SharedClient {
            client: Arc::downgrade(client),
            routes: routes.clone(),
        },
    );
}

/// The existing provider owns its connections; only standalone checks own an
/// endpoint. Dropping the resolver also releases a cancelled check's resources.
pub(super) struct UpdatePubsub {
    provider: Arc<dyn NostrEventSubscriber>,
    connections: UpdateConnections,
}

struct UpdateConnections {
    owned_fips: Option<(Arc<FipsPubsubClient>, Arc<FipsEndpoint>)>,
    relay: Option<RelayEventBus>,
    route_lease: Option<UpdateRouteLease>,
}

fn standalone_options(
    settings: &FipsTransportSettings,
    watching: bool,
    explicit_discovery: bool,
) -> Result<FipsEndpointOptions> {
    // The ephemeral update identity never listens on the user's sync ports.
    let settings = &FipsTransportSettings {
        websocket_bind_addr: None,
        udp_bind_addr: Some("0.0.0.0:0".into()),
        ..settings.clone()
    };
    let mut options = fips_endpoint_options(
        Keys::generate().secret_key().to_bech32()?,
        crate::fips_sync::IRIS_DRIVE_FIPS_DISCOVERY_SCOPE.into(),
        Vec::new(),
        &AppConfig::default(),
        settings,
    );
    if let Some(ws) = &mut options.websocket
        && watching
        && !explicit_discovery
        && settings.static_peer_hints.is_empty()
        && settings.bootstrap_peer_hints.is_empty()
        && ws.seed_urls == crate::fips_bootstrap::DEFAULT_FIPS_WEBSOCKET_SEED_URLS
    {
        // Keep both dialers for failover. Do not start a second local
        // discovery service for a standalone release-only subscription.
        ws.max_connections = Some(1);
        options.enable_lan_discovery = false;
        options.enable_local_rendezvous = false;
        options.enable_webrtc = false;
        options.share_local_candidates = false;
    }
    Ok(options)
}

impl UpdatePubsub {
    pub(super) async fn connect(config: &ProductUpdateConfig) -> Result<Arc<Self>> {
        Self::open(config, false).await
    }

    pub(super) async fn watch(config: &ProductUpdateConfig) -> Result<Arc<Self>> {
        Self::open(config, true).await
    }

    async fn open(config: &ProductUpdateConfig, watching: bool) -> Result<Arc<Self>> {
        let settings = FipsTransportSettings::from_env();
        let explicit_relays = std::env::var("IRIS_DRIVE_UPDATE_RELAYS")
            .ok()
            .map(|value| hashtree_updater::split_csv(&value));
        // Mesh mode ignores the legacy relay defaults. Only an explicit nonempty
        // override or disabling mesh selects relay transport for this check.
        if !settings.enable_mesh_pubsub
            || explicit_relays
                .as_ref()
                .is_some_and(|relays| !relays.is_empty())
        {
            let relays = explicit_relays.unwrap_or_else(|| config.relays.clone());
            if relays.is_empty() {
                bail!("update discovery requires an enabled pubsub transport");
            }
            let relay = RelayEventBus::new(
                relays,
                std::time::Duration::from_secs(UPDATE_MANIFEST_TIMEOUT_SECS),
            )
            .await?;
            return Ok(Arc::new(Self {
                provider: Arc::new(relay.clone()),
                connections: UpdateConnections {
                    owned_fips: None,
                    relay: Some(relay),
                    route_lease: None,
                },
            }));
        }
        let reference = super::product_update_reference(config.update_ref.as_deref())?;
        let publisher = fips_core::PeerIdentity::from_pubkey_str(&reference.npub)
            .context("invalid update publisher")?;
        let shared = config.config_dir.as_ref().and_then(|directory| {
            let clients = SHARED_CLIENTS.get()?.lock().ok()?;
            let entry = clients.get(directory)?;
            Some((entry.client.upgrade()?, entry.routes.clone()))
        });
        let (client, owned_fips, route_lease) = if let Some((client, routes)) = shared {
            let lease = routes.lease(publisher)?;
            (client, None, Some(lease))
        } else {
            let explicit_discovery = [
                "IRIS_DRIVE_FIPS_ENABLE_LAN_DISCOVERY",
                "IRIS_DRIVE_FIPS_ENABLE_LOCAL_RENDEZVOUS",
                "IRIS_DRIVE_FIPS_LOCAL_RENDEZVOUS_ADDR",
                "IRIS_DRIVE_FIPS_ENABLE_WEBRTC",
                "IRIS_FIPS_WEBSOCKET_BIND_ADDR",
                "IRIS_FIPS_WEBSOCKET_SEED_URLS",
            ]
            .iter()
            .any(|key| std::env::var_os(key).is_some());
            let options = standalone_options(&settings, watching, explicit_discovery)?;
            let endpoint = Box::pin(bind_drive_fips_endpoint(options))
                .await
                .context("starting update pubsub endpoint")?
                .native_endpoint;
            let peers: Vec<_> = settings
                .static_peer_hints
                .iter()
                .chain(&settings.bootstrap_peer_hints)
                .filter_map(|(key, addresses)| {
                    Some(FipsPeerConfig {
                        npub: PublicKey::parse(key).ok()?.to_bech32().ok()?,
                        udp_addresses: addresses.clone(),
                    })
                })
                .collect();
            set_fips_peer_configs(&endpoint, peers.clone()).await?;
            let mut policy = FipsPubsubPolicyOptions::default();
            policy.reputation.trusted_raters = settings.trusted_raters.into_iter().collect();
            let options = FipsPubsubClientOptions {
                routed_peers: peers
                    .into_iter()
                    .filter_map(|peer| fips_core::PeerIdentity::from_pubkey_str(&peer.npub).ok())
                    .chain(std::iter::once(publisher))
                    .map(|peer| (peer.pubkey_bytes(), peer))
                    .collect::<BTreeMap<_, _>>()
                    .into_values()
                    .collect(),
                ..Default::default()
            };
            let client =
                match FipsPubsubClient::start_with_reputation(endpoint.clone(), options, policy)
                    .await
                {
                    Ok(client) => Arc::new(client),
                    Err(error) => {
                        let _ = endpoint.shutdown().await;
                        return Err(error.into());
                    }
                };
            (client.clone(), Some((client, endpoint)), None)
        };
        Ok(Arc::new(Self {
            provider: Arc::new(client.fresh_subscriber()),
            connections: UpdateConnections {
                owned_fips,
                relay: None,
                route_lease,
            },
        }))
    }
}

impl UpdatePubsub {
    /// Automatic checks can start before the app's own sync connection is ready.
    /// Reserve the whole observation window for peers that can actually answer.
    pub(super) async fn wait_for_mesh_peer(&self, timeout: Duration) -> Result<()> {
        if let Some((client, _)) = &self.connections.owned_fips {
            wait_for_pubsub_peer(client, timeout).await?;
        } else if let Some(lease) = &self.connections.route_lease {
            wait_for_pubsub_peer(lease.client()?.as_ref(), timeout).await?;
        }
        Ok(())
    }
}

const MESH_JOIN_POLL: Duration = Duration::from_millis(100);

/// Waiting for a link is not a peer observation: report it as its own error.
pub(super) async fn wait_for_pubsub_peer(
    client: &FipsPubsubClient,
    timeout: Duration,
) -> Result<()> {
    let deadline = tokio::time::Instant::now() + timeout;
    while client.connected_peer_count()? == 0 {
        if tokio::time::Instant::now() >= deadline {
            bail!("Update check inconclusive: no FIPS pubsub peer connected within {timeout:?}");
        }
        tokio::time::sleep(MESH_JOIN_POLL).await;
    }
    Ok(())
}

#[async_trait]
impl NostrEventSubscriber for UpdatePubsub {
    async fn subscribe(
        &self,
        filters: Vec<Filter>,
        handler: NostrEventHandler,
    ) -> nostr_pubsub::Result<Box<dyn NostrEventSubscription>> {
        self.provider.subscribe(filters, handler).await
    }
}

impl Drop for UpdateConnections {
    fn drop(&mut self) {
        let owned = self.owned_fips.take();
        let relay = self.relay.take();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                if let Some(relay) = relay {
                    relay.client().disconnect().await;
                }
                if let Some((client, endpoint)) = owned {
                    client.shutdown_shared().await;
                    let _ = endpoint.shutdown().await;
                }
            });
        }
    }
}

#[cfg(test)]
mod tests;
