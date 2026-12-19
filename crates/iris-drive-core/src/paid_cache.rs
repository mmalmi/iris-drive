//! Opt-in "Earn with spare storage" paid-demand cache configuration and status.
//!
//! Persisted as `[paid_cache]` inside `<config_dir>/gateway-p2p.toml` so
//! existing installs remain unaffected and default to off. When enabled, the
//! embedded `htree` gateway caches only high-earning verified blobs under a
//! strict ciphertext-only guard (by default) and evicts lowest-earning hashes
//! per MB-day when disk usage approaches `max_disk_gb`.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::daemon::embedded_hashtree_state_root_in;
use crate::gateway_p2p::{GatewayP2pConfig, update_gateway_p2p_config};

const PAID_CACHE_FILE: &str = "paid-cache.json";
const MAX_PAID_CACHE_JSON_BYTES: u64 = 32 * 1024 * 1024;
const MAX_CASHU_MINTS: usize = 16;
const MIN_DISK_GB: u64 = 1;
const MAX_DISK_GB: u64 = 10_000;
const DEFAULT_DISK_GB: u64 = 10;
const DEFAULT_TARIFF_MSAT_PER_MB: u64 = 100;
const MAX_TARIFF_MSAT_PER_MB: u64 = 1_000_000;
const MIN_TARIFF_BLOB_MSAT: u64 = 10;
const BYTES_PER_MIB: u64 = 1_048_576;

fn default_true() -> bool {
    true
}

fn default_disk_gb() -> u64 {
    DEFAULT_DISK_GB
}

fn default_tariff_msat_per_mb() -> u64 {
    DEFAULT_TARIFF_MSAT_PER_MB
}

/// Persistent user settings for earning sats with spare ciphertext cache storage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PaidCacheConfig {
    /// Opt-in master toggle (default: false).
    pub enabled: bool,
    /// Maximum disk space allocated to cached paid hashes, in GB (`1..=10_000`).
    #[serde(default = "default_disk_gb")]
    pub max_disk_gb: u64,
    /// Reject plaintext, unencrypted tree nodes, bencode info dicts, and common
    /// media/archive headers from being persisted into the paid cache (default: true).
    #[serde(default = "default_true")]
    pub ciphertext_only: bool,
    /// Enable budget-gated multihop HTL forwarding for local misses (default: true).
    #[serde(default = "default_true")]
    pub forward: bool,
    /// When true, stop serving cached blobs for free over FIPS (default: false).
    pub paying_only: bool,
    /// Cashu mint URLs accepted for paid retrieval (requires `htree-cashu` helper).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cashu_mints: Vec<String>,
    /// Price in millisats per MiB (default: 100 msat/MiB ≈ 1 sat per 10 MiB).
    #[serde(default = "default_tariff_msat_per_mb")]
    pub tariff_msat_per_mb: u64,
    /// Optional peer-credit price per blob in sats (works with zero external mint).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_credit_sell_sat: Option<u64>,
}

impl Default for PaidCacheConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            max_disk_gb: DEFAULT_DISK_GB,
            ciphertext_only: true,
            forward: true,
            paying_only: false,
            cashu_mints: Vec::new(),
            tariff_msat_per_mb: DEFAULT_TARIFF_MSAT_PER_MB,
            peer_credit_sell_sat: None,
        }
    }
}

impl PaidCacheConfig {
    pub fn normalize(&mut self) {
        let mut deduped = Vec::new();
        for raw in &self.cashu_mints {
            let trimmed = raw.trim().trim_end_matches('/');
            if trimmed.is_empty() || deduped.iter().any(|existing: &String| existing == trimmed) {
                continue;
            }
            deduped.push(trimmed.to_owned());
        }
        self.cashu_mints = deduped;
        if self.peer_credit_sell_sat == Some(0) {
            self.peer_credit_sell_sat = None;
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            (MIN_DISK_GB..=MAX_DISK_GB).contains(&self.max_disk_gb),
            "paid cache disk limit must be between {MIN_DISK_GB} GB and {MAX_DISK_GB} GB"
        );
        ensure!(
            (1..=MAX_TARIFF_MSAT_PER_MB).contains(&self.tariff_msat_per_mb),
            "paid cache price must be between 1 and {MAX_TARIFF_MSAT_PER_MB} msat/MiB"
        );
        ensure!(
            self.cashu_mints.len() <= MAX_CASHU_MINTS,
            "at most {MAX_CASHU_MINTS} Cashu mints are supported"
        );
        for mint in &self.cashu_mints {
            let valid = mint.starts_with("https://") || mint.starts_with("http://");
            ensure!(
                valid,
                "Cashu mint URL `{mint}` must start with https:// or http://"
            );
        }
        if let Some(sat) = self.peer_credit_sell_sat {
            ensure!(
                (1..=10_000).contains(&sat),
                "peer credit price must be between 1 and 10000 sat"
            );
        }
        Ok(())
    }

