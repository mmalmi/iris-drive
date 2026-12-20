//! Embedded local-gateway P2P configuration and background resource limits.
//!
//! Persists optional user-configured gateway P2P and peer-budget settings in
//! `<config_dir>/gateway-p2p.toml` (kept separate from `config.toml` so
//! existing installs and older binaries remain unaffected).

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config_lock::ConfigMutationLock;

pub const GATEWAY_P2P_FILE: &str = "gateway-p2p.toml";
const MAX_GATEWAY_P2P_CONFIG_BYTES: u64 = 64 * 1024;
const MAX_STATIC_PEERS: usize = 64;
const MAX_ALLOWED_WRITE_NPUBS: usize = 64;
const KIB: u64 = 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GatewayStaticPeer {
    pub npub: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub udp_addresses: Vec<String>,
}

/// Per-peer resource allocation policy for inbound gateway FIPS blob serving.
///
/// Strangers are capped to a modest background budget (and local-cache-only
/// reads by default) so running Iris Drive never wrecks host CPU/bandwidth.
/// Peers that deliver SHA-256-verified bytes back promote automatically into
/// the `helpful` tier, and Cashu-paying or peer-credited peers unlock the
/// highest `paying` tier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GatewayPeerBudgetConfig {
    pub enabled: bool,
    /// Max free upload rate to a non-helpful stranger peer (KiB/s; 0 = unlimited).
    pub baseline_upload_kib_per_sec: u64,
    /// Max token-bucket burst for a stranger peer (KiB).
    pub baseline_burst_kib: u64,
    /// Max concurrent inbound blob reads per stranger peer.
    pub baseline_max_concurrent: usize,
    /// Whether strangers may trigger multihop forwarding (false = local cache only).
    pub baseline_allow_forwarding: bool,
    /// Aggregate free background upload cap across all stranger peers (KiB/s; 0 = unlimited).
    pub global_baseline_upload_kib_per_sec: u64,
    /// Max upload rate for mutually helpful peers (KiB/s; 0 = unlimited).
    pub helpful_upload_kib_per_sec: u64,
    /// Max token-bucket burst for mutually helpful peers (KiB).
    pub helpful_burst_kib: u64,
    /// Max concurrent inbound blob reads per mutually helpful peer.
    pub helpful_max_concurrent: usize,
    /// Whether mutually helpful peers may use multihop forwarding.
    pub helpful_allow_forwarding: bool,
    /// Verified bytes a peer must deliver to us before entering the helpful tier (KiB).
    pub helpful_min_received_kib: u64,
    /// Peer stays helpful while `served <= received * reciprocity_multiplier + helpful_grace_kib`.
    pub reciprocity_multiplier: u64,
    /// Extra grace bytes above the exact reciprocity multiple (KiB).
    pub helpful_grace_kib: u64,
    /// Max upload rate for Cashu-paying or peer-credited peers (KiB/s; 0 = unlimited).
    pub paying_upload_kib_per_sec: u64,
    /// Max token-bucket burst for paying/credited peers (KiB).
    pub paying_burst_kib: u64,
    /// Max concurrent inbound blob reads per paying/credited peer.
    pub paying_max_concurrent: usize,
    /// Whether paying/credited peers may use multihop forwarding.
    pub paying_allow_forwarding: bool,
}

impl Default for GatewayPeerBudgetConfig {
    fn default() -> Self {
        Self::default_for_os(std::env::consts::OS)
    }
}

