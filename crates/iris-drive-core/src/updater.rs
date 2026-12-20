use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
pub use hashtree_updater::{
    DownloadCallback, DownloadEvent, HapsInstallInfo, HapsManagedUpdateResult, ProductUpdateMode,
    ProductUpdateResult, SECURE_SOURCE_NAME, UpdateAsset, UpdateAutoCheckPolicy, UpdateManifest,
    apply_haps_managed_update, current_haps_install, detect_haps_install, haps_release_event_id,
    is_haps_managed_executable, is_haps_managed_install,
};
use hashtree_updater::{
    DownloadOptions, HashtreeUpdater, ProductAssetPolicy, ProductUpdateSelection,
    PubsubRootResolver, SecurePubsubBlossomConfig, UpdateEventCache, UpdateRef, UpdateStore,
    build_secure_pubsub_store_updater, build_update_store, current_archive_target, dedupe_nonempty,
    env_csv, platform_app_asset_suffixes, preferred_product_asset, product_result_from_selection,
    select_product_update_unified, select_product_update_with_fallback, selected_download_path,
    update_ref_from_override, write_downloaded_asset,
};

use crate::config::{AppConfig, DEFAULT_BLOSSOM_SERVERS};

type PeerUpdateSelection = ProductUpdateSelection<PubsubRootResolver, UpdateStore>;
type PeerUpdateUpdater = HashtreeUpdater<PubsubRootResolver, UpdateStore>;

pub(crate) mod pubsub;
mod watch;
use crate::paths::config_path_in;
use crate::update_announcement::{load_update_event_cache, persist_reference_cache};
pub use watch::{AppUpdateWatch, watch_app_updates};

pub const HAPS_APP_UPDATE_REF: &str =
    "haps://npub1xdhnr9mrv47kkrn95k6cwecearydeh8e895990n3acntwvmgk2dsdeeycm/iris-drive";
pub const HAPS_CLI_UPDATE_REF: &str =
    "haps://npub1xdhnr9mrv47kkrn95k6cwecearydeh8e895990n3acntwvmgk2dsdeeycm/idrive";
pub const HTREE_UPDATE_REF: &str = "htree://npub1xdhnr9mrv47kkrn95k6cwecearydeh8e895990n3acntwvmgk2dsdeeycm/releases%2Firis-drive/latest";

const UPDATE_CONNECT_TIMEOUT_SECS: u64 = 4;
/// A standalone check dials public seeds before any peer can answer.
const UPDATE_MESH_JOIN_TIMEOUT_SECS: u64 = 15;
const UPDATE_MANIFEST_TIMEOUT_SECS: u64 = 8;
const UPDATE_DOWNLOAD_TIMEOUT_SECS: u64 = 180;
/// Hashtree stores files in 2 MiB chunks. Smaller progress reads would fetch
/// each chunk several times.
const UPDATE_PROGRESS_CHUNK: u64 = 2 * 1024 * 1024;

