#[allow(clippy::wildcard_imports)]
use super::*;

pub(crate) fn cmd_publish(
    config_dir: &std::path::Path,
    relay_override: &[String],
    timeout_secs: u64,
) -> Result<()> {
    use iris_drive_core::relay_sync;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building tokio runtime")?;
    runtime.block_on(async {
        let config = AppConfig::load_or_default(config_path_in(config_dir))?;
        let state = config
            .profile
            .clone()
            .ok_or_else(|| anyhow::anyhow!("not initialized; run `idrive init` first"))?;
        let relays = pick_relays(&config, relay_override);
        let _ = timeout_secs; // connect timeout not used by add_relay; kept for future
        let client = relay_sync::connect(&relays)
            .await
            .context("connecting to relays")?;

        let report = Box::pin(publish_current_state(&client, config_dir, &config, &state, true)).await?;

        relay_sync::shutdown_client(&client).await;
        let drive_iris_to_url = report
            .root_cid
            .as_ref()
            .and_then(|_| drive_iris_to_url_for_primary_drive(&config));
        let snapshot_url = report
            .root_cid
            .as_deref()
            .and_then(drive_iris_to_snapshot_url_for_root);
        println!(
            "{}",
            json!({
                "relays": relays,
                "blossom_servers": config.blossom_servers,
                "published_profile_roster_ops": report.published_profile_roster_ops,
                "profile_roster_publish_error": report.profile_roster_publish_error,
                "published_device_approval_receipts": report.published_device_approval_receipts,
                "device_approval_receipt_publish_error": report.device_approval_receipt_publish_error,
                "published_drive_root": report.published_drive_root,
                "published_share_roots": report.published_share_roots,
                "drive_root_publish_error": report.drive_root_publish_error,
                "published_files_root": report.published_files_root,
                "files_root_publish_error": report.files_root_publish_error,
                "root_cid": report.root_cid,
                "drive_iris_to_url": drive_iris_to_url,
                "files_iris_to_url": drive_iris_to_url,
                "snapshot_url": snapshot_url,
                "permalink_url": snapshot_url,
                "blossom_upload_error": report.blossom_upload_error,
                "blossom_upload": report.blossom_upload.map(|r| json!({
                    "total_hashes": r.total_hashes,
                    "uploaded": r.uploaded,
                    "already_present": r.already_present,
                })),
            })
        );
        Ok::<_, anyhow::Error>(())
    })
}

#[derive(Debug, Default)]
pub(crate) struct PublishStateReport {
    published_profile_roster_ops: usize,
    profile_roster_publish_error: Option<String>,
    published_device_approval_receipts: usize,
    device_approval_receipt_publish_error: Option<String>,
    published_share_access_snapshots: usize,
    published_share_roots: usize,
    share_access_snapshot_publish_error: Option<String>,
    published_drive_root: bool,
    pub(crate) drive_root_publish_error: Option<String>,
    published_files_root: bool,
    files_root_publish_error: Option<String>,
    calendar_replica_pending: bool,
    root_cid: Option<String>,
    blossom_upload: Option<UploadReport>,
    blossom_upload_error: Option<String>,
}

include!("publish/direct_root.rs");
include!("publish/direct_root_recovery.rs");
include!("publish/writer_storage.rs");

pub(crate) async fn announce_current_state_direct(
    direct_roots: &mut DirectRootExchange,
    config_dir: &Path,
    fips_blocks: Option<&FsFipsBlockSync>,
) -> Result<()> {
    let config = AppConfig::load_or_default_cached_profile(config_path_in(config_dir))?;
    let Some(state) = config.profile.as_ref() else {
        return Ok(());
    };
    direct_roots
        .announce_current_state(config_dir, &config, state, fips_blocks)
        .await
}

