use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iris_drive_core::daemon_liveness::{daemon_liveness, process_is_running};
use iris_drive_core::gateway_p2p::GatewayP2pConfig;
use iris_drive_core::paths::{config_path_in, key_path_in};
use iris_drive_core::{AppConfig, AppKeyAuthorizationState};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DaemonDesiredState {
    Stop,
    Run {
        fingerprint: String,
        enable_gateway: bool,
    },
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct DaemonRuntimeStatus {
    pub running: bool,
    pub pid: Option<u32>,
    pub managed: bool,
    pub last_error: Option<String>,
}

#[derive(Debug)]
struct SupervisorInner {
    child: Option<Child>,
    active_fingerprint: Option<String>,
    last_error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DaemonSupervisor {
    data_dir: PathBuf,
    idrive_bin: Option<PathBuf>,
    inner: Arc<Mutex<SupervisorInner>>,
}

impl DaemonSupervisor {
    #[must_use]
    pub fn new(data_dir: PathBuf, idrive_bin: Option<PathBuf>) -> Self {
        Self {
            data_dir,
            idrive_bin,
            inner: Arc::new(Mutex::new(SupervisorInner {
                child: None,
                active_fingerprint: None,
                last_error: None,
            })),
        }
    }

    #[must_use]
    pub fn status(&self) -> DaemonRuntimeStatus {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        reap_child_if_exited(&mut inner);
        if let Some(child) = inner.child.as_ref() {
            return DaemonRuntimeStatus {
                running: true,
                pid: Some(child.id()),
                managed: true,
                last_error: inner.last_error.clone(),
            };
        }
        let external = daemon_liveness(&self.data_dir);
        DaemonRuntimeStatus {
            running: external.running,
            pid: external.pid,
            managed: self.idrive_bin.is_some(),
            last_error: inner.last_error.clone(),
        }
    }

    pub fn reconcile(&self, force_restart: bool) -> DaemonRuntimeStatus {
        let desired = desired_daemon_state(&self.data_dir);
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        reap_child_if_exited(&mut inner);

        let Some(idrive_bin) = self.idrive_bin.as_ref() else {
            let external = daemon_liveness(&self.data_dir);
            return DaemonRuntimeStatus {
                running: external.running,
                pid: external.pid,
                managed: false,
                last_error: inner.last_error.clone(),
            };
        };

        match desired {
            DaemonDesiredState::Stop => {
                stop_managed_child(&mut inner);
                inner.active_fingerprint = None;
                inner.last_error = None;
            }
            DaemonDesiredState::Run {
                fingerprint,
                enable_gateway,
            } => {
                let needs_restart = force_restart
                    || inner
                        .active_fingerprint
                        .as_deref()
                        .is_some_and(|active| active != fingerprint);
                if needs_restart {
                    stop_managed_child(&mut inner);
                }
                if inner.child.is_none() {
                    let external = daemon_liveness(&self.data_dir);
                    if external.running && !needs_restart {
                        inner.active_fingerprint = Some(fingerprint);
                        return DaemonRuntimeStatus {
                            running: true,
                            pid: external.pid,
                            managed: true,
                            last_error: inner.last_error.clone(),
                        };
                    }
                    match spawn_idrive_daemon(idrive_bin, &self.data_dir, enable_gateway) {
                        Ok(child) => {
                            tracing::info!(
                                pid = child.id(),
                                config_dir = %self.data_dir.display(),
                                "started supervised idrive daemon"
                            );
                            inner.child = Some(child);
                            inner.active_fingerprint = Some(fingerprint);
                            inner.last_error = None;
                        }
                        Err(error) => {
                            let message = format!("failed to start idrive daemon: {error}");
                            tracing::warn!("{message}");
                            inner.last_error = Some(message);
                        }
                    }
                }
            }
        }

        if let Some(child) = inner.child.as_ref() {
            DaemonRuntimeStatus {
                running: true,
                pid: Some(child.id()),
                managed: true,
                last_error: inner.last_error.clone(),
            }
        } else {
            let external = daemon_liveness(&self.data_dir);
            DaemonRuntimeStatus {
                running: external.running,
                pid: external.pid,
                managed: true,
                last_error: inner.last_error.clone(),
            }
        }
    }

    pub fn shutdown(&self) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        stop_managed_child(&mut inner);
        inner.active_fingerprint = None;
    }
}

#[must_use]
pub fn desired_daemon_state(data_dir: &Path) -> DaemonDesiredState {
    if !key_path_in(data_dir).is_file() {
        return DaemonDesiredState::Stop;
    }
    let Ok(config) = AppConfig::load_or_default(config_path_in(data_dir)) else {
        return DaemonDesiredState::Stop;
    };
    let Some(profile) = config.profile.as_ref() else {
        return DaemonDesiredState::Stop;
    };
    if !config.sync_enabled || profile.authorization_state == AppKeyAuthorizationState::Revoked {
        return DaemonDesiredState::Stop;
    }
    let gateway_p2p = GatewayP2pConfig::load(data_dir).unwrap_or_default();
    let enable_gateway =
        gateway_p2p.paid_cache.enabled || gateway_p2p.paid_retrieval.is_some();
    let fingerprint = format!(
        "{}|{}|{}|{}|{}|{}|{}",
        profile.profile_id,
        profile.app_key_pubkey,
        config.relays.join(","),
        config.blossom_servers.join(","),
        config.backup_targets.len(),
        u8::from(enable_gateway),
        gateway_p2p.paid_cache.fingerprint(),
    );
    DaemonDesiredState::Run {
        fingerprint,
        enable_gateway,
    }
}

fn spawn_idrive_daemon(
    idrive_bin: &Path,
    data_dir: &Path,
    enable_gateway: bool,
) -> std::io::Result<Child> {
    let mut cmd = Command::new(idrive_bin);
    cmd.arg("--config-dir")
        .arg(data_dir)
        .arg("daemon")
        .arg("--service");
    if !enable_gateway {
        cmd.arg("--no-gateway");
    }
    cmd.env("IRIS_DRIVE_PARENT_PID", std::process::id().to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()
}

fn reap_child_if_exited(inner: &mut SupervisorInner) {
    let Some(child) = inner.child.as_mut() else {
        return;
    };
    match child.try_wait() {
        Ok(None) => {}
        Ok(Some(status)) => {
            if !status.success() {
                inner.last_error = Some(format!("idrive daemon exited with {status}"));
            }
            inner.child = None;
        }
        Err(error) => {
            inner.last_error = Some(format!("checking idrive daemon status: {error}"));
            inner.child = None;
        }
    }
}

fn stop_managed_child(inner: &mut SupervisorInner) {
    let Some(mut child) = inner.child.take() else {
        return;
    };
    let pid = child.id();
    #[cfg(unix)]
    {
        if process_is_running(pid) {
            let _ = Command::new("/bin/kill")
                .arg("-TERM")
                .arg(pid.to_string())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => break,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[must_use]
pub fn resolve_idrive_cli_path(explicit: Option<PathBuf>) -> PathBuf {
    if let Some(path) = explicit {
        return path;
    }
    if let Ok(path) = std::env::var("IDRIVE_CLI_PATH")
        && !path.trim().is_empty()
    {
        return PathBuf::from(path);
    }
    if let Ok(exe) = std::env::current_exe() {
        let sibling = exe.with_file_name(if cfg!(windows) {
            "idrive.exe"
        } else {
            "idrive"
        });
        if sibling.is_file() {
            return sibling;
        }
    }
    PathBuf::from("idrive")
}

#[cfg(test)]
mod tests {
    use super::*;
    use iris_drive_app_core::{FfiApp, NativeAppAction};
    use iris_drive_core::gateway_p2p::update_gateway_p2p_config;

    #[test]
    fn desired_daemon_state_enables_gateway_only_when_paid_cache_opt_in() {
        let dir = tempfile::tempdir().unwrap();
        let app = FfiApp::new(dir.path().display().to_string(), "Umbrel".to_owned());
        let created = app.dispatch(NativeAppAction::CreateProfile {
            app_key_label: "Umbrel".to_owned(),
        });
        assert!(created.error.is_empty(), "{}", created.error);

        let default_state = desired_daemon_state(dir.path());
        let DaemonDesiredState::Run {
            fingerprint: fp_off,
            enable_gateway: gw_off,
        } = default_state
        else {
            panic!("expected Run state");
        };
        assert!(!gw_off, "embedded gateway stays off on Umbrel by default");

        update_gateway_p2p_config(dir.path(), |gw| {
            gw.paid_cache.enabled = true;
            gw.paid_cache.max_disk_gb = 30;
            gw.paid_cache.cashu_mints = vec!["https://mint.minibits.cash/Bitcoin".to_owned()];
            Ok(())
        })
        .unwrap();

        let enabled_state = desired_daemon_state(dir.path());
        let DaemonDesiredState::Run {
            fingerprint: fp_on,
            enable_gateway: gw_on,
        } = enabled_state
        else {
            panic!("expected Run state");
        };
        assert!(gw_on, "enabling paid cache turns on embedded gateway");
        assert_ne!(
            fp_off, fp_on,
            "fingerprint must change so supervisor restarts daemon"
        );
    }
}
