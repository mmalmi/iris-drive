//! Block traversal policies for live sync.
//!
//! Iris Drive roots carry `.hashtree/prev` history links. History is useful, but
//! it must not block current file sync: deleting a placeholder should not require
//! downloading the deleted file's old bytes through the history chain.

use std::collections::{HashSet, VecDeque};

use futures::stream::{FuturesUnordered, StreamExt};
use hashtree_core::{
    Cid, EncryptionMode, Hash, HashTree, HashTreeError, Link, LinkType, Store, TreeNode,
    decode_tree_node_by_cid, decrypt_object, try_decode_tree_node,
};

use crate::indexer::should_ignore_name;
use crate::merge::{META_DIR, PREV_LINK_PATH};

/// Bounded block-fetch/upload concurrency for live Drive tree sync.
/// Keeps worst-case in-flight buffers (8 × 2 MiB chunks) safely within
/// desktop and mobile extension memory budgets while saturating RTT.
pub(crate) const LIVE_SYNC_BLOCK_CONCURRENCY: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum WalkKind {
    RootDir,
    UserDir,
    MetaDir,
    MetaSubdir,
    Content,
    FileChunk(u64),
}

/// Collect blocks needed to read the current root.
///
/// This includes visible directory/file content (including internal directory
/// fanout pages) and current `.hashtree` metadata such as tombstones, root
/// metadata, and conflict records. It intentionally skips `.hashtree/prev`
/// targets because those are old history, not a prerequisite for applying the
/// current snapshot.
pub async fn collect_live_sync_hashes<S: Store>(
    tree: &HashTree<S>,
    root: &Cid,
    concurrency: usize,
) -> Result<HashSet<Hash>, HashTreeError> {
    collect_live_sync_hashes_inner(tree, root, concurrency, true).await
}

/// Collect live-sync block hashes using local size metadata to avoid reading
/// or decrypting raw leaf data blobs. Legacy Blob links can also point to file
/// nodes, so the declared plaintext size alone cannot prove a link is a leaf.
///
/// Use for local-store traversals (Blossom uploads, backup checks, local block
/// availability probes) where callers check or stream the returned hashes
/// directly rather than relying on traversal reads to populate a write-back
/// store.
pub async fn collect_live_sync_hashes_without_leaf_reads<S: Store>(
    tree: &HashTree<S>,
    root: &Cid,
    concurrency: usize,
) -> Result<HashSet<Hash>, HashTreeError> {
    collect_live_sync_hashes_inner(tree, root, concurrency, false).await
}

async fn collect_live_sync_hashes_inner<S: Store>(
    tree: &HashTree<S>,
    root: &Cid,
    concurrency: usize,
    read_leaf_blobs: bool,
) -> Result<HashSet<Hash>, HashTreeError> {
    let concurrency = concurrency.max(1);
    let prev_name = PREV_LINK_PATH
        .rsplit_once('/')
        .map_or(PREV_LINK_PATH, |(_, name)| name);
    let mut hashes = HashSet::new();
    let mut visited = HashSet::new();
    let mut pending = VecDeque::from([(root.clone(), WalkKind::RootDir, None)]);
    let mut active = FuturesUnordered::new();

    loop {
        while active.len() < concurrency {
            let Some((cid, kind, leaf_stored_size)) = pending.pop_front() else {
                break;
            };
            hashes.insert(cid.hash);
            if !visited.insert((cid.hash, cid.key, kind)) {
                continue;
            }
            active.push(async move {
                let node =
                    load_live_node(tree, &cid, kind, leaf_stored_size, read_leaf_blobs).await?;
                Ok::<_, HashTreeError>((cid, kind, node))
            });
        }

        let Some(result) = active.next().await else {
            break;
        };
        let (cid, kind, Some(node)) = result? else {
            continue;
        };
        pending.extend(live_children(&node, kind, prev_name));
        if kind.is_directory() && node.node_type == LinkType::File {
            // Historical directories split the encoded listing into file chunks.
            // The chunks above and the entries in the assembled listing are both live.
            if let Some(listing) = tree.get_directory_node(&cid).await?
                && listing.node_type.is_directory_like()
            {
                pending.extend(live_children(&listing, kind, prev_name));
            }
        }
    }
    Ok(hashes)
}