    /// True when Cashu provider selling can start (enabled + mints + helper present).
    #[must_use]
    pub fn cashu_selling_ready(&self, cashu_helper_available: bool) -> bool {
        self.enabled && !self.cashu_mints.is_empty() && cashu_helper_available
    }

    /// True when peer-credit selling can start (enabled + price + initialized credit journal).
    #[must_use]
    pub fn credit_selling_ready(&self, credit_journal_available: bool) -> bool {
        self.enabled && self.peer_credit_sell_sat.is_some() && credit_journal_available
    }

    /// True when at least one paid settlement rail is active.
    #[must_use]
    pub fn is_active(&self, cashu_helper_available: bool, credit_journal_available: bool) -> bool {
        self.cashu_selling_ready(cashu_helper_available)
            || self.credit_selling_ready(credit_journal_available)
    }

    /// Human-readable readiness warning when paid caching is enabled but cannot earn yet.
    #[must_use]
    pub fn warning(
        &self,
        cashu_helper_available: bool,
        credit_journal_available: bool,
    ) -> Option<String> {
        if !self.enabled {
            return None;
        }
        if self.cashu_mints.is_empty() && self.peer_credit_sell_sat.is_none() {
            return Some(
                "Add a Cashu mint URL or configure peer credit to start earning.".to_owned(),
            );
        }
        if !self.cashu_mints.is_empty() && !cashu_helper_available {
            return Some(
                "htree-cashu helper not found; install htree-cashu to receive Cashu payments."
                    .to_owned(),
            );
        }
        if self.peer_credit_sell_sat.is_some() && !credit_journal_available {
            return Some(
                "Peer credit journal not initialized; initialize credit.sqlite or add a Cashu mint."
                    .to_owned(),
            );
        }
        None
    }

    /// Build the `paidRetrieval` JSON object for `hashtree-embedded`'s `browser_settings.json`,
    /// merging over any advanced manual `paid_retrieval` table from `gateway-p2p.toml`.
    #[must_use]
    pub fn to_embedded_paid_retrieval_json(
        &self,
        manual_override: Option<Value>,
        cashu_helper_available: bool,
        credit_journal_available: bool,
    ) -> Option<Value> {
        if !self.enabled {
            return manual_override;
        }
        let mut root = match manual_override {
            Some(Value::Object(map)) => map,
            _ => Map::new(),
        };
        root.insert(
            "cache_ciphertext_only".to_owned(),
            json!(self.ciphertext_only),
        );
        if self.cashu_selling_ready(cashu_helper_available) && !root.contains_key("provider") {
            root.insert(
                "provider".to_owned(),
                json!({
                    "mints": self.cashu_mints,
                    "tariff": {
                        "msat": self.tariff_msat_per_mb,
                        "per_bytes": BYTES_PER_MIB,
                        "min_msat": MIN_TARIFF_BLOB_MSAT,
                    },
                    "forward": self.forward,
                    "paying_only": self.paying_only,
                }),
            );
        }
        if let Some(sell_sat) = self.peer_credit_sell_sat
            && credit_journal_available
            && !root.contains_key("credit")
        {
            root.insert(
                "credit".to_owned(),
                json!({
                    "sell_sat": sell_sat,
                    "forward": self.forward,
                    "paying_only": self.paying_only,
                }),
            );
        }
        if root.contains_key("provider")
            || root.contains_key("client")
            || root.contains_key("credit")
        {
            Some(Value::Object(root))
        } else {
            None
        }
    }

