//! Deduplicated v2 storage engine for friend backups.
//!
//! Layout under `<base_dir>`:
//! - `.format-v2` — marker file that causes older Drive writers (which reject
//!   unexpected entries under `friend-backups/`) to fail closed rather than
//!   writing outside the combined quota accounting.
//! - `store-v2/blocks/` — single shared verified `FsBlobStore` (1 body per hash).
//! - `store-v2/claims.wal` — checksummed, fsynced append-only WAL of per-friend
//!   block claims (current, historical, and partial) and committed manifests.
//! - `store-v2/manifests/<peer_hex>.json` — atomically committed recovery heads.
//! - `store-v2/store.lock` — exclusive advisory lock serializing store mutations.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use hashtree_core::{Hash, sha256};
use hashtree_fs::FsBlobStore;
use nostr_sdk::{PublicKey, ToBech32};
use serde::{Deserialize, Serialize};

use super::storage::{
    BackupEntry, BackupManifest, FriendBackupError, MAX_BLOB_BYTES, MAX_MANIFEST_BYTES,
    create_private_directory, invalid, parse_hash, sync_blob, sync_directory, verify_blob,
};

type Result<T> = std::result::Result<T, FriendBackupError>;

pub(crate) const FORMAT_MARKER: &str = ".format-v2";
pub(crate) const STORE_V2_DIR: &str = "store-v2";
const WAL_HEADER: &str = "IRIS-FRIEND-BACKUP-V2";
const WAL_FILE: &str = "claims.wal";
const LOCK_FILE: &str = "store.lock";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MigrationBatchReport {
    pub migrated_blocks: usize,
    pub deduplicated_blocks: usize,
    pub migrated_manifests: usize,
    pub remaining_legacy_blocks: usize,
    pub remaining_legacy_manifests: usize,
    pub completed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum WalEntry {
    ClaimAdd {
        peer_hex: String,
        hash_hex: String,
        size: u64,
    },
    ManifestCommit {
        peer_hex: String,
        manifest_hash_hex: String,
        manifest_size: u64,
    },
}

#[derive(Debug, Default)]
pub(crate) struct DedupState {
    pub claims_by_peer: BTreeMap<String, BTreeMap<String, u64>>,
    pub peers_by_hash: BTreeMap<String, BTreeSet<String>>,
    pub manifest_sizes: BTreeMap<String, u64>,
}

impl DedupState {
    pub fn peer_has_claim(&self, peer_hex: &str, hash_hex: &str) -> bool {
        self.claims_by_peer
            .get(peer_hex)
            .is_some_and(|claims| claims.contains_key(hash_hex))
    }

    pub fn peer_claim_bytes(&self, peer_hex: &str) -> Result<u64> {
        let mut total = 0_u64;
        if let Some(claims) = self.claims_by_peer.get(peer_hex) {
            for &size in claims.values() {
                total = total
                    .checked_add(size)
                    .ok_or_else(|| invalid("storage accounting overflow"))?;
            }
        }
        Ok(total)
    }

    pub fn any_enabled_peer_claims(&self, hash_hex: &str, enabled_hexes: &HashSet<String>) -> bool {
        self.peers_by_hash
            .get(hash_hex)
            .is_some_and(|peers| peers.iter().any(|peer| enabled_hexes.contains(peer)))
    }

    fn apply(&mut self, entry: WalEntry) {
        match entry {
            WalEntry::ClaimAdd {
                peer_hex,
                hash_hex,
                size,
            } => {
                self.claims_by_peer
                    .entry(peer_hex.clone())
                    .or_default()
                    .insert(hash_hex.clone(), size);
                self.peers_by_hash
                    .entry(hash_hex)
                    .or_default()
                    .insert(peer_hex);
            }
            WalEntry::ManifestCommit {
                peer_hex,
                manifest_size,
                ..
            } => {
                self.manifest_sizes.insert(peer_hex, manifest_size);
            }
        }
    }
}

pub(crate) fn store_v2_dir(base_dir: &Path) -> PathBuf {
    base_dir.join(STORE_V2_DIR)
}

pub(crate) fn blocks_v2_dir(base_dir: &Path) -> PathBuf {
    store_v2_dir(base_dir).join("blocks")
}

pub(crate) fn manifests_v2_dir(base_dir: &Path) -> PathBuf {
    store_v2_dir(base_dir).join("manifests")
}

pub(crate) fn manifest_v2_path(base_dir: &Path, peer_hex: &str) -> PathBuf {
    manifests_v2_dir(base_dir).join(format!("{peer_hex}.json"))
}

fn wal_path(base_dir: &Path) -> PathBuf {
    store_v2_dir(base_dir).join(WAL_FILE)
}

fn lock_path(base_dir: &Path) -> PathBuf {
    store_v2_dir(base_dir).join(LOCK_FILE)
}

pub(crate) struct StoreFileLock(File);

impl StoreFileLock {
    pub fn acquire(base_dir: &Path) -> Result<Self> {
        ensure_v2_initialized(base_dir)?;
        let path = lock_path(base_dir);
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&path)?;
        set_private_file_mode(&path)?;
        file.lock()?;
        Ok(Self(file))
    }
}

