use std::path::Path;

use anyhow::{Result, bail};
use clap::{Args, Subcommand};
use iris_drive_core::gateway_p2p::{
    GATEWAY_P2P_FILE, GatewayP2pConfig, GatewayStaticPeer, save_gateway_p2p_config,
    update_gateway_p2p_config,
};
use serde_json::{Value, json};

#[derive(Debug, Subcommand)]
pub(crate) enum GatewayP2pCmd {
    /// Print current embedded gateway P2P and background peer-budget settings as JSON.
    Status,
    /// Enable embedded gateway P2P connectivity.
    Enable,
    /// Disable embedded gateway P2P connectivity.
    Disable,
    /// Update gateway P2P, serverless mode, static peers, or peer resource budgets.
    Set(Box<GatewayP2pSetArgs>),
    /// Restore platform default gateway P2P and peer-budget settings.
    Reset,
}

#[derive(Debug, Args)]
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct GatewayP2pSetArgs {
    /// Run the embedded gateway with zero relays, Blossom servers, or WebSocket seeds.
    #[arg(long)]
    serverless: Option<bool>,
    /// Enable or disable direct FIPS UDP transport.
    #[arg(long)]
    udp: Option<bool>,
    /// Enable or disable FIPS LAN/mDNS peer discovery.
    #[arg(long)]
    lan: Option<bool>,
    /// Enable or disable bounded FIPS WebRTC peer transport.
    #[arg(long)]
    webrtc: Option<bool>,
    /// Enable or disable decentralized `nostr-pubsub` + `nostr-event-index` over FIPS.
    #[arg(long)]
    nostr_pubsub: Option<bool>,
    /// Allow gateway cache misses to fetch blobs from FIPS peers.
    #[arg(long)]
    fetch_from_peers: Option<bool>,
    /// Maximum concurrent FIPS WebRTC peer connections (1..=8).
    #[arg(long)]
    webrtc_max_connections: Option<usize>,
    /// Maximum concurrent unconfigured peers in open discovery (0..=16).
    #[arg(long)]
    open_discovery_max_pending: Option<usize>,
    /// Maximum inbound routed `nostr-pubsub` peers (0..=32).
    #[arg(long)]
    max_inbound_routed_pubsub_peers: Option<usize>,
    /// Enable or disable background peer upload/concurrency limits.
    #[arg(long)]
    budget_enabled: Option<bool>,
    /// Stranger free upload cap in KiB/s (0 = unlimited).
    #[arg(long)]
    baseline_kib: Option<u64>,
    /// Aggregate stranger free upload cap in KiB/s (0 = unlimited).
    #[arg(long)]
    global_baseline_kib: Option<u64>,
    /// Mutually helpful peer upload cap in KiB/s (0 = unlimited).
    #[arg(long)]
    helpful_kib: Option<u64>,
    /// Cashu-paying or peer-credited peer upload cap in KiB/s (0 = unlimited).
    #[arg(long)]
    paying_kib: Option<u64>,
    /// Allow strangers to trigger multihop forwarding (default: false).
    #[arg(long)]
    baseline_allow_forwarding: Option<bool>,
    /// Add or update a static FIPS peer (`npub1...` or `npub1...=host:port[,host:port]`).
    #[arg(long = "add-peer", value_name = "NPUB[=ADDRS]")]
    add_peers: Vec<String>,
    /// Remove all configured static FIPS peers before applying `--add-peer`.
    #[arg(long)]
    clear_peers: bool,
    /// Allow an npub to seed blobs via signed BUD-01 `PUT /upload`.
    #[arg(long = "allow-write-npub", value_name = "NPUB")]
    allow_write_npubs: Vec<String>,
    /// Clear all extra allowed write npubs before applying `--allow-write-npub`.
    #[arg(long)]
    clear_allowed_write_npubs: bool,
    /// Opt into earning sats with spare ciphertext cache storage.
    #[arg(long)]
    paid_cache: Option<bool>,
    /// Maximum disk space for cached paid hashes, in GB (1..=10000).
    #[arg(long)]
    paid_cache_gb: Option<u64>,
    /// Enforce strict ciphertext-only paid cache storage (default: true).
    #[arg(long)]
    paid_cache_ciphertext_only: Option<bool>,
    /// Enable budget-gated multihop HTL forwarding for paid cache misses.
    #[arg(long)]
    paid_cache_forward: Option<bool>,
    /// Serve cached paid blobs only to paying peers over FIPS.
    #[arg(long)]
    paid_cache_paying_only: Option<bool>,
    /// Add a Cashu mint URL for paid cache earning.
    #[arg(long = "paid-cache-mint", value_name = "URL")]
    paid_cache_mints: Vec<String>,
    /// Clear existing paid-cache Cashu mints before applying `--paid-cache-mint`.
    #[arg(long)]
    clear_paid_cache_mints: bool,
    /// Paid cache price in millisats per MiB (default: 100).
    #[arg(long)]
    paid_cache_msat_per_mb: Option<u64>,
    /// Optional peer-credit price per blob in sats (0 disables peer credit).
    #[arg(long)]
    paid_cache_credit_sat: Option<u64>,
}