pub(crate) async fn upload_tree_to_blossom_with_hashtree(
    config_dir: &std::path::Path,
    config: &AppConfig,
    device: &iris_drive_core::AppKey,
    root_cid: Cid,
    _previous_root_cid: Option<Cid>,
) -> Result<UploadReport> {
    if config.blossom_servers.is_empty() {
        return Err(anyhow::anyhow!("no blossom servers configured"));
    }

    let bclient =
        iris_drive_core::blossom_sync_client(device.keys().clone(), &config.blossom_servers);
    let daemon = Daemon::open(config_dir).context("opening daemon for blossom upload")?;
    iris_drive_core::blossom_sync::upload_tree(daemon.tree(), &root_cid, &bclient)
        .await
        .context("uploading tree to blossom")
}

pub(crate) async fn maybe_upload_root_to_blossom(
    config_dir: &std::path::Path,
    config: &AppConfig,
    device: &iris_drive_core::AppKey,
    root_cid_str: &str,
    previous_root_cid: Option<&str>,
) -> Result<(Option<UploadReport>, Option<String>)> {
    if config.blossom_servers.is_empty() {
        return Ok((None, Some("no Blossom servers configured".to_string())));
    }

    let root_cid =
        Cid::parse(root_cid_str).with_context(|| format!("parsing root cid {root_cid_str}"))?;
    let previous_root_cid = previous_root_cid
        .map(Cid::parse)
        .transpose()
        .context("parsing previous root cid")?;
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(BLOSSOM_UPLOAD_TIMEOUT_SECS),
        upload_tree_to_blossom_with_hashtree(
            config_dir,
            config,
            device,
            root_cid,
            previous_root_cid,
        ),
    )
    .await;
    Ok(match result {
        Ok(Ok(upload)) => (Some(upload), None),
        Ok(Err(error)) => (None, Some(format!("{error:#}"))),
        Err(_) => (
            None,
            Some(format!("timed out after {BLOSSOM_UPLOAD_TIMEOUT_SECS}s")),
        ),
    })
}

pub(crate) async fn start_fips_block_sync(
    config_dir: &std::path::Path,
    config: &AppConfig,
) -> Result<FsFipsBlockSync> {
    let device =
        iris_drive_core::AppKey::load(key_path_in(config_dir)).context("loading app key")?;
    let daemon = Daemon::open(config_dir).context("opening daemon for direct FIPS sync")?;
    let local = daemon.tree().get_store().clone();
    iris_drive_core::FipsBlockSync::start_for_drive(&device, local, config)
        .await
        .context("starting direct FIPS block sync")
}

pub(crate) async fn download_tree_over_fips_with_retry(
    fips: &FsFipsBlockSync,
    root: &Cid,
    policy: FipsDownloadPolicy,
) -> Result<DownloadReport> {
    let mut last_error: Option<anyhow::Error> = None;
    for delay in std::iter::once(0).chain(policy.retry_delays.iter().copied()) {
        if delay > 0 {
            tokio::time::sleep(std::time::Duration::from_secs(delay)).await;
        }
        let download = fips.download_tree(root);
        let result = if let Some(timeout) = policy.attempt_timeout {
            match tokio::time::timeout(timeout, download).await {
                Ok(result) => result.map_err(anyhow::Error::from),
                Err(_) => Err(anyhow::anyhow!(
                    "FIPS download timed out after {}s",
                    timeout.as_secs()
                )),
            }
        } else {
            download.await.map_err(anyhow::Error::from)
        };
        match result {
            Ok(report) => return Ok(report),
            Err(error) => last_error = Some(error),
        }
    }
    Err(last_error.unwrap_or_else(|| anyhow::anyhow!("FIPS download failed")))
}

#[derive(Clone, Copy)]
pub(crate) struct FipsDownloadPolicy {
    retry_delays: &'static [u64],
    attempt_timeout: Option<std::time::Duration>,
}

pub(crate) fn fips_download_policy(config: &AppConfig) -> FipsDownloadPolicy {
    if config.blossom_servers.is_empty() {
        FipsDownloadPolicy {
            retry_delays: FIPS_DOWNLOAD_RETRY_DELAYS,
            attempt_timeout: Some(std::time::Duration::from_secs(
                FIPS_DOWNLOAD_ATTEMPT_TIMEOUT_SECS,
            )),
        }
    } else {
        FipsDownloadPolicy {
            retry_delays: &[],
            // Blossom already runs concurrently. Let FIPS finish within its
            // per-blob search/reply-idle bounds instead of canceling valid
            // progress to "fall back". The root-apply caller still bounds the
            // complete race, and a successful Blossom result cancels this read.
            attempt_timeout: None,
        }
    }
}

