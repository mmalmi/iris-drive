use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path as AxumPath, State},
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::{get, post, put},
};
use base64::Engine;
use hashtree_core::{DirEntry, HashTree, HashTreeConfig, LinkType, MemoryStore, sha256};
use nostr_sdk::Event;
use serde_json::{Value, json};

use super::*;
use crate::backup_ops::restore_from_blossom_target;

#[derive(Default)]
struct TestLeaseServerState {
    blobs: HashMap<String, Vec<u8>>,
    owners: HashMap<String, HashSet<String>>, // pubkey_hex -> hashes
    quotes: HashMap<String, StorageQuote>,
    grants: HashMap<String, RemoteGrantStatus>,
    purchases: HashMap<String, PurchaseOutcome>,
    next_id: u64,
    fail_next_purchase_503: bool,
}

fn verify_nostr_pubkey(headers: &HeaderMap) -> Option<String> {
    let auth = headers.get("authorization")?.to_str().ok()?;
    let encoded = auth.strip_prefix("Nostr ")?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()?;
    let event: Event = serde_json::from_slice(&bytes).ok()?;
    event.verify().ok()?;
    Some(event.pubkey.to_hex())
}

async fn handle_terms() -> impl IntoResponse {
    Json(StorageTermsResponse {
        provider_id: "test-htree-node".into(),
        accepted_mints: vec!["http://127.0.0.1:3338".into()],
        quote_ttl_secs: 300,
        plans: vec![StoragePlanOffer {
            plan_id: "plan-10mb-30d".into(),
            label: "10 MB / 30d".into(),
            bucket: "hosted".into(),
            quota_bytes: 10 * 1024 * 1024,
            term_secs: 30 * 86_400,
            price_sat: 25,
            restore_terms: RestoreTerms {
                grace_secs: 7 * 86_400,
                included_restore_bytes: None,
                egress_msat_per_mib: None,
            },
            available_bytes: 100 * 1024 * 1024,
        }],
    })
}

async fn handle_quote(
    State(state): State<Arc<Mutex<TestLeaseServerState>>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    if verify_nostr_pubkey(&headers).is_none() {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error":"unauthorized"})),
        )
            .into_response();
    }
    let mut guard = state.lock().unwrap();
    guard.next_id += 1;
    let qid = format!("quote-{}", guard.next_id);
    let renew = body["renew_grant_id"].as_str().map(ToOwned::to_owned);
    let quote = StorageQuote {
        quote_id: qid.clone(),
        provider_id: "test-htree-node".into(),
        bucket: "hosted".into(),
        store_id: "default".into(),
        quota_bytes: 10 * 1024 * 1024,
        term_secs: 30 * 86_400,
        grace_secs: 7 * 86_400,
        price_sat: 25,
        created_at: 1_700_000_000,
        valid_until: 1_700_000_300,
        restore_terms: RestoreTerms {
            grace_secs: 7 * 86_400,
            ..RestoreTerms::default()
        },
        accepted_mints: vec!["http://127.0.0.1:3338".into()],
        renew_grant_id: renew,
    };
    guard.quotes.insert(qid, quote.clone());
    (StatusCode::OK, Json(quote)).into_response()
}