impl GatewayPeerBudgetConfig {
    #[must_use]
    pub fn default_for_os(os: &str) -> Self {
        // The pinned embedded server reserves whole blobs. Keep a burst for a
        // first read and per-tier caps until it supports a shared node budget.
        // Operators can donate more by raising the two baseline rates.
        if is_mobile_os(os) {
            Self {
                enabled: true,
                baseline_upload_kib_per_sec: 4,
                baseline_burst_kib: 256,
                baseline_max_concurrent: 1,
                baseline_allow_forwarding: false,
                global_baseline_upload_kib_per_sec: 16,
                helpful_upload_kib_per_sec: 1024,
                helpful_burst_kib: 2048,
                helpful_max_concurrent: 2,
                helpful_allow_forwarding: true,
                helpful_min_received_kib: 64,
                reciprocity_multiplier: 1,
                helpful_grace_kib: 0,
                paying_upload_kib_per_sec: 4096,
                paying_burst_kib: 8192,
                paying_max_concurrent: 4,
                paying_allow_forwarding: true,
            }
        } else {
            Self {
                enabled: true,
                baseline_upload_kib_per_sec: 8,
                baseline_burst_kib: 512,
                baseline_max_concurrent: 1,
                baseline_allow_forwarding: false,
                global_baseline_upload_kib_per_sec: 32,
                helpful_upload_kib_per_sec: 2048,
                helpful_burst_kib: 4096,
                helpful_max_concurrent: 4,
                helpful_allow_forwarding: true,
                helpful_min_received_kib: 64,
                reciprocity_multiplier: 1,
                helpful_grace_kib: 0,
                paying_upload_kib_per_sec: 8192,
                paying_burst_kib: 16384,
                paying_max_concurrent: 8,
                paying_allow_forwarding: true,
            }
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.baseline_max_concurrent >= 1 && self.baseline_max_concurrent <= 32,
            "baseline_max_concurrent must be between 1 and 32"
        );
        ensure!(
            self.helpful_max_concurrent >= 1 && self.helpful_max_concurrent <= 64,
            "helpful_max_concurrent must be between 1 and 64"
        );
        ensure!(
            self.paying_max_concurrent >= 1 && self.paying_max_concurrent <= 64,
            "paying_max_concurrent must be between 1 and 64"
        );
        ensure!(
            self.reciprocity_multiplier >= 1 && self.reciprocity_multiplier <= 100,
            "reciprocity_multiplier must be between 1 and 100"
        );
        Ok(())
    }

    /// Encodes this policy in the exact snake-case JSON schema consumed by
    /// `hashtree_embedded`'s `peerBudget` (`PeerResourcePolicyConfig`).
    #[must_use]
    pub fn to_embedded_json(&self) -> Value {
        json!({
            "enabled": self.enabled,
            "baseline_upload_bytes_per_sec": self.baseline_upload_kib_per_sec.saturating_mul(KIB),
            "baseline_burst_bytes": self.baseline_burst_kib.saturating_mul(KIB),
            "baseline_max_concurrent": self.baseline_max_concurrent,
            "baseline_allow_forwarding": self.baseline_allow_forwarding,
            "global_baseline_upload_bytes_per_sec": self.global_baseline_upload_kib_per_sec.saturating_mul(KIB),
            "helpful_upload_bytes_per_sec": self.helpful_upload_kib_per_sec.saturating_mul(KIB),
            "helpful_burst_bytes": self.helpful_burst_kib.saturating_mul(KIB),
            "helpful_max_concurrent": self.helpful_max_concurrent,
            "helpful_allow_forwarding": self.helpful_allow_forwarding,
            "helpful_min_received_bytes": self.helpful_min_received_kib.saturating_mul(KIB),
            "reciprocity_multiplier": self.reciprocity_multiplier,
            "helpful_grace_bytes": self.helpful_grace_kib.saturating_mul(KIB),
            "paying_upload_bytes_per_sec": self.paying_upload_kib_per_sec.saturating_mul(KIB),
            "paying_burst_bytes": self.paying_burst_kib.saturating_mul(KIB),
            "paying_max_concurrent": self.paying_max_concurrent,
            "paying_allow_forwarding": self.paying_allow_forwarding,
        })
    }
}