pub(crate) async fn download_roots_over_blossom(
    config_dir: &std::path::Path,
    config: &AppConfig,
    root_cid_strs: &[String],
) -> Result<DownloadReport> {
    if config.blossom_servers.is_empty() {
        return Err(anyhow::anyhow!("no blossom servers configured"));
    }

    let device =
        iris_drive_core::AppKey::load(key_path_in(config_dir)).context("loading app key")?;
    let daemon = Daemon::open(config_dir).context("opening daemon for Blossom sync")?;
    let local = daemon.tree().get_store().clone();
    let bclient =
        iris_drive_core::blossom_sync_client(device.keys().clone(), &config.blossom_servers);
    let mut totals = DownloadReport::default();
    for cid_str in root_cid_strs {
        let cid = Cid::parse(cid_str).with_context(|| format!("parsing root cid {cid_str}"))?;
        let report = iris_drive_core::blossom_sync::download_tree_with_retry(
            local.clone(),
            &cid,
            bclient.clone(),
            BLOSSOM_DOWNLOAD_RETRY_DELAYS,
        )
        .await
        .with_context(|| format!("downloading tree from Blossom for {cid_str}"))?;
        add_download_report(&mut totals, report);
    }
    Ok(totals)
}

pub(crate) fn add_download_report(total: &mut DownloadReport, report: DownloadReport) {
    total.total_hashes += report.total_hashes;
    total.fetched += report.fetched;
    total.already_local += report.already_local;
}

pub(crate) fn download_report_json(report: &DownloadReport) -> serde_json::Value {
    json!({
        "total_hashes": report.total_hashes,
        "fetched": report.fetched,
        "already_local": report.already_local,
    })
}

pub(crate) fn publish_state_report_json(report: &PublishStateReport) -> serde_json::Value {
    json!({
        "published_profile_roster_ops": report.published_profile_roster_ops,
        "profile_roster_publish_error": report.profile_roster_publish_error,
        "published_device_approval_receipts": report.published_device_approval_receipts,
        "device_approval_receipt_publish_error": report.device_approval_receipt_publish_error,
        "published_share_access_snapshots": report.published_share_access_snapshots,
        "share_access_snapshot_publish_error": report.share_access_snapshot_publish_error,
        "published_drive_root": report.published_drive_root,
                "published_share_roots": report.published_share_roots,
        "drive_root_publish_error": report.drive_root_publish_error,
        "published_files_root": report.published_files_root,
        "files_root_publish_error": report.files_root_publish_error,
        "root_cid": report.root_cid,
        "blossom_upload_error": report.blossom_upload_error,
        "blossom_upload": report.blossom_upload.as_ref().map(|r| json!({
            "total_hashes": r.total_hashes,
            "uploaded": r.uploaded,
            "already_present": r.already_present,
        })),
    })
}

pub(crate) async fn import_mount_root_for_publish(
    config_dir: &std::path::Path,
    visible_root: Cid,
    tombstone_base_root: Option<Cid>,
    tombstone_paths: Option<&BTreeSet<String>>,
) -> Result<Option<iris_drive_core::ImportReport>> {
    if !mount_visible_root_has_changed(&visible_root, tombstone_base_root.as_ref()) {
        let payload = json!({
            "event": "mounted_root_unchanged",
            "root_cid": visible_root.to_string(),
            "publish": {"queued": false},
        });
        write_daemon_status(config_dir, payload.clone());
        println!("{payload}");
        return Ok(None);
    }

    let mut daemon = Daemon::open(config_dir)
        .with_context(|| format!("opening daemon at {}", config_dir.display()))?;
    let import = daemon
        .import_visible_root_with_tombstone_base_and_paths(
            visible_root,
            tombstone_base_root,
            tombstone_paths,
        )
        .await
        .context("importing mounted root")?;
    Ok(Some(import))
}