async fn handle_purchase(
    State(state): State<Arc<Mutex<TestLeaseServerState>>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    if verify_nostr_pubkey(&headers).is_none() {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error":"unauthorized"})),
        )
            .into_response();
    }
    let mut guard = state.lock().unwrap();
    if guard.fail_next_purchase_503 {
        guard.fail_next_purchase_503 = false;
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"error":"transient mint timeout"})),
        )
            .into_response();
    }
    let purchase_id = body["purchase_id"].as_str().unwrap_or("").to_string();
    if let Some(mut existing) = guard.purchases.get(&purchase_id).cloned() {
        existing.replayed = true;
        return (StatusCode::OK, Json(existing)).into_response();
    }
    let quote_id = body["quote_id"].as_str().unwrap_or("").to_string();
    let Some(quote) = guard.quotes.get(&quote_id).cloned() else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":"unknown quote"})),
        )
            .into_response();
    };
    let grant = if let Some(ref renew_id) = quote.renew_grant_id {
        let g = guard.grants.get_mut(renew_id).unwrap();
        let new_exp = g.expires_at.unwrap_or(1_700_000_000) + quote.term_secs;
        g.expires_at = Some(new_exp);
        g.grace_until = Some(new_exp + quote.grace_secs);
        g.clone()
    } else {
        guard.next_id += 1;
        let gid = format!("grant-{}", guard.next_id);
        let exp = 1_700_000_000 + quote.term_secs;
        let g = RemoteGrantStatus {
            grant_id: gid.clone(),
            bucket: quote.bucket,
            store_id: quote.store_id,
            quota_bytes: quote.quota_bytes,
            used_bytes: 0,
            reserved_bytes: 0,
            state: "active".into(),
            expires_at: Some(exp),
            grace_until: Some(exp + quote.grace_secs),
            restore_terms: quote.restore_terms,
        };
        guard.grants.insert(gid, g.clone());
        g
    };
    let outcome = PurchaseOutcome {
        purchase_id: purchase_id.clone(),
        quote_id,
        grant: RemoteGrantRecord {
            grant_id: grant.grant_id,
            bucket: grant.bucket,
            store_id: grant.store_id,
            quota_bytes: grant.quota_bytes,
            used_bytes: grant.used_bytes,
            expires_at: grant.expires_at,
            grace_until: grant.grace_until,
            restore_terms: grant.restore_terms,
        },
        paid_sat: quote.price_sat,
        replayed: false,
    };
    guard.purchases.insert(purchase_id, outcome.clone());
    (StatusCode::OK, Json(outcome)).into_response()
}

async fn handle_grants(
    State(state): State<Arc<Mutex<TestLeaseServerState>>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if verify_nostr_pubkey(&headers).is_none() {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error":"unauthorized"})),
        )
            .into_response();
    }
    let guard = state.lock().unwrap();
    let grants: Vec<_> = guard.grants.values().cloned().collect();
    (StatusCode::OK, Json(json!({ "grants": grants }))).into_response()
}

async fn handle_upload(
    State(state): State<Arc<Mutex<TestLeaseServerState>>>,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    let Some(pubkey) = verify_nostr_pubkey(&headers) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error":"unauthorized"})),
        )
            .into_response();
    };
    let hash_hex = hex::encode(sha256(&body));
    let len = body.len() as u64;
    let mut guard = state.lock().unwrap();
    guard.blobs.insert(hash_hex.clone(), body.to_vec());
    let newly_owned = guard
        .owners
        .entry(pubkey)
        .or_default()
        .insert(hash_hex.clone());
    if newly_owned {
        for grant in guard.grants.values_mut() {
            grant.used_bytes = grant.used_bytes.saturating_add(len);
        }
    }
    (
        StatusCode::OK,
        Json(json!({
            "sha256": hash_hex,
            "size": len,
            "type": "application/octet-stream",
            "uploaded": 1_700_000_000_u64,
            "url": format!("http://127.0.0.1/{hash_hex}"),
        })),
    )
        .into_response()
}

async fn handle_head_blob(
    State(state): State<Arc<Mutex<TestLeaseServerState>>>,
    AxumPath(hash): AxumPath<String>,
) -> impl IntoResponse {
    let hash = hash.split('.').next().unwrap_or("").to_ascii_lowercase();
    let guard = state.lock().unwrap();
    if let Some(bytes) = guard.blobs.get(&hash) {
        (
            StatusCode::OK,
            [("content-length", bytes.len().to_string())],
        )
            .into_response()
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

async fn handle_get_blob(
    State(state): State<Arc<Mutex<TestLeaseServerState>>>,
    AxumPath(hash): AxumPath<String>,
) -> impl IntoResponse {
    let hash = hash.split('.').next().unwrap_or("").to_ascii_lowercase();
    let guard = state.lock().unwrap();
    if let Some(bytes) = guard.blobs.get(&hash) {
        (StatusCode::OK, bytes.clone()).into_response()
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

async fn handle_check_owned(
    State(state): State<Arc<Mutex<TestLeaseServerState>>>,
    AxumPath(pubkey): AxumPath<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let Some(caller) = verify_nostr_pubkey(&headers) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error":"unauthorized"})),
        )
            .into_response();
    };
    if !caller.eq_ignore_ascii_case(&pubkey) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"error":"pubkey mismatch"})),
        )
            .into_response();
    }
    let hashes = body["hashes"].as_array().cloned().unwrap_or_default();
    let guard = state.lock().unwrap();
    let owned = guard.owners.get(&caller);
    let mut bits = vec![0_u8; hashes.len().div_ceil(8)];
    for (idx, item) in hashes.iter().enumerate() {
        let hex = item.as_str().unwrap_or("").to_ascii_lowercase();
        let present = guard.blobs.contains_key(&hex) && owned.is_some_and(|set| set.contains(&hex));
        if present {
            bits[idx / 8] |= 1 << (idx % 8);
        }
    }
    let encoded = base64::engine::general_purpose::STANDARD.encode(bits);
    (
        StatusCode::OK,
        Json(json!({ "count": hashes.len(), "owned": encoded })),
    )
        .into_response()
}

