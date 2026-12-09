#[derive(Debug, Clone, Eq, PartialEq)]
#[cfg_attr(not(windows), allow(dead_code))]
enum WindowsCloudRootChange {
    Upsert(String),
    Delete(String),
    Rename {
        old_path: String,
        new_path: String,
    },
    Rescan {
        full: bool,
        recover_cached_deletes: bool,
        recursive_recent: bool,
    },
}

#[derive(Debug)]
enum WindowsCloudImportOutcome {
    Changed {
        root_cid: String,
        paths: Vec<String>,
    },
    Unchanged,
}

#[cfg(windows)]
fn start_windows_cloud_root_watch() -> Result<(
    Option<PathBuf>,
    Option<tokio::sync::mpsc::UnboundedReceiver<WindowsCloudRootChange>>,
    Option<notify::RecommendedWatcher>,
    Option<Value>,
)> {
    use notify::{RecursiveMode, Watcher};

    let root = match windows_cloud_root_setting()? {
        WindowsCloudRootSetting::Disabled => {
            return Ok((
                None,
                None,
                None,
                Some(json!({
                    "root": null,
                    "watching": false,
                    "disabled_by": "IRIS_DRIVE_WINDOWS_CLOUD_ROOT",
                })),
            ));
        }
        WindowsCloudRootSetting::Path(root) => root,
        WindowsCloudRootSetting::Default => {
            let home = dirs::home_dir().context("finding Windows profile directory")?;
            home.join("Iris Drive")
        }
    };
    std::fs::create_dir_all(&root)
        .with_context(|| format!("creating Windows Cloud Files root {}", root.display()))?;

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let callback_tx = tx.clone();
    let callback_root = root.clone();
    let mut watcher = notify::recommended_watcher(move |result| match result {
        Ok(event) => {
            for change in windows_cloud_changes_from_event(&callback_root, event) {
                let _ = callback_tx.send(change);
            }
        }
        Err(error) => {
            eprintln!("windows cloud root watch error: {error:#}");
        }
    })
    .context("creating Windows Cloud Files watcher")?;
    watcher
        .watch(&root, RecursiveMode::Recursive)
        .with_context(|| format!("watching Windows Cloud Files root {}", root.display()))?;
    let _ = tx.send(WindowsCloudRootChange::Rescan {
        full: true,
        recover_cached_deletes: windows_cloud_cached_delete_recovery_enabled(),
        recursive_recent: false,
    });
    let periodic_tx = tx.clone();
    let _ = std::thread::Builder::new()
        .name("windows-cloud-local-state-validate".to_string())
        .spawn(move || {
            loop {
                std::thread::sleep(std::time::Duration::from_secs(
                    WINDOWS_CLOUD_LOCAL_STATE_VALIDATE_INTERVAL_SECS,
                ));
                if periodic_tx
                    .send(windows_cloud_periodic_validate_change())
                    .is_err()
                {
                    break;
                }
            }
        });

    Ok((
        Some(root.clone()),
        Some(rx),
        Some(watcher),
        Some(json!({
            "root": root.display().to_string(),
            "watching": true,
        })),
    ))
}

#[derive(Debug, Clone, Eq, PartialEq)]
#[cfg_attr(not(windows), allow(dead_code))]
enum WindowsCloudRootSetting {
    Default,
    Disabled,
    Path(PathBuf),
}