pub(crate) fn gateway_p2p_status(config_dir: &Path) -> Value {
    match GatewayP2pConfig::load(config_dir) {
        Ok(config) => json!({
            "config_path": config_dir.join(GATEWAY_P2P_FILE).display().to_string(),
            "enabled": config.enabled,
            "serverless": config.serverless,
            "enable_udp": config.enable_udp,
            "enable_lan_discovery": config.enable_lan_discovery,
            "enable_webrtc": config.enable_webrtc,
            "enable_nostr_pubsub": config.enable_nostr_pubsub,
            "fetch_from_peers": config.fetch_from_peers,
            "webrtc_max_connections": config.webrtc_max_connections,
            "open_discovery_max_pending": config.open_discovery_max_pending,
            "max_inbound_routed_pubsub_peers": config.max_inbound_routed_pubsub_peers,
            "static_peer_count": config.static_peers.len(),
            "allowed_write_npub_count": config.allowed_write_npubs.len(),
            "paid_retrieval_configured": config.paid_retrieval.is_some(),
            "paid_cache": config.paid_cache,
            "background_budget": config.background_budget,
        }),
        Err(error) => json!({
            "error": format!("loading gateway P2P settings: {error:#}"),
        }),
    }
}

pub(crate) fn cmd_gateway_p2p(config_dir: &Path, command: Option<GatewayP2pCmd>) -> Result<()> {
    let command = command.unwrap_or(GatewayP2pCmd::Status);
    let (config, restart_required) = match command {
        GatewayP2pCmd::Status => (GatewayP2pConfig::load(config_dir)?, false),
        GatewayP2pCmd::Enable => (
            update_gateway_p2p_config(config_dir, |cfg| {
                cfg.enabled = true;
                Ok(())
            })?,
            true,
        ),
        GatewayP2pCmd::Disable => (
            update_gateway_p2p_config(config_dir, |cfg| {
                cfg.enabled = false;
                Ok(())
            })?,
            true,
        ),
        GatewayP2pCmd::Reset => (
            save_gateway_p2p_config(config_dir, &GatewayP2pConfig::default())?,
            true,
        ),
        GatewayP2pCmd::Set(args) => (apply_set_args(config_dir, &args)?, true),
    };
    println!(
        "{}",
        json!({
            "config_path": config_dir.join(GATEWAY_P2P_FILE).display().to_string(),
            "restart_required": restart_required,
            "gateway_p2p": config,
        })
    );
    Ok(())
}

fn apply_set_args(config_dir: &Path, args: &GatewayP2pSetArgs) -> Result<GatewayP2pConfig> {
    update_gateway_p2p_config(config_dir, |cfg| {
        if let Some(value) = args.serverless {
            cfg.serverless = value;
        }
        if let Some(value) = args.udp {
            cfg.enable_udp = value;
        }
        if let Some(value) = args.lan {
            cfg.enable_lan_discovery = value;
        }
        if let Some(value) = args.webrtc {
            cfg.enable_webrtc = value;
        }
        if let Some(value) = args.nostr_pubsub {
            cfg.enable_nostr_pubsub = value;
        }
        if let Some(value) = args.fetch_from_peers {
            cfg.fetch_from_peers = value;
        }
        if let Some(value) = args.webrtc_max_connections {
            cfg.webrtc_max_connections = value;
        }
        if let Some(value) = args.open_discovery_max_pending {
            cfg.open_discovery_max_pending = value;
        }
        if let Some(value) = args.max_inbound_routed_pubsub_peers {
            cfg.max_inbound_routed_pubsub_peers = value;
        }
        if let Some(value) = args.budget_enabled {
            cfg.background_budget.enabled = value;
        }
        if let Some(value) = args.baseline_kib {
            cfg.background_budget.baseline_upload_kib_per_sec = value;
        }
        if let Some(value) = args.global_baseline_kib {
            cfg.background_budget.global_baseline_upload_kib_per_sec = value;
        }
        if let Some(value) = args.helpful_kib {
            cfg.background_budget.helpful_upload_kib_per_sec = value;
        }
        if let Some(value) = args.paying_kib {
            cfg.background_budget.paying_upload_kib_per_sec = value;
        }
        if let Some(value) = args.baseline_allow_forwarding {
            cfg.background_budget.baseline_allow_forwarding = value;
        }
        if args.clear_peers {
            cfg.static_peers.clear();
        }
        for spec in &args.add_peers {
            let parsed = parse_static_peer_spec(spec)?;
            if let Some(existing) = cfg
                .static_peers
                .iter_mut()
                .find(|entry| entry.npub == parsed.npub)
            {
                existing.udp_addresses = parsed.udp_addresses;
            } else {
                cfg.static_peers.push(parsed);
            }
        }
        if args.clear_allowed_write_npubs {
            cfg.allowed_write_npubs.clear();
        }
        for npub in &args.allow_write_npubs {
            cfg.allowed_write_npubs.push(npub.trim().to_owned());
        }
        if let Some(value) = args.paid_cache {
            cfg.paid_cache.enabled = value;
        }
        if let Some(value) = args.paid_cache_gb {
            cfg.paid_cache.max_disk_gb = value;
        }
        if let Some(value) = args.paid_cache_ciphertext_only {
            cfg.paid_cache.ciphertext_only = value;
        }
        if let Some(value) = args.paid_cache_forward {
            cfg.paid_cache.forward = value;
        }
        if let Some(value) = args.paid_cache_paying_only {
            cfg.paid_cache.paying_only = value;
        }
        if args.clear_paid_cache_mints {
            cfg.paid_cache.cashu_mints.clear();
        }
        for mint in &args.paid_cache_mints {
            cfg.paid_cache.cashu_mints.push(mint.trim().to_owned());
        }
        if let Some(value) = args.paid_cache_msat_per_mb {
            cfg.paid_cache.tariff_msat_per_mb = value;
        }
        if let Some(value) = args.paid_cache_credit_sat {
            cfg.paid_cache.peer_credit_sell_sat = (value > 0).then_some(value);
        }
        Ok(())
    })
}

