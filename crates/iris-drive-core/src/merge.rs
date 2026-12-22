//! Multi-AppKey drive merge.
//!
//! Each authorized `AppKey` publishes its own htree root tree carrying
//! that app install's contribution to the drive. Core causal frontier merge
//! and ancestry ordering live in `hashtree-merge`; this module adapts
//! `iris-drive`'s `AppKeyRootRef`, ignored-path filter, and path-kind role
//! documents to `hashtree_merge::merge_causal_snapshots`.

use std::collections::BTreeMap;

pub use hashtree_merge::{
    CONFLICTS_PREFIX, META_DIR, ROOT_META_PATH, RootRelation, TOMBSTONE_PREFIX,
    original_path_from_tombstone, tombstone_path,
};
use hashtree_merge::{
    CausalConflictKind, CausalEntry, CausalObservation, CausalParent, CausalRootRef,
    CausalSnapshot, CausalTombstone, causal_relation, merge_causal_snapshots,
};
use serde::{Deserialize, Serialize};

use crate::config::AppKeyRootRef;
use crate::indexer::path_has_ignored_component;

/// Encrypted, durable per-path kind-replacement roles. Presence (including an
/// empty document) marks a root as role-aware; absence identifies legacy
/// roots that require conservative compatibility handling.
pub const PATH_KIND_REPLACEMENTS_PATH: &str = ".hashtree/path-kind-replacements";

/// Largest integer that round-trips losslessly through JavaScript JSON.
pub const MAX_PATH_KIND_REPLACEMENT_GENERATION: i64 = 9_007_199_254_740_991;

/// Directory-entry metadata key carrying SHA-256 of the whole file
/// plaintext. This is distinct from `hash`, which may be a chunk-tree
/// CID hash or encrypted node hash.
pub const WHOLE_FILE_HASH_META_KEY: &str = "whole_file_hash";

/// Directory-entry metadata key carrying the user-visible file mtime as Unix
/// seconds. This lives on the htree link so provider surfaces can expose a
/// stable per-file timestamp instead of the AppKey-root publish time.
pub const MODIFIED_AT_META_KEY: &str = "modified_at";

/// Reserved entry path for the directory-revision back-link.
pub const PREV_LINK_PATH: &str = ".hashtree/prev";

/// One entry from an `AppKey`'s tree, as observed by the merge engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppKeyFileEntry {
    pub path: String,
    pub hash: [u8; 32],
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whole_file_hash: Option<[u8; 32]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_at: Option<i64>,
}

/// One tombstone from an `AppKey`'s tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppKeyTombstone {
    /// Original path that was removed (the `.hashtree/tombstones/`
    /// prefix has been stripped).
    pub path: String,
    /// Unix-seconds when this `AppKey` removed the file.
    pub tombstoned_at: i64,
}

/// One active logical path-kind replacement authored by an `AppKey` root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathKindReplacement {
    pub path: String,
    pub generation: i64,
}

/// Deterministic encrypted wire representation stored at
/// `.hashtree/path-kind-replacements`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathKindReplacementDocument {
    pub schema: u16,
    pub replacements: Vec<PathKindReplacement>,
}

impl PathKindReplacementDocument {
    pub const SCHEMA: u16 = 1;
}

/// What a single `AppKey` contributes to a merge.
#[derive(Debug, Clone)]
pub struct AppKeySnapshot<'a> {
    pub app_key_pubkey: &'a str,
    pub root: &'a AppKeyRootRef,
    pub files: Vec<AppKeyFileEntry>,
    pub tombstones: Vec<AppKeyTombstone>,
    /// `None` means the encrypted role document is absent (legacy root).
    /// `Some([])` is a role-aware root with no active replacements.
    pub path_kind_replacements: Option<Vec<PathKindReplacement>>,
}

/// One file in the merged view. `source_app_key_pubkey` is the `AppKey` whose
/// write currently wins for this path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergedEntry {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_path: Option<String>,
    pub hash: [u8; 32],
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whole_file_hash: Option<[u8; 32]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_at: Option<i64>,
    pub source_app_key_pubkey: String,
    pub published_at: i64,
}

/// A winning file candidate hidden by a tombstone, together with the exact
/// root that supplied that tombstone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuppressedMergedEntry {
    pub entry: MergedEntry,
    pub tombstone_app_key_pubkey: String,
    pub tombstone_root: AppKeyRootRef,
    pub tombstoned_at: i64,
}

/// The winning tombstone for one logical path, including its snapshot
/// provenance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergedTombstone {
    pub path: String,
    pub tombstoned_at: i64,
    pub source_app_key_pubkey: String,
    pub source_root: AppKeyRootRef,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergedPathKindReplacement {
    pub path: String,
    pub generation: i64,
    pub source_app_key_pubkey: String,
    pub source_root: AppKeyRootRef,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergedPathKindRoleRoot {
    pub source_app_key_pubkey: String,
    pub source_root: AppKeyRootRef,
}

/// Why a path is conflicted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergedConflictKind {
    WriteWrite,
    WriteDelete,
}