fn update_mesh_join_timeout() -> Duration {
    #[cfg(test)]
    if let Some(ms) = std::env::var("IRIS_DRIVE_TEST_UPDATE_MESH_JOIN_TIMEOUT_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
    {
        return Duration::from_millis(ms);
    }
    Duration::from_secs(UPDATE_MESH_JOIN_TIMEOUT_SECS)
}
const DEFAULT_UPDATE_BLOSSOM_READ_SERVERS: &[&str] = &[
    "https://cdn.iris.to",
    "https://upload.iris.to",
    "https://blossom.primal.net",
];

#[derive(Clone, Debug, Default)]
pub struct ProductUpdateConfig {
    pub relays: Vec<String>,
    pub blossom_servers: Vec<String>,
    pub embedded_hashtree_base_url: Option<String>,
    pub update_ref: Option<String>,
    pub config_dir: Option<PathBuf>,
}

#[must_use]
pub fn product_update_config_for_dir(config_dir: &Path) -> ProductUpdateConfig {
    let config = AppConfig::load_or_default(config_path_in(config_dir)).unwrap_or_default();
    product_update_config(config_dir, config)
}

#[must_use]
pub fn product_update_config(config_dir: &Path, config: AppConfig) -> ProductUpdateConfig {
    ProductUpdateConfig {
        relays: config.relays,
        blossom_servers: config.blossom_servers,
        embedded_hashtree_base_url: running_embedded_hashtree_url(config_dir),
        update_ref: std::env::var("IRIS_DRIVE_UPDATE_HTREE_REF")
            .ok()
            .filter(|value| !value.trim().is_empty()),
        config_dir: Some(config_dir.to_path_buf()),
    }
}

fn running_embedded_hashtree_url(config_dir: &Path) -> Option<String> {
    use crate::daemon_liveness::{daemon_lock_pid, fresh_daemon_status};

    let status = fresh_daemon_status(config_dir)?;
    // The profile lock disappears on shutdown. A new daemon must advertise its
    // own endpoint before clients reuse the port from the previous generation.
    let owner = daemon_lock_pid(config_dir)?;
    if status["pid"].as_u64()? != u64::from(owner) {
        return None;
    }
    let base = status["embedded_hashtree"]["base_url"].as_str()?;
    let address: std::net::SocketAddr = base.strip_prefix("http://")?.parse().ok()?;
    (address.ip().is_loopback() && address.port() != 0).then(|| base.to_owned())
}

pub fn check_product_update_blocking(
    current_version: &str,
    mode: ProductUpdateMode,
    config: ProductUpdateConfig,
) -> Result<ProductUpdateResult> {
    on_update_thread(move || {
        let runtime = update_runtime()?;
        runtime.block_on(check_product_update(current_version, mode, config))
    })
}

// Native dispatch queues can have only 512 KiB of stack. Construct and poll
// network startup futures on an owned thread instead of the FFI caller's stack.
fn on_update_thread<T: Send>(operation: impl FnOnce() -> Result<T> + Send) -> Result<T> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("iris-drive-update".to_owned())
            .stack_size(8 * 1024 * 1024)
            .spawn_scoped(scope, operation)
            .context("failed to start update thread")?
            .join()
            .map_err(|_| anyhow::anyhow!("update thread panicked"))?
    })
}

fn update_runtime() -> Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .context("failed to start update runtime")
}

/// Keep resolver keys and transport errors in diagnostics, out of native views.
#[must_use]
pub fn update_check_message(detail: &str) -> &'static str {
    if detail.contains("Update check inconclusive") || detail.contains("timed out") {
        "Couldn't reach the update service. Try again later."
    } else {
        "Couldn't verify the latest update. Try again later."
    }
}

pub async fn check_product_update(
    current_version: &str,
    mode: ProductUpdateMode,
    config: ProductUpdateConfig,
) -> Result<ProductUpdateResult> {
    let selection = select_update(current_version, mode, config).await?;
    Ok(result_from_selection(current_version, &selection, None))
}

pub fn download_product_update_blocking(
    current_version: &str,
    mode: ProductUpdateMode,
    config: ProductUpdateConfig,
    download_dir: Option<&Path>,
) -> Result<ProductUpdateResult> {
    on_update_thread(move || {
        let runtime = update_runtime()?;
        runtime.block_on(download_product_update(
            current_version,
            mode,
            config,
            download_dir,
        ))
    })
}

pub async fn download_product_update(
    current_version: &str,
    mode: ProductUpdateMode,
    config: ProductUpdateConfig,
    download_dir: Option<&Path>,
) -> Result<ProductUpdateResult> {
    let selection = select_update(current_version, mode, config).await?;
    let destination = download_selection(&selection, download_dir, None).await?;
    Ok(result_from_selection(
        current_version,
        &selection,
        Some(&destination),
    ))
}

/// The signed desktop app release chosen for an install.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedAppRelease {
    pub tag: String,
    pub asset: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VerifiedAppDownload {
    UpToDate {
        tag: String,
    },
    Downloaded {
        release: VerifiedAppRelease,
        path: PathBuf,
    },
}