/// Persistent settings for Iris Drive's embedded `*.iris.localhost` P2P gateway.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GatewayP2pConfig {
    /// Enable FIPS P2P transport inside the embedded `*.iris.localhost` gateway.
    pub enabled: bool,
    /// Disable all external Nostr relays, Blossom servers, and WebSocket seeds
    /// for the embedded gateway so apps rely exclusively on direct P2P.
    pub serverless: bool,
    /// Enable direct FIPS UDP transport.
    pub enable_udp: bool,
    /// Enable FIPS LAN/mDNS peer discovery.
    pub enable_lan_discovery: bool,
    /// Enable bounded FIPS WebRTC peer transport.
    pub enable_webrtc: bool,
    /// Enable decentralized `nostr-pubsub` + `nostr-event-index` over FIPS.
    pub enable_nostr_pubsub: bool,
    /// Allow gateway cache misses to fetch blobs from FIPS peers.
    pub fetch_from_peers: bool,
    /// Maximum concurrent FIPS WebRTC peer connections (`1..=8`).
    pub webrtc_max_connections: usize,
    /// Maximum concurrent unconfigured peers in open discovery (`0..=16`).
    pub open_discovery_max_pending: usize,
    /// Maximum inbound routed `nostr-pubsub` peers (`0..=32`).
    pub max_inbound_routed_pubsub_peers: usize,
    /// FIPS blob request timeout in milliseconds (`500..=120_000`).
    pub request_timeout_ms: u64,
    /// Explicit FIPS signaling relays (`None` = inherit/default; `Some([])` = none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fips_relays: Option<Vec<String>>,
    /// Explicit FIPS WebSocket seed URLs (`None` = default seeds on default network; `Some([])` = none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub websocket_seed_urls: Option<Vec<String>>,
    /// Optional loopback rendezvous override (unset uses FIPS default `127.0.0.1:21211`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_rendezvous_addr: Option<String>,
    /// Preconfigured static FIPS peers for immediate zero-server connectivity.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub static_peers: Vec<GatewayStaticPeer>,
    /// Additional Nostr npubs allowed to seed blobs via signed BUD-01 `PUT /upload`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_write_npubs: Vec<String>,
    /// Background resource limits and reciprocity/paid tier allocations.
    pub background_budget: GatewayPeerBudgetConfig,
    /// Optional `hashtree` `[paid_retrieval]` table (Cashu seller/buyer and/or
    /// peer credit). Absent by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paid_retrieval: Option<toml::Table>,
    /// Opt-in "Earn with spare storage" paid-demand cache configuration.
    #[serde(default)]
    pub paid_cache: crate::paid_cache::PaidCacheConfig,
}

impl Default for GatewayP2pConfig {
    fn default() -> Self {
        Self::default_for_os(std::env::consts::OS)
    }
}

impl GatewayP2pConfig {
    #[must_use]
    pub fn default_for_os(os: &str) -> Self {
        let mobile = is_mobile_os(os);
        Self {
            enabled: true,
            serverless: false,
            enable_udp: true,
            enable_lan_discovery: os != "android",
            enable_webrtc: !mobile,
            enable_nostr_pubsub: true,
            fetch_from_peers: true,
            webrtc_max_connections: if mobile { 2 } else { 4 },
            open_discovery_max_pending: if mobile { 2 } else { 4 },
            max_inbound_routed_pubsub_peers: if mobile { 4 } else { 8 },
            // The embedded relay queries the tree and index filters sequentially,
            // then spends up to 4s reading peer indexes. Keep a mobile refresh
            // inside 8s, including room for HTTP and signature verification.
            request_timeout_ms: if mobile { 1_500 } else { 10_000 },
            fips_relays: None,
            websocket_seed_urls: None,
            local_rendezvous_addr: None,
            static_peers: Vec::new(),
            allowed_write_npubs: Vec::new(),
            background_budget: GatewayPeerBudgetConfig::default_for_os(os),
            paid_retrieval: None,
            paid_cache: crate::paid_cache::PaidCacheConfig::default(),
        }
    }