impl WalkKind {
    fn is_directory(self) -> bool {
        matches!(
            self,
            Self::RootDir | Self::UserDir | Self::MetaDir | Self::MetaSubdir
        )
    }
}

async fn load_live_node<S: Store>(
    tree: &HashTree<S>,
    cid: &Cid,
    kind: WalkKind,
    leaf_stored_size: Option<u64>,
    read_leaf_blobs: bool,
) -> Result<Option<TreeNode>, HashTreeError> {
    let store = tree.get_store();
    let is_compressed_leaf = cid.key.is_some_and(|key| key.mode().is_compressed());
    if !read_leaf_blobs && is_compressed_leaf {
        return Ok(None);
    }
    if !read_leaf_blobs && let Some(size) = leaf_stored_size {
        let actual = store
            .blob_size(&cid.hash)
            .await
            .map_err(|e| HashTreeError::Store(e.to_string()))?;
        if actual == Some(size) {
            return Ok(None);
        }
    }
    let Some(data) = store
        .get(&cid.hash)
        .await
        .map_err(|e| HashTreeError::Store(e.to_string()))?
    else {
        return Ok(None);
    };
    if is_compressed_leaf {
        return Ok(None);
    }
    if let WalkKind::FileChunk(size) = kind {
        // For links inside a file, Hashtree reads equal-length Blob children as
        // literal bytes, even if those bytes happen to encode another tree.
        let bytes = match cid.key {
            Some(key) => {
                decrypt_object(&data, &key).map_err(|e| HashTreeError::Decryption(e.to_string()))?
            }
            None => data,
        };
        return Ok(if size == bytes.len() as u64 {
            None
        } else {
            try_decode_tree_node(&bytes).filter(|node| node.node_type == LinkType::File)
        });
    }
    decode_tree_node_by_cid(cid, data)
}

fn live_children<'a>(
    node: &'a TreeNode,
    kind: WalkKind,
    prev_name: &'a str,
) -> impl Iterator<Item = (Cid, WalkKind, Option<u64>)> + 'a {
    let legacy_fanout = is_legacy_directory_fanout(node);
    node.links.iter().filter_map(move |link| {
        let child_kind = classify_link(node, link, kind, legacy_fanout, prev_name)?;
        // A named Blob starts a file, so it may be a legacy manifest even when
        // its encoded length equals its payload length. Any manifest with a
        // child contains at least the child's complete hash.
        let leaf_stored_size = if link.link_type == LinkType::Blob {
            let mode = link.key.map(|key| key.mode());
            let overhead = match mode {
                None => Some(0),
                Some(EncryptionMode::LegacyChk | EncryptionMode::ChkV1) => {
                    Some(hashtree_core::crypto::encrypted_size_chk(0) as u64)
                }
                Some(EncryptionMode::RndV1) => {
                    Some(hashtree_core::crypto::encrypted_size(0) as u64)
                }
                // Compressed suites are always leaf blobs whose stored size depends on
                // DEFLATE output; load_live_node skips decoding them directly by mode.
                Some(EncryptionMode::ChkDeflateV1 | EncryptionMode::RndDeflateV1) => None,
            };
            overhead
                .and_then(|overhead| link.size.checked_add(overhead))
                .filter(|stored| {
                    // Historical named manifests can be plaintext despite a legacy key.
                    let max_plaintext = if mode == Some(EncryptionMode::LegacyChk) {
                        *stored
                    } else {
                        link.size
                    };
                    matches!(child_kind, WalkKind::FileChunk(_))
                        || max_plaintext < std::mem::size_of::<Hash>() as u64
                })
        } else {
            None
        };
        Some((
            Cid {
                hash: link.hash,
                key: link.key,
            },
            child_kind,
            leaf_stored_size,
        ))
    })
}