/// File-producing side of a conflicted path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergedConflictFile {
    pub app_key_pubkey: String,
    pub app_key_seq: u64,
    pub root_cid: String,
    #[serde(default)]
    pub published_at: i64,
    pub content_hash: String,
    pub content_cid_hash: String,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_at: Option<i64>,
}

/// Tombstone-producing side of a conflicted path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergedConflictTombstone {
    pub app_key_pubkey: String,
    pub app_key_seq: u64,
    pub root_cid: String,
    pub tombstoned_at: i64,
}

/// Provenance for a conflicted path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergedConflict {
    pub path: String,
    pub kind: MergedConflictKind,
    pub files: Vec<MergedConflictFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tombstone: Option<MergedConflictTombstone>,
}

/// The full merged drive view.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MergedView {
    pub files: Vec<MergedEntry>,
    pub suppressed_files: Vec<SuppressedMergedEntry>,
    pub tombstones: Vec<MergedTombstone>,
    pub path_kind_replacements: Vec<MergedPathKindReplacement>,
    pub path_kind_role_roots: Vec<MergedPathKindRoleRoot>,
    pub suppressed_by_tombstone: Vec<String>,
    pub conflicts: Vec<String>,
    pub conflict_details: Vec<MergedConflict>,
}

fn to_causal_root(root: &AppKeyRootRef) -> CausalRootRef {
    CausalRootRef {
        root_cid: root.root_cid.clone(),
        published_at: root.published_at,
        seq: root.app_key_seq,
        parents: root
            .parents
            .iter()
            .map(|p| CausalParent {
                writer_id: p.app_key_pubkey.clone(),
                seq: p.app_key_seq,
                root_cid: p.root_cid.clone(),
            })
            .collect(),
        observed: root
            .observed
            .iter()
            .map(|(k, o)| {
                (
                    k.clone(),
                    CausalObservation {
                        seq: o.app_key_seq,
                        root_cid: o.root_cid.clone(),
                    },
                )
            })
            .collect(),
        local_only: root.local_only,
    }
}

fn from_causal_root(root: &CausalRootRef) -> AppKeyRootRef {
    AppKeyRootRef {
        root_cid: root.root_cid.clone(),
        published_at: root.published_at,
        dck_generation: 0,
        app_key_seq: root.seq,
        parents: root
            .parents
            .iter()
            .map(|p| crate::RootParent {
                app_key_pubkey: p.writer_id.clone(),
                app_key_seq: p.seq,
                root_cid: p.root_cid.clone(),
            })
            .collect(),
        observed: root
            .observed
            .iter()
            .map(|(k, o)| {
                (
                    k.clone(),
                    crate::RootObservation {
                        app_key_seq: o.seq,
                        root_cid: o.root_cid.clone(),
                    },
                )
            })
            .collect(),
        local_only: root.local_only,
    }
}

fn to_merged_entry(entry: hashtree_merge::MergedCausalEntry) -> MergedEntry {
    MergedEntry {
        path: entry.path,
        source_path: None,
        hash: entry.hash,
        size: entry.size,
        whole_file_hash: entry.content_hash,
        modified_at: entry.modified_at,
        source_app_key_pubkey: entry.source_writer_id,
        published_at: entry.published_at,
    }
}

