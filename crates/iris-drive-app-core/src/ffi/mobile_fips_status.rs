#[cfg(any(test, all(not(test), any(target_os = "ios", target_os = "android"))))]
use std::path::Path;
#[cfg(any(test, target_os = "ios", target_os = "android"))]
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(all(not(test), any(target_os = "ios", target_os = "android")))]
use iris_drive_core::fips_status::normalize_fips_status_value;
#[cfg(any(test, all(not(test), any(target_os = "ios", target_os = "android"))))]
use iris_drive_core::{AppConfig, AppKeyAuthorizationState};
#[cfg(any(test, all(not(test), any(target_os = "ios", target_os = "android"))))]
use serde_json::Value;
#[cfg(all(not(test), any(target_os = "ios", target_os = "android")))]
use serde_json::json;

use super::NativeAppRuntime;

#[cfg(any(test, all(not(test), any(target_os = "ios", target_os = "android"))))]
// Connectivity changes are still written immediately. Only volatile counters
// and the freshness timestamp wait for this heartbeat, avoiding needless disk
// writes and UI recomposition while an otherwise idle mobile link is stable.
pub(super) const NATIVE_FIPS_STATUS_STABLE_WRITE_MIN_SECS: u64 = 60;

#[cfg(any(test, target_os = "ios", target_os = "android"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AppKeyLinkTick {
    Due,
    Wake,
    Stop,
}

#[cfg(any(test, target_os = "ios", target_os = "android"))]
pub(super) async fn wait_for_app_key_link_exchange_tick(
    mut tick: std::pin::Pin<&mut tokio::time::Sleep>,
    wake: &mut tokio::sync::watch::Receiver<()>,
    stop: &AtomicBool,
) -> AppKeyLinkTick {
    tokio::select! {
        changed = wake.changed() => {
            if changed.is_err() || stop.load(Ordering::Acquire) {
                AppKeyLinkTick::Stop
            } else {
                tick.as_mut().reset(tokio::time::Instant::now());
                AppKeyLinkTick::Wake
            }
        }
        () = tick.as_mut() => {
            if stop.load(Ordering::Acquire) {
                AppKeyLinkTick::Stop
            } else {
                AppKeyLinkTick::Due
            }
        }
    }
}

#[cfg(all(not(test), any(target_os = "ios", target_os = "android")))]
#[derive(Default)]
pub(super) struct NativeFipsStatusWriteCache {
    stable_value: Option<Value>,
    written_at: u64,
}

#[cfg(all(not(test), any(target_os = "ios", target_os = "android")))]
const NATIVE_PRESENCE_COALESCE_INTERVAL: std::time::Duration =
    std::time::Duration::from_millis(250);

#[cfg(all(not(test), any(target_os = "ios", target_os = "android")))]
pub(super) async fn observe_presence(
    config_dir: &Path,
    sync: &iris_drive_core::FsFipsBlockSync,
    stop: &AtomicBool,
) -> Result<(), String> {
    let mut presence_changes = sync.subscribe_presence_changes();
    let mut write_cache = NativeFipsStatusWriteCache::default();
    while !stop.load(Ordering::Acquire) {
        if let Err(error) =
            super::write_native_fips_status_cached(config_dir, sync, None, &mut write_cache).await
        {
            tracing::warn!(%error, "writing native FIPS presence status failed");
        }
        let last_refresh = tokio::time::Instant::now();
        // Browser peers use authenticated route feedback and never open the native
        // control channel. Read local measurements without sending network probes.
        let interval = if sync.authorized_peer_ids().is_empty() {
            std::time::Duration::from_millis(super::APP_KEY_LINK_EXCHANGE_IDLE_TICK_MILLIS)
        } else {
            std::time::Duration::from_secs(15)
        };
        tokio::select! {
            event = presence_changes.changed() => {
                event.map_err(|_| "native FIPS presence channel closed".to_owned())?;
                if let Some(remaining) =
                    NATIVE_PRESENCE_COALESCE_INTERVAL.checked_sub(last_refresh.elapsed())
                {
                    tokio::time::sleep(remaining).await;
                    let _ = presence_changes.borrow_and_update();
                }
            }
            () = tokio::time::sleep(interval) => {}
        }
    }
    Ok(())
}