impl Drop for StoreFileLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Create `<base_dir>/.format-v2` and `<base_dir>/store-v2/` so older Drive
/// binaries immediately fail closed instead of bypassing combined quota.
pub(crate) fn ensure_v2_initialized(base_dir: &Path) -> Result<()> {
    create_private_directory(base_dir)?;
    let v2 = store_v2_dir(base_dir);
    create_private_directory(&v2)?;
    create_private_directory(&manifests_v2_dir(base_dir))?;
    let marker = base_dir.join(FORMAT_MARKER);
    if !marker.exists() {
        let mut temp = tempfile::NamedTempFile::new_in(base_dir)?;
        set_private_file_mode(temp.path())?;
        temp.write_all(b"{\"version\":2}\n")?;
        temp.as_file().sync_all()?;
        temp.persist(&marker).map_err(|e| e.error)?;
        sync_directory(base_dir)?;
    }
    Ok(())
}

pub(crate) fn load_state(base_dir: &Path) -> Result<DedupState> {
    let mut state = DedupState::default();
    let path = wal_path(base_dir);
    if !path.exists() {
        return Ok(state);
    }
    let file = File::open(&path)?;
    let mut lines = BufReader::new(file).lines();
    let Some(first) = lines.next() else {
        return Ok(state);
    };
    if first?.trim() != WAL_HEADER {
        return Err(invalid("corrupt friend backup v2 journal header"));
    }
    for line_res in lines {
        let Ok(line) = line_res else {
            break;
        };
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
        let Ok(entry) = serde_json::from_str::<WalEntry>(payload) else {
            break;
        };
        state.apply(entry);
    }
    Ok(state)
}

fn append_wal(base_dir: &Path, entry: &WalEntry) -> Result<()> {
    ensure_v2_initialized(base_dir)?;
    let path = wal_path(base_dir);
    let needs_header = !path.exists() || fs::metadata(&path).map_or(0, |m| m.len()) == 0;
    let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
    set_private_file_mode(&path)?;
    if needs_header {
        writeln!(file, "{WAL_HEADER}")?;
    }
    let payload = serde_json::to_string(entry)?;
    let checksum = hex::encode(sha256(payload.as_bytes()));
    writeln!(file, "{checksum}\t{payload}")?;
    file.sync_all()?;
    Ok(())
}

pub(crate) fn record_claim(
    base_dir: &Path,
    state: &mut DedupState,
    peer_hex: &str,
    hash_hex: &str,
    size: u64,
) -> Result<()> {
    if state.peer_has_claim(peer_hex, hash_hex) {
        return Ok(());
    }
    let entry = WalEntry::ClaimAdd {
        peer_hex: peer_hex.to_string(),
        hash_hex: hash_hex.to_string(),
        size,
    };
    append_wal(base_dir, &entry)?;
    state.apply(entry);
    Ok(())
}