/// Resolve the signed app release over the mesh, then download it with byte
/// progress. `on_found` runs before any asset bytes are read.
pub fn download_verified_app_update_blocking(
    current_version: &str,
    config: ProductUpdateConfig,
    download_dir: Option<&Path>,
    on_found: Box<dyn FnOnce(&VerifiedAppRelease) + Send>,
    on_event: DownloadCallback,
) -> Result<VerifiedAppDownload> {
    let current_version = current_version.to_owned();
    let download_dir = download_dir.map(Path::to_path_buf);
    on_update_thread(move || {
        let runtime = update_runtime()?;
        runtime.block_on(async move {
            let selection = select_update(&current_version, ProductUpdateMode::App, config).await?;
            if !selection.update_available {
                return Ok(VerifiedAppDownload::UpToDate { tag: selection.tag });
            }
            let release = VerifiedAppRelease {
                tag: selection.tag.clone(),
                asset: selection.asset.name.clone(),
            };
            on_found(&release);
            let path =
                download_selection(&selection, download_dir.as_deref(), Some(on_event)).await?;
            Ok(VerifiedAppDownload::Downloaded { release, path })
        })
    })
}

async fn select_update(
    current_version: &str,
    mode: ProductUpdateMode,
    config: ProductUpdateConfig,
) -> Result<PeerUpdateSelection> {
    secure_selection(current_version, mode, config)
        .await
        .context("signed hashtree update check failed")
}

fn result_from_selection(
    current_version: &str,
    selection: &PeerUpdateSelection,
    path: Option<&Path>,
) -> ProductUpdateResult {
    product_result_from_selection(current_version, selection, SECURE_SOURCE_NAME, true, path)
}

fn inconclusive_observation(error: &hashtree_updater::UpdateError) -> bool {
    matches!(error, hashtree_updater::UpdateError::Resolve(
        hashtree_resolver::ResolverError::Network(reason)
    ) if reason.contains("Update check inconclusive:"))
}

async fn secure_selection(
    current_version: &str,
    mode: ProductUpdateMode,
    config: ProductUpdateConfig,
) -> Result<PeerUpdateSelection> {
    let explicit_override = explicit_update_override(config.update_ref.as_deref())?;
    let fallback_ref = UpdateRef::parse(HTREE_UPDATE_REF)?;
    let primary_ref = match explicit_override.clone() {
        Some(reference) => reference,
        None => UpdateRef::parse(match mode {
            ProductUpdateMode::App => HAPS_APP_UPDATE_REF,
            ProductUpdateMode::Cli => HAPS_CLI_UPDATE_REF,
        })?,
    };
    let updater = build_secure_updater(&config, &primary_ref, &fallback_ref).await?;
    let resolver = updater.resolver().clone();
    let store = updater.tree().get_store();
    let select = |updater| async {
        if let Some(reference) = explicit_override.clone() {
            select_product_update_unified(
                updater,
                reference,
                current_version,
                mode,
                &asset_policy(),
            )
            .await
        } else {
            select_product_update_with_fallback(
                updater,
                primary_ref.clone(),
                fallback_ref.clone(),
                current_version,
                mode,
                &asset_policy(),
            )
            .await
        }
    };
    let mut selection = select(updater).await;
    // A live route to a seed can predate the publisher route. Give a quiet
    // mesh one more full observation on the same connection and watermark.
    if selection.as_ref().is_err_and(inconclusive_observation) {
        let tree = hashtree_core::HashTree::new(hashtree_core::HashTreeConfig::new(store).public());
        selection = select(HashtreeUpdater::new(resolver.clone(), tree)).await;
    }
    if let Some(directory) = config.config_dir.as_deref() {
        // Persist rollback watermark for the observed primary (or legacy) ref.
        let watermark_ref = if explicit_override.is_some() {
            &primary_ref
        } else if resolver
            .latest_event(&fallback_ref.resolver_key())
            .await?
            .is_some()
            && resolver
                .latest_event(&primary_ref.resolver_key())
                .await?
                .is_none()
        {
            &fallback_ref
        } else {
            &primary_ref
        };
        if let Some(event) = resolver.latest_event(&watermark_ref.resolver_key()).await? {
            let mut cache = UpdateEventCache::new(watermark_ref)?;
            cache.ingest_event(event)?;
            persist_reference_cache(directory, watermark_ref, &cache)
                .map_err(anyhow::Error::msg)?;
        }
    }
    selection.with_context(|| {
        format!(
            "failed to resolve signed hashtree release for {}",
            asset_policy().noun(mode)
        )
    })
}