impl NativeAppRuntime {
    #[allow(clippy::unused_self)]
    pub(super) fn reconcile_app_key_link_exchange(&mut self, wake: bool) {
        #[cfg(not(any(test, target_os = "ios", target_os = "android")))]
        let _ = wake;
        #[cfg(any(test, target_os = "ios", target_os = "android"))]
        if wake {
            self.app_key_link_exchange_wake.send_replace(());
        }
        #[cfg(all(not(test), any(target_os = "ios", target_os = "android")))]
        {
            let Ok(config) = self.load_config() else {
                self.stop_app_key_link_exchange();
                return;
            };
            if !native_app_key_link_exchange_should_run(&config) {
                self.stop_app_key_link_exchange();
                write_native_fips_paused(Path::new(&self.data_dir));
                return;
            }
            self.app_key_link_exchange_stop
                .store(false, std::sync::atomic::Ordering::Release);
            if self
                .app_key_link_exchange_running
                .swap(true, std::sync::atomic::Ordering::AcqRel)
            {
                return;
            }
            if self
                .app_key_link_exchange_thread
                .as_ref()
                .is_some_and(std::thread::JoinHandle::is_finished)
                && let Some(handle) = self.app_key_link_exchange_thread.take()
            {
                let _ = handle.join();
            }

            let data_dir = self.data_dir.clone();
            let running = self.app_key_link_exchange_running.clone();
            let stop = self.app_key_link_exchange_stop.clone();
            let wake = self.app_key_link_exchange_wake.subscribe();
            let config_mutation = self.config_mutation.clone();
            self.app_key_link_exchange_thread = Some(std::thread::spawn(move || {
                if let Err(error) =
                    super::run_app_key_link_exchange(&data_dir, stop, wake, config_mutation)
                {
                    tracing::warn!(error = %error, "native app-key-link FIPS exchange stopped");
                }
                running.store(false, std::sync::atomic::Ordering::Release);
            }));
        }
    }

    #[allow(clippy::unused_self)]
    pub(super) fn stop_app_key_link_exchange(&mut self) {
        #[cfg(all(not(test), any(target_os = "ios", target_os = "android")))]
        {
            self.app_key_link_exchange_stop
                .store(true, std::sync::atomic::Ordering::Release);
            self.app_key_link_exchange_wake.send_replace(());
        }
    }
}

#[cfg(any(test, all(not(test), any(target_os = "ios", target_os = "android"))))]
pub(super) fn native_app_key_link_exchange_should_run(config: &AppConfig) -> bool {
    let Some(profile) = config.profile.as_ref() else {
        return false;
    };
    match profile.authorization_state {
        AppKeyAuthorizationState::Authorized | AppKeyAuthorizationState::AwaitingApproval => true,
        AppKeyAuthorizationState::Revoked => false,
    }
}

#[cfg(all(not(test), any(target_os = "ios", target_os = "android")))]
pub(super) fn write_native_fips_error(config_dir: &Path, error: &str) {
    let raw = json!({
        "running": false,
        "updated_at": super::unix_now_seconds(),
        "online_devices": [],
        "online_peers": [],
        "direct_devices": [],
        "direct_peers": [],
        "connected_peers": [],
        "mesh_devices": [],
        "mesh_peers": [],
        "peer_statuses": [],
        "error": error,
    });
    let value = normalize_fips_status_value(
        Some(&raw),
        false,
        false,
        Value::String(error.to_owned()),
        &[],
    );
    if let Err(write_error) = write_native_fips_status_value(config_dir, &value) {
        tracing::warn!(error = %write_error, "writing native FIPS error failed");
    }
}

