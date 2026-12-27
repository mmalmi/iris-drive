use super::{FfiApp, NativeAppRuntime, ProviderSummaryMode};
use crate::NativeAppAction;
use crate::native_provider::{
    native_sync_status_label, provider_list, run_native_sync_once,
    run_native_sync_pending_device_approval_acks,
};
use crate::state::NativeAppState;

impl FfiApp {
    /// Provider scans and network sync can wait on peers. Keep those waits out
    /// of the shared state lock used by a new screen and explicit approvals.
    pub(super) fn dispatch_concurrent_work(&self, action: &NativeAppAction) -> NativeAppState {
        let work = self.with_runtime(|runtime| runtime.background_work.clone());
        let _work = work
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let sync = matches!(
            action,
            NativeAppAction::StartSync | NativeAppAction::RestartSync
        );
        let prepared = self.with_runtime(|runtime| {
            runtime.state_revision = runtime.state_revision.wrapping_add(1);
            let mut kept_error = false;
            if sync {
                runtime.state.error.clear();
                runtime.dispatch(NativeAppAction::RefreshProfile);
                if !runtime.persist_sync_intent(true) {
                    return None;
                }
                runtime.set_sync_running(true);
                runtime.reconcile_app_key_link_exchange(true);
            } else {
                kept_error = runtime.clear_error_before(action);
            }
            let data_dir = runtime.data_dir.clone();
            Some((data_dir, runtime.state_revision, kept_error))
        });
        let Some((data_dir, revision, kept_error)) = prepared else {
            return self.state();
        };

        let ack_sync = matches!(action, NativeAppAction::SyncApprovalAcks);
        let sync_result = sync.then(|| run_native_sync_once(&data_dir));
        let ack_result = ack_sync.then(|| run_native_sync_pending_device_approval_acks(&data_dir));
        let provider = provider_list(&data_dir, true);

        self.with_runtime(|runtime| {
            // Approval, logout, pause, or a later action wins over this work.
            // Its disk changes are picked up by the next ordinary refresh.
            if runtime.state_revision != revision {
                return runtime.state();
            }
            if let Some(result) = sync_result {
                runtime.apply_sync_result(&result);
            }
            if let Some(result) = ack_result {
                runtime.apply_approval_ack_result(result);
            }
            runtime.reload_from_disk_preserving_error(ProviderSummaryMode::Skip);
            runtime.clear_error_after_setup(kept_error);
            if let Ok(value) = provider {
                runtime.apply_provider_summary(&value);
            }
            runtime.reconcile_app_key_link_exchange(sync || ack_sync);
            runtime.start_browser_gateway_if_needed();
            runtime.state()
        })
    }
}

impl NativeAppRuntime {
    /// Forget the last error before a new action. The apps also refresh
    /// themselves every few seconds; until setup is done, that must not wipe
    /// the reason why the last step failed. Returns whether it was kept.
    pub(super) fn clear_error_before(&mut self, action: &NativeAppAction) -> bool {
        let refresh = matches!(
            action,
            NativeAppAction::Refresh | NativeAppAction::RefreshProfile
        );
        let keep = refresh && !self.state.ui.setup_complete;
        if !keep {
            self.state.error.clear();
        }
        keep
    }

    /// A refresh found that setup is done, for example because another device
    /// approved this one: the failed step no longer matters.
    pub(super) fn clear_error_after_setup(&mut self, kept_error: bool) {
        if kept_error && self.state.ui.setup_complete {
            self.state.error.clear();
        }
    }

    pub(super) fn apply_sync_result(
        &mut self,
        result: &anyhow::Result<iris_drive_core::NetworkSyncReport>,
    ) {
        match result {
            Ok(report) => {
                native_sync_status_label(report).clone_into(&mut self.state.ui.sync.status);
            }
            Err(error) => {
                "sync error".clone_into(&mut self.state.ui.sync.status);
                self.state.error = format!("syncing drive: {error:#}");
            }
        }
        self.refresh_sync_status_label();
    }
}
