use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::view::{ACTION_SHOW_FILE, DesktopPlatform, desktop_update_view, preview_update_view};
use super::*;

/// One scripted download: progress events, each released by the test, then
/// a result.
struct Script {
    events: Vec<Progress>,
    result: Result<DownloadResult, StepError>,
}

struct FakeBackend {
    scripts: Mutex<Vec<Script>>,
    release: Mutex<Receiver<()>>,
    verify: Mutex<Vec<Result<PathBuf, StepError>>>,
    install: Mutex<Vec<Result<InstallOutcome, StepError>>>,
    opened: Mutex<Vec<(String, Option<PathBuf>)>>,
}

impl UpdateBackend for FakeBackend {
    fn download(
        &self,
        _request: &UpdateRequest,
        progress: ProgressSink,
    ) -> Result<DownloadResult, StepError> {
        let script = self.scripts.lock().unwrap().remove(0);
        for event in script.events {
            if self.release.lock().unwrap().recv().is_err() {
                break;
            }
            progress(event);
        }
        let _ = self.release.lock().unwrap().recv();
        script.result
    }

    fn verify(&self, download: &Path, _tag: &str) -> Result<PathBuf, StepError> {
        let mut verify = self.verify.lock().unwrap();
        if verify.is_empty() {
            Ok(download.with_extension("verified"))
        } else {
            verify.remove(0)
        }
    }

    fn install(
        &self,
        _verified: &Path,
        _tag: &str,
        _request: &UpdateRequest,
    ) -> Result<InstallOutcome, StepError> {
        let mut install = self.install.lock().unwrap();
        if install.is_empty() {
            Ok(InstallOutcome::Restart)
        } else {
            install.remove(0)
        }
    }

    fn open(&self, action: &str, download: Option<&Path>) -> Result<(), String> {
        self.opened
            .lock()
            .unwrap()
            .push((action.to_string(), download.map(Path::to_path_buf)));
        Ok(())
    }
}

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

struct Harness {
    flow: UpdateFlow,
    backend: Arc<FakeBackend>,
    step: Sender<()>,
    request: UpdateRequest,
    dir: PathBuf,
}