fn classify_link(
    node: &TreeNode,
    link: &Link,
    kind: WalkKind,
    legacy_fanout: bool,
    prev_name: &str,
) -> Option<WalkKind> {
    if node.node_type == LinkType::File {
        return Some(if link.link_type == LinkType::Blob {
            WalkKind::FileChunk(link.size)
        } else {
            WalkKind::Content
        });
    }
    if kind.is_directory() && is_internal_directory_link(node, link, legacy_fanout) {
        return Some(kind);
    }
    let is_dir = matches!(link.link_type, LinkType::Dir | LinkType::Fanout);
    match kind {
        WalkKind::RootDir => {
            let name = link.name.as_deref().unwrap_or_default();
            if name == META_DIR {
                Some(if is_dir {
                    WalkKind::MetaDir
                } else {
                    WalkKind::Content
                })
            } else if should_ignore_name(name) {
                None
            } else if is_dir {
                Some(WalkKind::UserDir)
            } else {
                Some(WalkKind::Content)
            }
        }
        WalkKind::UserDir => {
            let name = link.name.as_deref().unwrap_or_default();
            if should_ignore_name(name) {
                None
            } else if is_dir {
                Some(WalkKind::UserDir)
            } else {
                Some(WalkKind::Content)
            }
        }
        WalkKind::MetaDir => {
            let name = link.name.as_deref().unwrap_or_default();
            if name == prev_name {
                None
            } else if is_dir {
                Some(WalkKind::MetaSubdir)
            } else {
                Some(WalkKind::Content)
            }
        }
        WalkKind::MetaSubdir if is_dir => Some(WalkKind::MetaSubdir),
        WalkKind::Content | WalkKind::FileChunk(_) | WalkKind::MetaSubdir => {
            Some(WalkKind::Content)
        }
    }
}

fn is_internal_chunk_name(name: &str) -> bool {
    name.strip_prefix("_chunk_").is_some_and(|suffix| {
        !suffix.is_empty()
            && suffix.bytes().all(|byte| byte.is_ascii_digit())
            && suffix.parse::<usize>().is_ok()
    })
}

fn is_legacy_directory_fanout(node: &TreeNode) -> bool {
    node.node_type == LinkType::Dir
        && !node.links.is_empty()
        && node.links.iter().all(|link| {
            link.link_type == LinkType::Dir
                && link.name.as_deref().is_some_and(is_internal_chunk_name)
        })
}

fn is_internal_directory_link(node: &TreeNode, link: &Link, legacy_fanout: bool) -> bool {
    if node.node_type == LinkType::Fanout {
        return matches!(link.link_type, LinkType::Dir | LinkType::Fanout);
    }
    legacy_fanout
        && link.link_type == LinkType::Dir
        && link.name.as_deref().is_some_and(is_internal_chunk_name)
}

/// Verify every referenced encrypted block without retaining file bytes or
/// fetching the same blocks a second time for integrity checks.
pub(crate) async fn verify_reachable_blocks<S: Store>(
    tree: &HashTree<S>,
    root: &Cid,
) -> Result<(), HashTreeError> {
    let store = RequiredBlocks(tree.get_store().clone());
    let verified = HashTree::new(hashtree_core::HashTreeConfig::new(std::sync::Arc::new(
        store,
    )));
    hashtree_core::diff::collect_hashes(&verified, root, LIVE_SYNC_BLOCK_CONCURRENCY).await?;
    Ok(())
}

struct RequiredBlocks<S: Store>(std::sync::Arc<S>);

#[async_trait::async_trait]
impl<S: Store> Store for RequiredBlocks<S> {
    async fn put(&self, hash: Hash, data: Vec<u8>) -> Result<bool, hashtree_core::StoreError> {
        self.0.put(hash, data).await
    }

    async fn get(&self, hash: &Hash) -> Result<Option<Vec<u8>>, hashtree_core::StoreError> {
        let bytes = self.0.get(hash).await?.ok_or_else(|| {
            hashtree_core::StoreError::Other("Required file block is unavailable".into())
        })?;
        if hashtree_core::sha256(&bytes) != *hash {
            return Err(hashtree_core::StoreError::Other(
                "File block failed its integrity check".into(),
            ));
        }
        Ok(Some(bytes))
    }