fn explicit_update_override(override_ref: Option<&str>) -> Result<Option<UpdateRef>> {
    let env_ref = std::env::var("IRIS_DRIVE_UPDATE_HTREE_REF")
        .ok()
        .filter(|value| !value.trim().is_empty());
    let raw = override_ref
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or(env_ref.as_deref());
    raw.map(UpdateRef::parse).transpose().map_err(Into::into)
}

pub(crate) fn product_update_reference(override_ref: Option<&str>) -> Result<UpdateRef> {
    update_ref_from_override(
        override_ref,
        Some("IRIS_DRIVE_UPDATE_HTREE_REF"),
        HTREE_UPDATE_REF,
    )
    .map_err(Into::into)
}

async fn build_secure_updater(
    config: &ProductUpdateConfig,
    primary_ref: &UpdateRef,
    fallback_ref: &UpdateRef,
) -> Result<PeerUpdateUpdater> {
    let provider = tokio::time::timeout(
        Duration::from_secs(UPDATE_CONNECT_TIMEOUT_SECS),
        pubsub::UpdatePubsub::connect(config),
    )
    .await
    .context("starting update pubsub transport timed out")??;
    provider
        .wait_for_mesh_peer(update_mesh_join_timeout())
        .await?;
    let store = update_store(config)?;
    let updater = build_secure_pubsub_store_updater(
        provider,
        store,
        Duration::from_secs(UPDATE_MANIFEST_TIMEOUT_SECS),
    );
    if let Some(directory) = config.config_dir.as_deref() {
        for reference in [primary_ref, fallback_ref] {
            if let Ok(cache) = load_update_event_cache(directory, reference) {
                for event in cache.resolver_events() {
                    let _ = updater.resolver().ingest_event(event).await;
                }
            }
        }
    }
    Ok(updater)
}

fn update_store(config: &ProductUpdateConfig) -> Result<std::sync::Arc<UpdateStore>> {
    let (primary, peers) = match pubsub::storage(config.config_dir.as_deref()) {
        Some((store, route)) => (store, Some(route)),
        None => (
            std::sync::Arc::new(hashtree_core::MemoryStore::new())
                as std::sync::Arc<dyn hashtree_core::Store>,
            None,
        ),
    };
    Ok(build_update_store(
        primary,
        peers,
        SecurePubsubBlossomConfig {
            blossom_read_servers: blossom_read_servers(config),
            manifest_timeout: Duration::from_secs(UPDATE_MANIFEST_TIMEOUT_SECS),
            download_timeout: Duration::from_secs(UPDATE_DOWNLOAD_TIMEOUT_SECS),
        },
    )?)
}

fn blossom_read_servers(config: &ProductUpdateConfig) -> Vec<String> {
    if let Some(override_servers) = env_csv("IRIS_DRIVE_UPDATE_BLOSSOM_SERVERS") {
        return override_servers;
    }

    let mut servers = Vec::new();
    if let Some(base_url) = config
        .embedded_hashtree_base_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        servers.push(base_url.to_string());
    }
    servers.extend(config.blossom_servers.iter().cloned());
    servers.extend(
        DEFAULT_BLOSSOM_SERVERS
            .iter()
            .map(|value| (*value).to_string()),
    );
    servers.extend(
        DEFAULT_UPDATE_BLOSSOM_READ_SERVERS
            .iter()
            .map(|value| (*value).to_string()),
    );
    dedupe_nonempty(servers)
}

fn update_download_options() -> DownloadOptions {
    DownloadOptions {
        progress_chunk: Some(UPDATE_PROGRESS_CHUNK),
        ..DownloadOptions::default()
    }
}

