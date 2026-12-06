use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use hashtree_core::{
    BlobReply, BlobRequest, BlobRoute, Cid, DirEntry, HashTree, HashTreeConfig, LinkType,
    MemoryStore, Store, sha256,
};
use hashtree_fs::FsBlobStore;
use nostr_sdk::nips::nip44;
use nostr_sdk::{Keys, PublicKey, ToBech32};

use super::FORMAT_MARKER;
use crate::friend_backup::storage::{FriendBackupStore, parse_hash, prepare_backup};

struct CountingRoute {
    inner: Arc<dyn BlobRoute>,
    calls: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl BlobRoute for CountingRoute {
    async fn route(
        &self,
        req: BlobRequest,
    ) -> std::result::Result<BlobReply, hashtree_core::StoreError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.inner.route(req).await
    }
}

fn capsule(keys: &Keys, root: &Cid) -> String {
    nip44::encrypt(
        keys.secret_key(),
        &keys.public_key(),
        root.to_string(),
        nip44::Version::V2,
    )
    .unwrap()
}

async fn make_encrypted_tree(
    path: &Path,
    filename: &str,
    payload: &[u8],
) -> (HashTree<FsBlobStore>, Cid) {
    let store = Arc::new(FsBlobStore::new(path).unwrap());
    let tree = HashTree::new(HashTreeConfig::new(store));
    let (file, _) = tree.put(payload).await.unwrap();
    let root = tree
        .put_directory(vec![DirEntry {
            name: filename.into(),
            hash: file.hash,
            key: file.key,
            link_type: LinkType::File,
            size: payload.len() as u64,
            meta: None,
        }])
        .await
        .unwrap();
    (tree, root)
}

/// Simulates the legacy (pre-v2) `all_usage_bytes()` directory check to confirm
/// that older writers fail closed as soon as `.format-v2` / `store-v2` exists.
fn legacy_writer_accepts_base_dir(base_dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(base_dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            return false;
        };
        if !kind.is_dir() {
            return false;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let Ok(pk) = PublicKey::parse(&name) else {
            return false;
        };
        if pk.to_hex() != name {
            return false;
        }
    }
    true
}

