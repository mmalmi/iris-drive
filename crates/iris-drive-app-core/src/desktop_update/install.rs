use std::ffi::OsStr;
use std::fs;
#[cfg(not(target_os = "macos"))]
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use iris_drive_core::updater::{
    DownloadCallback, DownloadEvent, ProductUpdateConfig, ProductUpdateMode, VerifiedAppDownload,
    VerifiedAppRelease, apply_haps_managed_update, check_product_update_blocking,
    current_haps_install, detect_haps_install, download_verified_app_update_blocking,
    product_update_config_for_dir,
};

use super::flow::{
    DownloadResult, InstallOutcome, Progress, ProgressSink, StepError, UpdateBackend, UpdateRequest,
};
use super::view::{
    ACTION_OPEN_INSTALLER, ACTION_OPEN_WEBSITE, ACTION_SHOW_FILE, RELEASES_URL, UpdateFailure,
};

/// Downloads signed releases and installs them on this computer.
pub struct SystemBackend;

impl UpdateBackend for SystemBackend {
    fn download(
        &self,
        request: &UpdateRequest,
        progress: ProgressSink,
    ) -> Result<DownloadResult, StepError> {
        let config = request
            .data_dir_path()
            .map_or_else(ProductUpdateConfig::default, |dir| {
                product_update_config_for_dir(&dir)
            });
        if current_haps_install().is_some() {
            let check = check_product_update_blocking(
                request.resolved_current_version(),
                ProductUpdateMode::App,
                config,
            )
            .map_err(|error| StepError::new(UpdateFailure::NotFound, format!("{error:#}")))?;
            if !check.available {
                return Ok(DownloadResult::UpToDate { tag: check.tag });
            }
            progress(Progress::Found {
                tag: check.tag.clone(),
            });
            let applied = apply_haps_managed_update(None).map_err(|error| {
                StepError::new(UpdateFailure::InstallFailed, format!("{error:#}"))
            })?;
            let launch_target = applied
                .app_path
                .clone()
                .or_else(|| {
                    applied
                        .command_path(Some("iris-drive"))
                        .map(Path::to_path_buf)
                })
                .ok_or_else(|| {
                    StepError::new(
                        UpdateFailure::InstallFailed,
                        "Haps update succeeded but reported no launchable app path",
                    )
                })?;
            return Ok(DownloadResult::Downloaded {
                tag: check.tag,
                path: launch_target,
            });
        }
        let found = Arc::new(AtomicBool::new(false));
        let on_found = {
            let found = Arc::clone(&found);
            let progress = Arc::clone(&progress);
            Box::new(move |release: &VerifiedAppRelease| {
                found.store(true, Ordering::SeqCst);
                progress(Progress::Found {
                    tag: release.tag.clone(),
                });
            })
        };
        let total = Arc::new(AtomicU64::new(0));
        let on_event: DownloadCallback = Arc::new(move |event| {
            let (received, size) = match event {
                DownloadEvent::Started { content_length } => {
                    total.store(content_length.unwrap_or_default(), Ordering::SeqCst);
                    (0, content_length)
                }
                DownloadEvent::Progress { downloaded, .. } => {
                    let size = total.load(Ordering::SeqCst);
                    (downloaded, (size > 0).then_some(size))
                }
                DownloadEvent::Finished { total } => (total, Some(total)),
            };
            progress(Progress::Bytes {
                received,
                total: size,
            });
        });
        let download_dir = download_dir();
        match download_verified_app_update_blocking(
            request.resolved_current_version(),
            config,
            Some(&download_dir),
            on_found,
            on_event,
        ) {
            Ok(VerifiedAppDownload::UpToDate { tag }) => Ok(DownloadResult::UpToDate { tag }),
            Ok(VerifiedAppDownload::Downloaded { release, path }) => {
                Ok(DownloadResult::Downloaded {
                    tag: release.tag,
                    path,
                })
            }
            Err(error) => {
                let failure = if found.load(Ordering::SeqCst) {
                    UpdateFailure::DownloadFailed
                } else {
                    UpdateFailure::NotFound
                };
                Err(StepError::new(failure, format!("{error:#}")))
            }
        }
    }