    /// Build the `torrentSeeder` JSON object activating `PaidDemandCache` retention & eviction.
    #[must_use]
    pub fn to_embedded_torrent_seeder_json(&self) -> Option<Value> {
        self.enabled.then(|| {
            json!({
                "enabled": true,
                "retain_paid_hashes": true,
                "max_disk_gb": self.max_disk_gb.max(MIN_DISK_GB),
                "scan_interval_secs": 30,
            })
        })
    }

    /// Deterministic fingerprint string for daemon supervisor change detection.
    #[must_use]
    pub fn fingerprint(&self) -> String {
        format!(
            "{}:{}:{}:{}:{}:{}:{}:{}",
            u8::from(self.enabled),
            self.max_disk_gb,
            u8::from(self.ciphertext_only),
            u8::from(self.forward),
            u8::from(self.paying_only),
            self.tariff_msat_per_mb,
            self.peer_credit_sell_sat.unwrap_or(0),
            self.cashu_mints.join(",")
        )
    }
}

/// Live metrics persisted by `hashtree-cli`'s `PaidDemandCache` (`paid-cache.json`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaidCacheStatsSnapshot {
    pub cached_hashes: u64,
    pub cached_bytes: u64,
    pub paid_hits: u64,
    pub earned_msat: u64,
}

/// Combined config + live stats returned to CLI, native shells, and web control panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaidCacheOverview {
    pub config: PaidCacheConfig,
    pub stats: PaidCacheStatsSnapshot,
    pub cashu_helper_available: bool,
    pub active: bool,
    pub warning: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawPaidCachedBlob {
    #[serde(default)]
    size_bytes: u64,
    #[serde(default)]
    paid_hits: u64,
    #[serde(default)]
    earned_msat: u64,
}

#[derive(Debug, Deserialize)]
struct RawPaidCacheFile {
    #[serde(default)]
    entries: HashMap<String, RawPaidCachedBlob>,
}

/// Check whether the `htree-cashu` helper binary is discoverable via env, sibling dir, or `PATH`.
#[must_use]
pub fn cashu_helper_available() -> bool {
    for env_key in [
        "CASHU_SERVICE_HELPER",
        "HTREE_CASHU_HELPER",
        "CARGO_BIN_EXE_htree-cashu",
    ] {
        if let Ok(path) = std::env::var(env_key)
            && PathBuf::from(path).is_file()
        {
            return true;
        }
    }
    let bin_name = if cfg!(windows) {
        "htree-cashu.exe"
    } else {
        "htree-cashu"
    };
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
        && dir.join(bin_name).is_file()
    {
        return true;
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            if dir.join(bin_name).is_file() {
                return true;
            }
        }
    }
    false
}

/// Read persisted paid-demand cache counters from `<embedded_state_root>/data/paid-cache.json`.
#[must_use]
pub fn read_paid_cache_stats(config_dir: &Path) -> PaidCacheStatsSnapshot {
    let path = embedded_hashtree_state_root_in(config_dir)
        .join("data")
        .join(PAID_CACHE_FILE);
    let Ok(file) = std::fs::File::open(path) else {
        return PaidCacheStatsSnapshot::default();
    };
    let mut raw = Vec::new();
    if file
        .take(MAX_PAID_CACHE_JSON_BYTES + 1)
        .read_to_end(&mut raw)
        .is_err()
        || raw.len() as u64 > MAX_PAID_CACHE_JSON_BYTES
    {
        return PaidCacheStatsSnapshot::default();
    }
    let Ok(parsed) = serde_json::from_slice::<RawPaidCacheFile>(&raw) else {
        return PaidCacheStatsSnapshot::default();
    };
    let mut snapshot = PaidCacheStatsSnapshot {
        cached_hashes: parsed.entries.len() as u64,
        ..PaidCacheStatsSnapshot::default()
    };
    for entry in parsed.entries.values() {
        snapshot.cached_bytes = snapshot.cached_bytes.saturating_add(entry.size_bytes);
        snapshot.paid_hits = snapshot.paid_hits.saturating_add(entry.paid_hits);
        snapshot.earned_msat = snapshot.earned_msat.saturating_add(entry.earned_msat);
    }
    snapshot
}