async fn download_selection(
    selection: &PeerUpdateSelection,
    download_dir: Option<&Path>,
    on_event: Option<DownloadCallback>,
) -> Result<PathBuf> {
    let workspace = create_update_workspace(download_dir)?;
    let destination = selected_download_path(
        Some(workspace.path()),
        &selection.asset.name,
        asset_policy().download_file_name_fallback(),
    )?;
    let downloaded = selection
        .updater
        .download(&selection.check, update_download_options(), on_event)
        .await
        .with_context(|| {
            format!(
                "failed to download verified hashtree asset {}",
                selection.asset.name
            )
        })?;
    write_downloaded_asset(&destination, &downloaded.bytes)?;
    let _ = workspace.keep();
    Ok(destination)
}

/// Create a unique, private directory for verified update files.
pub fn create_update_workspace(parent: Option<&Path>) -> Result<tempfile::TempDir> {
    let mut builder = tempfile::Builder::new();
    builder.prefix("iris-drive-update-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    match parent {
        Some(parent) => {
            std::fs::create_dir_all(parent).context("creating update download directory")?;
            builder.tempdir_in(parent)
        }
        None => builder.tempdir(),
    }
    .context("creating private update workspace")
}

#[must_use]
pub fn preferred_cli_asset(manifest: &UpdateManifest) -> Option<UpdateAsset> {
    preferred_product_asset(manifest, ProductUpdateMode::Cli, &asset_policy())
}

#[must_use]
pub fn preferred_app_asset(manifest: &UpdateManifest) -> Option<UpdateAsset> {
    preferred_product_asset(manifest, ProductUpdateMode::App, &asset_policy())
}

#[must_use]
pub fn current_target() -> &'static str {
    current_archive_target()
}

fn asset_policy() -> ProductAssetPolicy {
    ProductAssetPolicy::new("idrive", "idrive CLI", "Iris Drive app")
        .with_app_asset_suffixes(platform_app_asset_suffixes().iter().copied())
        .with_download_file_name_fallback("iris-drive-update")
}

#[must_use]
pub fn version_is_newer(candidate: &str, current: &str) -> bool {
    let left = version_parts(candidate);
    let right = version_parts(current);
    for index in 0..left.len().max(right.len()) {
        let left_value = left.get(index).copied().unwrap_or_default();
        let right_value = right.get(index).copied().unwrap_or_default();
        if left_value != right_value {
            return left_value > right_value;
        }
    }
    false
}

