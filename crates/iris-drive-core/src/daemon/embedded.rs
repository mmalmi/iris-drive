use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use nostr_sdk::{PublicKey, ToBech32};
use serde_json::{Map, Value, json};

use crate::config::{AppConfig, DEFAULT_BLOSSOM_SERVERS, DEFAULT_RELAYS};
use crate::fips_bootstrap::DEFAULT_FIPS_WEBSOCKET_SEED_URLS;
use crate::gateway_p2p::GatewayP2pConfig;
use crate::paths::key_path_in;

pub struct EmbeddedHashtreeHost {
    runtime: hashtree_embedded::HostDaemonRuntime,
    status: hashtree_embedded::HostDaemonStatus,
}

impl EmbeddedHashtreeHost {
    pub fn start(config_dir: &Path, config: &AppConfig) -> Result<Self> {
        let state_root = embedded_hashtree_state_root_in(config_dir);
        let embedded_config_dir = state_root.join("config");
        std::fs::create_dir_all(&embedded_config_dir)
            .with_context(|| format!("creating {}", embedded_config_dir.display()))?;
        let settings = embedded_browser_settings_in(config_dir, config);
        let settings_path = embedded_config_dir.join("browser_settings.json");
        std::fs::write(&settings_path, serde_json::to_vec_pretty(&settings)?)
            .with_context(|| format!("writing {}", settings_path.display()))?;

        // Keep the embedded gateway's FIPS identity isolated from Iris Drive's
        // private AppKey so public gateway P2P never collides with or advertises
        // the Drive roster key. Older installs copied `device_key_path` here;
        // remove any legacy identical copy so hashtree generates a dedicated key.
        let embedded_key_path = embedded_config_dir.join("keys");
        let device_key_path = key_path_in(config_dir);
        if embedded_key_path.exists()
            && device_key_path.exists()
            && let (Ok(embedded_bytes), Ok(device_bytes)) = (
                std::fs::read(&embedded_key_path),
                std::fs::read(&device_key_path),
            )
            && embedded_bytes == device_bytes
        {
            let _ = std::fs::remove_file(&embedded_key_path);
        }

        let runtime = hashtree_embedded::HostDaemonRuntime::start(
            hashtree_embedded::HostDaemonOptions::new(state_root),
        )?;
        let status = runtime.status();
        Ok(Self { runtime, status })
    }

    #[must_use]
    pub fn status(&self) -> &hashtree_embedded::HostDaemonStatus {
        &self.status
    }

    #[must_use]
    pub fn status_payload(&self) -> Value {
        json!({
            "base_url": self.status.base_url.clone(),
            "self_npub": self.status.self_npub.clone(),
            "config_dir": self.status.config_dir.display().to_string(),
            "data_dir": self.status.data_dir.display().to_string(),
        })
    }
}

impl Drop for EmbeddedHashtreeHost {
    fn drop(&mut self) {
        self.runtime.shutdown();
    }
}