#[cfg(all(not(test), any(target_os = "ios", target_os = "android")))]
pub(super) fn write_native_fips_paused(config_dir: &Path) {
    let raw = json!({
        "running": false,
        "updated_at": super::unix_now_seconds(),
        "online_devices": [],
        "online_peers": [],
        "direct_devices": [],
        "direct_peers": [],
        "connected_peers": [],
        "mesh_devices": [],
        "mesh_peers": [],
        "peer_statuses": [],
        "error": Value::Null,
    });
    let value = normalize_fips_status_value(Some(&raw), false, false, Value::Null, &[]);
    if let Err(error) = write_native_fips_status_value(config_dir, &value) {
        tracing::warn!(error = %error, "writing native FIPS paused status failed");
    }
}

#[cfg(all(not(test), any(target_os = "ios", target_os = "android")))]
pub(super) fn write_native_fips_status_value_cached(
    config_dir: &Path,
    value: &serde_json::Value,
    cache: &mut NativeFipsStatusWriteCache,
) -> Result<(), String> {
    let now = super::unix_now_seconds();
    let stable = native_fips_status_stable_value(value);
    if cache.stable_value.as_ref() == Some(&stable)
        && cache.written_at > 0
        && now.saturating_sub(cache.written_at) < NATIVE_FIPS_STATUS_STABLE_WRITE_MIN_SECS
    {
        return Ok(());
    }
    let path = super::native_fips_status_path(config_dir);
    let data =
        serde_json::to_vec(value).map_err(|error| format!("encoding FIPS status: {error}"))?;
    std::fs::write(&path, data).map_err(|error| format!("writing {}: {error}", path.display()))?;
    cache.stable_value = Some(stable);
    cache.written_at = now;
    Ok(())
}

#[cfg(any(test, all(not(test), any(target_os = "ios", target_os = "android"))))]
pub(super) fn write_native_fips_status_value(
    config_dir: &Path,
    value: &serde_json::Value,
) -> Result<(), String> {
    let path = super::native_fips_status_path(config_dir);
    if !native_fips_status_write_is_due(&path, value, super::unix_now_seconds()) {
        return Ok(());
    }
    let data =
        serde_json::to_vec(value).map_err(|error| format!("encoding FIPS status: {error}"))?;
    std::fs::write(&path, data).map_err(|error| format!("writing {}: {error}", path.display()))
}

#[cfg(any(test, all(not(test), any(target_os = "ios", target_os = "android"))))]
pub(super) fn native_fips_status_write_is_due(path: &Path, value: &Value, now: u64) -> bool {
    let Ok(existing_data) = std::fs::read(path) else {
        return true;
    };
    let Ok(existing_value) = serde_json::from_slice::<Value>(&existing_data) else {
        return true;
    };
    if existing_value == *value {
        return false;
    }
    if native_fips_status_stable_value(&existing_value) != native_fips_status_stable_value(value) {
        return true;
    }
    let existing_updated_at = existing_value
        .get("updated_at")
        .and_then(Value::as_u64)
        .unwrap_or_default();
    existing_updated_at == 0
        || now.saturating_sub(existing_updated_at) >= NATIVE_FIPS_STATUS_STABLE_WRITE_MIN_SECS
}

#[cfg(any(test, all(not(test), any(target_os = "ios", target_os = "android"))))]
fn native_fips_status_stable_value(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(key, _)| !native_fips_status_volatile_key(key))
                .map(|(key, value)| (key.clone(), native_fips_status_stable_value(value)))
                .collect(),
        ),
        Value::Array(values) => {
            Value::Array(values.iter().map(native_fips_status_stable_value).collect())
        }
        value => value.clone(),
    }
}

#[cfg(any(test, all(not(test), any(target_os = "ios", target_os = "android"))))]
fn native_fips_status_volatile_key(key: &str) -> bool {
    matches!(
        key,
        "bytes_recv"
            | "bytes_sent"
            | "connection_label"
            | "packets_recv"
            | "packets_sent"
            | "srtt_ms"
            | "updated_at"
    )
}