/// Write a verified blob into the shared deduplicated `store-v2/blocks/` store.
/// Returns `Ok(true)` if newly written physically, `Ok(false)` if deduplicated.
pub(crate) fn put_shared_verified_blob(
    base_dir: &Path,
    entry: &BackupEntry,
    hash: Hash,
    data: &[u8],
) -> Result<bool> {
    verify_blob(entry, data)?;
    ensure_v2_initialized(base_dir)?;
    let blocks = blocks_v2_dir(base_dir);
    let store = FsBlobStore::new(&blocks)?;
    if store.put_sync(hash, data)? {
        sync_blob(&blocks, &entry.hash)?;
        Ok(true)
    } else {
        let existing = store
            .get_sync(&hash)?
            .ok_or_else(|| FriendBackupError::Missing(entry.hash.clone()))?;
        verify_blob(entry, &existing)?;
        Ok(false)
    }
}

pub(crate) fn commit_manifest_v2(
    base_dir: &Path,
    state: &mut DedupState,
    peer_hex: &str,
    bytes: &[u8],
) -> Result<()> {
    ensure_v2_initialized(base_dir)?;
    let manifests_dir = manifests_v2_dir(base_dir);
    let mut temp = tempfile::NamedTempFile::new_in(&manifests_dir)?;
    set_private_file_mode(temp.path())?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(manifest_v2_path(base_dir, peer_hex))
        .map_err(|e| e.error)?;
    sync_directory(&manifests_dir)?;
    let entry = WalEntry::ManifestCommit {
        peer_hex: peer_hex.to_string(),
        manifest_hash_hex: hex::encode(sha256(bytes)),
        manifest_size: bytes.len() as u64,
    };
    append_wal(base_dir, &entry)?;
    state.apply(entry);
    sync_directory(&store_v2_dir(base_dir))?;
    sync_directory(base_dir)?;
    if let Some(parent) = base_dir.parent() {
        sync_directory(parent)?;
    }
    Ok(())
}

pub(crate) fn read_manifest_bytes(base_dir: &Path, peer_hex: &str) -> Result<Option<Vec<u8>>> {
    let v2_path = manifest_v2_path(base_dir, peer_hex);
    if let Some(bytes) = read_checked_manifest_file(&v2_path)? {
        return Ok(Some(bytes));
    }
    let legacy_path = base_dir.join(peer_hex).join("manifest.json");
    read_checked_manifest_file(&legacy_path)
}

fn read_checked_manifest_file(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
        Ok(metadata) if metadata.len() > MAX_MANIFEST_BYTES as u64 => {
            Err(invalid("stored manifest exceeds 8 MiB"))
        }
        Ok(_) => Ok(Some(fs::read(path)?)),
    }
}

pub(crate) fn read_shared_blob(base_dir: &Path, hash: &Hash) -> Result<Option<Vec<u8>>> {
    let blocks = blocks_v2_dir(base_dir);
    read_blob_from_dir(&blocks, hash)
}

pub(crate) fn read_legacy_peer_blob(
    base_dir: &Path,
    peer_hex: &str,
    hash: &Hash,
) -> Result<Option<Vec<u8>>> {
    let blocks = base_dir.join(peer_hex).join("blocks");
    read_blob_from_dir(&blocks, hash)
}

fn read_blob_from_dir(blocks: &Path, hash: &Hash) -> Result<Option<Vec<u8>>> {
    if !blocks.exists() {
        return Ok(None);
    }
    let store = FsBlobStore::new(blocks)?;
    if store
        .blob_size_sync(hash)?
        .is_some_and(|size| size > MAX_BLOB_BYTES as u64)
    {
        return Err(FriendBackupError::InvalidBlob(hex::encode(hash)));
    }
    Ok(store.get_sync(hash)?)
}

