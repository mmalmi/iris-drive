//! Operations on the folder visible in the mobile Files tab.
use std::path::Path;

use anyhow::{Context, Result, ensure};
use hashtree_core::Cid;
use hashtree_provider::ProviderFs;
use iris_drive_core::{
    AppConfig, Daemon, config_lock::ConfigMutationLock, indexer::should_ignore_name,
    paths::provider_root_staging_path_in, provider::list::find_provider_dir_entries,
    provider::normalize_provider_parent_path, shared_content::ensure_shared_path_writable,
};
use serde_json::{Value, json};

use super::{
    create_provider_dir, native_provider, native_provider_runtime,
    provider_write_is_probable_os_placeholder, source_len, unique_provider_path,
    write_provider_file_from_path,
};

pub(super) fn check_profile(config: &AppConfig, expected: &str) -> Result<()> {
    ensure!(
        config.profile.as_ref().is_some_and(
            |profile| profile.is_authorized() && profile.profile_id.to_string() == expected
        ),
        "The signed-in Drive profile changed"
    );
    Ok(())
}

pub(crate) fn list_json(dir: &str, profile: &str, parent: &str) -> Value {
    let result = native_provider_runtime().and_then(|rt| {
        rt.block_on(async {
            let parent = normalize_provider_parent_path(parent)?;
            let daemon = Daemon::open(dir)?;
            check_profile(daemon.config(), profile)?;
            let (_, visible, _) =
                iris_drive_core::provider::projection::provider_projection(&daemon).await?;
            let mut entries = find_provider_dir_entries(daemon.tree(), &visible.root_cid, &parent)
                .await?
                .context("This folder is no longer available")?;
            entries.sort_by_cached_key(|entry| {
                (entry.kind != "directory", entry.display_name.to_lowercase())
            });
            let writable =
                ensure_shared_path_writable(daemon.config(), &format!("{parent}/file")).is_ok();
            let dir_path = Path::new(dir);
            let link_store =
                iris_drive_core::link_shares::LinkShareStore::load(dir_path).unwrap_or_default();
            let active_join_links =
                iris_drive_core::link_shares::active_join_link_share_ids(dir_path);
            let enriched_entries: Vec<Value> = entries
                .into_iter()
                .map(|entry| {
                    let access = iris_drive_core::link_shares::item_access_for_provider_path(
                        daemon.config(),
                        &link_store.records,
                        &active_join_links,
                        &entry.path,
                    );
                    let can_share =
                        iris_drive_core::link_shares::can_set_link_access_at_provider_path(
                            daemon.config(),
                            &entry.path,
                        );
                    let mut obj = serde_json::to_value(&entry).unwrap_or_else(|_| json!({}));
                    if let Some(map) = obj.as_object_mut() {
                        map.insert("access".to_owned(), json!(access.kind()));
                        map.insert("access_label".to_owned(), json!(access.label()));
                        map.insert("access_detail".to_owned(), json!(access.detail()));
                        map.insert("can_share".to_owned(), json!(can_share));
                    }
                    obj
                })
                .collect();
            let folder_access = if parent.is_empty() {
                iris_drive_core::link_shares::ItemAccess::Private
            } else {
                iris_drive_core::link_shares::item_access_for_provider_path(
                    daemon.config(),
                    &link_store.records,
                    &active_join_links,
                    &parent,
                )
            };
            let can_share_folder = !parent.is_empty()
                && iris_drive_core::link_shares::can_set_link_access_at_provider_path(
                    daemon.config(),
                    &parent,
                );
            Ok(json!({
                "entries": enriched_entries,
                "writable": writable,
                "folder_access": folder_access.kind(),
                "folder_access_label": folder_access.label(),
                "folder_access_detail": folder_access.detail(),
                "can_share": can_share_folder,
            }))
        })
    });
    result.unwrap_or_else(|error| json!({"error": format!("{error:#}")}))
}

/// Check the profile, permissions, parent and name under the same lock as the
/// commit. A picker can return after another device has removed the destination.
pub(crate) fn add_json(dir: &str, profile: &str, parent: &str, name: &str, source: &str) -> Value {
    let result = native_provider_runtime().and_then(|rt| {
        rt.block_on(async {
            let parent = normalize_provider_parent_path(parent)?;
            let name = name.trim();
            ensure!(
                !name.is_empty()
                    && name != "."
                    && name != ".."
                    && !name.contains(['/', ':', '\\'])
                    && !name.chars().any(char::is_control),
                "Use a single file or folder name"
            );
            ensure!(!should_ignore_name(name), "This name is reserved by Drive");
            let dir_path = Path::new(dir);
            let _lock = ConfigMutationLock::acquire(dir_path).await?;
            let (mut daemon, provider, base) = native_provider(dir).await?;
            check_profile(daemon.config(), profile)?;
            ensure!(
                !provider_root_staging_path_in(dir_path).try_exists()?,
                "A file change is pending. Try again."
            );
            let entries = find_provider_dir_entries(daemon.tree(), &base, &parent)
                .await?
                .context("The destination folder is no longer available")?;
            let path = unique_provider_path(&entries, &parent, name, None);
            ensure_shared_path_writable(daemon.config(), &path)?;
            if source.is_empty() {
                create_provider_dir(&provider, &path).await?;
            } else {
                let source = Path::new(source);
                ensure!(
                    source_len(source)? != 0
                        || !provider_write_is_probable_os_placeholder(&entries, &path, &[]),
                    "Refusing an empty system placeholder"
                );
                write_provider_file_from_path(&provider, &path, source).await?;
            }
            let root =
                Cid::parse(provider.anchor().await.as_str()).context("reading saved Drive root")?;
            super::stage_pending_root(&mut daemon, profile, root, base).await?;
            Ok(json!({"path": path}))
        })
    });
    result.unwrap_or_else(|error| json!({"error": format!("{error:#}")}))
}

#[cfg(any(test, target_os = "android"))]
pub(crate) fn publish_json(dir: &str, profile: &str, allow_network: bool) -> Value {
    let uploads = super::pending_upload::PendingUpload::SharedFiles;
    if matches!(
        uploads.path(Path::new(dir), profile).try_exists(),
        Ok(false)
    ) {
        return json!({"ok": true, "pending": false});
    }
    uploads.publish_json(dir, Some(profile), allow_network)
}

#[cfg(test)]
mod tests;