    pub fn load(config_dir: &Path) -> Result<Self> {
        let path = config_dir.join(GATEWAY_P2P_FILE);
        let file = match std::fs::File::open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => return Err(error).with_context(|| format!("opening {}", path.display())),
        };
        let mut contents = String::new();
        file.take(MAX_GATEWAY_P2P_CONFIG_BYTES + 1)
            .read_to_string(&mut contents)?;
        ensure!(
            contents.len() as u64 <= MAX_GATEWAY_P2P_CONFIG_BYTES,
            "gateway P2P settings file is too large"
        );
        let mut config: Self = toml::from_str(&contents).context("reading gateway P2P settings")?;
        config.normalize();
        config.validate()?;
        Ok(config)
    }

    pub fn normalize(&mut self) {
        if let Some(relays) = self.fips_relays.as_mut() {
            *relays = dedupe_trimmed(relays);
        }
        if let Some(urls) = self.websocket_seed_urls.as_mut() {
            *urls = dedupe_trimmed(urls);
        }
        self.local_rendezvous_addr = self
            .local_rendezvous_addr
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        for peer in &mut self.static_peers {
            peer.npub = peer.npub.trim().to_owned();
            peer.udp_addresses = dedupe_trimmed(&peer.udp_addresses);
        }
        self.static_peers.retain(|peer| !peer.npub.is_empty());
        self.allowed_write_npubs = dedupe_trimmed(&self.allowed_write_npubs);
        self.paid_cache.normalize();
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            (1..=8).contains(&self.webrtc_max_connections),
            "webrtc_max_connections must be between 1 and 8"
        );
        ensure!(
            self.open_discovery_max_pending <= 16,
            "open_discovery_max_pending must be at most 16"
        );
        ensure!(
            self.max_inbound_routed_pubsub_peers <= 32,
            "max_inbound_routed_pubsub_peers must be at most 32"
        );
        ensure!(
            (500..=120_000).contains(&self.request_timeout_ms),
            "request_timeout_ms must be between 500 and 120000"
        );
        ensure!(
            self.static_peers.len() <= MAX_STATIC_PEERS,
            "at most {MAX_STATIC_PEERS} static gateway peers are supported"
        );
        let mut seen_peers = BTreeSet::new();
        for peer in &self.static_peers {
            ensure!(
                peer.npub.starts_with("npub1"),
                "static gateway peer `{}` must be an npub1... identifier",
                peer.npub
            );
            ensure!(
                seen_peers.insert(peer.npub.clone()),
                "duplicate static gateway peer `{}`",
                peer.npub
            );
        }
        ensure!(
            self.allowed_write_npubs.len() <= MAX_ALLOWED_WRITE_NPUBS,
            "at most {MAX_ALLOWED_WRITE_NPUBS} allowed write npubs are supported"
        );
        for npub in &self.allowed_write_npubs {
            ensure!(
                npub.starts_with("npub1"),
                "allowed_write_npubs entry `{npub}` must be an npub1... identifier"
            );
        }
        if let Some(table) = self.paid_retrieval.as_ref() {
            for key in table.keys() {
                ensure!(
                    matches!(
                        key.as_str(),
                        "credit" | "provider" | "client" | "cache_ciphertext_only"
                    ),
                    "unsupported paid_retrieval section `{key}` (expected credit, provider, client, or cache_ciphertext_only)"
                );
            }
            let _ = serde_json::to_value(table)
                .context("encoding paid_retrieval settings for embedded gateway")?;
        }
        self.paid_cache.validate()?;
        self.background_budget.validate()?;
        Ok(())
    }

    #[must_use]
    pub fn paid_retrieval_json(&self) -> Option<Value> {
        self.paid_retrieval
            .as_ref()
            .and_then(|table| serde_json::to_value(table).ok())
    }

    fn save_locked(&self, config_dir: &Path) -> Result<()> {
        std::fs::create_dir_all(config_dir)?;
        let encoded = toml::to_string_pretty(self).context("encoding gateway P2P settings")?;
        let mut file = tempfile::NamedTempFile::new_in(config_dir)?;
        file.write_all(encoded.as_bytes())?;
        file.as_file().sync_all()?;
        file.persist(config_dir.join(GATEWAY_P2P_FILE))
            .map_err(|error| error.error)
            .context("writing gateway P2P settings")?;
        Ok(())
    }
}

pub fn save_gateway_p2p_config(
    config_dir: &Path,
    config: &GatewayP2pConfig,
) -> Result<GatewayP2pConfig> {
    let _lock = ConfigMutationLock::acquire_blocking(config_dir)?;
    let mut normalized = config.clone();
    normalized.normalize();
    normalized.validate()?;
    normalized.save_locked(config_dir)?;
    Ok(normalized)
}

pub fn update_gateway_p2p_config<F>(config_dir: &Path, mutate: F) -> Result<GatewayP2pConfig>
where
    F: FnOnce(&mut GatewayP2pConfig) -> Result<()>,
{
    let _lock = ConfigMutationLock::acquire_blocking(config_dir)?;
    let mut config = GatewayP2pConfig::load(config_dir)?;
    mutate(&mut config)?;
    config.normalize();
    config.validate()?;
    config.save_locked(config_dir)?;
    Ok(config)
}

fn is_mobile_os(os: &str) -> bool {
    matches!(os, "android" | "ios")
}