    async fn has(&self, hash: &Hash) -> Result<bool, hashtree_core::StoreError> {
        self.0.has(hash).await
    }

    async fn delete(&self, hash: &Hash) -> Result<bool, hashtree_core::StoreError> {
        self.0.delete(hash).await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use hashtree_core::{
        DEFAULT_CHUNK_SIZE, DirEntry, HashTreeConfig, LinkType, MemoryStore, StoreError,
    };

    struct RecordingStore {
        inner: Arc<MemoryStore>,
        gets: Mutex<Vec<Hash>>,
    }

    impl RecordingStore {
        fn new(inner: Arc<MemoryStore>) -> Self {
            Self {
                inner,
                gets: Mutex::new(Vec::new()),
            }
        }

        fn gets(&self) -> Vec<Hash> {
            self.gets.lock().unwrap().clone()
        }
    }

    #[async_trait::async_trait]
    impl Store for RecordingStore {
        async fn put(&self, hash: Hash, data: Vec<u8>) -> Result<bool, StoreError> {
            self.inner.put(hash, data).await
        }

        async fn get(&self, hash: &Hash) -> Result<Option<Vec<u8>>, StoreError> {
            self.gets.lock().unwrap().push(*hash);
            self.inner.get(hash).await
        }

        async fn has(&self, hash: &Hash) -> Result<bool, StoreError> {
            self.inner.has(hash).await
        }

        async fn blob_size(&self, hash: &Hash) -> Result<Option<u64>, StoreError> {
            self.inner.blob_size(hash).await
        }

        async fn delete(&self, hash: &Hash) -> Result<bool, StoreError> {
            self.inner.delete(hash).await
        }
    }

    #[tokio::test]
    async fn live_sync_preserves_small_legacy_blob_linked_chunked_files() {
        let store = Arc::new(MemoryStore::new());
        let tree = HashTree::new(HashTreeConfig::new(store.clone()).with_chunk_size(1024));
        let payload: Vec<u8> = (0u8..251).cycle().take(3073).collect();
        let (file, size) = tree.put(&payload).await.unwrap();
        // Legacy directories label chunked files as Blob even when the writer
        // used a smaller chunk size than today's default.
        let root = tree
            .put_directory(vec![
                DirEntry::from_cid("legacy.bin", &file)
                    .with_size(size)
                    .with_link_type(LinkType::Blob),
            ])
            .await
            .unwrap();
        let hashes = collect_live_sync_hashes_without_leaf_reads(&tree, &root, 8)
            .await
            .unwrap();
        let expected = collect_live_sync_hashes(&tree, &root, 8).await.unwrap();
        assert_eq!(
            hashes, expected,
            "local-only traversal must retain legacy file children"
        );
        let destination = Arc::new(MemoryStore::new());
        for hash in hashes {
            destination
                .put(hash, store.get(&hash).await.unwrap().unwrap())
                .await
                .unwrap();
        }
        let reader = HashTree::new(HashTreeConfig::new(destination));
        let resolved = reader.resolve(&root, "legacy.bin").await.unwrap().unwrap();
        assert_eq!(reader.get(&resolved, None).await.unwrap().unwrap(), payload);
    }

    #[tokio::test]
    async fn live_sync_hashes_skip_prev_history_target() {
        let store = Arc::new(MemoryStore::new());
        let tree = HashTree::new(HashTreeConfig::new(store));
        let (file_cid, _) = tree.put(b"visible bytes").await.unwrap();
        let visible_root = tree
            .put_directory(vec![DirEntry {
                name: "visible.txt".to_string(),
                hash: file_cid.hash,
                key: file_cid.key,
                link_type: LinkType::File,
                size: 13,
                meta: None,
            }])
            .await
            .unwrap();
        let missing_prev = Cid {
            hash: [9; 32],
            key: None,
        };
        let root_with_history = crate::indexer::layer_prev_link(&tree, visible_root, &missing_prev)
            .await
            .unwrap();

        let hashes = collect_live_sync_hashes(&tree, &root_with_history, 4)
            .await
            .unwrap();

        assert!(hashes.contains(&root_with_history.hash));
        assert!(hashes.contains(&file_cid.hash));
        assert!(!hashes.contains(&missing_prev.hash));
    }

    #[tokio::test]
    async fn live_sync_hashes_include_fanout_directory_pages() {
        let store = Arc::new(MemoryStore::new());
        let tree = HashTree::new(HashTreeConfig::new(store.clone()));

        // >174 entries triggers hashtree-core LinkType::Fanout internal directory pages.
        let mut photo_entries = Vec::with_capacity(200);
        for i in 0..200 {
            let body = format!("photo-{i:04}");
            let (cid, size) = tree.put(body.as_bytes()).await.unwrap();
            photo_entries.push(
                DirEntry::from_cid(format!("img_{i:04}.jpg"), &cid)
                    .with_size(size)
                    .with_link_type(LinkType::Blob),
            );
        }
        let photos_cid = tree.put_directory(photo_entries).await.unwrap();
        let root = tree
            .put_directory(vec![
                DirEntry::from_cid("Photos", &photos_cid).with_link_type(LinkType::Dir),
            ])
            .await
            .unwrap();

        let collected = collect_live_sync_hashes_without_leaf_reads(&tree, &root, 8)
            .await
            .unwrap();

        // Copy only collected blocks to a fresh store and verify listing + reading succeed.
        let dest_store = Arc::new(MemoryStore::new());
        for hash in &collected {
            let bytes = store.get(hash).await.unwrap().expect("block must exist");
            dest_store.put(*hash, bytes).await.unwrap();
        }
        let dest_tree = HashTree::new(HashTreeConfig::new(dest_store));
        let listed_root = dest_tree.list_directory(&root).await.unwrap();
        assert_eq!(listed_root.len(), 1);
        let photos_entry = &listed_root[0];
        let listed_photos = dest_tree
            .list_directory(&Cid {
                hash: photos_entry.hash,
                key: photos_entry.key,
            })
            .await
            .unwrap();
        assert_eq!(listed_photos.len(), 200);
        // Must include root + photos fanout root + >=2 internal fanout pages + 200 photo blobs.
        assert!(collected.len() >= 204);
    }

    #[tokio::test]
    async fn live_sync_hashes_without_leaf_reads_skips_file_blob_reads() {
        let base_store = Arc::new(MemoryStore::new());
        let write_tree = HashTree::new(HashTreeConfig::new(base_store.clone()));

        let (small_cid, small_size) = write_tree.put(b"small blob").await.unwrap();
        let big_bytes = vec![0x5Au8; DEFAULT_CHUNK_SIZE * 2 + 123];
        let (big_cid, big_size) = write_tree.put(&big_bytes).await.unwrap();
        let root = write_tree
            .put_directory(vec![
                DirEntry::from_cid("small.txt", &small_cid)
                    .with_size(small_size)
                    .with_link_type(LinkType::Blob),
                DirEntry::from_cid("big.bin", &big_cid)
                    .with_size(big_size)
                    .with_link_type(LinkType::File),
            ])
            .await
            .unwrap();

        let full_hashes = collect_live_sync_hashes(&write_tree, &root, 8)
            .await
            .unwrap();

        let recording = Arc::new(RecordingStore::new(base_store));
        let read_tree = HashTree::new(HashTreeConfig::new(recording.clone()));
        let fast_hashes = collect_live_sync_hashes_without_leaf_reads(&read_tree, &root, 8)
            .await
            .unwrap();

        assert_eq!(fast_hashes, full_hashes);
        let gets = recording.gets();
        // Only root dir and big.bin's File tree node should have been read (2 blocks total),
        // NOT small.txt's blob or any of big.bin's 3 leaf chunks!
        assert_eq!(gets.len(), 2);
        assert!(gets.contains(&root.hash));
        assert!(gets.contains(&big_cid.hash));
        assert!(!gets.contains(&small_cid.hash));
    }
}

#[cfg(test)]
mod legacy_tests;