fn version_parts(value: &str) -> Vec<u32> {
    value
        .trim_matches(|ch: char| ch == 'v' || ch == 'V' || ch.is_whitespace())
        .split(|ch: char| !ch.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .map(|part| part.parse::<u32>().unwrap_or_default())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_quiet_or_interrupted_observation_gets_a_second_window() {
        use hashtree_resolver::ResolverError;
        use hashtree_updater::UpdateError;
        let quiet = "Update check inconclusive: no current peer observation for npub1example";
        assert!(inconclusive_observation(&UpdateError::Resolve(
            ResolverError::Network(quiet.into())
        )));
        assert!(!inconclusive_observation(&UpdateError::ReleaseNotFound(
            "npub1example".into()
        )));
        assert!(!inconclusive_observation(&UpdateError::InvalidReference(
            quiet.into()
        )));
        assert!(!inconclusive_observation(&UpdateError::Resolve(
            ResolverError::Network("invalid signature".into())
        )));
        assert_eq!(
            update_check_message(quiet),
            "Couldn't reach the update service. Try again later."
        );
        assert_eq!(
            update_check_message("invalid signature from npub1example"),
            "Couldn't verify the latest update. Try again later."
        );
    }

    #[test]
    fn native_update_config_uses_the_running_profiles_embedded_hashtree() {
        let directory = tempfile::tempdir().unwrap();
        let profile = directory.path();
        let lock = crate::daemon_liveness::daemon_lock_path(profile);
        let status = profile.join(crate::daemon_liveness::DAEMON_STATUS_FILE_NAME);
        let pid = std::process::id();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let endpoint = "http://127.0.0.1:18432";
        let write_status = |updated_at, running, url| {
            let value = serde_json::json!({
                "pid": pid, "running": running, "fresh": true, "updated_at": updated_at,
                "embedded_hashtree": {"base_url": url},
            });
            std::fs::write(&status, value.to_string()).unwrap();
        };
        let address = || product_update_config_for_dir(profile).embedded_hashtree_base_url;

        std::fs::write(&lock, pid.to_string()).unwrap();
        write_status(now, true, endpoint);
        assert_eq!(address().as_deref(), Some(endpoint));
        write_status(now - 60, true, endpoint);
        assert!(address().is_none());
        write_status(now, false, endpoint);
        assert!(address().is_none());
        write_status(now, true, "http://example.org:18432");
        assert!(address().is_none());
        write_status(now, true, endpoint);
        std::fs::write(&lock, (pid + 1).to_string()).unwrap();
        assert!(address().is_none());
        std::fs::remove_file(lock).unwrap();
        assert!(address().is_none());
    }

    #[test]
    fn blocking_updates_fit_native_dispatch_stack() {
        const CHILD: &str = "IRIS_DRIVE_TEST_UPDATE_SMALL_STACK";
        if let Ok(operation) = std::env::var(CHILD) {
            std::thread::Builder::new()
                .stack_size(512 * 1024)
                .spawn(move || {
                    let directory = tempfile::tempdir().unwrap();
                    let config = ProductUpdateConfig {
                        config_dir: Some(directory.path().to_owned()),
                        ..ProductUpdateConfig::default()
                    };
                    let result = if operation == "check" {
                        check_product_update_blocking("0.1.38", ProductUpdateMode::App, config)
                    } else {
                        download_product_update_blocking(
                            "0.1.38",
                            ProductUpdateMode::App,
                            config,
                            Some(directory.path()),
                        )
                    };
                    assert!(
                        result.is_err(),
                        "isolated transport has no signed update root"
                    );
                })
                .unwrap()
                .join()
                .unwrap();
            return;
        }
        let children = ["check", "download"]
            .into_iter()
            .map(|operation| {
                let mut child = std::process::Command::new(std::env::current_exe().unwrap());
                child
                    .args([
                        "--exact",
                        "updater::tests::blocking_updates_fit_native_dispatch_stack",
                        "--nocapture",
                    ])
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped())
                    .env(CHILD, operation)
                    .env("IRIS_DRIVE_TEST_UPDATE_MESH_JOIN_TIMEOUT_MS", "200");
                for feature in [
                    "BOOTSTRAP",
                    "LAN_DISCOVERY",
                    "NOSTR_DISCOVERY",
                    "WEBRTC",
                    "LOCAL_RENDEZVOUS",
                ] {
                    child.env(format!("IRIS_DRIVE_FIPS_ENABLE_{feature}"), "false");
                }
                child.env("IRIS_DRIVE_FIPS_ENABLE_MESH_PUBSUB", "true");
                child.env("IRIS_DRIVE_FIPS_ENABLE_UDP", "true");
                child.env("IRIS_DRIVE_FIPS_STATIC_PEERS", "");
                child.env("IRIS_DRIVE_UPDATE_RELAYS", "");
                child.env("IRIS_FIPS_WEBSOCKET_SEED_URLS", "");
                (operation, child.spawn().unwrap())
            })
            .collect::<Vec<_>>();
        for (operation, child) in children {
            let result = child.wait_with_output().unwrap();
            assert!(
                result.status.success(),
                "{operation} on a native-sized stack failed: {}",
                String::from_utf8_lossy(&result.stderr)
            );
        }
    }

    #[tokio::test]
    async fn invalid_signed_reference_fails_without_starting_an_unsigned_update() {
        use futures::FutureExt;

        let config = ProductUpdateConfig {
            update_ref: Some("not-a-signed-update-reference".to_string()),
            ..ProductUpdateConfig::default()
        };
        let check = check_product_update("0.0.0", ProductUpdateMode::Cli, config.clone())
            .now_or_never()
            .expect("an invalid signed reference must fail before any network request");
        assert!(check.is_err());

        let destination = tempfile::tempdir().unwrap();
        let download = download_product_update(
            "0.0.0",
            ProductUpdateMode::Cli,
            config,
            Some(destination.path()),
        )
        .now_or_never()
        .expect("downloads must also reject an invalid signed reference immediately");
        assert!(download.is_err());
        assert_eq!(std::fs::read_dir(destination.path()).unwrap().count(), 0);
    }

    #[test]
    fn preferred_cli_asset_ignores_desktop_artifacts_for_same_target() {
        let manifest = UpdateManifest {
            tag: Some("v1.2.3".to_string()),
            assets: vec![
                UpdateAsset {
                    name: "iris-drive-v1.2.3-linux-x64.deb".to_string(),
                    path: "assets/iris-drive-v1.2.3-linux-x64.deb".to_string(),
                    ..UpdateAsset::default()
                },
                UpdateAsset {
                    name: format!(
                        "idrive-v1.2.3-{}{}",
                        current_target(),
                        hashtree_updater::archive_extension_for_target(current_target())
                    ),
                    path: "assets/idrive.tar.gz".to_string(),
                    ..UpdateAsset::default()
                },
            ],
            ..UpdateManifest::default()
        };

        let asset = preferred_cli_asset(&manifest).expect("idrive CLI asset");

        assert!(asset.name.starts_with("idrive-v1.2.3-"));
    }

    #[test]
    fn preferred_app_asset_uses_current_platform_artifacts_only() {
        let suffixes = platform_app_asset_suffixes();
        if suffixes.is_empty() {
            return;
        }
        let wanted = format!("iris-drive-v1.2.3{}", suffixes[0]);
        let manifest = UpdateManifest {
            tag: Some("v1.2.3".to_string()),
            assets: vec![
                UpdateAsset {
                    name: "idrive-v1.2.3-x86_64-unknown-linux-gnu.tar.gz".to_string(),
                    path: "assets/idrive.tar.gz".to_string(),
                    ..UpdateAsset::default()
                },
                UpdateAsset {
                    name: wanted.clone(),
                    path: format!("assets/{wanted}"),
                    ..UpdateAsset::default()
                },
            ],
            ..UpdateManifest::default()
        };

        let asset = preferred_app_asset(&manifest).expect("app asset");

        assert_eq!(asset.name, wanted);
    }

    #[test]
    fn compares_semver_like_update_tags() {
        assert!(version_is_newer("v0.2.28", "0.2.27"));
        assert!(!version_is_newer("v0.2.27", "0.2.27"));
        assert!(!version_is_newer("v0.2.26", "0.2.27"));
    }

    #[test]
    fn progress_reads_match_two_mib_hashtree_chunks() {
        assert_eq!(
            update_download_options().progress_chunk,
            Some(2 * 1024 * 1024)
        );
    }

    #[test]
    fn verified_app_download_rejects_invalid_signed_reference_immediately() {
        let destination = tempfile::tempdir().unwrap();
        let config = ProductUpdateConfig {
            update_ref: Some("not-a-signed-update-reference".to_string()),
            ..ProductUpdateConfig::default()
        };
        let found = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let found_flag = std::sync::Arc::clone(&found);
        let result = download_verified_app_update_blocking(
            "0.0.0",
            config,
            Some(destination.path()),
            Box::new(move |_| found_flag.store(true, std::sync::atomic::Ordering::SeqCst)),
            std::sync::Arc::new(|_| {}),
        );
        assert!(result.is_err());
        assert!(!found.load(std::sync::atomic::Ordering::SeqCst));
        assert_eq!(std::fs::read_dir(destination.path()).unwrap().count(), 0);
    }

    #[test]
    fn windows_app_version_compares_against_release_tags() {
        // IrisDrive.exe sends the workspace version stamped into its informational version.
        assert!(version_is_newer("v0.1.42", "0.1.41"));
        assert!(!version_is_newer("v0.1.41", "0.1.41"));
        assert!(!version_is_newer("v0.1.40", "0.1.41"));
        // Builds that lacked the stamp sent the .NET default assembly version, which outranks
        // every 0.x release tag, so they were never offered an update.
        assert!(!version_is_newer("v0.1.42", "1.0.0.0"));
    }
}