struct RecordingLeaseWallet {
    sends: AtomicUsize,
    tokens: Mutex<BTreeMap<String, LeaseWalletToken>>,
}

impl RecordingLeaseWallet {
    fn new() -> Self {
        Self {
            sends: AtomicUsize::new(0),
            tokens: Mutex::new(BTreeMap::new()),
        }
    }
}

#[async_trait]
impl LeaseWalletAdapter for RecordingLeaseWallet {
    async fn send_request(
        &self,
        request_id: &str,
        mint_url: &str,
        amount_sat: u64,
        _max_fee_sat: u64,
    ) -> Result<LeaseWalletToken> {
        let mut guard = self.tokens.lock().unwrap();
        if let Some(existing) = guard.get(request_id) {
            return Ok(existing.clone());
        }
        let n = self.sends.fetch_add(1, Ordering::SeqCst) + 1;
        let tok = LeaseWalletToken {
            mint_url: mint_url.to_string(),
            token: format!("cashuBtest-token-{n}"),
            amount_sat,
            send_fee_sat: 0,
            operation_id: format!("op-{n}"),
        };
        guard.insert(request_id.to_string(), tok.clone());
        Ok(tok)
    }

    async fn recover_send(&self, request_id: &str) -> Result<Option<LeaseWalletToken>> {
        Ok(self.tokens.lock().unwrap().get(request_id).cloned())
    }