#[tokio::test]
async fn shared_ciphertext_deduplicates_on_disk_and_skips_only_under_active_audience() {
    let temp = tempfile::tempdir().unwrap();
    let config_dir = temp.path().join("config");
    std::fs::create_dir_all(&config_dir).unwrap();

    let alice = Keys::generate();
    let bob = Keys::generate();
    let charlie = Keys::generate();
    let alice_npub = alice.public_key().to_bech32().unwrap();
    let bob_npub = bob.public_key().to_bech32().unwrap();
    let charlie_npub = charlie.public_key().to_bech32().unwrap();

    // Shared encrypted snapshot owned by both Alice and Bob (same ciphertext hashes).
    let (tree, root) = make_encrypted_tree(
        &temp.path().join("src"),
        "shared.txt",
        b"identical encrypted backup across friends",
    )
    .await;
    let alice_prep = prepare_backup(
        &tree,
        &root,
        capsule(&alice, &root),
        temp.path().join("exp-alice"),
    )
    .await
    .unwrap();
    let bob_prep = prepare_backup(
        &tree,
        &root,
        capsule(&bob, &root),
        temp.path().join("exp-bob"),
    )
    .await
    .unwrap();
    let charlie_prep = prepare_backup(
        &tree,
        &root,
        capsule(&charlie, &root),
        temp.path().join("exp-charlie"),
    )
    .await
    .unwrap();

    let block_count = alice_prep.manifest.entries.len();
    assert!(block_count >= 2);

    crate::friend_backup::set_capacity(&config_dir, 10_000_000).unwrap();
    crate::friend_backup::upsert_friend(
        &config_dir,
        &alice_npub,
        Some("Alice".into()),
        2_000_000,
        true,
    )
    .unwrap();
    crate::friend_backup::upsert_friend(
        &config_dir,
        &bob_npub,
        Some("Bob".into()),
        2_000_000,
        true,
    )
    .unwrap();

    let base_dir = config_dir.join("friend-backups");
    let host = FriendBackupStore::open(&base_dir).unwrap();

    // 1. Alice uploads first -> fetches all blocks from source.
    let alice_calls = Arc::new(AtomicUsize::new(0));
    let alice_route = CountingRoute {
        inner: alice_prep.route(),
        calls: alice_calls.clone(),
    };
    let alice_report = host
        .retain_authorized(&config_dir, &alice_npub, &alice_prep.manifest, &alice_route)
        .await
        .unwrap();
    assert_eq!(alice_report.downloaded, block_count);
    assert_eq!(alice_calls.load(Ordering::SeqCst), block_count);
    assert!(host.is_v2_initialized());
    assert!(
        !legacy_writer_accepts_base_dir(&base_dir),
        "older writers must fail closed once v2 format marker is present"
    );

    // 2. Enabled Bob uploads identical ciphertext -> Bob could already read those verified
    //    bytes under the active enabled-friends-by-hash policy, so transfer is skipped (0 source calls)
    //    while Bob is charged independently and physical disk still holds 1 copy!
    let bob_calls = Arc::new(AtomicUsize::new(0));
    let bob_route = CountingRoute {
        inner: bob_prep.route(),
        calls: bob_calls.clone(),
    };
    let bob_report = host
        .retain_authorized(&config_dir, &bob_npub, &bob_prep.manifest, &bob_route)
        .await
        .unwrap();
    assert_eq!(bob_report.downloaded, 0);
    assert_eq!(bob_report.already_present, block_count);
    assert_eq!(bob_calls.load(Ordering::SeqCst), 0);

    let (phys_count, _phys_bytes) = host.physical_blocks_stats().unwrap();
    assert_eq!(
        phys_count, block_count,
        "shared ciphertext must be stored once physically"
    );
    let usage = host.all_usage_bytes().unwrap();
    assert!(usage[&alice_npub] > 0);
    assert!(usage[&bob_npub] > 0);

    // 3. Privacy check: when Admission::Fixed (no enabled-friends cross-friend read audience)
    //    is used for a new claimant Charlie, transfer is NOT skipped (Charlie must transfer bytes
    //    to prove possession!), yet physical storage STILL deduplicates to the single copy!
    let charlie_calls = Arc::new(AtomicUsize::new(0));
    let charlie_route = CountingRoute {
        inner: charlie_prep.route(),
        calls: charlie_calls.clone(),
    };
    let charlie_report = host
        .retain(
            &charlie_npub,
            2_000_000,
            &charlie_prep.manifest,
            &charlie_route,
        )
        .await
        .unwrap();
    assert_eq!(charlie_report.downloaded, block_count);
    assert_eq!(charlie_calls.load(Ordering::SeqCst), block_count);
    let (phys_count_after, _) = host.physical_blocks_stats().unwrap();
    assert_eq!(phys_count_after, block_count);

    // 4. Cold restore for Bob into a fresh empty MemoryStore recovers exact plaintext.
    let route = host.route_for(&bob_npub).unwrap();
    let restored_store = Arc::new(MemoryStore::new());
    for entry in &bob_prep.manifest.entries {
        let hash = parse_hash(&entry.hash).unwrap();
        let BlobReply::Data(bytes) = route.route(BlobRequest { hash, htl: 0 }).await.unwrap()
        else {
            panic!("missing block for bob");
        };
        assert_eq!(sha256(&bytes), hash);
        restored_store.put(hash, bytes).await.unwrap();
    }
    let recovered_cid = nip44::decrypt(
        bob.secret_key(),
        &bob.public_key(),
        &host
            .current_manifest(&bob_npub)
            .unwrap()
            .unwrap()
            .encrypted_root_cid,
    )
    .unwrap();
    let restored = HashTree::new(HashTreeConfig::new(restored_store));
    let entry = restored
        .list_directory(&Cid::parse(&recovered_cid).unwrap())
        .await
        .unwrap()
        .remove(0);
    let recovered_bytes = restored
        .get(
            &Cid {
                hash: entry.hash,
                key: entry.key,
            },
            None,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        recovered_bytes,
        b"identical encrypted backup across friends"
    );
}