pub(crate) fn peer_has_blob_size(
    base_dir: &Path,
    state: &DedupState,
    peer_hex: &str,
    hash: &Hash,
) -> Result<Option<u64>> {
    let hash_hex = hex::encode(hash);
    if let Some(&size) = state
        .claims_by_peer
        .get(peer_hex)
        .and_then(|claims| claims.get(&hash_hex))
    {
        let blocks = blocks_v2_dir(base_dir);
        if blocks.exists() && FsBlobStore::new(&blocks)?.blob_size_sync(hash)?.is_some() {
            return Ok(Some(size));
        }
    }
    let legacy_blocks = base_dir.join(peer_hex).join("blocks");
    if legacy_blocks.exists()
        && let Some(size) = FsBlobStore::new(&legacy_blocks)?.blob_size_sync(hash)?
    {
        return Ok(Some(size));
    }
    Ok(None)
}

pub(crate) fn read_peer_retained_blob(
    base_dir: &Path,
    state: &DedupState,
    peer_hex: &str,
    hash: &Hash,
) -> Result<Option<Vec<u8>>> {
    let hash_hex = hex::encode(hash);
    if state.peer_has_claim(peer_hex, &hash_hex)
        && let Some(bytes) = read_shared_blob(base_dir, hash)?
    {
        return Ok(Some(bytes));
    }
    read_legacy_peer_blob(base_dir, peer_hex, hash)
}

/// Check if the sender could already retrieve the locally verified bytes under
/// the active enabled-friends-by-hash policy without violating privacy.
///
/// Returns:
/// - `Ok(Some(true))` if `peer_hex` itself already holds verified bytes for `entry`
/// - `Ok(Some(false))` if another currently enabled friend holds verified bytes
///   for `entry` under the same active policy (transfer can be skipped, claim still charged)
/// - `Ok(None)` if the transfer MUST be fetched from `source`
pub(crate) fn can_skip_transfer_for_policy(
    base_dir: &Path,
    state: &DedupState,
    peer_hex: &str,
    enabled_peer_hexes: Option<&HashSet<String>>,
    entry: &BackupEntry,
    hash: &Hash,
) -> Result<Option<bool>> {
    if let Some(bytes) = read_peer_retained_blob(base_dir, state, peer_hex, hash)? {
        verify_blob(entry, &bytes)?;
        return Ok(Some(true));
    }
    let Some(enabled) = enabled_peer_hexes else {
        return Ok(None);
    };
    if !enabled.contains(peer_hex) {
        return Ok(None);
    }
    if state.any_enabled_peer_claims(&entry.hash, enabled)
        && let Some(bytes) = read_shared_blob(base_dir, hash)?
    {
        verify_blob(entry, &bytes)?;
        return Ok(Some(false));
    }
    // Also check unmigrated legacy directories of OTHER enabled friends.
    for other_hex in enabled {
        if other_hex == peer_hex {
            continue;
        }
        if let Some(bytes) = read_legacy_peer_blob(base_dir, other_hex, hash)? {
            verify_blob(entry, &bytes)?;
            return Ok(Some(false));
        }
    }
    Ok(None)
}

pub(crate) fn peer_usage_bytes(base_dir: &Path, state: &DedupState, peer_hex: &str) -> Result<u64> {
    let mut total = state.peer_claim_bytes(peer_hex)?;
    let v2_manifest = manifest_v2_path(base_dir, peer_hex);
    let has_v2_manifest = if v2_manifest.exists() {
        total = total
            .checked_add(fs::metadata(&v2_manifest)?.len())
            .ok_or_else(|| invalid("storage accounting overflow"))?;
        true
    } else {
        false
    };
    let legacy_dir = base_dir.join(peer_hex);
    if legacy_dir.exists() {
        let claimed = state.claims_by_peer.get(peer_hex);
        let legacy_extra = legacy_dir_unaccounted_bytes(&legacy_dir, claimed, has_v2_manifest)?;
        total = total
            .checked_add(legacy_extra)
            .ok_or_else(|| invalid("storage accounting overflow"))?;
    }
    Ok(total)
}