pub(crate) async fn publish_imported_mount_root(
    client: &nostr_sdk::Client,
    config_dir: &std::path::Path,
    import: iris_drive_core::ImportReport,
    direct_roots: &mut DirectRootExchange,
    fips_blocks: Option<&FsFipsBlockSync>,
    daemon_tasks: &DaemonTaskSet,
) -> Result<()> {
    let updated_config = AppConfig::load_or_default(config_path_in(config_dir))?;
    let Some(updated_state) = updated_config.profile.clone() else {
        return Err(anyhow::anyhow!("missing account after mount import"));
    };
    direct_roots.invalidate_current_sync_events_cache();
    let direct_root_mesh_error =
        match announce_current_state_direct(direct_roots, config_dir, fips_blocks).await {
            Ok(()) => None,
            Err(error) => Some(format!("{error:#}")),
        };
    daemon_tasks.push(spawn_publish_current_state(
        client.clone(),
        config_dir.to_path_buf(),
        updated_config,
        updated_state,
        true,
        "mounted_root_publish_finished",
        json!({"root_cid": import.root_cid.clone()}),
    ));
    println!(
        "{}",
        json!({
            "event": "mounted_root",
            "import": {
                "root_cid": import.root_cid,
                "file_count": import.file_count,
                "top_level_entries": import.top_level_entries,
            },
            "direct_root_mesh_error": direct_root_mesh_error,
            "publish": {"queued": true, "upload_blossom": true},
        })
    );
    Ok(())
}

fn mount_visible_root_has_changed(visible_root: &Cid, tombstone_base_root: Option<&Cid>) -> bool {
    !tombstone_base_root.is_some_and(|base| base == visible_root)
}

pub(crate) fn spawn_publish_current_state(
    client: nostr_sdk::Client,
    config_dir: PathBuf,
    config: AppConfig,
    state: ProfileState,
    upload_blossom: bool,
    event_name: &'static str,
    context: Value,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let started = std::time::Instant::now();
        let mut retry_calendar = false;
        let payload = match Box::pin(publish_current_state(
            &client,
            &config_dir,
            &config,
            &state,
            upload_blossom,
        ))
        .await
        {
            Ok(report) => {
                retry_calendar = report.calendar_replica_pending;
                json!({
                    "event": event_name,
                    "elapsed_ms": started.elapsed().as_millis(),
                    "context": context,
                    "publish": publish_state_report_json(&report),
                })
            }
            Err(error) => json!({
                "event": format!("{event_name}_error"),
                "elapsed_ms": started.elapsed().as_millis(),
                "context": context,
                "error": format!("{error:#}"),
            }),
        };
        write_daemon_status(&config_dir, payload.clone());
        println!("{payload}");
        if retry_calendar && upload_blossom && !config.blossom_servers.is_empty() {
            retry_writer_storage_publication(&client, &config_dir, &state).await;
        }
    })
}