fn parse_static_peer_spec(raw: &str) -> Result<GatewayStaticPeer> {
    let (npub, addrs) = match raw.split_once('=') {
        Some((npub, rest)) => (
            npub.trim(),
            rest.split(',')
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(str::to_owned)
                .collect(),
        ),
        None => (raw.trim(), Vec::new()),
    };
    if !npub.starts_with("npub1") {
        bail!("static peer `{raw}` must start with npub1...");
    }
    Ok(GatewayStaticPeer {
        npub: npub.to_owned(),
        udp_addresses: addrs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_set_and_reset_roundtrip_gateway_p2p_config() {
        let dir = tempfile::tempdir().unwrap();
        let peer_npub = iris_drive_core::gateway::IRIS_SITES_PORTAL_NPUB;
        let args = GatewayP2pSetArgs {
            serverless: Some(true),
            udp: Some(true),
            lan: Some(false),
            webrtc: Some(false),
            nostr_pubsub: Some(true),
            fetch_from_peers: Some(true),
            webrtc_max_connections: Some(2),
            open_discovery_max_pending: Some(1),
            max_inbound_routed_pubsub_peers: Some(4),
            budget_enabled: Some(true),
            baseline_kib: Some(64),
            global_baseline_kib: Some(128),
            helpful_kib: Some(2048),
            paying_kib: Some(16384),
            baseline_allow_forwarding: Some(false),
            add_peers: vec![format!("{peer_npub}=127.0.0.1:2121")],
            clear_peers: false,
            allow_write_npubs: vec![peer_npub.to_owned()],
            clear_allowed_write_npubs: false,
            paid_cache: Some(true),
            paid_cache_gb: Some(50),
            paid_cache_ciphertext_only: Some(true),
            paid_cache_forward: Some(true),
            paid_cache_paying_only: Some(false),
            paid_cache_mints: vec!["https://mint.minibits.cash/Bitcoin".to_owned()],
            clear_paid_cache_mints: false,
            paid_cache_msat_per_mb: Some(200),
            paid_cache_credit_sat: Some(1),
        };
        let saved = apply_set_args(dir.path(), &args).unwrap();
        assert!(saved.serverless);
        assert!(!saved.enable_webrtc);
        assert_eq!(saved.background_budget.baseline_upload_kib_per_sec, 64);
        assert_eq!(saved.background_budget.paying_upload_kib_per_sec, 16384);
        assert_eq!(saved.static_peers.len(), 1);
        assert_eq!(
            saved.static_peers[0].udp_addresses,
            vec!["127.0.0.1:2121".to_owned()]
        );
        assert_eq!(saved.allowed_write_npubs, vec![peer_npub.to_owned()]);
        assert!(saved.paid_cache.enabled);
        assert_eq!(saved.paid_cache.max_disk_gb, 50);
        assert!(saved.paid_cache.ciphertext_only);
        assert_eq!(
            saved.paid_cache.cashu_mints,
            vec!["https://mint.minibits.cash/Bitcoin".to_owned()]
        );
        assert_eq!(saved.paid_cache.tariff_msat_per_mb, 200);
        assert_eq!(saved.paid_cache.peer_credit_sell_sat, Some(1));

        let status = gateway_p2p_status(dir.path());
        assert_eq!(status["serverless"], true);
        assert_eq!(status["static_peer_count"], 1);
        assert_eq!(
            status["background_budget"]["paying_upload_kib_per_sec"],
            16384
        );
        assert_eq!(status["paid_cache"]["enabled"], true);
        assert_eq!(status["paid_cache"]["max_disk_gb"], 50);
    }
}