    async fn revoke_payment(&self, _mint_url: &str, _operation_id: &str) -> Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn drive_lease_purchase_retry_renewal_ownership_audit_and_cold_restore() {
    let temp = tempfile::tempdir().unwrap();
    let config_dir = temp.path().join("drive-config");
    std::fs::create_dir_all(&config_dir).unwrap();
    let _app_key = crate::AppKey::load_or_generate(key_path_in(&config_dir)).unwrap();

    let server_state = Arc::new(Mutex::new(TestLeaseServerState::default()));
    let router = Router::new()
        .route("/storage/terms", get(handle_terms))
        .route("/storage/quote", post(handle_quote))
        .route("/storage/purchase", post(handle_purchase))
        .route("/storage/grants", get(handle_grants))
        .route("/upload", put(handle_upload))
        .route("/list/:pubkey/check", post(handle_check_owned))
        .route("/:hash", get(handle_get_blob).head(handle_head_blob))
        .with_state(server_state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server_task = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let server_url = format!("http://{addr}");

    // 1. Fetch & cache terms.
    let terms = fetch_and_cache_terms(&config_dir, &server_url)
        .await
        .unwrap();
    assert_eq!(terms.provider_id, "test-htree-node");
    assert_eq!(terms.plans.len(), 1);

    // 2. Purchase lease with transient 503 failure -> retry with same purchase_id settles
    //    with EXACTLY ONE wallet debit!
    let wallet = RecordingLeaseWallet::new();
    server_state.lock().unwrap().fail_next_purchase_503 = true;
    let first_err = purchase_or_renew_with_wallet(
        &config_dir,
        &server_url,
        "plan-10mb-30d",
        None,
        None,
        1,
        Some("drive-buy-1".into()),
        &wallet,
    )
    .await;
    assert!(first_err.is_err());
    assert_eq!(wallet.sends.load(Ordering::SeqCst), 1);

    let settled = retry_purchase_with_wallet(&config_dir, "drive-buy-1", 1, &wallet)
        .await
        .unwrap();
    assert_eq!(
        wallet.sends.load(Ordering::SeqCst),
        1,
        "retry must not debit wallet twice"
    );
    assert_eq!(settled.paid_sat, 25);
    let grant_id = settled.grant.grant_id.clone();

    // Replaying exact same purchase_id returns replayed=true with 0 extra debits.
    let replay = purchase_or_renew_with_wallet(
        &config_dir,
        &server_url,
        "plan-10mb-30d",
        None,
        None,
        1,
        Some("drive-buy-1".into()),
        &wallet,
    )
    .await
    .unwrap();
    assert!(replay.replayed);
    assert_eq!(wallet.sends.load(Ordering::SeqCst), 1);

    // 3. Upload an encrypted Drive tree to the leased Blossom server, then audit availability + ownership.
    let local_store = Arc::new(MemoryStore::new());
    let tree = HashTree::new(HashTreeConfig::new(local_store.clone()));
    let secret = b"top secret encrypted drive document restored cold";
    let (file_cid, _) = tree.put(secret).await.unwrap();
    let root_cid = tree
        .put_directory(vec![DirEntry {
            name: "notes.txt".into(),
            hash: file_cid.hash,
            key: file_cid.key,
            link_type: LinkType::File,
            size: secret.len() as u64,
            meta: None,
        }])
        .await
        .unwrap();
    let device = crate::AppKey::load(key_path_in(&config_dir)).unwrap();
    let blossom =
        crate::blossom_sync_client(device.keys().clone(), std::slice::from_ref(&server_url));
    let upload = crate::blossom_sync::upload_tree(&tree, &root_cid, &blossom)
        .await
        .unwrap();
    assert!(
        upload.total_hashes >= 2 && upload.uploaded + upload.already_present == upload.total_hashes,
        "unexpected upload report: {upload:?}"
    );
    assert!(
        !server_state.lock().unwrap().blobs.is_empty(),
        "server should hold uploaded blobs"
    );

    // Audit confirms BOTH presence AND ownership for this identity!
    let check_ok =
        crate::blossom_sync::check_tree_on_server(&tree, &root_cid, &blossom, &server_url, 8)
            .await
            .unwrap();
    assert_eq!(check_ok.state(), "verified");
    assert_eq!(check_ok.ownership_checked, check_ok.sampled_hashes);
    assert_eq!(check_ok.ownership_confirmed, check_ok.sampled_hashes);
    assert_eq!(check_ok.ownership_unconfirmed, 0);

    // If ownership record is missing on the server (e.g. disposable cache hit only), audit catches it!
    server_state.lock().unwrap().owners.clear();
    let check_unowned =
        crate::blossom_sync::check_tree_on_server(&tree, &root_cid, &blossom, &server_url, 8)
            .await
            .unwrap();
    assert_eq!(check_unowned.state(), "unconfirmed");
    assert_eq!(
        check_unowned.ownership_unconfirmed,
        check_unowned.sampled_hashes
    );

    // 4. Renew the grant -> expires_at extends by term_secs, 1 additional debit (total 2).
    let renewed = purchase_or_renew_with_wallet(
        &config_dir,
        &server_url,
        "plan-10mb-30d",
        Some(grant_id.clone()),
        None,
        1,
        Some("drive-renew-1".into()),
        &wallet,
    )
    .await
    .unwrap();
    assert_eq!(renewed.grant.grant_id, grant_id);
    assert!(renewed.grant.expires_at > settled.grant.expires_at);
    assert_eq!(wallet.sends.load(Ordering::SeqCst), 2);

    let overview = load_lease_overview(&config_dir).unwrap();
    assert_eq!(overview.purchases.len(), 2);
    assert_eq!(overview.grants_by_server[&server_url].len(), 1);

    // 5. Independent cold restore into a brand-new empty directory using ONLY
    //    the Blossom server URL + consumer-held root_cid (with decryption key)!
    let restore_dir = temp.path().join("cold-restore-out");
    let restored = restore_from_blossom_target(
        &config_dir,
        &server_url,
        &root_cid.to_string(),
        &restore_dir,
    )
    .await
    .unwrap();
    assert_eq!(restored.files_restored, 1);
    assert_eq!(
        std::fs::read(restore_dir.join("notes.txt")).unwrap(),
        secret
    );

    server_task.abort();
}
