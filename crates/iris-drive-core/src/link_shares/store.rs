use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::{LinkAccess, LinkShare, merge_link_shares};

pub const LINK_SHARES_FILE: &str = "link-shares.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishedLinkTree {
    pub hash_hex: String,
    pub access: LinkAccess,
    pub created_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkShareStore {
    #[serde(default)]
    pub records: Vec<LinkShare>,
    #[serde(default)]
    pub published: BTreeMap<String, PublishedLinkTree>,
    #[serde(default)]
    pub retired: BTreeSet<String>,
}

impl LinkShareStore {
    pub fn load(config_dir: &Path) -> Result<Self> {
        let path = config_dir.join(LINK_SHARES_FILE);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => return Err(error).with_context(|| format!("reading {}", path.display())),
        };
        let mut store: Self = serde_json::from_slice(&bytes)
            .with_context(|| format!("parsing {}", path.display()))?;
        store.records.retain(LinkShare::is_valid);
        Ok(store)
    }

    pub fn save(&self, config_dir: &Path) -> Result<()> {
        let path = config_dir.join(LINK_SHARES_FILE);
        let bytes = serde_json::to_vec_pretty(self)?;
        crate::atomic_write(&path, &bytes)
            .with_context(|| format!("writing {}", path.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }

    pub fn merge(&mut self, incoming: &[LinkShare]) -> bool {
        let merged = merge_link_shares(&self.records, incoming);
        if merged == self.records {
            return false;
        }
        self.records = merged;
        true
    }

    #[must_use]
    pub fn last_created_at(&self, tree_key: &str) -> i64 {
        self.published
            .get(tree_key)
            .map_or(0, |item| item.created_at)
    }

    pub fn record_published(&mut self, record: &LinkShare, hash_hex: String, created_at: i64) {
        self.published.insert(
            record.tree_key(),
            PublishedLinkTree {
                hash_hex,
                access: record.access,
                created_at,
            },
        );
    }

    pub fn record_retired(&mut self, record: &LinkShare, created_at: i64) {
        self.published.insert(
            record.tree_key(),
            PublishedLinkTree {
                hash_hex: String::new(),
                access: LinkAccess::Off,
                created_at,
            },
        );
        self.retired.insert(record.retired_marker());
    }
}