#[cfg_attr(not(windows), allow(dead_code))]
fn windows_cloud_root_setting() -> Result<WindowsCloudRootSetting> {
    match std::env::var("IRIS_DRIVE_WINDOWS_CLOUD_ROOT") {
        Ok(value) => Ok(windows_cloud_root_setting_from_env_value(Some(&value))),
        Err(std::env::VarError::NotPresent) => Ok(windows_cloud_root_setting_from_env_value(None)),
        Err(error) => Err(error).context("reading IRIS_DRIVE_WINDOWS_CLOUD_ROOT"),
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
fn windows_cloud_root_setting_from_env_value(
    value: Option<&str>,
) -> WindowsCloudRootSetting {
    let Some(value) = value else {
        return WindowsCloudRootSetting::Default;
    };
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return WindowsCloudRootSetting::Default;
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "0" | "false" | "off" | "disabled" | "none" => WindowsCloudRootSetting::Disabled,
        _ => WindowsCloudRootSetting::Path(PathBuf::from(trimmed)),
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
fn windows_cloud_periodic_validate_change() -> WindowsCloudRootChange {
    WindowsCloudRootChange::Rescan {
        full: false,
        recover_cached_deletes: false,
        recursive_recent: false,
    }
}

fn windows_cloud_changes_with_event_rescan(
    mut changes: Vec<WindowsCloudRootChange>,
) -> Vec<WindowsCloudRootChange> {
    let has_local_event = changes.iter().any(|change| {
        matches!(
            change,
            WindowsCloudRootChange::Upsert(_)
                | WindowsCloudRootChange::Delete(_)
                | WindowsCloudRootChange::Rename { .. }
        )
    });
    let has_rescan = changes
        .iter()
        .any(|change| matches!(change, WindowsCloudRootChange::Rescan { .. }));
    if has_local_event && !has_rescan {
        changes.push(WindowsCloudRootChange::Rescan {
            full: false,
            recover_cached_deletes: false,
            recursive_recent: true,
        });
    }
    changes
}

#[cfg(windows)]
fn windows_cloud_changes_from_event(
    root: &Path,
    event: notify::Event,
) -> Vec<WindowsCloudRootChange> {
    use notify::event::{EventKind, ModifyKind, RenameMode};

    match event.kind {
        EventKind::Modify(ModifyKind::Name(RenameMode::Both)) if event.paths.len() >= 2 => {
            match (
                windows_cloud_relative_path(root, &event.paths[0]),
                windows_cloud_relative_path(root, &event.paths[1]),
            ) {
                (Some(old_path), Some(new_path)) => {
                    vec![WindowsCloudRootChange::Rename { old_path, new_path }]
                }
                _ => Vec::new(),
            }
        }
        EventKind::Modify(ModifyKind::Name(RenameMode::From)) | EventKind::Remove(_) => event
            .paths
            .iter()
            .filter_map(|path| windows_cloud_relative_path(root, path))
            .map(WindowsCloudRootChange::Delete)
            .collect(),
        EventKind::Modify(ModifyKind::Name(RenameMode::Both))
        | EventKind::Modify(ModifyKind::Name(RenameMode::To))
        | EventKind::Modify(ModifyKind::Name(RenameMode::Any))
        | EventKind::Modify(ModifyKind::Name(RenameMode::Other))
        | EventKind::Create(_)
        | EventKind::Modify(ModifyKind::Any)
        | EventKind::Modify(ModifyKind::Data(_))
        | EventKind::Modify(ModifyKind::Metadata(_))
        | EventKind::Modify(ModifyKind::Other)
        | EventKind::Any
        | EventKind::Other => event
            .paths
            .iter()
            .filter_map(|path| windows_cloud_relative_path(root, path))
            .map(WindowsCloudRootChange::Upsert)
            .collect(),
        EventKind::Access(_) => Vec::new(),
    }
}

const WINDOWS_CLOUD_RECENT_STAT_SETTLE_SECS: u64 = 2;

#[derive(Debug, Clone, Eq, PartialEq)]
struct WindowsCloudFileStatStamp {
    exists: bool,
    len: u64,
    modified: Option<std::time::SystemTime>,
}

#[derive(Debug, Clone, Eq, PartialEq)]
struct WindowsCloudTopLevelStamp {
    name: String,
    is_dir: bool,
    is_reparse: bool,
    len: u64,
    modified: Option<std::time::SystemTime>,
}

#[derive(Debug, Clone, Default)]
struct WindowsCloudIdleValidationCache {
    config_stamps: Option<[WindowsCloudFileStatStamp; 4]>,
    top_level_entries: Option<Vec<WindowsCloudTopLevelStamp>>,
    tracked_paths: Vec<String>,
    has_pending_stale_cleanup: bool,
    clean_pruned_root: Option<Cid>,
}

impl WindowsCloudIdleValidationCache {
    fn can_skip_periodic_validate(
        &self,
        config_dir: &Path,
        sync_root: &Path,
        changes: &[WindowsCloudRootChange],
    ) -> bool {
        self.can_skip_periodic_validate_at(
            config_dir,
            sync_root,
            changes,
            std::time::SystemTime::now(),
        )
    }

    fn can_skip_periodic_validate_at(
        &self,
        config_dir: &Path,
        sync_root: &Path,
        changes: &[WindowsCloudRootChange],
        now: std::time::SystemTime,
    ) -> bool {
        if changes.is_empty()
            || !changes
                .iter()
                .all(|change| *change == windows_cloud_periodic_validate_change())
        {
            return false;
        }
        if self.has_pending_stale_cleanup {
            return false;
        }
        let (Some(cached_config_stamps), Some(cached_top_level)) = (
            self.config_stamps.as_ref(),
            self.top_level_entries.as_ref(),
        ) else {
            return false;
        };
        let current_config_stamps = windows_cloud_config_state_stamps(config_dir);
        if &current_config_stamps != cached_config_stamps {
            return false;
        }
        let settle_cutoff = now
            .checked_sub(std::time::Duration::from_secs(
                WINDOWS_CLOUD_RECENT_STAT_SETTLE_SECS,
            ))
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        if current_config_stamps
            .iter()
            .any(|stamp| stamp.exists && windows_cloud_modified_is_unsettled(stamp.modified, settle_cutoff))
        {
            return false;
        }
        let Ok((current_top_level, has_unsettled_top_level)) =
            windows_cloud_top_level_stamps(sync_root, settle_cutoff)
        else {
            return false;
        };
        if has_unsettled_top_level || &current_top_level != cached_top_level {
            return false;
        }
        for path in &self.tracked_paths {
            let full_path = windows_cloud_full_path(sync_root, path);
            if std::fs::symlink_metadata(&full_path).is_err() {
                return false;
            }
        }
        true
    }

    fn record_completed_pass(
        &mut self,
        config_dir: &Path,
        sync_root: &Path,
        expected_entries: &[WindowsCloudExpectedEntry],
        written_state: &[WindowsCloudLocalStateEntry],
        clean_pruned_root: Option<Cid>,
    ) {
        let expected_paths: BTreeSet<&str> = expected_entries
            .iter()
            .map(|entry| entry.path.as_str())
            .collect();
        self.has_pending_stale_cleanup = written_state.iter().any(|entry| {
            normalize_provider_path(&entry.path).is_ok_and(|path| {
                !iris_drive_core::path_has_ignored_component(&path)
                    && !expected_paths.contains(path.as_str())
            })
        });
        self.tracked_paths = written_state
            .iter()
            .filter_map(|entry| normalize_provider_path(&entry.path).ok())
            .filter(|path| !iris_drive_core::path_has_ignored_component(path))
            .collect();
        self.config_stamps = Some(windows_cloud_config_state_stamps(config_dir));
        self.top_level_entries = windows_cloud_top_level_stamps(
            sync_root,
            std::time::SystemTime::UNIX_EPOCH,
        )
        .ok()
        .map(|(entries, _)| entries);
        self.clean_pruned_root = clean_pruned_root;
    }
}

fn windows_cloud_modified_is_unsettled(
    modified: Option<std::time::SystemTime>,
    settle_cutoff: std::time::SystemTime,
) -> bool {
    modified.is_some_and(|modified| modified >= settle_cutoff)
}

fn windows_cloud_file_stat_stamp(path: &Path) -> WindowsCloudFileStatStamp {
    match std::fs::metadata(path) {
        Ok(metadata) => WindowsCloudFileStatStamp {
            exists: true,
            len: metadata.len(),
            modified: metadata.modified().ok(),
        },
        Err(_) => WindowsCloudFileStatStamp {
            exists: false,
            len: 0,
            modified: None,
        },
    }
}

fn windows_cloud_config_state_stamps(config_dir: &Path) -> [WindowsCloudFileStatStamp; 4] {
    [
        windows_cloud_file_stat_stamp(&config_path_in(config_dir)),
        windows_cloud_file_stat_stamp(&config_dir.join(WINDOWS_CLOUD_LOCAL_STATE_FILE)),
        windows_cloud_file_stat_stamp(&config_dir.join("windows-cloud-provider-paths.json")),
        windows_cloud_file_stat_stamp(&config_dir.join(WINDOWS_CLOUD_CLEANUP_DELETE_FILE)),
    ]
}

fn windows_cloud_top_level_stamps(
    sync_root: &Path,
    settle_cutoff: std::time::SystemTime,
) -> Result<(Vec<WindowsCloudTopLevelStamp>, bool)> {
    let mut entries = Vec::new();
    let mut has_unsettled = false;
    if !sync_root.is_dir() {
        return Ok((entries, false));
    }
    for entry in
        std::fs::read_dir(sync_root).with_context(|| format!("reading {}", sync_root.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        let metadata = match std::fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("reading metadata for {}", path.display()));
            }
        };
        let is_dir = metadata.is_dir();
        let is_reparse = windows_cloud_metadata_is_reparse_point(&metadata);
        let modified = metadata.modified().ok();
        if (!is_reparse || is_dir) && windows_cloud_modified_is_unsettled(modified, settle_cutoff) {
            has_unsettled = true;
        }
        entries.push(WindowsCloudTopLevelStamp {
            name: entry.file_name().to_string_lossy().into_owned(),
            is_dir,
            is_reparse,
            len: if is_dir { 0 } else { metadata.len() },
            modified,
        });
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    Ok((entries, has_unsettled))
}

#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
async fn import_windows_cloud_root_changes_and_publish(
    client: &nostr_sdk::Client,
    config_dir: &Path,
    sync_root: &Path,
    changes: Vec<WindowsCloudRootChange>,
    idle_cache: &mut WindowsCloudIdleValidationCache,
    direct_roots: &mut DirectRootExchange,
    fips_blocks: Option<&FsFipsBlockSync>,
    daemon_tasks: &DaemonTaskSet,
) -> Result<WindowsCloudImportOutcome> {
    let changes = windows_cloud_changes_with_event_rescan(changes);
    if idle_cache.can_skip_periodic_validate(config_dir, sync_root, &changes) {
        return Ok(WindowsCloudImportOutcome::Unchanged);
    }
    let config_lock = ConfigMutationLock::acquire(config_dir).await?;
    let daemon = Daemon::open(config_dir).context("opening daemon for Windows Cloud Files root")?;
    let visible = iris_drive_core::primary_merged_root(daemon.tree(), daemon.config())
        .await
        .context("building Windows Cloud Files provider root")?;
    let provider = HashTreeProviderFs::open(daemon.tree_handle(), visible.root_cid.clone()).await?;
    let before = provider.current_root().await;
    let placeholder_paths = load_windows_cloud_provider_path_cache(config_dir);
    let previous_local_state = load_windows_cloud_local_state(config_dir);
    let protected_local_mutations = windows_cloud_protected_local_mutation_paths(&changes);
    let mut changed_paths = BTreeSet::new();
    let mut tombstone_paths = BTreeSet::new();
    if idle_cache.clean_pruned_root.as_ref() != Some(&before) {
        for path in prune_ignored_provider_paths(&provider).await? {
            changed_paths.insert(path);
        }
    }
    let expected_root = provider.current_root().await;
    let expected_entries =
        windows_cloud_provider_expected_entries(daemon.tree(), &expected_root).await?;
    let expected_paths: BTreeSet<String> = expected_entries
        .iter()
        .map(|entry| entry.path.clone())
        .collect();
    for path in windows_cloud_remove_stale_synced_local_items(
        sync_root,
        &expected_paths,
        &previous_local_state,
        &protected_local_mutations,
    ) {
        changed_paths.insert(path);
    }

    for change in changes {
        match change {
            WindowsCloudRootChange::Upsert(path) => {
                if apply_windows_cloud_upsert(&provider, sync_root, &path, &placeholder_paths)
                    .await?
                {
                    changed_paths.insert(path);
                }
            }
            WindowsCloudRootChange::Delete(path) => {
                if consume_windows_cloud_cleanup_delete_marker(config_dir, &path) {
                    continue;
                }
                if apply_windows_cloud_delete_if_local_missing(&provider, sync_root, &path).await? {
                    changed_paths.insert(path.clone());
                    tombstone_paths.insert(path);
                }
            }
            WindowsCloudRootChange::Rename { old_path, new_path } => {
                if apply_windows_cloud_rename(
                    &provider,
                    sync_root,
                    &old_path,
                    &new_path,
                    &placeholder_paths,
                )
                .await?
                {
                    changed_paths.insert(old_path.clone());
                    changed_paths.insert(new_path);
                    tombstone_paths.insert(old_path);
                }
            }
            WindowsCloudRootChange::Rescan {
                full,
                recover_cached_deletes,
                recursive_recent,
            } => {
                for path in windows_cloud_rescan_missing_cached_provider_paths(
                    sync_root,
                    &placeholder_paths,
                    recover_cached_deletes,
                )? {
                    if consume_windows_cloud_cleanup_delete_marker(config_dir, &path) {
                        continue;
                    }
                    if apply_windows_cloud_delete(&provider, &path).await? {
                        changed_paths.insert(path.clone());
                        tombstone_paths.insert(path);
                    }
                }
                let local_paths = if full {
                    windows_cloud_local_projected_paths(sync_root)?
                } else if recursive_recent {
                    windows_cloud_recent_local_projected_paths_recursive(sync_root)?
                } else {
                    windows_cloud_recent_local_projected_paths(sync_root)?
                };
                for path in local_paths {
                    if apply_windows_cloud_upsert(&provider, sync_root, &path, &placeholder_paths)
                        .await?
                    {
                        changed_paths.insert(path);
                    }
                }
            }
        }
    }
    for path in windows_cloud_missing_previous_local_state_paths(
        sync_root,
        &previous_local_state,
        &protected_local_mutations,
    )? {
        if apply_windows_cloud_delete(&provider, &path).await? {
            changed_paths.insert(path.clone());
            tombstone_paths.insert(path);
        }
    }

    let root = provider.current_root().await;
    let current_entries = if root == expected_root {
        expected_entries
    } else {
        windows_cloud_provider_expected_entries(daemon.tree(), &root).await?
    };
    let snapshot_protected_paths = BTreeSet::new();
    drop(provider);
    drop(daemon);

    if root == before {
        let written_state = write_windows_cloud_local_state(
            config_dir,
            sync_root,
            &current_entries,
            &previous_local_state,
            &snapshot_protected_paths,
        );
        idle_cache.record_completed_pass(
            config_dir,
            sync_root,
            &current_entries,
            &written_state,
            Some(expected_root),
        );
        return Ok(WindowsCloudImportOutcome::Unchanged);
    }

    let import = import_mount_root_for_publish(
        config_dir,
        root.clone(),
        Some(before),
        Some(&tombstone_paths),
    )
    .await
    .context("importing Windows Cloud Files root")?;
    drop(config_lock);
    if let Some(import) = import {
        publish_imported_mount_root(
            client,
            config_dir,
            import,
            direct_roots,
            fips_blocks,
            daemon_tasks,
        )
        .await
        .context("publishing Windows Cloud Files root")?;
    }

    // Write synced local-state only after the config root has advanced. If this
    // cache wins the race against provider list, the Windows app can mistake a
    // fresh local mutation for stale projection residue and prune it.
    let written_state = write_windows_cloud_local_state(
        config_dir,
        sync_root,
        &current_entries,
        &previous_local_state,
        &snapshot_protected_paths,
    );
    idle_cache.record_completed_pass(
        config_dir,
        sync_root,
        &current_entries,
        &written_state,
        None,
    );

    Ok(WindowsCloudImportOutcome::Changed {
        root_cid: root.to_string(),
        paths: changed_paths.into_iter().collect(),
    })
}

fn windows_cloud_protected_local_mutation_paths(
    changes: &[WindowsCloudRootChange],
) -> BTreeSet<String> {
    let mut protected = BTreeSet::new();
    for change in changes {
        match change {
            WindowsCloudRootChange::Upsert(path) => {
                windows_cloud_insert_path_and_ancestors(&mut protected, path);
            }
            WindowsCloudRootChange::Rename { new_path, .. } => {
                windows_cloud_insert_path_and_ancestors(&mut protected, new_path);
            }
            WindowsCloudRootChange::Delete(_)
            | WindowsCloudRootChange::Rescan { .. } => {}
        }
    }
    protected
}

fn windows_cloud_insert_path_and_ancestors(paths: &mut BTreeSet<String>, path: &str) {
    let Ok(mut path) = normalize_provider_path(path) else {
        return;
    };
    while !path.is_empty() {
        paths.insert(path.clone());
        let Some((parent, _name)) = path.rsplit_once('/') else {
            break;
        };
        path = parent.to_string();
    }
}