/// Merge across all authorized `AppKey` snapshots via `hashtree-merge`.
#[must_use]
pub fn merge_drives(authorized_app_keys: &[&str], snapshots: &[AppKeySnapshot<'_>]) -> MergedView {
    struct OwnedInputs<'a> {
        writer_id: &'a str,
        root: CausalRootRef,
        entries: Vec<CausalEntry>,
        tombstones: Vec<CausalTombstone>,
    }

    let allow: std::collections::BTreeSet<&str> = authorized_app_keys.iter().copied().collect();

    let mut path_kind_replacements = Vec::new();
    let mut path_kind_role_roots = Vec::new();
    let mut root_lookup: BTreeMap<(&str, u64, &str), &AppKeyRootRef> = BTreeMap::new();

    let mut owned: Vec<OwnedInputs<'_>> = Vec::with_capacity(snapshots.len());
    for snap in snapshots {
        if !allow.contains(snap.app_key_pubkey) {
            continue;
        }
        root_lookup.insert(
            (
                snap.app_key_pubkey,
                snap.root.app_key_seq,
                snap.root.root_cid.as_str(),
            ),
            snap.root,
        );
        if let Some(replacements) = &snap.path_kind_replacements {
            path_kind_role_roots.push(MergedPathKindRoleRoot {
                source_app_key_pubkey: snap.app_key_pubkey.to_string(),
                source_root: snap.root.clone(),
            });
            path_kind_replacements.extend(replacements.iter().map(|replacement| {
                MergedPathKindReplacement {
                    path: replacement.path.clone(),
                    generation: replacement.generation,
                    source_app_key_pubkey: snap.app_key_pubkey.to_string(),
                    source_root: snap.root.clone(),
                }
            }));
        }
        let entries = snap
            .files
            .iter()
            .filter(|file| !path_has_ignored_component(&file.path))
            .map(|file| CausalEntry {
                path: file.path.clone(),
                hash: file.hash,
                size: file.size,
                content_hash: file.whole_file_hash,
                modified_at: file.modified_at,
            })
            .collect();
        let tombstones = snap
            .tombstones
            .iter()
            .filter(|t| !path_has_ignored_component(&t.path))
            .map(|t| CausalTombstone {
                path: t.path.clone(),
                tombstoned_at: t.tombstoned_at,
            })
            .collect();
        owned.push(OwnedInputs {
            writer_id: snap.app_key_pubkey,
            root: to_causal_root(snap.root),
            entries,
            tombstones,
        });
    }

    let causal_snaps: Vec<CausalSnapshot<'_>> = owned
        .iter()
        .map(|item| CausalSnapshot {
            writer_id: item.writer_id,
            root: &item.root,
            entries: &item.entries,
            tombstones: &item.tombstones,
        })
        .collect();

    let merged = merge_causal_snapshots(authorized_app_keys, &causal_snaps);
    let resolve_root = |writer_id: &str, root: &CausalRootRef| -> AppKeyRootRef {
        root_lookup
            .get(&(writer_id, root.seq, root.root_cid.as_str()))
            .map_or_else(|| from_causal_root(root), |found| (*found).clone())
    };

    path_kind_replacements.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then(left.source_app_key_pubkey.cmp(&right.source_app_key_pubkey))
            .then(left.generation.cmp(&right.generation))
    });
    path_kind_role_roots.sort_by(|left, right| {
        left.source_app_key_pubkey
            .cmp(&right.source_app_key_pubkey)
            .then(left.source_root.root_cid.cmp(&right.source_root.root_cid))
    });

    MergedView {
        files: merged.entries.into_iter().map(to_merged_entry).collect(),
        suppressed_files: merged
            .suppressed_entries
            .into_iter()
            .map(|item| {
                let tombstone_root = resolve_root(&item.tombstone_writer_id, &item.tombstone_root);
                SuppressedMergedEntry {
                    entry: to_merged_entry(item.entry),
                    tombstone_app_key_pubkey: item.tombstone_writer_id,
                    tombstone_root,
                    tombstoned_at: item.tombstoned_at,
                }
            })
            .collect(),
        tombstones: merged
            .tombstones
            .into_iter()
            .map(|t| {
                let source_root = resolve_root(&t.source_writer_id, &t.source_root);
                MergedTombstone {
                    path: t.path,
                    tombstoned_at: t.tombstoned_at,
                    source_app_key_pubkey: t.source_writer_id,
                    source_root,
                }
            })
            .collect(),
        path_kind_replacements,
        path_kind_role_roots,
        suppressed_by_tombstone: merged.suppressed_paths,
        conflicts: merged.conflicts,
        conflict_details: merged
            .conflict_details
            .into_iter()
            .map(|detail| MergedConflict {
                path: detail.path,
                kind: match detail.kind {
                    CausalConflictKind::WriteWrite => MergedConflictKind::WriteWrite,
                    CausalConflictKind::WriteDelete => MergedConflictKind::WriteDelete,
                },
                files: detail
                    .entries
                    .into_iter()
                    .map(|f| MergedConflictFile {
                        app_key_pubkey: f.writer_id,
                        app_key_seq: f.seq,
                        root_cid: f.root_cid,
                        published_at: f.published_at,
                        content_hash: f.content_hash,
                        content_cid_hash: f.content_cid_hash,
                        size: f.size,
                        modified_at: f.modified_at,
                    })
                    .collect(),
                tombstone: detail.tombstone.map(|t| MergedConflictTombstone {
                    app_key_pubkey: t.writer_id,
                    app_key_seq: t.seq,
                    root_cid: t.root_cid,
                    tombstoned_at: t.tombstoned_at,
                }),
            })
            .collect(),
    }
}

pub(crate) fn root_relation(
    left_app_key: &str,
    left: &AppKeyRootRef,
    right_app_key: &str,
    right: &AppKeyRootRef,
) -> RootRelation {
    let left_causal = to_causal_root(left);
    let right_causal = to_causal_root(right);
    causal_relation(left_app_key, &left_causal, right_app_key, &right_causal)
}

mod tree_walk;
pub use tree_walk::walk_app_key_tree;
pub(crate) use tree_walk::{UserTreeIndex, walk_app_key_tree_indexed};

#[cfg(test)]
mod tests;