    fn verify(&self, download: &Path, _tag: &str) -> Result<PathBuf, StepError> {
        if current_haps_install().is_some() && detect_haps_install(download).is_some() {
            return platform::verify_haps_target(download);
        }
        platform::verify(download)
    }

    fn install(
        &self,
        verified: &Path,
        _tag: &str,
        request: &UpdateRequest,
    ) -> Result<InstallOutcome, StepError> {
        if current_haps_install().is_some() && detect_haps_install(verified).is_some() {
            return platform::relaunch_haps_target(verified, request);
        }
        platform::install(verified, request)
    }

    fn open(&self, action: &str, download: Option<&Path>) -> Result<(), String> {
        match (action, download) {
            (ACTION_OPEN_WEBSITE, _) => platform::open(OsStr::new(RELEASES_URL)),
            (ACTION_SHOW_FILE, Some(path)) => platform::reveal(path),
            (ACTION_OPEN_INSTALLER, Some(path)) => platform::open(path.as_os_str()),
            _ => Err("The download is no longer available".to_string()),
        }
    }
}

fn download_dir() -> PathBuf {
    let dir = std::env::var_os("IRIS_DRIVE_UPDATE_DOWNLOAD_DIR")
        .filter(|value| !value.is_empty())
        .map_or_else(
            || {
                dirs::cache_dir()
                    .or_else(dirs::data_local_dir)
                    .unwrap_or_else(std::env::temp_dir)
                    .join("iris-drive")
                    .join("update-downloads")
            },
            PathBuf::from,
        );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if fs::create_dir_all(&dir).is_ok()
            && fs::symlink_metadata(&dir).is_ok_and(|meta| meta.file_type().is_dir())
        {
            let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
        }
    }
    dir
}

fn damaged(detail: impl Into<String>) -> StepError {
    StepError::new(UpdateFailure::Damaged, detail)
}

fn install_failed(detail: impl Into<String>) -> StepError {
    StepError::new(UpdateFailure::InstallFailed, detail)
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(not(target_os = "macos"))]
fn read_magic(path: &Path, len: usize) -> Result<Vec<u8>, StepError> {
    let mut file =
        fs::File::open(path).map_err(|error| damaged(format!("{}: {error}", path.display())))?;
    let mut magic = vec![0; len];
    file.read_exact(&mut magic)
        .map_err(|error| damaged(format!("{}: {error}", path.display())))?;
    Ok(magic)
}