pub(crate) fn embedded_browser_settings_in(config_dir: &Path, config: &AppConfig) -> Value {
    let storage_max_size_gb = crate::storage_buckets::StorageBucketsConfig::load(config_dir)
        .map_or(1, |buckets| buckets.embedded_storage_max_size_gb());
    let gateway_p2p = GatewayP2pConfig::load(config_dir).unwrap_or_default();
    let cashu_ready = crate::paid_cache::cashu_helper_available();
    let credit_ready = crate::paid_cache::credit_journal_available(config_dir);
    embedded_browser_settings_with_rails(
        config,
        storage_max_size_gb,
        &gateway_p2p,
        cashu_ready,
        credit_ready,
    )
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn embedded_browser_settings(config: &AppConfig) -> Value {
    embedded_browser_settings_with_rails(config, 1, &GatewayP2pConfig::default(), false, false)
}

pub(crate) fn embedded_browser_settings_with_rails(
    config: &AppConfig,
    storage_max_size_gb: u64,
    gateway_p2p: &GatewayP2pConfig,
    cashu_helper_available: bool,
    credit_journal_available: bool,
) -> Value {
    let env_webrtc = optional_bool_env("IRIS_DRIVE_FIPS_ENABLE_WEBRTC");
    let env_lan = optional_bool_env("IRIS_DRIVE_FIPS_ENABLE_LAN_DISCOVERY");
    let env_ws_seeds = optional_csv_env("IRIS_FIPS_WEBSOCKET_SEED_URLS");
    let env_rendezvous = non_empty_env("IRIS_DRIVE_GATEWAY_FIPS_LOCAL_RENDEZVOUS_ADDR");

    let effective_serverless = gateway_p2p.serverless || config.relays.is_empty();
    let nostr_relays = if gateway_p2p.serverless {
        Vec::new()
    } else {
        embedded_browser_nostr_relays(config)
    };
    let public_root_read_relays = if gateway_p2p.serverless {
        BTreeMap::new()
    } else {
        public_catalog_read_relays(config)
    };
    let blossom_servers = if gateway_p2p.serverless {
        Vec::new()
    } else {
        config.blossom_servers.clone()
    };

    let enable_fips = gateway_p2p.enabled;
    let enable_fips_udp = enable_fips && gateway_p2p.enable_udp;
    let enable_fips_webrtc = enable_fips && gateway_p2p.enable_webrtc && env_webrtc.unwrap_or(true);
    let enable_fips_lan =
        enable_fips && gateway_p2p.enable_lan_discovery && env_lan.unwrap_or(true);
    let fetch_from_fips_peers = enable_fips && gateway_p2p.fetch_from_peers;
    let decentralized_pubsub = enable_fips && gateway_p2p.enable_nostr_pubsub;
    let nostr_event_transport = if decentralized_pubsub && effective_serverless {
        "fips-local-only"
    } else {
        "relay"
    };

    let is_default_relays = config.relays == DEFAULT_RELAYS;
    let fips_relays: Option<Vec<String>> = if !enable_fips {
        Some(Vec::new())
    } else if let Some(relays) = gateway_p2p.fips_relays.as_ref() {
        Some(relays.clone())
    } else if effective_serverless {
        Some(Vec::new())
    } else if !is_default_relays {
        Some(config.relays.clone())
    } else {
        None
    };

    let fips_websocket_seed_urls: Vec<String> = if !enable_fips {
        Vec::new()
    } else if let Some(override_seeds) = env_ws_seeds {
        override_seeds
    } else if let Some(seeds) = gateway_p2p.websocket_seed_urls.as_ref() {
        seeds.clone()
    } else if effective_serverless || !is_default_relays || !enable_fips_webrtc {
        Vec::new()
    } else {
        DEFAULT_FIPS_WEBSOCKET_SEED_URLS
            .iter()
            .map(|url| (*url).to_owned())
            .collect()
    };

    let allowed_npubs = embedded_allowed_npubs(config, gateway_p2p);
    let fips_peers = gateway_p2p
        .static_peers
        .iter()
        .map(|peer| {
            json!({
                "npub": peer.npub,
                "udp_addresses": peer.udp_addresses,
            })
        })
        .collect::<Vec<_>>();

    let effective_storage_max_size_gb = if gateway_p2p.paid_cache.enabled {
        storage_max_size_gb
            .max(gateway_p2p.paid_cache.max_disk_gb)
            .max(1)
    } else {
        storage_max_size_gb.max(1)
    };
    let mut map = Map::new();
    map.insert(
        "storageMaxSizeGb".to_owned(),
        json!(effective_storage_max_size_gb),
    );
    map.insert("socialGraphDbMaxSizeGb".to_owned(), json!(1));
    map.insert("spamboxDbMaxSizeGb".to_owned(), json!(0));
    map.insert("nostrRelays".to_owned(), json!(nostr_relays));
    map.insert(
        "publicRootReadRelays".to_owned(),
        json!(public_root_read_relays),
    );
    map.insert("blossomReadServers".to_owned(), json!(blossom_servers));
    map.insert("blossomWriteServers".to_owned(), json!(blossom_servers));
    map.insert("enableWebrtc".to_owned(), json!(false));
    map.insert("enableMulticast".to_owned(), json!(false));
    map.insert("enableFips".to_owned(), json!(enable_fips));
    map.insert("enableFipsUdp".to_owned(), json!(enable_fips_udp));
    map.insert("enableFipsWebrtc".to_owned(), json!(enable_fips_webrtc));
    map.insert("enableFipsLanDiscovery".to_owned(), json!(enable_fips_lan));
    if let Some(relays) = fips_relays {
        map.insert("fipsRelays".to_owned(), json!(relays));
    }
    map.insert(
        "fipsWebsocketSeedUrls".to_owned(),
        json!(fips_websocket_seed_urls),
    );
    map.insert("fipsPeers".to_owned(), json!(fips_peers));
    map.insert(
        "fipsOpenDiscoveryMaxPending".to_owned(),
        json!(if enable_fips {
            gateway_p2p.open_discovery_max_pending
        } else {
            0
        }),
    );
    map.insert(
        "fipsWebrtcMaxConnections".to_owned(),
        json!(gateway_p2p.webrtc_max_connections.clamp(1, 8)),
    );
    if let Some(rendezvous) = env_rendezvous.or_else(|| gateway_p2p.local_rendezvous_addr.clone()) {
        map.insert("fipsLocalRendezvousAddr".to_owned(), json!(rendezvous));
    }
    map.insert(
        "fipsRequestTimeoutMs".to_owned(),
        json!(gateway_p2p.request_timeout_ms),
    );
    map.insert(
        "fetchFromFipsPeers".to_owned(),
        json!(fetch_from_fips_peers),
    );
    map.insert(
        "decentralizedPubsub".to_owned(),
        json!(decentralized_pubsub),
    );
    map.insert(
        "nostrEventTransport".to_owned(),
        json!(nostr_event_transport),
    );
    map.insert(
        "fipsPubsubMaxInboundRoutedPeers".to_owned(),
        json!(if decentralized_pubsub {
            gateway_p2p.max_inbound_routed_pubsub_peers
        } else {
            0
        }),
    );
    map.insert(
        "peerBudget".to_owned(),
        gateway_p2p.background_budget.to_embedded_json(),
    );
    if let Some(paid_retrieval) = gateway_p2p.paid_cache.to_embedded_paid_retrieval_json(
        gateway_p2p.paid_retrieval_json(),
        cashu_helper_available,
        credit_journal_available,
    ) {
        map.insert("paidRetrieval".to_owned(), paid_retrieval);
    }
    if gateway_p2p.paid_cache.enabled && !gateway_p2p.paid_cache.cashu_mints.is_empty() {
        map.insert(
            "cashuAcceptedMints".to_owned(),
            json!(gateway_p2p.paid_cache.cashu_mints),
        );
    }
    if let Some(torrent_seeder) = gateway_p2p.paid_cache.to_embedded_torrent_seeder_json() {
        map.insert("torrentSeeder".to_owned(), torrent_seeder);
    }
    map.insert("socialGraphCrawlDepth".to_owned(), json!(0));
    map.insert("syncEnabled".to_owned(), json!(false));
    map.insert("syncOwn".to_owned(), json!(false));
    map.insert("syncFollowed".to_owned(), json!(false));
    map.insert("publicWrites".to_owned(), json!(false));
    map.insert("publicPlaintextReads".to_owned(), json!(false));
    map.insert("allowedNpubs".to_owned(), json!(allowed_npubs));
    Value::Object(map)
}

fn embedded_allowed_npubs(config: &AppConfig, gateway_p2p: &GatewayP2pConfig) -> Vec<String> {
    let mut allowed = vec![crate::gateway::IRIS_SITES_PORTAL_NPUB.to_owned()];
    if let Some(profile) = config.profile.as_ref()
        && let Ok(pubkey) = PublicKey::from_hex(&profile.app_key_pubkey)
        && let Ok(npub) = pubkey.to_bech32()
        && !allowed.iter().any(|existing| existing == &npub)
    {
        allowed.push(npub);
    }
    for npub in &gateway_p2p.allowed_write_npubs {
        let trimmed = npub.trim();
        if !trimmed.is_empty() && !allowed.iter().any(|existing| existing == trimmed) {
            allowed.push(trimmed.to_owned());
        }
    }
    allowed
}

/// These public catalog trees have an authoritative signed root index on the
/// default Iris file server. A custom networking policy defines its own sources.
fn public_catalog_read_relays(config: &AppConfig) -> BTreeMap<String, &'static str> {
    if config.relays != DEFAULT_RELAYS || config.blossom_servers != DEFAULT_BLOSSOM_SERVERS {
        return BTreeMap::new();
    }
    let owner = crate::gateway::IRIS_SITES_PORTAL_NPUB;
    [
        "appstore",
        "cashu-me",
        "iris-stack-site",
        crate::gateway::IRIS_SITES_PORTAL_TREE,
        "wallet",
        "webvm-site",
    ]
    .into_iter()
    .map(|tree| (format!("{owner}/{tree}"), "wss://upload.iris.to/ws"))
    .collect()
}

pub(crate) fn embedded_browser_nostr_relays(config: &AppConfig) -> Vec<String> {
    if config.relays.is_empty() {
        return Vec::new();
    }
    let mut relays = config.relays.clone();
    for relay in hashtree_resolver::nostr::NostrResolverConfig::default().relays {
        if !relays.iter().any(|existing| same_relay(existing, &relay)) {
            relays.push(relay);
        }
    }
    relays
}

pub(crate) fn same_relay(left: &str, right: &str) -> bool {
    left.trim()
        .trim_end_matches('/')
        .eq_ignore_ascii_case(right.trim().trim_end_matches('/'))
}

#[must_use]
pub fn embedded_hashtree_state_root_in(config_dir: &Path) -> PathBuf {
    if config_dir.file_name().and_then(|name| name.to_str()) == Some("Config")
        && let Some(app_data_dir) = config_dir.parent()
    {
        return app_data_dir.join("Hashtree");
    }
    config_dir.join("Hashtree")
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn optional_bool_env(name: &str) -> Option<bool> {
    let raw = std::env::var(name).ok()?;
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn optional_csv_env(name: &str) -> Option<Vec<String>> {
    let raw = std::env::var(name).ok()?;
    let items = raw
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect();
    Some(items)
}
