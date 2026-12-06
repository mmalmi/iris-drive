//! Fixed-term prepaid storage lease client and durable local audit log for Iris Drive.
//!
//! Speaks the `htree` storage lease HTTP contract (`/storage/terms`, `/storage/quote`,
//! `/storage/purchase`, `/storage/grants`) while keeping all Drive recovery roots and
//! decryption keys strictly on the client.
//!
//! Lease state is persisted under `<config_dir>/storage-leases/` (separate from any
//! paid-retrieval account state) and Cashu sends are tagged `purpose = "storage-lease"`
//! with `request_id = "lease:<purchase_id>"`.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use base64::Engine;
use hashtree_core::sha256;
use nostr_sdk::{EventBuilder, Keys, Kind, Tag, TagKind, Timestamp};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::process::Command as TokioCommand;
use uuid::Uuid;

use crate::backup_ops::{add_blossom_server, normalize_blossom_url};
use crate::paths::key_path_in;

const BLOSSOM_AUTH_KIND: u16 = 24242;
const LEASE_WAL_HEADER: &str = "IRIS-DRIVE-LEASE-WAL-V1";
const STORAGE_LEASES_DIR: &str = "storage-leases";
const PURCHASES_WAL_FILE: &str = "purchases.wal";
const TERMS_CACHE_FILE: &str = "terms-cache.json";
const GRANTS_CACHE_FILE: &str = "grants-cache.json";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreTerms {
    #[serde(default)]
    pub grace_secs: u64,
    #[serde(default)]
    pub included_restore_bytes: Option<u64>,
    #[serde(default)]
    pub egress_msat_per_mib: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoragePlanOffer {
    pub plan_id: String,
    pub label: String,
    pub bucket: String,
    pub quota_bytes: u64,
    pub term_secs: u64,
    pub price_sat: u64,
    #[serde(default)]
    pub restore_terms: RestoreTerms,
    #[serde(default)]
    pub available_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageTermsResponse {
    pub provider_id: String,
    pub accepted_mints: Vec<String>,
    pub quote_ttl_secs: u64,
    pub plans: Vec<StoragePlanOffer>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageQuote {
    pub quote_id: String,
    pub provider_id: String,
    pub bucket: String,
    pub store_id: String,
    pub quota_bytes: u64,
    pub term_secs: u64,
    pub grace_secs: u64,
    pub price_sat: u64,
    pub created_at: u64,
    pub valid_until: u64,
    #[serde(default)]
    pub restore_terms: RestoreTerms,
    pub accepted_mints: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renew_grant_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteGrantRecord {
    pub grant_id: String,
    pub bucket: String,
    pub store_id: String,
    pub quota_bytes: u64,
    #[serde(default)]
    pub used_bytes: u64,
    #[serde(default)]
    pub expires_at: Option<u64>,
    #[serde(default)]
    pub grace_until: Option<u64>,
    #[serde(default)]
    pub restore_terms: RestoreTerms,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteGrantStatus {
    pub grant_id: String,
    pub bucket: String,
    pub store_id: String,
    pub quota_bytes: u64,
    #[serde(default)]
    pub used_bytes: u64,
    #[serde(default)]
    pub reserved_bytes: u64,
    pub state: String,
    #[serde(default)]
    pub expires_at: Option<u64>,
    #[serde(default)]
    pub grace_until: Option<u64>,
    #[serde(default)]
    pub restore_terms: RestoreTerms,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PurchaseOutcome {
    pub purchase_id: String,
    pub quote_id: String,
    pub grant: RemoteGrantRecord,
    pub paid_sat: u64,
    #[serde(default)]
    pub replayed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DrivePurchaseStatus {
    PendingSend,
    TokenPrepared,
    Activated,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DrivePurchaseRecord {
    pub purchase_id: String,
    pub server_url: String,
    pub quote_id: String,
    pub plan_id: String,
    pub mint_url: String,
    pub price_sat: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renew_grant_id: Option<String>,
    pub status: DrivePurchaseStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<String>,
    #[serde(default)]
    pub send_fee_sat: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grant_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grace_until: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageLeaseOverview {
    pub terms_by_server: BTreeMap<String, StorageTermsResponse>,
    pub grants_by_server: BTreeMap<String, Vec<RemoteGrantStatus>>,
    pub purchases: Vec<DrivePurchaseRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeaseWalletToken {
    pub mint_url: String,
    pub token: String,
    pub amount_sat: u64,
    pub send_fee_sat: u64,
    pub operation_id: String,
}

#[async_trait]
pub trait LeaseWalletAdapter: Send + Sync {
    async fn send_request(
        &self,
        request_id: &str,
        mint_url: &str,
        amount_sat: u64,
        max_fee_sat: u64,
    ) -> Result<LeaseWalletToken>;

    async fn recover_send(&self, request_id: &str) -> Result<Option<LeaseWalletToken>>;

    async fn revoke_payment(&self, mint_url: &str, operation_id: &str) -> Result<()>;
}

/// Default Cashu lease wallet adapter backed by the durable `htree-cashu` helper.
#[derive(Debug, Clone)]
pub struct HtreeCashuLeaseWallet {
    helper_path: PathBuf,
    data_dir: PathBuf,
}

impl HtreeCashuLeaseWallet {
    pub fn discover(data_dir: impl Into<PathBuf>) -> Result<Self> {
        let data_dir = data_dir.into();
        for env_key in [
            "CASHU_SERVICE_HELPER",
            "HTREE_CASHU_HELPER",
            "CARGO_BIN_EXE_htree-cashu",
        ] {
            if let Ok(path) = std::env::var(env_key) {
                let candidate = PathBuf::from(path);
                if candidate.is_file() {
                    return Ok(Self {
                        helper_path: candidate,
                        data_dir,
                    });
                }
            }
        }
        let bin_name = if cfg!(windows) {
            "htree-cashu.exe"
        } else {
            "htree-cashu"
        };
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            let sibling = dir.join(bin_name);
            if sibling.is_file() {
                return Ok(Self {
                    helper_path: sibling,
                    data_dir,
                });
            }
        }
        Ok(Self {
            helper_path: PathBuf::from(bin_name),
            data_dir,
        })
    }

    async fn run_json(&self, args: &[OsString]) -> Result<Value> {
        let output = TokioCommand::new(&self.helper_path)
            .arg("--data-dir")
            .arg(&self.data_dir)
            .args(args)
            .output()
            .await
            .with_context(|| {
                format!(
                    "launching Cashu wallet helper '{}' (install htree-cashu or set CASHU_SERVICE_HELPER)",
                    self.helper_path.display()
                )
            })?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            bail!(
                "Cashu wallet helper exited with {}: {}",
                output.status,
                stderr.trim()
            );
        }
        serde_json::from_slice(&output.stdout).context("parsing Cashu helper JSON")
    }
}

#[async_trait]
impl LeaseWalletAdapter for HtreeCashuLeaseWallet {
    async fn send_request(
        &self,
        request_id: &str,
        mint_url: &str,
        amount_sat: u64,
        max_fee_sat: u64,
    ) -> Result<LeaseWalletToken> {
        let reply = self
            .run_json(&[
                OsString::from("internal"),
                OsString::from("send-request"),
                OsString::from("--request-id"),
                OsString::from(request_id),
                OsString::from("--mint"),
                OsString::from(mint_url),
                OsString::from("--amount-sat"),
                OsString::from(amount_sat.to_string()),
                OsString::from("--max-fee-sat"),
                OsString::from(max_fee_sat.to_string()),
                OsString::from("--purpose"),
                OsString::from("storage-lease"),
            ])
            .await?;
        match reply["status"].as_str().unwrap_or("") {
            "ok" => parse_wallet_token(&reply),
            status => bail!(
                "Cashu send failed ({status}): {}",
                reply["error"].as_str().unwrap_or("unknown error")
            ),
        }
    }

    async fn recover_send(&self, request_id: &str) -> Result<Option<LeaseWalletToken>> {
        let reply = self
            .run_json(&[
                OsString::from("internal"),
                OsString::from("recover-send"),
                OsString::from("--request-id"),
                OsString::from(request_id),
            ])
            .await?;
        match reply["status"].as_str().unwrap_or("") {
            "found" => Ok(Some(parse_wallet_token(&reply)?)),
            "not_found" => Ok(None),
            other => bail!("unexpected recover-send status: {other}"),
        }
    }

    async fn revoke_payment(&self, mint_url: &str, operation_id: &str) -> Result<()> {
        let _ = self
            .run_json(&[
                OsString::from("internal"),
                OsString::from("revoke"),
                OsString::from("--mint"),
                OsString::from(mint_url),
                OsString::from("--operation-id"),
                OsString::from(operation_id),
            ])
            .await?;
        Ok(())
    }
}

fn parse_wallet_token(reply: &Value) -> Result<LeaseWalletToken> {
    Ok(LeaseWalletToken {
        mint_url: reply["mint_url"]
            .as_str()
            .context("missing mint_url in wallet reply")?
            .to_string(),
        token: reply["token"]
            .as_str()
            .context("missing token in wallet reply")?
            .to_string(),
        amount_sat: reply["amount_sat"]
            .as_u64()
            .context("missing amount_sat in wallet reply")?,
        send_fee_sat: reply["send_fee_sat"].as_u64().unwrap_or(0),
        operation_id: reply["operation_id"]
            .as_str()
            .context("missing operation_id in wallet reply")?
            .to_string(),
    })
}

fn http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .context("building storage lease HTTP client")
}

fn signed_lease_auth(keys: &Keys, action: &str) -> Result<String> {
    let expires = Timestamp::now().as_secs() + 300;
    let event = EventBuilder::new(Kind::Custom(BLOSSOM_AUTH_KIND), "")
        .tags([
            Tag::custom(TagKind::Custom("t".into()), [action]),
            Tag::custom(TagKind::Custom("expiration".into()), [expires.to_string()]),
        ])
        .sign_with_keys(keys)?;
    Ok(format!(
        "Nostr {}",
        base64::engine::general_purpose::STANDARD.encode(serde_json::to_vec(&event)?)
    ))
}

fn lease_keys(config_dir: &Path) -> Result<Keys> {
    let device = crate::AppKey::load(key_path_in(config_dir)).context("loading Drive app key")?;
    Ok(device.keys().clone())
}

pub async fn fetch_and_cache_terms(
    config_dir: &Path,
    server_url: &str,
) -> Result<StorageTermsResponse> {
    let base = normalize_blossom_url(server_url)?;
    let resp = http_client()?
        .get(format!("{base}/storage/terms"))
        .send()
        .await
        .context("querying /storage/terms")?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        bail!("GET /storage/terms failed ({status}): {text}");
    }
    let terms: StorageTermsResponse =
        serde_json::from_str(&text).context("parsing /storage/terms JSON")?;
    let mut cache = load_terms_cache(config_dir)?;
    cache.insert(base, terms.clone());
    save_json_cache(&lease_dir(config_dir).join(TERMS_CACHE_FILE), &cache)?;
    Ok(terms)
}

pub async fn refresh_grants(config_dir: &Path, server_url: &str) -> Result<Vec<RemoteGrantStatus>> {
    #[derive(Deserialize)]
    struct GrantsEnvelope {
        grants: Vec<RemoteGrantStatus>,
    }
    let base = normalize_blossom_url(server_url)?;
    let keys = lease_keys(config_dir)?;
    let auth = signed_lease_auth(&keys, "lease-status")?;
    let resp = http_client()?
        .get(format!("{base}/storage/grants"))
        .header("Authorization", auth)
        .send()
        .await
        .context("querying /storage/grants")?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        bail!("GET /storage/grants failed ({status}): {text}");
    }
    let parsed: GrantsEnvelope =
        serde_json::from_str(&text).context("parsing /storage/grants JSON")?;
    let mut cache = load_grants_cache(config_dir)?;
    cache.insert(base, parsed.grants.clone());
    save_json_cache(&lease_dir(config_dir).join(GRANTS_CACHE_FILE), &cache)?;
    Ok(parsed.grants)
}

pub async fn purchase_lease(
    config_dir: &Path,
    server_url: &str,
    plan_id: &str,
    preferred_mint: Option<&str>,
    max_fee_sat: u64,
    explicit_purchase_id: Option<String>,
) -> Result<PurchaseOutcome> {
    let wallet = HtreeCashuLeaseWallet::discover(config_dir)?;
    purchase_or_renew_with_wallet(
        config_dir,
        server_url,
        plan_id,
        None,
        preferred_mint,
        max_fee_sat,
        explicit_purchase_id,
        &wallet,
    )
    .await
}

pub async fn renew_lease(
    config_dir: &Path,
    server_url: &str,
    grant_id: &str,
    plan_id: &str,
    preferred_mint: Option<&str>,
    max_fee_sat: u64,
    explicit_purchase_id: Option<String>,
) -> Result<PurchaseOutcome> {
    let wallet = HtreeCashuLeaseWallet::discover(config_dir)?;
    purchase_or_renew_with_wallet(
        config_dir,
        server_url,
        plan_id,
        Some(grant_id.to_string()),
        preferred_mint,
        max_fee_sat,
        explicit_purchase_id,
        &wallet,
    )
    .await
}

pub async fn purchase_or_renew_with_wallet<W: LeaseWalletAdapter>(
    config_dir: &Path,
    server_url: &str,
    plan_id: &str,
    renew_grant_id: Option<String>,
    preferred_mint: Option<&str>,
    max_fee_sat: u64,
    explicit_purchase_id: Option<String>,
    wallet: &W,
) -> Result<PurchaseOutcome> {
    let base = normalize_blossom_url(server_url)?;
    let keys = lease_keys(config_dir)?;
    let purchase_id = explicit_purchase_id.unwrap_or_else(|| format!("lease-{}", Uuid::new_v4()));

    // If this purchase_id already has a local record, resume it idempotently
    // rather than issuing a second quote or spending a second token!
    if let Some(existing) = load_purchase_map(config_dir)?.remove(&purchase_id) {
        return resume_existing_purchase(config_dir, &keys, existing, max_fee_sat, wallet).await;
    }

    let quote = request_quote(&base, &keys, plan_id, renew_grant_id.clone()).await?;
    let mint_url = select_mint(&quote.accepted_mints, preferred_mint)?;

    let record = DrivePurchaseRecord {
        purchase_id: purchase_id.clone(),
        server_url: base,
        quote_id: quote.quote_id,
        plan_id: plan_id.to_string(),
        mint_url,
        price_sat: quote.price_sat,
        renew_grant_id,
        status: DrivePurchaseStatus::PendingSend,
        token: None,
        operation_id: None,
        send_fee_sat: 0,
        grant_id: None,
        quota_bytes: Some(quote.quota_bytes),
        expires_at: None,
        grace_until: None,
        last_error: None,
        updated_at: now_unix(),
    };
    append_purchase_record(config_dir, &record)?;
    resume_existing_purchase(config_dir, &keys, record, max_fee_sat, wallet).await
}

pub async fn retry_purchase_with_wallet<W: LeaseWalletAdapter>(
    config_dir: &Path,
    purchase_id: &str,
    max_fee_sat: u64,
    wallet: &W,
) -> Result<PurchaseOutcome> {
    let keys = lease_keys(config_dir)?;
    let record = load_purchase_map(config_dir)?
        .remove(purchase_id)
        .ok_or_else(|| anyhow::anyhow!("unknown local lease purchase '{purchase_id}'"))?;
    resume_existing_purchase(config_dir, &keys, record, max_fee_sat, wallet).await
}

async fn resume_existing_purchase<W: LeaseWalletAdapter>(
    config_dir: &Path,
    keys: &Keys,
    mut record: DrivePurchaseRecord,
    max_fee_sat: u64,
    wallet: &W,
) -> Result<PurchaseOutcome> {
    let wallet_req_id = format!("lease:{}", record.purchase_id);
    let token = if let Some(tok) = record.token.clone() {
        tok
    } else {
        let sent = match wallet.recover_send(&wallet_req_id).await? {
            Some(recovered) => recovered,
            None => {
                wallet
                    .send_request(
                        &wallet_req_id,
                        &record.mint_url,
                        record.price_sat,
                        max_fee_sat,
                    )
                    .await?
            }
        };
        record.status = DrivePurchaseStatus::TokenPrepared;
        record.token = Some(sent.token.clone());
        record.operation_id = Some(sent.operation_id);
        record.send_fee_sat = sent.send_fee_sat;
        record.updated_at = now_unix();
        append_purchase_record(config_dir, &record)?;
        sent.token
    };

    let auth = signed_lease_auth(keys, "lease-purchase")?;
    let resp = http_client()?
        .post(format!("{}/storage/purchase", record.server_url))
        .header("Authorization", auth)
        .json(&serde_json::json!({
            "purchase_id": record.purchase_id,
            "quote_id": record.quote_id,
            "mint_url": record.mint_url,
            "token": token,
        }))
        .send()
        .await
        .context("posting /storage/purchase")?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();

    if status.is_success() {
        let outcome: PurchaseOutcome =
            serde_json::from_str(&text).context("parsing /storage/purchase JSON")?;
        record.status = DrivePurchaseStatus::Activated;
        record.grant_id = Some(outcome.grant.grant_id.clone());
        record.quota_bytes = Some(outcome.grant.quota_bytes);
        record.expires_at = outcome.grant.expires_at;
        record.grace_until = outcome.grant.grace_until;
        record.last_error = None;
        record.updated_at = now_unix();
        append_purchase_record(config_dir, &record)?;
        // Register the leased Blossom destination automatically so Drive can sync & audit it.
        let _ = add_blossom_server(config_dir, &record.server_url);
        // Best-effort refresh of live grant list so UI shows up-to-date terms immediately.
        let _ = refresh_grants(config_dir, &record.server_url).await;
        return Ok(outcome);
    }

    if status.is_server_error() && status != reqwest::StatusCode::INSUFFICIENT_STORAGE {
        record.last_error = Some(format!("{status}: {text}"));
        record.updated_at = now_unix();
        append_purchase_record(config_dir, &record)?;
        bail!("POST /storage/purchase temporarily failed ({status}); safe to retry: {text}");
    }

    if let Some(op_id) = record.operation_id.as_deref() {
        let _ = wallet.revoke_payment(&record.mint_url, op_id).await;
    }
    record.status = DrivePurchaseStatus::Failed;
    record.last_error = Some(format!("{status}: {text}"));
    record.updated_at = now_unix();
    append_purchase_record(config_dir, &record)?;
    bail!("POST /storage/purchase rejected ({status}): {text}")
}

async fn request_quote(
    base: &str,
    keys: &Keys,
    plan_id: &str,
    renew_grant_id: Option<String>,
) -> Result<StorageQuote> {
    let auth = signed_lease_auth(keys, "lease-quote")?;
    let resp = http_client()?
        .post(format!("{base}/storage/quote"))
        .header("Authorization", auth)
        .json(&serde_json::json!({
            "plan_id": plan_id,
            "renew_grant_id": renew_grant_id,
        }))
        .send()
        .await
        .context("posting /storage/quote")?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        bail!("POST /storage/quote failed ({status}): {text}");
    }
    serde_json::from_str(&text).context("parsing /storage/quote JSON")
}

pub fn load_lease_overview(config_dir: &Path) -> Result<StorageLeaseOverview> {
    let terms_by_server = load_terms_cache(config_dir)?;
    let grants_by_server = load_grants_cache(config_dir)?;
    let mut purchases: Vec<DrivePurchaseRecord> =
        load_purchase_map(config_dir)?.into_values().collect();
    purchases.sort_by_key(|a| std::cmp::Reverse(a.updated_at));
    Ok(StorageLeaseOverview {
        terms_by_server,
        grants_by_server,
        purchases,
    })
}

fn select_mint(accepted: &[String], preferred: Option<&str>) -> Result<String> {
    let normalize = |url: &str| url.trim().trim_end_matches('/').to_ascii_lowercase();
    if let Some(pref) = preferred.filter(|p| !p.trim().is_empty()) {
        let norm_pref = normalize(pref);
        if let Some(found) = accepted.iter().find(|m| normalize(m) == norm_pref) {
            return Ok(found.clone());
        }
        bail!("mint '{pref}' is not accepted by storage provider");
    }
    accepted
        .first()
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("storage provider advertises no accepted mints"))
}

fn lease_dir(config_dir: &Path) -> PathBuf {
    config_dir.join(STORAGE_LEASES_DIR)
}

fn ensure_private_lease_dir(config_dir: &Path) -> Result<PathBuf> {
    let dir = lease_dir(config_dir);
    fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    }
    Ok(dir)
}

fn set_private_file(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = path;
}

fn load_purchase_map(config_dir: &Path) -> Result<BTreeMap<String, DrivePurchaseRecord>> {
    let path = lease_dir(config_dir).join(PURCHASES_WAL_FILE);
    let mut map = BTreeMap::new();
    if !path.exists() {
        return Ok(map);
    }
    let file = File::open(&path)?;
    let mut lines = BufReader::new(file).lines();
    let Some(first) = lines.next() else {
        return Ok(map);
    };
    if first?.trim() != LEASE_WAL_HEADER {
        bail!("corrupt Drive storage-leases WAL header");
    }
    for line_res in lines {
        let Ok(line) = line_res else { break };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((checksum, payload)) = trimmed.split_once('\t') else {
            break;
        };
        if checksum != hex::encode(sha256(payload.as_bytes())) {
            break;
        }
        let Ok(rec) = serde_json::from_str::<DrivePurchaseRecord>(payload) else {
            break;
        };
        map.insert(rec.purchase_id.clone(), rec);
    }
    Ok(map)
}

fn append_purchase_record(config_dir: &Path, rec: &DrivePurchaseRecord) -> Result<()> {
    let dir = ensure_private_lease_dir(config_dir)?;
    let path = dir.join(PURCHASES_WAL_FILE);
    let needs_header = !path.exists() || fs::metadata(&path).map_or(0, |m| m.len()) == 0;
    let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
    set_private_file(&path);
    if needs_header {
        writeln!(file, "{LEASE_WAL_HEADER}")?;
    }
    let payload = serde_json::to_string(rec)?;
    let checksum = hex::encode(sha256(payload.as_bytes()));
    writeln!(file, "{checksum}\t{payload}")?;
    file.sync_all()?;
    Ok(())
}

fn load_terms_cache(config_dir: &Path) -> Result<BTreeMap<String, StorageTermsResponse>> {
    let path = lease_dir(config_dir).join(TERMS_CACHE_FILE);
    if !path.exists() {
        return Ok(BTreeMap::new());
    }
    let text = fs::read_to_string(&path)?;
    Ok(serde_json::from_str(&text).unwrap_or_default())
}

fn load_grants_cache(config_dir: &Path) -> Result<BTreeMap<String, Vec<RemoteGrantStatus>>> {
    let path = lease_dir(config_dir).join(GRANTS_CACHE_FILE);
    if !path.exists() {
        return Ok(BTreeMap::new());
    }
    let text = fs::read_to_string(&path)?;
    Ok(serde_json::from_str(&text).unwrap_or_default())
}

fn save_json_cache<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
        }
    }
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    set_private_file(temp.path());
    temp.write_all(&serde_json::to_vec_pretty(value)?)?;
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
#[path = "storage_lease_tests.rs"]
mod tests;