#[allow(clippy::too_many_lines)]
pub(crate) async fn publish_current_state(
    client: &nostr_sdk::Client,
    config_dir: &std::path::Path,
    _config: &AppConfig,
    state: &ProfileState,
    upload_blossom: bool,
) -> Result<PublishStateReport> {
    use iris_drive_core::relay_sync;

    let prepared = iris_drive_core::shared_content::prepare_shared_folder_roots(config_dir).await?;
    let config = &prepared;
    let state = config.profile.as_ref().unwrap_or(state);
    let mut report = PublishStateReport::default();
    let approval_handoff = if state.pending_device_approval_receipts.is_empty() {
        None
    } else {
        match iris_drive_core::prepare_device_approval_root_handoff(config_dir).await {
            Ok(handoff) => {
                report.root_cid = Some(handoff.root.root_cid.clone());
                report.blossom_upload = Some(handoff.blossom_upload);
                Some(handoff)
            }
            Err(error) => {
                let error = format!("preparing device approval Drive root: {error:#}");
                report.blossom_upload_error = Some(error.clone());
                report.drive_root_publish_error = Some(error.clone());
                report.device_approval_receipt_publish_error = Some(error);
                return Ok(report);
            }
        }
    };
    let refreshed_config = if approval_handoff.is_some() {
        Some(
            AppConfig::load_or_default(config_path_in(config_dir))
                .context("reloading device approval Drive root")?,
        )
    } else {
        None
    };
    let config = refreshed_config.as_ref().unwrap_or(config);
    let state = refreshed_config
        .as_ref()
        .and_then(|config| config.profile.as_ref())
        .unwrap_or(state);
    let publisher = relay_sync::DriveEventPublisher::for_config_dir(config_dir, client);

    if !state.profile_roster_ops.is_empty() {
        match relay_publish_with_timeout(
            publisher.publish_nostr_identity_roster_ops(&state.profile_roster_ops),
        )
        .await
        {
            Ok(event_ids) => report.published_profile_roster_ops = event_ids.len(),
            Err(error) => {
                report.profile_roster_publish_error = Some(error);
                if approval_handoff.is_some() {
                    return Ok(report);
                }
            }
        }
        // Acceptances signed by recovery phrases this device added.
        if let Err(error) = relay_publish_with_timeout(
            iris_drive_core::recovery_acceptance::publish_queued_facet_acceptances(
                client, config_dir,
            ),
        )
        .await
        {
            report.profile_roster_publish_error.get_or_insert(error);
        }
    }
    if let Some(handoff) = approval_handoff.as_ref() {
        let device = iris_drive_core::identity::AppKey::load(key_path_in(config_dir))
            .context("loading AppKey for device approval Drive root")?;
        match relay_publish_with_timeout(handoff.publish(config_dir, client, device.keys())).await {
            Ok(_) => report.published_drive_root = true,
            Err(error) => {
                report.drive_root_publish_error = Some(error);
                return Ok(report);
            }
        }
    }
    for pending in &state.pending_device_approval_receipts {
        match relay_publish_with_timeout(publisher.publish_pending_device_approval_receipt(pending))
            .await
        {
            Ok(_) => report.published_device_approval_receipts += 1,
            Err(error) => report.device_approval_receipt_publish_error = Some(error),
        }
    }

    if !config.shared_folders.is_empty() {
        let device = iris_drive_core::identity::AppKey::load(key_path_in(config_dir))
            .context("loading app key")?;
        for folder in &config.shared_folders {
            if !iris_drive_core::shared_folder_app_key_can_admin(folder, &state.app_key_pubkey) {
                continue;
            }
            let snapshot = match iris_drive_core::sign_share_access_snapshot(
                device.keys(),
                folder,
                folder.access.updated_at,
            ) {
                Ok(snapshot) => snapshot,
                Err(error) => {
                    report.share_access_snapshot_publish_error = Some(error.to_string());
                    continue;
                }
            };
            match relay_publish_with_timeout(publisher.publish_share_access_snapshot(&snapshot))
                .await
            {
                Ok(_) => report.published_share_access_snapshots += 1,
                Err(error) => report.share_access_snapshot_publish_error = Some(error),
            }
        }
    }

    let device = iris_drive_core::identity::AppKey::load(key_path_in(config_dir))?;
    for folder in &config.shared_folders {
        if !iris_drive_core::shared_folder_app_key_can_write_roots(folder, &state.app_key_pubkey)
            && iris_drive_core::guest_room::held_role(folder, &state.app_key_pubkey)
                == Some(iris_drive_core::ShareRole::Editor)
        {
            match iris_drive_core::guest_room::sync::publish(client, config_dir, folder.share_id)
                .await
            {
                Err(err) => report.drive_root_publish_error = Some(err.to_string()),
                Ok(true) => report.published_share_roots += 1,
                Ok(false) => {}
            }
        }
        if !iris_drive_core::shared_folder_app_key_can_write_roots(folder, &state.app_key_pubkey) {
            continue;
        }
        let Some(root) = folder.app_key_roots.get(&state.app_key_pubkey) else {
            continue;
        };
        if root.local_only {
            continue;
        }
        if upload_blossom {
            let (uploaded, error) =
                maybe_upload_root_to_blossom(config_dir, config, &device, &root.root_cid, None)
                    .await?;
            if uploaded.is_none() || error.is_some() {
                report.drive_root_publish_error =
                    Some(error.unwrap_or_else(|| "Could not upload shared folder".into()));
                continue;
            }
        }
        match relay_publish_with_timeout(relay_sync::publish_drive_root(
            config_dir,
            client,
            device.keys(),
            &folder.share_id.to_string(),
            iris_drive_core::PRIMARY_DRIVE_ID,
            &iris_drive_core::shared_content::share_root_for_publish(folder, root),
            &iris_drive_core::shared_folder_key_recipient_pubkeys(folder),
        ))
        .await
        {
            Ok(_) => report.published_share_roots += 1,
            Err(error) => report.drive_root_publish_error = Some(error),
        }
    }

    if approval_handoff.is_none()
        && let Some(drive) = config.drive(iris_drive_core::private_trash::DRIVE_ID)
    {
        let recipients = iris_drive_core::drive_root_key_recipient_pubkeys(state, drive);
        if !recipients.is_empty()
            && let Some(root) = publishable_app_key_root(config_dir, drive, state).await?
        {
            ensure_publishable_root_locally_available(config_dir, config, &root.root_cid).await?;
            let device = iris_drive_core::AppKey::load(key_path_in(config_dir))
                .context("loading app key")?;
            if upload_blossom {
                let (uploaded, error) =
                    maybe_upload_root_to_blossom(config_dir, config, &device, &root.root_cid, None)
                        .await?;
                if uploaded.is_none() || error.is_some() {
                    report.drive_root_publish_error = Some(format!(
                        "withheld Trash root: {}",
                        error.as_deref().unwrap_or("blocks unavailable on Blossom")
                    ));
                    return Ok(report);
                }
            }
            if let Err(error) = relay_publish_with_timeout(relay_sync::publish_drive_root(
                config_dir,
                client,
                device.keys(),
                &state.root_scope_id(),
                &drive.drive_id,
                &root,
                &recipients,
            ))
            .await
            {
                report.drive_root_publish_error = Some(error);
                return Ok(report);
            }
        }
    }

    let approval_root_cid = approval_handoff
        .as_ref()
        .map(|handoff| handoff.root.root_cid.as_str());
    let mut published_primary_files_root = false;
    if state.can_write_roots()
        && let Some(drive) = config.drive(iris_drive_core::PRIMARY_DRIVE_ID)
        && let Some(root) = publishable_app_key_root(config_dir, drive, state).await?
    {
        let authorized_app_key_pubkeys =
            iris_drive_core::drive_root_key_recipient_pubkeys(state, drive);
        if authorized_app_key_pubkeys.is_empty() {
            return Ok(report);
        }
        ensure_publishable_root_locally_available(config_dir, config, &root.root_cid).await?;
        let device = iris_drive_core::identity::AppKey::load(key_path_in(config_dir))
            .context("loading app key")?;
        report.root_cid = Some(root.root_cid.clone());

        let approval_root_already_published =
            approval_root_cid == Some(root.root_cid.as_str()) && report.published_drive_root;
        let mut root_blocks_available = approval_root_already_published || !upload_blossom;
        if upload_blossom && !approval_root_already_published {
            let (blossom_upload, blossom_upload_error) =
                maybe_upload_root_to_blossom(config_dir, config, &device, &root.root_cid, None)
                    .await?;
            root_blocks_available = blossom_upload.is_some() && blossom_upload_error.is_none();
            report.blossom_upload = blossom_upload;
            report.blossom_upload_error = blossom_upload_error;
        }

        if !root_blocks_available {
            report.drive_root_publish_error = Some(
                "withheld Drive root because its blocks are unavailable on Blossom".to_string(),
            );
        } else if !approval_root_already_published {
            match relay_publish_with_timeout(relay_sync::publish_drive_root(
                config_dir,
                client,
                device.keys(),
                &state.root_scope_id(),
                &drive.drive_id,
                &root,
                &authorized_app_key_pubkeys,
            ))
            .await
            {
                Ok(_) => report.published_drive_root = true,
                Err(error) => report.drive_root_publish_error = Some(error),
            }
        }
        published_primary_files_root = root_blocks_available;
    }

    if state.can_write_roots() {
        let account = Profile::load(state.clone(), config_dir).context("loading profile")?;
        let device = iris_drive_core::identity::AppKey::load(key_path_in(config_dir))
            .context("loading app key")?;
        let local_replica = iris_drive_core::calendar::local_replica_tree(config_dir, state)?;
        for drive in config.drives.iter().filter(|drive| {
            drive.drive_id == iris_drive_core::PRIMARY_DRIVE_ID
                || local_replica.as_deref() == Some(drive.drive_id.as_str())
        }) {
            let Some(root) = publishable_app_key_root(config_dir, drive, state).await? else {
                continue;
            };
            let is_calendar_replica = local_replica.as_deref() == Some(drive.drive_id.as_str());
            report.calendar_replica_pending |= is_calendar_replica;
            ensure_publishable_root_locally_available(config_dir, config, &root.root_cid).await?;
            let mut root_blocks_available = !upload_blossom
                || (drive.drive_id == iris_drive_core::PRIMARY_DRIVE_ID
                    && published_primary_files_root);
            if upload_blossom
                && !(drive.drive_id == iris_drive_core::PRIMARY_DRIVE_ID
                    && published_primary_files_root)
            {
                let (upload, upload_error) =
                    maybe_upload_root_to_blossom(config_dir, config, &device, &root.root_cid, None)
                        .await?;
                root_blocks_available = upload.is_some() && upload_error.is_none();
                if let Some(error) = upload_error {
                    let detail = format!("{}: {error}", drive.drive_id);
                    report.files_root_publish_error = Some(
                        report
                            .files_root_publish_error
                            .take()
                            .map_or(detail.clone(), |existing| format!("{existing}; {detail}")),
                    );
                }
            }
            if !root_blocks_available {
                continue;
            }
            match relay_publish_with_timeout(publisher.publish_files_root(
                account.app_key.keys(),
                &drive.drive_id,
                &root,
            ))
            .await
            {
                Ok(_) => {
                    report.published_files_root = true;
                    if is_calendar_replica {
                        report.calendar_replica_pending = false;
                    }
                }
                Err(error) => {
                    let detail = format!("{}: {error}", drive.drive_id);
                    report.files_root_publish_error = Some(
                        report
                            .files_root_publish_error
                            .take()
                            .map_or(detail.clone(), |existing| format!("{existing}; {detail}")),
                    );
                }
            }
        }
    }

    Ok(report)
}