fn dedupe_trimmed(values: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for raw in values {
        let trimmed = raw.trim();
        if trimmed.is_empty() || out.iter().any(|existing: &String| existing == trimmed) {
            continue;
        }
        out.push(trimmed.to_owned());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_loads_bounded_platform_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = GatewayP2pConfig::load(dir.path()).unwrap();
        assert!(cfg.enabled);
        assert!(!cfg.serverless);
        assert!(cfg.enable_udp);
        assert!(cfg.enable_nostr_pubsub);
        assert!(cfg.fetch_from_peers);
        assert!(cfg.background_budget.enabled);
        assert!(!cfg.background_budget.baseline_allow_forwarding);
        assert!(cfg.background_budget.helpful_allow_forwarding);
        assert!(cfg.background_budget.paying_allow_forwarding);
        assert!(
            cfg.background_budget.baseline_upload_kib_per_sec
                < cfg.background_budget.helpful_upload_kib_per_sec
        );
        assert!(
            cfg.background_budget.helpful_upload_kib_per_sec
                < cfg.background_budget.paying_upload_kib_per_sec
        );

        let mobile = GatewayP2pConfig::default_for_os("ios");
        assert!(mobile.enabled);
        assert!(!mobile.enable_webrtc);
        assert!(mobile.enable_lan_discovery);
        assert_eq!(mobile.webrtc_max_connections, 2);

        let android = GatewayP2pConfig::default_for_os("android");
        assert!(!android.enable_webrtc);
        assert!(!android.enable_lan_discovery);
    }

    #[test]
    fn mobile_gateway_leaves_time_for_the_index_query_during_interactive_refresh() {
        for os in ["ios", "android"] {
            let config = GatewayP2pConfig::default_for_os(os);
            assert!(2 * config.request_timeout_ms + 4_000 < 8_000);
        }
        assert_eq!(
            GatewayP2pConfig::default_for_os("linux").request_timeout_ms,
            10_000
        );
    }

    #[test]
    fn embedded_budget_keeps_free_service_small_and_rewards_useful_bytes_one_for_one() {
        for (os, peer, total) in [("linux", 8, 32), ("ios", 4, 16), ("android", 4, 16)] {
            let cfg = GatewayPeerBudgetConfig::default_for_os(os);
            let budget = cfg.to_embedded_json();
            assert_eq!(budget["baseline_upload_bytes_per_sec"], peer * 1024);
            assert_eq!(budget["global_baseline_upload_bytes_per_sec"], total * 1024);
            assert_eq!(budget["reciprocity_multiplier"], 1);
            assert_eq!(budget["helpful_grace_bytes"], 0);
            assert!(!cfg.baseline_allow_forwarding);
            assert!(cfg.helpful_allow_forwarding);
        }
    }

    #[test]
    fn persist_and_validate_serverless_and_budget_settings() {
        let dir = tempfile::tempdir().unwrap();
        let saved = update_gateway_p2p_config(dir.path(), |cfg| {
            cfg.serverless = true;
            cfg.webrtc_max_connections = 3;
            cfg.background_budget.baseline_upload_kib_per_sec = 64;
            cfg.background_budget.helpful_upload_kib_per_sec = 4096;
            cfg.background_budget.paying_upload_kib_per_sec = 16384;
            cfg.static_peers.push(GatewayStaticPeer {
                npub: crate::gateway::IRIS_SITES_PORTAL_NPUB.to_owned(),
                udp_addresses: vec!["127.0.0.1:2121".to_owned()],
            });
            cfg.allowed_write_npubs
                .push(crate::gateway::IRIS_SITES_PORTAL_NPUB.to_owned());
            let mut credit = toml::Table::new();
            credit.insert("sell_sat".to_owned(), toml::Value::Integer(50));
            let mut paid = toml::Table::new();
            paid.insert("credit".to_owned(), toml::Value::Table(credit));
            cfg.paid_retrieval = Some(paid);
            Ok(())
        })
        .unwrap();

        let reloaded = GatewayP2pConfig::load(dir.path()).unwrap();
        assert_eq!(reloaded, saved);
        assert!(reloaded.serverless);
        assert_eq!(
            reloaded.background_budget.to_embedded_json()["baseline_upload_bytes_per_sec"],
            json!(64 * 1024)
        );
        assert_eq!(
            reloaded.paid_retrieval_json().unwrap()["credit"]["sell_sat"],
            json!(50)
        );

        assert!(
            update_gateway_p2p_config(dir.path(), |cfg| {
                cfg.webrtc_max_connections = 9;
                Ok(())
            })
            .is_err()
        );
        assert!(
            update_gateway_p2p_config(dir.path(), |cfg| {
                cfg.allowed_write_npubs.push("not-an-npub".to_owned());
                Ok(())
            })
            .is_err()
        );
    }
}