/// Check whether the embedded gateway's peer-credit journal (`credit.sqlite`) exists.
#[must_use]
pub fn credit_journal_available(config_dir: &Path) -> bool {
    embedded_hashtree_state_root_in(config_dir)
        .join("data")
        .join("paid-retrieval")
        .join("credit.sqlite")
        .is_file()
}

/// Build the full paid-cache overview for `config_dir`.
pub fn paid_cache_overview(config_dir: &Path) -> Result<PaidCacheOverview> {
    let gateway = GatewayP2pConfig::load(config_dir)?;
    let helper = cashu_helper_available();
    let credit_ready = credit_journal_available(config_dir);
    let config = gateway.paid_cache;
    let active = config.is_active(helper, credit_ready);
    let warning = config.warning(helper, credit_ready);
    let stats = read_paid_cache_stats(config_dir);
    Ok(PaidCacheOverview {
        config,
        stats,
        cashu_helper_available: helper,
        active,
        warning,
    })
}

/// Persist updated paid spare-storage settings atomically inside `gateway-p2p.toml`.
pub fn save_paid_cache_config(
    config_dir: &Path,
    paid_cache: PaidCacheConfig,
) -> Result<PaidCacheConfig> {
    let updated = update_gateway_p2p_config(config_dir, |cfg| {
        cfg.paid_cache = paid_cache;
        Ok(())
    })?;
    Ok(updated.paid_cache)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_opt_in_and_ciphertext_only() {
        let cfg = PaidCacheConfig::default();
        assert!(!cfg.enabled);
        assert!(cfg.ciphertext_only);
        assert!(cfg.forward);
        assert!(!cfg.paying_only);
        assert_eq!(cfg.max_disk_gb, 10);
        assert_eq!(cfg.tariff_msat_per_mb, 100);
        assert_eq!(cfg.cashu_mints, Vec::<String>::new());
        assert!(
            cfg.to_embedded_paid_retrieval_json(None, true, true)
                .is_none()
        );
        assert!(cfg.to_embedded_torrent_seeder_json().is_none());
    }

    #[test]
    fn enabled_cashu_config_synthesizes_ciphertext_only_provider_and_seeder() {
        let mut cfg = PaidCacheConfig {
            enabled: true,
            max_disk_gb: 50,
            ciphertext_only: true,
            forward: true,
            paying_only: false,
            cashu_mints: vec![" https://mint.minibits.cash/Bitcoin/ ".to_owned()],
            tariff_msat_per_mb: 250,
            peer_credit_sell_sat: Some(1),
        };
        cfg.normalize();
        cfg.validate().unwrap();
        assert_eq!(cfg.cashu_mints, vec!["https://mint.minibits.cash/Bitcoin"]);

        let paid = cfg
            .to_embedded_paid_retrieval_json(None, true, true)
            .unwrap();
        assert_eq!(paid["cache_ciphertext_only"], json!(true));
        assert_eq!(paid["provider"]["forward"], json!(true));
        assert_eq!(paid["provider"]["tariff"]["msat"], json!(250));
        assert_eq!(
            paid["provider"]["mints"],
            json!(["https://mint.minibits.cash/Bitcoin"])
        );
        assert_eq!(paid["credit"]["sell_sat"], json!(1));

        // Missing helper omits Cashu provider cleanly (so embedded gateway still starts)
        // while keeping initialized peer-credit active and surfacing a clear warning.
        let paid_no_helper = cfg
            .to_embedded_paid_retrieval_json(None, false, true)
            .unwrap();
        assert!(paid_no_helper.get("provider").is_none());
        assert_eq!(paid_no_helper["credit"]["sell_sat"], json!(1));
        assert!(cfg.warning(false, true).unwrap().contains("htree-cashu"));

        // Missing credit journal omits credit cleanly rather than failing embedded startup.
        let paid_no_credit = cfg.to_embedded_paid_retrieval_json(None, false, false);
        assert!(paid_no_credit.is_none());

        let seeder = cfg.to_embedded_torrent_seeder_json().unwrap();
        assert_eq!(seeder["enabled"], json!(true));
        assert_eq!(seeder["retain_paid_hashes"], json!(true));
        assert_eq!(seeder["max_disk_gb"], json!(50));
    }

    #[test]
    fn reads_paid_cache_stats_from_embedded_data_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = embedded_hashtree_state_root_in(tmp.path()).join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        std::fs::write(
            data_dir.join(PAID_CACHE_FILE),
            serde_json::to_vec(&json!({
                "version": 1,
                "entries": {
                    "aa": { "sizeBytes": 4096, "paidHits": 3, "earnedMsat": 150, "firstPaidAt": 1, "lastPaidAt": 2 },
                    "bb": { "sizeBytes": 8192, "paidHits": 1, "earnedMsat": 50, "firstPaidAt": 1, "lastPaidAt": 2 }
                }
            }))
            .unwrap(),
        )
        .unwrap();

        let stats = read_paid_cache_stats(tmp.path());
        assert_eq!(stats.cached_hashes, 2);
        assert_eq!(stats.cached_bytes, 12_288);
        assert_eq!(stats.paid_hits, 4);
        assert_eq!(stats.earned_msat, 200);
    }

    #[test]
    fn rejects_invalid_mint_url_and_disk_bounds() {
        let mut cfg = PaidCacheConfig {
            enabled: true,
            max_disk_gb: 0,
            ..PaidCacheConfig::default()
        };
        assert!(cfg.validate().is_err());

        cfg.max_disk_gb = 20;
        cfg.cashu_mints = vec!["ftp://bad-mint.example".to_owned()];
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn embedded_host_starts_with_ciphertext_only_paid_cache_enabled() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = crate::config::AppConfig::default();
        cfg.relays.clear();
        cfg.blossom_servers.clear();

        let mut gw = GatewayP2pConfig {
            enabled: true,
            serverless: true,
            enable_udp: false,
            enable_lan_discovery: false,
            enable_webrtc: false,
            enable_nostr_pubsub: false,
            fetch_from_peers: false,
            paid_cache: PaidCacheConfig {
                enabled: true,
                max_disk_gb: 25,
                ciphertext_only: true,
                forward: true,
                paying_only: false,
                cashu_mints: Vec::new(),
                tariff_msat_per_mb: 100,
                peer_credit_sell_sat: Some(1),
            },
            ..GatewayP2pConfig::default()
        };
        gw.normalize();
        crate::gateway_p2p::save_gateway_p2p_config(dir.path(), &gw).unwrap();

        // Without credit.sqlite initialized, EmbeddedHashtreeHost still starts cleanly
        // (omitting uninitialized credit rail) while activating PaidDemandCache settings,
        // and paid_cache_overview surfaces a clear setup warning.
        let overview = paid_cache_overview(dir.path()).unwrap();
        assert!(overview.config.enabled);
        assert!(!overview.active);
        assert!(
            overview
                .warning
                .as_deref()
                .unwrap_or("")
                .contains("credit.sqlite")
        );

        let host = crate::daemon::EmbeddedHashtreeHost::start(dir.path(), &cfg).unwrap();
        let base_url = host.status().base_url.clone();

        let settings_raw = std::fs::read_to_string(
            embedded_hashtree_state_root_in(dir.path())
                .join("config")
                .join("browser_settings.json"),
        )
        .unwrap();
        let settings: Value = serde_json::from_str(&settings_raw).unwrap();
        assert_eq!(settings["storageMaxSizeGb"], json!(25));
        assert_eq!(settings["torrentSeeder"]["enabled"], json!(true));
        assert_eq!(settings["torrentSeeder"]["retain_paid_hashes"], json!(true));
        assert_eq!(settings["torrentSeeder"]["max_disk_gb"], json!(25));

        let rt = tokio::runtime::Runtime::new().unwrap();
        let node_status: Value = rt.block_on(async {
            reqwest::Client::new()
                .get(format!("{base_url}/api/node/status"))
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap()
        });
        assert_eq!(node_status["settings"]["retainPaidHashes"], json!(true));
        assert_eq!(node_status["settings"]["maxDiskGb"], json!(25));
    }
}