pub(crate) fn spawn_initial_publish(
    client: nostr_sdk::Client,
    config_dir: PathBuf,
    startup_config: AppConfig,
    startup_state: ProfileState,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let retry_storage = match tokio::time::timeout(
            std::time::Duration::from_secs(STARTUP_NETWORK_TIMEOUT_SECS),
            Box::pin(publish_current_state(
                &client,
                &config_dir,
                &startup_config,
                &startup_state,
                true,
            )),
        )
        .await
        {
            Ok(Ok(report)) => {
                let incomplete = report.blossom_upload.is_none()
                    || report.blossom_upload_error.is_some()
                    || report.calendar_replica_pending;
                let drive_iris_to_url = report
                    .root_cid
                    .as_ref()
                    .and_then(|_| drive_iris_to_url_for_primary_drive(&startup_config));
                let snapshot_url = report
                    .root_cid
                    .as_deref()
                    .and_then(drive_iris_to_snapshot_url_for_root);
                println!(
                    "{}",
                    json!({
                            "event": "initial_publish",
                            "published_profile_roster_ops": report.published_profile_roster_ops,
                            "profile_roster_publish_error": report.profile_roster_publish_error,
                            "published_device_approval_receipts": report.published_device_approval_receipts,
                            "device_approval_receipt_publish_error": report.device_approval_receipt_publish_error,
                            "published_share_access_snapshots": report.published_share_access_snapshots,
                            "share_access_snapshot_publish_error": report.share_access_snapshot_publish_error,
                            "published_drive_root": report.published_drive_root,
                    "published_share_roots": report.published_share_roots,
                            "drive_root_publish_error": report.drive_root_publish_error,
                            "published_files_root": report.published_files_root,
                            "files_root_publish_error": report.files_root_publish_error,
                            "root_cid": report.root_cid,
                            "drive_iris_to_url": drive_iris_to_url,
                            "files_iris_to_url": drive_iris_to_url,
                            "snapshot_url": snapshot_url,
                            "permalink_url": snapshot_url,
                            "blossom_upload_error": report.blossom_upload_error,
                            "blossom_upload": report.blossom_upload.map(|r| json!({
                                "total_hashes": r.total_hashes,
                                "uploaded": r.uploaded,
                                "already_present": r.already_present,
                            })),
                        })
                );
                incomplete
            }
            Ok(Err(error)) => {
                println!(
                    "{}",
                    json!({"event": "initial_publish_error", "error": error.to_string()})
                );
                true
            }
            Err(_) => {
                println!(
                    "{}",
                    json!({
                        "event": "initial_publish_error",
                        "error": format!("timed out after {STARTUP_NETWORK_TIMEOUT_SECS}s"),
                    })
                );
                true
            }
        };
        if retry_storage
            && startup_state.can_write_roots()
            && !startup_config.blossom_servers.is_empty()
        {
            retry_writer_storage_publication(&client, &config_dir, &startup_state).await;
        }
    })
}