pub(crate) fn all_usage_bytes(base_dir: &Path) -> Result<BTreeMap<String, u64>> {
    let mut peer_hexes = BTreeSet::new();
    let state = load_state(base_dir)?;
    for peer in state.claims_by_peer.keys() {
        peer_hexes.insert(peer.clone());
    }
    for peer in state.manifest_sizes.keys() {
        peer_hexes.insert(peer.clone());
    }
    if base_dir.exists() {
        for entry in fs::read_dir(base_dir)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().to_string();
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                return Err(invalid("symlinks are not allowed in friend backup storage"));
            }
            if name == FORMAT_MARKER && kind.is_file() {
                continue;
            }
            if name == STORE_V2_DIR && kind.is_dir() {
                continue;
            }
            if !kind.is_dir() {
                return Err(invalid("unexpected entry in friend backup directory"));
            }
            let key =
                PublicKey::parse(&name).map_err(|_| invalid("invalid friend backup directory"))?;
            if key.to_hex() != name {
                return Err(invalid("invalid friend backup directory"));
            }
            peer_hexes.insert(name);
        }
    }
    let mut usage = BTreeMap::new();
    for peer_hex in peer_hexes {
        let key =
            PublicKey::parse(&peer_hex).map_err(|_| invalid("invalid friend backup peer id"))?;
        let Ok(npub) = key.to_bech32();
        let bytes = peer_usage_bytes(base_dir, &state, &peer_hex)?;
        if bytes > 0 {
            usage.insert(npub, bytes);
        }
    }
    Ok(usage)
}

/// Physical statistics for the shared deduplicated `store-v2/blocks/` CAS.
pub(crate) fn physical_store_stats(base_dir: &Path) -> Result<(usize, u64)> {
    let blocks = blocks_v2_dir(base_dir);
    if !blocks.exists() {
        return Ok((0, 0));
    }
    let mut count = 0_usize;
    let mut bytes = 0_u64;
    let mut dirs = vec![blocks];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                return Err(invalid("symlinks are not allowed in friend backup storage"));
            }
            if kind.is_dir() {
                dirs.push(entry.path());
            } else if kind.is_file() {
                count += 1;
                bytes = bytes
                    .checked_add(entry.metadata()?.len())
                    .ok_or_else(|| invalid("storage accounting overflow"))?;
            }
        }
    }
    Ok((count, bytes))
}

/// Resumable, verified batch migration from legacy per-friend directories
/// (`<base_dir>/<peer_hex>/{blocks,manifest.json}`) into the shared
/// deduplicated `store-v2/`.
///
/// Retains and accounts for ALL legacy blocks (including historical/orphan
/// blocks outside current manifests) and leaves stray partial files untouched
/// and accounted for.
pub(crate) fn migrate_legacy_batch(
    base_dir: &Path,
    max_blocks: usize,
) -> Result<MigrationBatchReport> {
    if !base_dir.exists() {
        return Ok(MigrationBatchReport {
            completed: true,
            ..MigrationBatchReport::default()
        });
    }
    let _lock = StoreFileLock::acquire(base_dir)?;
    let mut state = load_state(base_dir)?;
    let mut report = MigrationBatchReport::default();

    let mut legacy_peers = Vec::new();
    for entry in fs::read_dir(base_dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            return Err(invalid("symlinks are not allowed in friend backup storage"));
        }
        if name == FORMAT_MARKER || name == STORE_V2_DIR {
            continue;
        }
        if !kind.is_dir() {
            return Err(invalid("unexpected entry in friend backup directory"));
        }
        let key =
            PublicKey::parse(&name).map_err(|_| invalid("invalid friend backup directory"))?;
        if key.to_hex() != name {
            return Err(invalid("invalid friend backup directory"));
        }
        legacy_peers.push(name);
    }
    legacy_peers.sort();

    let mut budget = max_blocks.max(1);
    for peer_hex in &legacy_peers {
        let peer_dir = base_dir.join(peer_hex);
        let blocks_dir = peer_dir.join("blocks");
        let legacy_blocks = list_legacy_blocks(&blocks_dir)?;
        let mut peer_blocks_remaining = legacy_blocks.len();

        for (hash_hex, path) in legacy_blocks {
            if budget == 0 {
                break;
            }
            let hash = parse_hash(&hash_hex)?;
            let data = fs::read(&path)?;
            let entry = BackupEntry {
                hash: hash_hex.clone(),
                size: data.len() as u64,
            };
            let inserted = put_shared_verified_blob(base_dir, &entry, hash, &data)?;
            record_claim(base_dir, &mut state, peer_hex, &hash_hex, entry.size)?;
            fs::remove_file(&path)?;
            if inserted {
                report.migrated_blocks += 1;
            } else {
                report.deduplicated_blocks += 1;
            }
            budget -= 1;
            peer_blocks_remaining -= 1;
        }
        report.remaining_legacy_blocks += peer_blocks_remaining;

        if peer_blocks_remaining == 0 {
            remove_empty_dirs(&blocks_dir);
            let legacy_manifest = peer_dir.join("manifest.json");
            if legacy_manifest.exists() {
                let bytes = fs::read(&legacy_manifest)?;
                // Validate manifest integrity before moving recovery head.
                BackupManifest::from_bytes(&bytes)?;
                if !manifest_v2_path(base_dir, peer_hex).exists() {
                    commit_manifest_v2(base_dir, &mut state, peer_hex, &bytes)?;
                }
                fs::remove_file(&legacy_manifest)?;
                report.migrated_manifests += 1;
            }
            // Only remove the peer dir if completely empty; any stray partial files
            // (e.g. crashed-upload.tmp) stay on disk and stay accounted!
            let _ = fs::remove_dir(&peer_dir);
        } else if peer_dir.join("manifest.json").exists() {
            report.remaining_legacy_manifests += 1;
        }
    }

    report.completed =
        report.remaining_legacy_blocks == 0 && report.remaining_legacy_manifests == 0;
    Ok(report)
}