#[cfg(not(target_os = "windows"))]
fn run(program: &str, args: &[&OsStr]) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("{program}: {error}"))?;
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if output.status.success() {
        Ok(stderr)
    } else {
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let message = if stderr.is_empty() { stdout } else { stderr };
        Err(format!("{program} failed: {message}"))
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn env_is_truthy(name: &str) -> bool {
    std::env::var(name).is_ok_and(|value| {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

#[cfg(target_os = "macos")]
pub(super) mod platform {
    use std::ffi::{CStr, CString, c_char};
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::process::CommandExt;
    use std::sync::RwLock;

    use super::super::flow::UpdateRequest;
    use super::super::view::UpdateFailure;
    use super::{
        Command, InstallOutcome, OsStr, Path, PathBuf, Stdio, StepError, damaged, env_is_truthy,
        file_name, fs, install_failed, run,
    };

    pub type MacosUpdateInstallerFn = extern "C" fn(
        archive_path: *const c_char,
        config_dir: *const c_char,
        previous_team: *const c_char,
        skip_open: bool,
        error_buf: *mut c_char,
        error_buf_len: usize,
    ) -> i32;

    const INSTALLER_RESULT_OK: i32 = 0;
    const INSTALLER_RESULT_DAMAGED: i32 = 1;
    const INSTALLER_RESULT_NO_PERMISSION: i32 = 2;

    static MACOS_UPDATE_INSTALLER: RwLock<Option<MacosUpdateInstallerFn>> = RwLock::new(None);

    pub fn register_update_installer(installer: Option<MacosUpdateInstallerFn>) {
        let mut slot = MACOS_UPDATE_INSTALLER
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *slot = installer;
    }

    fn registered_update_installer() -> Option<MacosUpdateInstallerFn> {
        *MACOS_UPDATE_INSTALLER
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    const APP_BUNDLE_ID: &str = "to.iris.drive.macos";
    const FILE_PROVIDER_BUNDLE_ID: &str = "to.iris.drive.macos.FileProvider";
    const PREVIOUS_SIGNING_TEAM: &str = "J8PPJKD7TA";
    const CURRENT_SIGNING_TEAM: &str = "8G9P8AN75D";

    const PRIVILEGED_APPLESCRIPT: &str = r#"on run argv
    set helperPath to item 1 of argv
    set currentApp to item 2 of argv
    set newApp to item 3 of argv
    set logPath to item 4 of argv
    do shell script quoted form of helperPath & " " & quoted form of currentApp & " " & quoted form of newApp & " " & quoted form of logPath with administrator privileges
end run
"#;

    pub(in super::super) const RELAUNCH_SCRIPT: &str = r#"#!/bin/sh
set -eu
current_app="$1"
old_pid="$2"
config_dir="${3:-}"
log_path="${4:-${TMPDIR:-/tmp}/iris-drive-install-update.log}"
previous_team="${5:-}"

exec >>"$log_path" 2>&1
echo "iris-drive updater: waiting to relaunch after pid $old_pid"
max_ticks="${IRIS_DRIVE_UPDATE_CLOSE_WAIT_TICKS:-240}"
count=0
while kill -0 "$old_pid" 2>/dev/null && [ "$count" -lt "$max_ticks" ]; do
    sleep 0.25
    count=$((count + 1))
done
if kill -0 "$old_pid" 2>/dev/null; then
    echo "iris-drive updater: old app pid $old_pid did not exit"
    exit 1
fi

installed_team="$(/usr/bin/codesign -dv --verbose=4 "$current_app" 2>&1 | /usr/bin/sed -n 's/^TeamIdentifier=//p' | /usr/bin/head -n 1)"
if [ -n "$previous_team" ] && [ "$installed_team" != "$previous_team" ]; then
    # The new signing team's app moves the Drive folder before starting the service.
    echo "iris-drive updater: signing team changed; leaving the service to the updated app"
elif [ -n "$config_dir" ] && [ -x "$current_app/Contents/MacOS/idrive" ]; then
    "$current_app/Contents/MacOS/idrive" --config-dir "$config_dir" service start --json >/dev/null 2>&1 || true
fi

echo "iris-drive updater: opening updated app"
[ -n "${IRIS_DRIVE_UPDATE_SKIP_OPEN:-}" ] || /usr/bin/open "$current_app"
"#;

    pub fn verify_haps_target(app: &Path) -> Result<PathBuf, StepError> {
        validate_macos_app(app, current_app_bundle().as_deref())?;
        Ok(app.to_path_buf())
    }

    pub fn relaunch_haps_target(
        new_app: &Path,
        request: &UpdateRequest,
    ) -> Result<InstallOutcome, StepError> {
        let previous_team = current_app_bundle()
            .as_deref()
            .and_then(team_identifier)
            .unwrap_or_default();
        let config_dir = request
            .data_dir_path()
            .map(|dir| dir.display().to_string())
            .unwrap_or_default();
        let log_path = std::env::temp_dir().join("iris-drive-install-update.log");
        Command::new("/bin/sh")
            .args(["-c", RELAUNCH_SCRIPT, "iris-drive-relaunch-update"])
            .arg(new_app)
            .arg(std::process::id().to_string())
            .arg(&config_dir)
            .arg(&log_path)
            .arg(&previous_team)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .map_err(|error| install_failed(format!("Could not start the relauncher: {error}")))?;
        Ok(InstallOutcome::Restart)
    }

    pub fn verify(download: &Path) -> Result<PathBuf, StepError> {
        let name = file_name(download);
        if !name.to_ascii_lowercase().ends_with(".app.tar.gz") {
            return Err(damaged(format!("Expected a macOS app archive, got {name}")));
        }
        // Unpack into a temporary directory only to verify the bundle inside.
        // Removing it immediately avoids leaving a sandbox-quarantined .app on disk:
        // the unsandboxed updater XPC service (or Archive Utility) unpacks the
        // verified .app.tar.gz cleanly without macOS sandbox quarantine flags.
        let unpack = tempfile::Builder::new()
            .prefix("iris-drive-verify-")
            .tempdir()
            .map_err(|error| install_failed(error.to_string()))?;
        let app = unpack_macos_archive(download, unpack.path())?;
        validate_macos_app(&app, current_app_bundle().as_deref())?;
        Ok(download.to_path_buf())
    }

    fn unpack_macos_archive(download: &Path, unpack_dir: &Path) -> Result<PathBuf, StepError> {
        run(
            "/usr/bin/tar",
            &[
                OsStr::new("-xzf"),
                download.as_os_str(),
                OsStr::new("-C"),
                unpack_dir.as_os_str(),
            ],
        )
        .map_err(damaged)?;
        find_app_bundle(unpack_dir)
            .ok_or_else(|| damaged("Downloaded update did not contain Iris Drive.app"))
    }

    pub(in super::super) fn validate_macos_app(
        app: &Path,
        current: Option<&Path>,
    ) -> Result<(), StepError> {
        let executable = app.join("Contents/MacOS/Iris Drive");
        if !is_executable(&executable) {
            return Err(damaged(
                "Downloaded app is missing its Iris Drive executable",
            ));
        }
        run(
            "/usr/bin/codesign",
            &[
                OsStr::new("--verify"),
                OsStr::new("--deep"),
                OsStr::new("--strict"),
                app.as_os_str(),
            ],
        )
        .map_err(damaged)?;
        if bundle_identifier(app).as_deref() != Some(APP_BUNDLE_ID) {
            return Err(damaged("Downloaded app has the wrong bundle identifier"));
        }
        let extension = app.join("Contents/PlugIns/IrisDriveFileProvider.appex");
        if !extension.is_dir() {
            return Err(damaged(
                "Downloaded app is missing its File Provider extension",
            ));
        }
        if bundle_identifier(&extension).as_deref() != Some(FILE_PROVIDER_BUNDLE_ID) {
            return Err(damaged(
                "Downloaded File Provider has the wrong bundle identifier",
            ));
        }
        let app_team =
            team_identifier(app).ok_or_else(|| damaged("Downloaded app is ad-hoc signed"))?;
        if team_identifier(&extension).as_deref() != Some(app_team.as_str()) {
            return Err(damaged(
                "Downloaded app and File Provider signing teams differ",
            ));
        }
        if entitlement_value(app, r"com\.apple\.security\.app-sandbox").as_deref() != Some("true") {
            return Err(damaged("Downloaded app is missing its sandbox entitlement"));
        }
        if entitlement_value(&extension, r"com\.apple\.security\.app-sandbox").as_deref()
            != Some("true")
        {
            return Err(damaged(
                "Downloaded File Provider is missing its sandbox entitlement",
            ));
        }
        let expected_group = format!("{app_team}.to.iris.drive");
        if entitlement_value(app, r"com\.apple\.security\.application-groups.0").as_deref()
            != Some(expected_group.as_str())
        {
            return Err(damaged(
                "Downloaded app is missing its File Provider app group",
            ));
        }
        if entitlement_value(&extension, r"com\.apple\.security\.application-groups.0").as_deref()
            != Some(expected_group.as_str())
        {
            return Err(damaged("Downloaded File Provider is missing its app group"));
        }
        if let Some(current) = current
            && let Some(current_team) = team_identifier(current)
            && current_team != app_team
            && !(current_team == PREVIOUS_SIGNING_TEAM && app_team == CURRENT_SIGNING_TEAM)
        {
            return Err(damaged(format!(
                "The new app signing team {app_team} differs from the installed app ({current_team})"
            )));
        }
        Ok(())
    }

    pub fn install(verified: &Path, request: &UpdateRequest) -> Result<InstallOutcome, StepError> {
        let current = current_app_bundle()
            .ok_or_else(|| install_failed("This copy of Iris Drive is not inside an app bundle"))?;
        let previous_team = team_identifier(&current).unwrap_or_default();
        let config_dir = request
            .data_dir_path()
            .map(|dir| dir.display().to_string())
            .unwrap_or_default();
        if verified.is_file()
            && let Some(installer) = registered_update_installer()
        {
            return run_registered_installer(
                installer,
                verified,
                &config_dir,
                &previous_team,
                env_is_truthy("IRIS_DRIVE_UPDATE_SKIP_OPEN"),
            );
        }
        let _unpacked_temp;
        let new_app = if verified.is_file() {
            let temp = tempfile::Builder::new()
                .prefix("iris-drive-install-")
                .tempdir()
                .map_err(|error| install_failed(error.to_string()))?;
            let app = unpack_macos_archive(verified, temp.path())?;
            _unpacked_temp = Some(temp);
            app
        } else {
            _unpacked_temp = None;
            verified.to_path_buf()
        };
        let script = copy_install_script(&current)?;
        let log_path = std::env::temp_dir().join("iris-drive-install-update.log");
        let direct = run(
            "/bin/sh",
            &[
                script.path().as_os_str(),
                current.as_os_str(),
                new_app.as_os_str(),
                log_path.as_os_str(),
            ],
        );
        if direct.is_err() {
            run_privileged_install(script.path(), &current, &new_app, &log_path)?;
        }
        if !is_executable(&current.join("Contents/MacOS/Iris Drive")) {
            return Err(install_failed(
                "Installed update is missing the Iris Drive executable",
            ));
        }
        Command::new("/bin/sh")
            .args(["-c", RELAUNCH_SCRIPT, "iris-drive-relaunch-update"])
            .arg(&current)
            .arg(std::process::id().to_string())
            .arg(&config_dir)
            .arg(&log_path)
            .arg(&previous_team)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .map_err(|error| install_failed(format!("Could not start the relauncher: {error}")))?;
        Ok(InstallOutcome::Restart)
    }

    pub(in super::super) fn run_registered_installer(
        installer: MacosUpdateInstallerFn,
        archive: &Path,
        config_dir: &str,
        previous_team: &str,
        skip_open: bool,
    ) -> Result<InstallOutcome, StepError> {
        let archive_c = CString::new(archive.to_string_lossy().as_bytes())
            .map_err(|error| install_failed(format!("Invalid archive path: {error}")))?;
        let config_c = CString::new(config_dir)
            .map_err(|error| install_failed(format!("Invalid config directory: {error}")))?;
        let team_c = CString::new(previous_team)
            .map_err(|error| install_failed(format!("Invalid signing team: {error}")))?;
        let mut error_buf = vec![0_u8; 4096];
        let code = installer(
            archive_c.as_ptr(),
            config_c.as_ptr(),
            team_c.as_ptr(),
            skip_open,
            error_buf.as_mut_ptr().cast::<c_char>(),
            error_buf.len(),
        );
        if code == INSTALLER_RESULT_OK {
            return Ok(InstallOutcome::Restart);
        }
        let message = error_buf
            .iter()
            .position(|&byte| byte == 0)
            .and_then(|end| CStr::from_bytes_with_nul(&error_buf[..=end]).ok())
            .map(|cstr| cstr.to_string_lossy().trim().to_string())
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| "Update installer failed".to_string());
        match code {
            INSTALLER_RESULT_DAMAGED => Err(damaged(message)),
            INSTALLER_RESULT_NO_PERMISSION => {
                Err(StepError::new(UpdateFailure::NoPermission, message))
            }
            _ => Err(install_failed(message)),
        }
    }

    fn copy_install_script(current_app: &Path) -> Result<tempfile::NamedTempFile, StepError> {
        let bundled = current_app.join("Contents/Resources/iris-drive-install-update.sh");
        if !bundled.is_file() {
            return Err(install_failed("Iris Drive update installer is missing"));
        }
        let bytes = fs::read(&bundled)
            .map_err(|error| install_failed(format!("Could not read update installer: {error}")))?;
        let mut temp = tempfile::Builder::new()
            .prefix("iris-drive-install-update-")
            .suffix(".sh")
            .tempfile()
            .map_err(|error| install_failed(error.to_string()))?;
        temp.write_all(&bytes)
            .map_err(|error| install_failed(error.to_string()))?;
        fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o700))
            .map_err(|error| install_failed(error.to_string()))?;
        Ok(temp)
    }

    fn run_privileged_install(
        script: &Path,
        current_app: &Path,
        new_app: &Path,
        log_path: &Path,
    ) -> Result<(), StepError> {
        let mut apple = tempfile::Builder::new()
            .prefix("iris-drive-authorize-update-")
            .suffix(".applescript")
            .tempfile()
            .map_err(|error| install_failed(error.to_string()))?;
        apple
            .write_all(PRIVILEGED_APPLESCRIPT.as_bytes())
            .map_err(|error| install_failed(error.to_string()))?;
        let output = Command::new("/usr/bin/osascript")
            .arg(apple.path())
            .arg(script)
            .arg(current_app)
            .arg(new_app)
            .arg(log_path)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| install_failed(format!("Administrator install failed: {error}")))?;
        if output.status.success() {
            return Ok(());
        }
        let details = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if details.is_empty() || details.contains("User canceled") || details.contains("(-128)") {
            Err(install_failed("Administrator install was cancelled"))
        } else if details.contains("(-60005)") || details.contains("Operation not permitted") {
            Err(StepError::new(UpdateFailure::NoPermission, details))
        } else {
            Err(install_failed(format!(
                "Administrator install failed: {details}"
            )))
        }
    }

    pub fn reveal(path: &Path) -> Result<(), String> {
        run("/usr/bin/open", &[OsStr::new("-R"), path.as_os_str()]).map(|_| ())
    }

    pub fn open(target: &OsStr) -> Result<(), String> {
        run("/usr/bin/open", &[target]).map(|_| ())
    }

    fn current_app_bundle() -> Option<PathBuf> {
        let exe = std::env::current_exe().ok()?;
        exe.ancestors()
            .find(|path| path.extension().is_some_and(|ext| ext == "app"))
            .map(Path::to_path_buf)
    }

    fn find_app_bundle(dir: &Path) -> Option<PathBuf> {
        let mut pending = vec![dir.to_path_buf()];
        while let Some(dir) = pending.pop() {
            for entry in fs::read_dir(&dir).ok()?.flatten() {
                let path = entry.path();
                if path.extension().is_some_and(|ext| ext == "app")
                    && matches!(
                        path.file_name().and_then(OsStr::to_str),
                        Some("Iris Drive.app" | "IrisDriveMac.app")
                    )
                {
                    return Some(path);
                }
                if path.is_dir() {
                    pending.push(path);
                }
            }
        }
        None
    }

    fn is_executable(path: &Path) -> bool {
        fs::metadata(path)
            .is_ok_and(|meta| meta.is_file() && (meta.permissions().mode() & 0o111) != 0)
    }

    fn team_identifier(app: &Path) -> Option<String> {
        let details = run(
            "/usr/bin/codesign",
            &[
                OsStr::new("-dv"),
                OsStr::new("--verbose=4"),
                app.as_os_str(),
            ],
        )
        .ok()?;
        details
            .lines()
            .find_map(|line| line.strip_prefix("TeamIdentifier="))
            .map(str::trim)
            .filter(|team| !team.is_empty() && *team != "not set")
            .map(str::to_string)
    }

    fn bundle_identifier(app: &Path) -> Option<String> {
        let plist = app.join("Contents/Info.plist");
        let output = Command::new("/usr/bin/plutil")
            .args(["-extract", "CFBundleIdentifier", "raw", "-o", "-"])
            .arg(plist)
            .stdin(Stdio::null())
            .output()
            .ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
            .filter(|id| !id.is_empty())
    }

    fn entitlement_value(bundle: &Path, key_path: &str) -> Option<String> {
        let codesign = Command::new("/usr/bin/codesign")
            .args(["-d", "--entitlements", ":-"])
            .arg(bundle)
            .stdin(Stdio::null())
            .output()
            .ok()?;
        if !codesign.status.success() {
            return None;
        }
        let mut plutil = Command::new("/usr/bin/plutil")
            .args(["-extract", key_path, "raw", "-o", "-", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        if let Some(mut stdin) = plutil.stdin.take() {
            let _ = stdin.write_all(&codesign.stdout);
        }
        let output = plutil.wait_with_output().ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
    }
}

#[cfg(target_os = "windows")]
pub(super) mod platform {
    use std::os::windows::process::CommandExt;

    use super::super::flow::UpdateRequest;
    use super::{
        Command, InstallOutcome, OsStr, Path, PathBuf, Stdio, StepError, damaged, env_is_truthy,
        file_name, fs, install_failed, read_magic,
    };

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

    const INSTALL_SCRIPT: &str = r"param([int]$AppPid, [string]$Setup, [string]$App)
# Run the installer once the running app has exited, then start the new app.
$deadline = (Get-Date).AddSeconds(60)
while (Get-Process -Id $AppPid -ErrorAction SilentlyContinue) {
  if ((Get-Date) -gt $deadline) { exit 1 }
  Start-Sleep -Milliseconds 200
}
$installer = Start-Process -FilePath $Setup -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' -Wait -PassThru
Start-Process -FilePath $App
exit $installer.ExitCode
";

    const RELAUNCH_HAPS_SCRIPT: &str = r"param([int]$AppPid, [string]$App)
$deadline = (Get-Date).AddSeconds(60)
while (Get-Process -Id $AppPid -ErrorAction SilentlyContinue) {
  if ((Get-Date) -gt $deadline) { exit 1 }
  Start-Sleep -Milliseconds 200
}
Start-Process -FilePath $App
";

    pub fn verify_haps_target(app: &Path) -> Result<PathBuf, StepError> {
        if !app.is_file() {
            return Err(damaged(format!(
                "Updated Haps executable is missing at {}",
                app.display()
            )));
        }
        Ok(app.to_path_buf())
    }

    pub fn relaunch_haps_target(
        new_app: &Path,
        _request: &UpdateRequest,
    ) -> Result<InstallOutcome, StepError> {
        if !env_is_truthy("IRIS_DRIVE_UPDATE_SKIP_OPEN") {
            let script = std::env::temp_dir().join(format!(
                "iris-drive-haps-relaunch-{}.ps1",
                std::process::id()
            ));
            fs::write(&script, RELAUNCH_HAPS_SCRIPT)
                .map_err(|error| install_failed(error.to_string()))?;
            Command::new("powershell.exe")
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-WindowStyle",
                    "Hidden",
                    "-File",
                ])
                .arg(&script)
                .arg("-AppPid")
                .arg(std::process::id().to_string())
                .arg("-App")
                .arg(new_app)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP)
                .spawn()
                .map_err(|error| {
                    install_failed(format!("Could not start the relauncher: {error}"))
                })?;
        }
        Ok(InstallOutcome::Restart)
    }

    pub fn verify(download: &Path) -> Result<PathBuf, StepError> {
        let name = file_name(download);
        if !name.to_ascii_lowercase().ends_with(".exe") {
            return Err(damaged(format!("Expected a Windows installer, got {name}")));
        }
        if read_magic(download, 2)? != b"MZ" {
            return Err(damaged(format!("{name} is not a Windows program")));
        }
        Ok(download.to_path_buf())
    }

    pub fn install(setup: &Path, _request: &UpdateRequest) -> Result<InstallOutcome, StepError> {
        let app = std::env::current_exe().map_err(|error| install_failed(error.to_string()))?;
        let script = setup.with_file_name("iris-drive-install-update.ps1");
        fs::write(&script, INSTALL_SCRIPT).map_err(|error| install_failed(error.to_string()))?;
        if !env_is_truthy("IRIS_DRIVE_UPDATE_SKIP_OPEN") {
            Command::new("powershell.exe")
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-WindowStyle",
                    "Hidden",
                    "-File",
                ])
                .arg(&script)
                .arg("-AppPid")
                .arg(std::process::id().to_string())
                .arg("-Setup")
                .arg(setup)
                .arg("-App")
                .arg(&app)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP)
                .spawn()
                .map_err(|error| {
                    install_failed(format!("Could not start the installer: {error}"))
                })?;
        }
        Ok(InstallOutcome::Restart)
    }

    pub fn reveal(path: &Path) -> Result<(), String> {
        let mut select = std::ffi::OsString::from("/select,");
        select.push(path.as_os_str());
        Command::new("explorer.exe")
            .arg(select)
            .spawn()
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    pub fn open(target: &OsStr) -> Result<(), String> {
        Command::new("explorer.exe")
            .arg(target)
            .spawn()
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub(super) mod platform {
    use std::os::unix::fs::PermissionsExt;

    use super::super::flow::UpdateRequest;
    use super::{
        InstallOutcome, OsStr, Path, PathBuf, StepError, damaged, file_name, fs, install_failed,
        read_magic, run,
    };

    fn extension(path: &Path) -> String {
        path.extension()
            .and_then(OsStr::to_str)
            .unwrap_or_default()
            .to_ascii_lowercase()
    }

    pub fn verify_haps_target(app: &Path) -> Result<PathBuf, StepError> {
        if !app.is_file() {
            return Err(damaged(format!(
                "Updated Haps executable is missing at {}",
                app.display()
            )));
        }
        Ok(app.to_path_buf())
    }

    pub fn relaunch_haps_target(
        new_app: &Path,
        _request: &UpdateRequest,
    ) -> Result<InstallOutcome, StepError> {
        use std::os::unix::process::CommandExt;
        const SCRIPT: &str = r#"pid="$1"; app="$2"
tries=0
while kill -0 "$pid" 2>/dev/null && [ "$tries" -lt 600 ]; do
  sleep 0.1
  tries=$((tries + 1))
done
[ -n "${IRIS_DRIVE_UPDATE_SKIP_OPEN:-}" ] || exec "$app""#;
        std::process::Command::new("/bin/sh")
            .args(["-c", SCRIPT, "iris-drive-haps-relaunch"])
            .arg(std::process::id().to_string())
            .arg(new_app)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .process_group(0)
            .spawn()
            .map_err(|error| install_failed(format!("Could not start the relauncher: {error}")))?;
        Ok(InstallOutcome::Restart)
    }

    pub fn verify(download: &Path) -> Result<PathBuf, StepError> {
        let name = file_name(download);
        let expected: &[u8] = match extension(download).as_str() {
            "deb" => b"!<arch>\n",
            "rpm" => &[0xed, 0xab, 0xee, 0xdb],
            "zst" => &[0x28, 0xb5, 0x2f, 0xfd],
            "appimage" => b"\x7fELF",
            _ => &[],
        };
        if read_magic(download, expected.len().max(1))?.starts_with(expected) {
            Ok(download.to_path_buf())
        } else {
            Err(damaged(format!("{name} is not a valid package")))
        }
    }

    pub fn install(package: &Path, _request: &UpdateRequest) -> Result<InstallOutcome, StepError> {
        if extension(package) == "appimage" {
            let meta =
                fs::symlink_metadata(package).map_err(|error| install_failed(error.to_string()))?;
            if !meta.file_type().is_file() {
                return Err(install_failed(format!(
                    "{} is not a regular file",
                    package.display()
                )));
            }
            let file =
                fs::File::open(package).map_err(|error| install_failed(error.to_string()))?;
            let mut permissions = file
                .metadata()
                .map_err(|error| install_failed(error.to_string()))?
                .permissions();
            permissions.set_mode(0o755);
            file.set_permissions(permissions)
                .map_err(|error| install_failed(error.to_string()))?;
        }
        Ok(InstallOutcome::Downloaded)
    }

    pub fn reveal(path: &Path) -> Result<(), String> {
        let folder = path.parent().unwrap_or(path);
        open(folder.as_os_str())
    }

    pub fn open(target: &OsStr) -> Result<(), String> {
        run("xdg-open", &[target]).map(|_| ())
    }
}