impl Harness {
    fn new(scripts: Vec<Script>, timeouts: Timeouts) -> Self {
        let (step, release) = channel();
        let backend = Arc::new(FakeBackend {
            scripts: Mutex::new(scripts),
            release: Mutex::new(release),
            verify: Mutex::new(Vec::new()),
            install: Mutex::new(Vec::new()),
            opened: Mutex::new(Vec::new()),
        });
        let dir = std::env::temp_dir().join(format!(
            "iris-drive-desktop-update-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let request = UpdateRequest {
            current_version: "0.1.54".to_string(),
            data_dir: dir.display().to_string(),
        };
        Self {
            flow: UpdateFlow::new(backend.clone(), timeouts),
            backend,
            step,
            request,
            dir,
        }
    }

    fn view(&self, platform: DesktopPlatform) -> DesktopUpdateView {
        desktop_update_view(&self.flow.snapshot(), platform)
    }

    /// Release the backend's next event and wait for `title` to show.
    fn advance_to(&self, title: &str) -> DesktopUpdateView {
        self.step.send(()).unwrap();
        self.wait_for(title)
    }

    fn wait_for(&self, title: &str) -> DesktopUpdateView {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let view = self.view(DesktopPlatform::Macos);
            if view.title == title {
                return view;
            }
            assert!(
                Instant::now() < deadline,
                "expected {title:?}, still showing {view:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn marker(&self) -> PathBuf {
        self.dir.join("update-pending.json")
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn found() -> Progress {
    Progress::Found {
        tag: "v0.1.55".to_string(),
    }
}

fn bytes(received: u64) -> Progress {
    Progress::Bytes {
        received,
        total: Some(69_000_000),
    }
}

fn downloaded() -> DownloadResult {
    DownloadResult::Downloaded {
        tag: "v0.1.55".to_string(),
        path: PathBuf::from("/downloads/iris-drive-v0.1.55-macos-arm64.app.tar.gz"),
    }
}

fn quick_timeouts() -> Timeouts {
    Timeouts {
        find: Duration::from_secs(5),
        stall: Duration::from_secs(5),
        verify: Duration::from_secs(5),
        install: Duration::from_secs(5),
        close: Duration::from_millis(300),
    }
}

#[test]
fn install_shows_every_step_then_restarts_and_reports_the_result_after_relaunch() {
    let harness = Harness::new(
        vec![Script {
            events: vec![found(), bytes(0), bytes(29_000_000)],
            result: Ok(downloaded()),
        }],
        Timeouts::default(),
    );
    let idle = harness.view(DesktopPlatform::Macos);
    assert!(!idle.active && !idle.busy);
    assert_eq!(
        (idle.primary_action.as_str(), idle.primary_label.as_str()),
        ("install", "Install")
    );

    harness.flow.start(&harness.request);
    let fetching = harness.wait_for("Finding the update…");
    assert!(fetching.busy && fetching.active && fetching.primary_action.is_empty());

    let started = harness.advance_to("Downloading v0.1.55… 0.0 MB");
    assert_eq!(started.progress, None);
    let zero = harness.advance_to("Downloading v0.1.55… 0%");
    assert_eq!(zero.progress, Some(0.0));
    let partial = harness.advance_to("Downloading v0.1.55… 42%");
    assert_eq!(partial.detail, "29 MB of 69 MB");
    assert!(partial.busy && !partial.quit);

    harness.flow.start(&harness.request);
    assert_eq!(
        harness.view(DesktopPlatform::Macos).title,
        "Downloading v0.1.55… 42%",
        "pressing Install again while busy must not restart the download"
    );

    let restarting = harness.advance_to("Restarting to finish the update…");
    assert!(restarting.busy && restarting.quit);
    assert!(restarting.download_path.ends_with(".verified"));
    assert!(
        harness.marker().exists(),
        "the relaunched app needs the marker"
    );

    let relaunched = UpdateFlow::new(harness.backend.clone(), Timeouts::default());
    let mut new_version = harness.request.clone();
    new_version.current_version = "0.1.55".to_string();
    relaunched.resume(&new_version);
    let updated = desktop_update_view(&relaunched.snapshot(), DesktopPlatform::Macos);
    assert_eq!(updated.title, "Updated to v0.1.55");
    assert!(updated.active && !updated.busy && updated.primary_action.is_empty());
    assert!(!harness.marker().exists(), "the result is reported once");
}

#[test]
fn an_install_that_did_not_finish_offers_retry_and_the_download_after_relaunch() {
    let harness = Harness::new(
        vec![Script {
            events: vec![found()],
            result: Ok(downloaded()),
        }],
        Timeouts::default(),
    );
    harness.flow.start(&harness.request);
    harness.wait_for("Finding the update…");
    harness.advance_to("Downloading v0.1.55… 0.0 MB");
    harness.advance_to("Restarting to finish the update…");

    let relaunched = UpdateFlow::new(harness.backend.clone(), Timeouts::default());
    relaunched.resume(&harness.request);
    let snapshot = relaunched.snapshot();
    // The fake download path does not exist on disk, so only the website is offered.
    let view = desktop_update_view(&snapshot, DesktopPlatform::Macos);
    assert_eq!(view.title, "The update to v0.1.55 didn't finish.");
    assert_eq!(
        (view.primary_action.as_str(), view.primary_label.as_str()),
        ("retry", "Retry")
    );
    assert_eq!(view.secondary_label, "Download page");

    let with_file = UpdateSnapshot {
        download: Some(PathBuf::from("/downloads/setup.exe")),
        ..snapshot
    };
    let windows = desktop_update_view(&with_file, DesktopPlatform::Windows);
    assert_eq!(
        (
            windows.secondary_action.as_str(),
            windows.secondary_label.as_str()
        ),
        ("open_installer", "Open installer")
    );
    let mac = desktop_update_view(&with_file, DesktopPlatform::Macos);
    assert_eq!(mac.secondary_label, "Show in Finder");
}

#[test]
fn a_stalled_download_fails_plainly_and_retry_starts_over() {
    let harness = Harness::new(
        vec![
            Script {
                events: vec![found(), bytes(1_000_000)],
                result: Ok(downloaded()),
            },
            Script {
                events: vec![found()],
                result: Ok(downloaded()),
            },
        ],
        Timeouts {
            stall: Duration::from_millis(300),
            ..quick_timeouts()
        },
    );
    harness.flow.start(&harness.request);
    harness.wait_for("Finding the update…");
    harness.advance_to("Downloading v0.1.55… 0.0 MB");
    harness.advance_to("Downloading v0.1.55… 1%");

    let stalled = harness.wait_for("The download stopped.");
    assert!(!stalled.busy && stalled.active);
    assert_eq!(stalled.primary_label, "Retry");
    assert_eq!(stalled.secondary_action, "open_website");

    harness.flow.perform(ACTION_RETRY, &harness.request);
    // The first attempt's late result must not overwrite the retry.
    harness.step.send(()).unwrap();
    harness.wait_for("Finding the update…");
    harness.advance_to("Downloading v0.1.55… 0.0 MB");
    harness.advance_to("Restarting to finish the update…");
}

#[test]
fn finding_the_release_times_out_with_retry() {
    let harness = Harness::new(
        vec![Script {
            events: vec![found()],
            result: Ok(downloaded()),
        }],
        Timeouts {
            find: Duration::from_millis(200),
            ..quick_timeouts()
        },
    );
    harness.flow.start(&harness.request);
    let failed = harness.wait_for("Finding the update took too long.");
    assert_eq!(failed.primary_action, "retry");
    assert_eq!(failed.detail, "No verified release arrived in time");
}

#[test]
fn each_failed_step_says_what_went_wrong() {
    let not_found = Harness::new(
        vec![Script {
            events: vec![],
            result: Err(StepError::new(
                UpdateFailure::NotFound,
                "Update check inconclusive: no current peer observation for npub1example/releases",
            )),
        }],
        quick_timeouts(),
    );
    not_found.flow.start(&not_found.request);
    let view = not_found.advance_to("Couldn't find a verified copy of the update.");
    assert_eq!(
        view.detail,
        "Couldn't reach the update service. Try again later."
    );
    assert_eq!(view.secondary_label, "Download page");

    let damaged = Harness::new(
        vec![Script {
            events: vec![found()],
            result: Ok(downloaded()),
        }],
        quick_timeouts(),
    );
    damaged
        .backend
        .verify
        .lock()
        .unwrap()
        .push(Err(StepError::new(
            UpdateFailure::Damaged,
            "codesign failed",
        )));
    damaged.flow.start(&damaged.request);
    damaged.wait_for("Finding the update…");
    damaged.advance_to("Downloading v0.1.55… 0.0 MB");
    let view = damaged.advance_to("The download was damaged, so it wasn't installed.");
    assert_eq!(
        view.secondary_label, "Download page",
        "never offer a damaged file"
    );

    let read_only = Harness::new(
        vec![Script {
            events: vec![found()],
            result: Ok(downloaded()),
        }],
        quick_timeouts(),
    );
    read_only
        .backend
        .install
        .lock()
        .unwrap()
        .push(Err(StepError::new(
            UpdateFailure::NoPermission,
            "/Applications is not writable",
        )));
    read_only.flow.start(&read_only.request);
    read_only.wait_for("Finding the update…");
    read_only.advance_to("Downloading v0.1.55… 0.0 MB");
    let view = read_only.advance_to("Iris Drive can't replace itself in this folder.");
    assert_eq!(view.secondary_label, "Show in Finder");
    read_only
        .flow
        .perform(&view.secondary_action, &read_only.request);
    assert_eq!(
        read_only.backend.opened.lock().unwrap().as_slice(),
        [(
            "show_file".to_string(),
            Some(PathBuf::from(
                "/downloads/iris-drive-v0.1.55-macos-arm64.app.tar.verified"
            ))
        )]
    );
}

#[test]
fn an_app_that_does_not_close_reports_it_and_clears_the_marker() {
    let harness = Harness::new(
        vec![Script {
            events: vec![found()],
            result: Ok(downloaded()),
        }],
        quick_timeouts(),
    );
    harness.flow.start(&harness.request);
    harness.wait_for("Finding the update…");
    harness.advance_to("Downloading v0.1.55… 0.0 MB");
    harness.advance_to("Restarting to finish the update…");
    let failed = harness.wait_for("Iris Drive didn't close, so the update couldn't finish.");
    assert!(!failed.quit && failed.primary_action == "retry");
    assert!(!harness.marker().exists());
}

#[test]
fn linux_stops_at_a_verified_download_the_user_installs() {
    let harness = Harness::new(
        vec![Script {
            events: vec![found(), bytes(69_000_000)],
            result: Ok(downloaded()),
        }],
        quick_timeouts(),
    );
    harness
        .backend
        .install
        .lock()
        .unwrap()
        .push(Ok(InstallOutcome::Downloaded));
    assert_eq!(
        harness.view(DesktopPlatform::Linux).primary_label,
        "Download update"
    );
    harness.flow.start(&harness.request);
    harness.wait_for("Finding the update…");
    harness.advance_to("Downloading v0.1.55… 0.0 MB");
    harness.advance_to("Downloading v0.1.55… 100%");
    harness.advance_to("v0.1.55 is downloaded. Install it from the file.");
    let view = harness.view(DesktopPlatform::Linux);
    assert_eq!(
        (view.primary_action.as_str(), view.primary_label.as_str()),
        (ACTION_SHOW_FILE, "Show download")
    );
    assert!(!view.busy && !harness.marker().exists());
}

#[test]
fn installing_when_already_current_says_so() {
    let harness = Harness::new(
        vec![Script {
            events: vec![],
            result: Ok(DownloadResult::UpToDate {
                tag: "v0.1.54".to_string(),
            }),
        }],
        quick_timeouts(),
    );
    harness.flow.start(&harness.request);
    let view = harness.advance_to("Iris Drive is up to date");
    assert!(!view.busy && view.primary_action.is_empty());
}

#[test]
fn preview_views_cover_fixture_steps_without_quitting() {
    let downloading = preview_update_view("downloading", DesktopPlatform::Macos);
    assert_eq!(downloading.step, "downloading");
    assert_eq!(downloading.title, "Downloading v0.1.55… 55%");
    assert_eq!(downloading.detail, "38 MB of 69 MB");
    assert!(downloading.busy && downloading.progress.is_some());

    let restarting = preview_update_view("restarting", DesktopPlatform::Macos);
    assert_eq!(restarting.step, "restarting");
    assert!(!restarting.quit, "preview must never quit the fixture app");

    let failed = preview_update_view("failed:disk full", DesktopPlatform::Windows);
    assert_eq!(failed.step, "failed");
    assert_eq!(failed.detail, "disk full");
    assert_eq!(failed.primary_label, "Retry");
    assert_eq!(failed.secondary_label, "Open installer");
}

#[test]
fn c_abi_desktop_update_decodes_requests_and_previews() {
    use std::ffi::{CStr, CString};

    let call = |action: &str, request: &str| -> DesktopUpdateView {
        let action = CString::new(action).unwrap();
        let request = CString::new(request).unwrap();
        let ptr = crate::c_abi::iris_drive_desktop_update_json(action.as_ptr(), request.as_ptr());
        assert!(!ptr.is_null());
        let json = unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned();
        unsafe { crate::c_abi::iris_drive_string_free(ptr) };
        serde_json::from_str(&json).unwrap()
    };

    let preview = call("preview:downloading", "{}");
    assert_eq!(preview.step, "downloading");
    assert_eq!(preview.title, "Downloading v0.1.55… 55%");
    assert_eq!(preview.detail, "38 MB of 69 MB");
    assert!(preview.busy && preview.progress.is_some());

    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("update-pending.json");
    std::fs::write(&marker, r#"{"version":"v99.0.0"}"#).unwrap();
    let request = serde_json::json!({
        "currentVersion": "99.0.0",
        "dataDir": dir.path().display().to_string(),
    })
    .to_string();
    let resumed = call("resume", &request);
    assert_eq!(resumed.step, "updated");
    assert_eq!(resumed.title, "Updated to v99.0.0");
    assert!(!marker.exists());
}

#[test]
fn download_page_url_points_to_irisdrive_org() {
    assert_eq!(super::view::RELEASES_URL, "https://irisdrive.org");
}

#[cfg(target_os = "macos")]
mod macos_install_checks {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;
    use std::time::{Duration, Instant};

    use super::super::InstallOutcome;
    use super::super::install::platform::{
        RELAUNCH_SCRIPT, run_registered_installer, validate_macos_app,
    };
    use super::super::view::UpdateFailure;

    fn write_ad_hoc_app(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
        let app = dir.join(name);
        let extension = app.join("Contents/PlugIns/IrisDriveFileProvider.appex");
        fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        fs::create_dir_all(extension.join("Contents/MacOS")).unwrap();
        fs::write(
            app.join("Contents/Info.plist"),
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>to.iris.drive.macos</string>
<key>CFBundleExecutable</key><string>Iris Drive</string>
<key>CFBundlePackageType</key><string>APPL</string>
</dict></plist>"#,
        )
        .unwrap();
        fs::write(
            extension.join("Contents/Info.plist"),
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>to.iris.drive.macos.FileProvider</string>
<key>CFBundleExecutable</key><string>IrisDriveFileProvider</string>
<key>CFBundlePackageType</key><string>XPC!</string>
</dict></plist>"#,
        )
        .unwrap();
        fs::copy("/usr/bin/true", app.join("Contents/MacOS/Iris Drive")).unwrap();
        fs::copy(
            "/usr/bin/true",
            extension.join("Contents/MacOS/IrisDriveFileProvider"),
        )
        .unwrap();
        fs::set_permissions(
            app.join("Contents/MacOS/Iris Drive"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        fs::set_permissions(
            extension.join("Contents/MacOS/IrisDriveFileProvider"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        let sign = |path: &std::path::Path| {
            let status = Command::new("/usr/bin/codesign")
                .args([
                    "--force",
                    "--timestamp=none",
                    "--options",
                    "runtime",
                    "--sign",
                    "-",
                ])
                .arg(path)
                .status()
                .unwrap();
            assert!(status.success());
        };
        sign(&extension);
        sign(&app);
        app
    }

    #[test]
    fn macos_verify_rejects_ad_hoc_app_before_install() {
        let dir = tempfile::tempdir().unwrap();
        let app = write_ad_hoc_app(dir.path(), "Iris Drive.app");
        let error = validate_macos_app(&app, None).unwrap_err();
        assert_eq!(error.failure, UpdateFailure::Damaged);
        assert!(error.detail.contains("ad-hoc"), "{}", error.detail);
    }

    #[test]
    fn macos_registered_xpc_installer_maps_status_codes() {
        use std::ffi::{CStr, c_char};
        use std::path::Path;

        extern "C" fn ok_installer(
            archive: *const c_char,
            config: *const c_char,
            team: *const c_char,
            skip_open: bool,
            _err: *mut c_char,
            _cap: usize,
        ) -> i32 {
            let archive = unsafe { CStr::from_ptr(archive) }.to_str().unwrap();
            let config = unsafe { CStr::from_ptr(config) }.to_str().unwrap();
            let team = unsafe { CStr::from_ptr(team) }.to_str().unwrap();
            assert_eq!(archive, "/tmp/update.app.tar.gz");
            assert_eq!(config, "/tmp/config");
            assert_eq!(team, "8G9P8AN75D");
            assert!(skip_open);
            0
        }

        extern "C" fn no_permission_installer(
            _archive: *const c_char,
            _config: *const c_char,
            _team: *const c_char,
            _skip_open: bool,
            err: *mut c_char,
            cap: usize,
        ) -> i32 {
            let msg = b"Applications is read-only\0";
            let len = msg.len().min(cap);
            unsafe {
                std::ptr::copy_nonoverlapping(msg.as_ptr().cast::<c_char>(), err, len);
                *err.add(len - 1) = 0;
            }
            2
        }

        extern "C" fn damaged_installer(
            _archive: *const c_char,
            _config: *const c_char,
            _team: *const c_char,
            _skip_open: bool,
            err: *mut c_char,
            cap: usize,
        ) -> i32 {
            let msg = b"bad signature\0";
            let len = msg.len().min(cap);
            unsafe {
                std::ptr::copy_nonoverlapping(msg.as_ptr().cast::<c_char>(), err, len);
                *err.add(len - 1) = 0;
            }
            1
        }

        let ok = run_registered_installer(
            ok_installer,
            Path::new("/tmp/update.app.tar.gz"),
            "/tmp/config",
            "8G9P8AN75D",
            true,
        )
        .unwrap();
        assert_eq!(ok, InstallOutcome::Restart);

        let denied = run_registered_installer(
            no_permission_installer,
            Path::new("/tmp/update.app.tar.gz"),
            "",
            "",
            false,
        )
        .unwrap_err();
        assert_eq!(denied.failure, UpdateFailure::NoPermission);
        assert_eq!(denied.detail, "Applications is read-only");

        let damaged = run_registered_installer(
            damaged_installer,
            Path::new("/tmp/update.app.tar.gz"),
            "",
            "",
            false,
        )
        .unwrap_err();
        assert_eq!(damaged.failure, UpdateFailure::Damaged);
        assert_eq!(damaged.detail, "bad signature");
    }

    #[test]
    fn macos_relaunch_waits_for_pid_exit_and_respects_timeout() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("Iris Drive.app");
        fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        let log = dir.path().join("relaunch.log");

        let mut exiting = Command::new("/bin/sleep").arg("0.15").spawn().unwrap();
        let pid = exiting.id();
        let reaper = std::thread::spawn(move || exiting.wait());
        let started = Instant::now();
        let status = Command::new("/bin/sh")
            .args(["-c", RELAUNCH_SCRIPT, "relaunch"])
            .arg(&app)
            .arg(pid.to_string())
            .arg("")
            .arg(&log)
            .arg("")
            .env("IRIS_DRIVE_UPDATE_SKIP_OPEN", "1")
            .status()
            .unwrap();
        reaper.join().unwrap().unwrap();
        assert!(status.success());
        assert!(started.elapsed() >= Duration::from_millis(100));

        let mut stuck = Command::new("/bin/sleep").arg("30").spawn().unwrap();
        let status = Command::new("/bin/sh")
            .args(["-c", RELAUNCH_SCRIPT, "relaunch"])
            .arg(&app)
            .arg(stuck.id().to_string())
            .arg("")
            .arg(&log)
            .arg("")
            .env("IRIS_DRIVE_UPDATE_SKIP_OPEN", "1")
            .env("IRIS_DRIVE_UPDATE_CLOSE_WAIT_TICKS", "2")
            .status()
            .unwrap();
        stuck.kill().unwrap();
        stuck.wait().unwrap();
        assert!(!status.success());
    }
}