fn list_legacy_blocks(blocks_dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    let mut found = Vec::new();
    if !blocks_dir.exists() {
        return Ok(found);
    }
    let mut stack = vec![blocks_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                return Err(invalid("symlinks are not allowed in friend backup storage"));
            }
            let path = entry.path();
            if kind.is_dir() {
                stack.push(path);
            } else if kind.is_file()
                && let Some(hash_hex) = legacy_block_hash_from_path(blocks_dir, &path)
            {
                found.push((hash_hex, path));
            }
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(found)
}

fn legacy_block_hash_from_path(blocks_dir: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(blocks_dir).ok()?;
    let parts: Vec<&str> = rel
        .components()
        .filter_map(|c| c.as_os_str().to_str())
        .collect();
    if parts.len() == 3 && parts[0].len() == 2 && parts[1].len() == 2 {
        let candidate = format!("{}{}{}", parts[0], parts[1], parts[2]);
        if parse_hash(&candidate).is_ok() {
            return Some(candidate);
        }
    }
    None
}

fn legacy_dir_unaccounted_bytes(
    peer_dir: &Path,
    claimed: Option<&BTreeMap<String, u64>>,
    has_v2_manifest: bool,
) -> Result<u64> {
    let blocks_dir = peer_dir.join("blocks");
    let manifest_path = peer_dir.join("manifest.json");
    let mut total = 0_u64;
    let mut dirs = vec![peer_dir.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                return Err(invalid("symlinks are not allowed in friend backup storage"));
            }
            let path = entry.path();
            if kind.is_dir() {
                dirs.push(path);
            } else if kind.is_file() {
                if has_v2_manifest && path == manifest_path {
                    continue;
                }
                if let Some(claimed_map) = claimed
                    && path.starts_with(&blocks_dir)
                    && let Some(hash_hex) = legacy_block_hash_from_path(&blocks_dir, &path)
                    && claimed_map.contains_key(&hash_hex)
                {
                    continue;
                }
                total = total
                    .checked_add(entry.metadata()?.len())
                    .ok_or_else(|| invalid("storage accounting overflow"))?;
            } else {
                return Err(invalid("unexpected file in friend backup storage"));
            }
        }
    }
    Ok(total)
}

fn remove_empty_dirs(root: &Path) {
    if !root.exists() {
        return;
    }
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|k| k.is_dir()) {
                remove_empty_dirs(&entry.path());
            }
        }
    }
    let _ = fs::remove_dir(root);
}

fn set_private_file_mode(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

#[cfg(test)]
#[path = "dedup_tests.rs"]
mod tests;