#[tokio::test]
async fn resumable_verified_batch_migration_preserves_history_partials_dedup_and_cold_restore() {
    let temp = tempfile::tempdir().unwrap();
    let base_dir = temp.path().join("friend-backups");

    let alice = Keys::generate();
    let bob = Keys::generate();
    let alice_npub = alice.public_key().to_bech32().unwrap();
    let bob_npub = bob.public_key().to_bech32().unwrap();
    let alice_hex = alice.public_key().to_hex();
    let bob_hex = bob.public_key().to_hex();

    // Create shared encrypted snapshot for both Alice & Bob plus an older historical
    // block for Alice outside her current manifest + a stray partial file.
    let (tree, root) = make_encrypted_tree(
        &temp.path().join("src"),
        "legacy.txt",
        b"legacy encrypted backup migrated into shared v2 CAS",
    )
    .await;
    let alice_prep = prepare_backup(
        &tree,
        &root,
        capsule(&alice, &root),
        temp.path().join("exp-alice"),
    )
    .await
    .unwrap();
    let bob_prep = prepare_backup(
        &tree,
        &root,
        capsule(&bob, &root),
        temp.path().join("exp-bob"),
    )
    .await
    .unwrap();

    // Populate LEGACY v1 per-friend layout on disk: <base>/<peer_hex>/{blocks,manifest.json}.
    let alice_legacy = base_dir.join(&alice_hex);
    let bob_legacy = base_dir.join(&bob_hex);
    let alice_blocks = FsBlobStore::new(alice_legacy.join("blocks")).unwrap();
    let bob_blocks = FsBlobStore::new(bob_legacy.join("blocks")).unwrap();
    for entry in &alice_prep.manifest.entries {
        let hash = parse_hash(&entry.hash).unwrap();
        let bytes = tree.get_store().get(&hash).await.unwrap().unwrap();
        alice_blocks.put_sync(hash, &bytes).unwrap();
        bob_blocks.put_sync(hash, &bytes).unwrap();
    }
    // Historical block outside Alice's current manifest (must be migrated & accounted!).
    let historical_blob = b"historical encrypted block from an earlier snapshot";
    let historical_hash = sha256(historical_blob);
    alice_blocks
        .put_sync(historical_hash, historical_blob)
        .unwrap();
    // Stray partial file in Alice's legacy directory (must remain accounted!).
    std::fs::write(alice_legacy.join("crashed-upload.tmp"), vec![0u8; 512]).unwrap();

    std::fs::write(
        alice_legacy.join("manifest.json"),
        alice_prep.manifest.to_bytes().unwrap(),
    )
    .unwrap();
    std::fs::write(
        bob_legacy.join("manifest.json"),
        bob_prep.manifest.to_bytes().unwrap(),
    )
    .unwrap();

    assert!(legacy_writer_accepts_base_dir(&base_dir));

    let host = FriendBackupStore::open(&base_dir).unwrap();
    let usage_before = host.all_usage_bytes().unwrap();
    let alice_before = usage_before[&alice_npub];
    let bob_before = usage_before[&bob_npub];

    // Step 1: Migrate only 2 blocks (simulating interrupted/bounded batch).
    let batch1 = host.migrate_legacy_batch(2).unwrap();
    assert!(!batch1.completed);
    assert_eq!(batch1.migrated_blocks + batch1.deduplicated_blocks, 2);
    assert!(base_dir.join(FORMAT_MARKER).is_file());
    assert!(
        !legacy_writer_accepts_base_dir(&base_dir),
        "legacy writers must be blocked immediately after first migration batch"
    );

    // Mid-migration usage accounting is exact (zero double counting, zero dropped bytes!).
    let usage_mid = host.all_usage_bytes().unwrap();
    assert_eq!(usage_mid[&alice_npub], alice_before);
    assert_eq!(usage_mid[&bob_npub], bob_before);

    // Cold restore for BOTH Alice and Bob works mid-migration!
    for (npub, prep) in [(&alice_npub, &alice_prep), (&bob_npub, &bob_prep)] {
        let route = host.route_for(npub).unwrap();
        for entry in &prep.manifest.entries {
            let hash = parse_hash(&entry.hash).unwrap();
            let BlobReply::Data(bytes) = route.route(BlobRequest { hash, htl: 0 }).await.unwrap()
            else {
                panic!("mid-migration read failed for {npub}");
            };
            assert_eq!(sha256(&bytes), hash);
        }
    }

    // Step 2: Resume until complete.
    let rest = host.migrate_all_legacy().unwrap();
    assert!(rest.completed);
    assert_eq!(rest.remaining_legacy_blocks, 0);
    assert_eq!(rest.remaining_legacy_manifests, 0);

    // Logical accounting after full migration matches exact pre-migration bytes
    // (including historical block + 512-byte crashed-upload.tmp)!
    let usage_after = host.all_usage_bytes().unwrap();
    assert_eq!(usage_after[&alice_npub], alice_before);
    assert_eq!(usage_after[&bob_npub], bob_before);

    // Physical CAS holds shared blocks ONCE + 1 historical block (deduplicated!).
    let shared_count = alice_prep.manifest.entries.len();
    let (phys_count, _) = host.physical_blocks_stats().unwrap();
    assert_eq!(phys_count, shared_count + 1);

    // Historical block is still readable via Alice's route, NOT via Bob's route!
    assert_eq!(
        host.route_for(&alice_npub)
            .unwrap()
            .route(BlobRequest {
                hash: historical_hash,
                htl: 0,
            })
            .await
            .unwrap(),
        BlobReply::Data(historical_blob.to_vec())
    );
    assert_eq!(
        host.route_for(&bob_npub)
            .unwrap()
            .route(BlobRequest {
                hash: historical_hash,
                htl: 0,
            })
            .await
            .unwrap(),
        BlobReply::NoResult
    );

    // Full cold restore for Bob after migration recovers exact plaintext.
    let bob_route = host.route_for(&bob_npub).unwrap();
    let restored_store = Arc::new(MemoryStore::new());
    for entry in &bob_prep.manifest.entries {
        let hash = parse_hash(&entry.hash).unwrap();
        let BlobReply::Data(bytes) = bob_route.route(BlobRequest { hash, htl: 0 }).await.unwrap()
        else {
            panic!("missing post-migration block for bob");
        };
        restored_store.put(hash, bytes).await.unwrap();
    }
    let recovered_cid = nip44::decrypt(
        bob.secret_key(),
        &bob.public_key(),
        &host
            .current_manifest(&bob_npub)
            .unwrap()
            .unwrap()
            .encrypted_root_cid,
    )
    .unwrap();
    let restored = HashTree::new(HashTreeConfig::new(restored_store));
    let entry = restored
        .list_directory(&Cid::parse(&recovered_cid).unwrap())
        .await
        .unwrap()
        .remove(0);
    assert_eq!(
        restored
            .get(
                &Cid {
                    hash: entry.hash,
                    key: entry.key,
                },
                None,
            )
            .await
            .unwrap()
            .unwrap(),
        b"legacy encrypted backup migrated into shared v2 CAS"
    );
}