pub(crate) const DAEMON_HEARTBEAT_INTERVAL_SECS: u64 = 8;
const DAEMON_HEARTBEAT_RECENT_WRITE_SKIP_SECS: u64 = 6;

pub(crate) fn daemon_heartbeat_write_due(config_dir: &Path, now: std::time::SystemTime) -> bool {
    let status_path = crate::status::daemon_status_path(config_dir);
    let Ok(metadata) = std::fs::metadata(&status_path) else {
        return true;
    };
    let Ok(modified) = metadata.modified() else {
        return true;
    };
    now.duration_since(modified).map_or(true, |elapsed| {
        elapsed >= std::time::Duration::from_secs(DAEMON_HEARTBEAT_RECENT_WRITE_SKIP_SECS)
    })
}

pub(crate) fn spawn_daemon_heartbeat(config_dir: PathBuf) {
    let _ = std::thread::Builder::new()
        .name("idrive-status-heartbeat".to_string())
        .spawn(move || {
            loop {
                std::thread::sleep(std::time::Duration::from_secs(
                    DAEMON_HEARTBEAT_INTERVAL_SECS,
                ));
                if daemon_heartbeat_write_due(&config_dir, std::time::SystemTime::now()) {
                    write_daemon_status(&config_dir, json!({"event": "heartbeat"}));
                }
            }
        });
}

pub(crate) async fn relay_publish_with_timeout<T, F>(future: F) -> std::result::Result<T, String>
where
    F: std::future::Future<
            Output = std::result::Result<T, iris_drive_core::relay_sync::RelayError>,
        >,
{
    relay_publish_with_timeout_duration(
        std::time::Duration::from_secs(RELAY_PUBLISH_TIMEOUT_SECS),
        future,
    )
    .await
}

pub(crate) async fn relay_publish_with_timeout_duration<T, F>(
    timeout: std::time::Duration,
    future: F,
) -> std::result::Result<T, String>
where
    F: std::future::Future<
            Output = std::result::Result<T, iris_drive_core::relay_sync::RelayError>,
        >,
{
    match tokio::time::timeout(timeout, future).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(error.to_string()),
        Err(_) => Err(format!("timed out after {}s", timeout.as_secs())),
    }
}

#[cfg(test)]
mod tests;
