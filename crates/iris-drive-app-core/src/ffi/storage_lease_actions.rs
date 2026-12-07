//! Paid fixed-term storage lease and independent cold restore actions shared
//! across Iris Drive native shells and the web control panel.

use std::path::Path;

use iris_drive_core::backup_ops::restore_from_blossom_target;
use iris_drive_core::storage_lease::{
    DrivePurchaseStatus, fetch_and_cache_terms, load_lease_overview, purchase_lease,
    refresh_grants, renew_lease,
};

use super::backup_actions::block_on_backup_operation;
use super::{NativeAppRuntime, label_option};
use crate::state::{UiStorageGrant, UiStorageLeasePlan, UiStorageLeases, UiStoragePurchase};

impl NativeAppRuntime {
    pub(super) fn refresh_storage_lease_terms(&mut self, server: &str) {
        let data_dir = self.data_dir.clone();
        let server = server.to_owned();
        if let Err(error) = block_on_backup_operation(async move {
            fetch_and_cache_terms(Path::new(&data_dir), &server).await
        }) {
            self.state.error = format!("loading storage lease plans: {error:#}");
        }
    }

    pub(super) fn purchase_storage_lease(
        &mut self,
        server: &str,
        plan_id: &str,
        mint_url: &str,
        max_fee_sat: u64,
    ) {
        let data_dir = self.data_dir.clone();
        let server = server.to_owned();
        let plan_id = plan_id.to_owned();
        let mint = label_option(mint_url);
        let max_fee_sat = max_fee_sat.max(1);
        if let Err(error) = block_on_backup_operation(async move {
            purchase_lease(
                Path::new(&data_dir),
                &server,
                &plan_id,
                mint.as_deref(),
                max_fee_sat,
                None,
            )
            .await
        }) {
            self.state.error = format!("purchasing storage lease: {error:#}");
        }
    }

    pub(super) fn renew_storage_lease(
        &mut self,
        server: &str,
        grant_id: &str,
        plan_id: &str,
        mint_url: &str,
        max_fee_sat: u64,
    ) {
        let data_dir = self.data_dir.clone();
        let server = server.to_owned();
        let grant_id = grant_id.to_owned();
        let plan_id = plan_id.to_owned();
        let mint = label_option(mint_url);
        let max_fee_sat = max_fee_sat.max(1);
        if let Err(error) = block_on_backup_operation(async move {
            renew_lease(
                Path::new(&data_dir),
                &server,
                &grant_id,
                &plan_id,
                mint.as_deref(),
                max_fee_sat,
                None,
            )
            .await
        }) {
            self.state.error = format!("renewing storage lease: {error:#}");
        }
    }

    pub(super) fn refresh_storage_leases(&mut self, server: &str) {
        let data_dir = self.data_dir.clone();
        let server = server.to_owned();
        if let Err(error) =
            block_on_backup_operation(
                async move { refresh_grants(Path::new(&data_dir), &server).await },
            )
        {
            self.state.error = format!("refreshing storage grants: {error:#}");
        }
    }

    pub(super) fn restore_backup_target(
        &mut self,
        server: &str,
        root_cid: &str,
        destination_path: &str,
    ) {
        let data_dir = self.data_dir.clone();
        let server = server.to_owned();
        let root_cid = root_cid.to_owned();
        let dest = destination_path.to_owned();
        match block_on_backup_operation(async move {
            restore_from_blossom_target(Path::new(&data_dir), &server, &root_cid, Path::new(&dest))
                .await
        }) {
            Ok(report) => {
                self.state.ui.storage_leases.last_restore_summary = format!(
                    "Restored {} file(s) ({} bytes) into {}",
                    report.files_restored, report.bytes_restored, report.destination_path
                );
            }
            Err(error) => {
                self.state.error = format!("restoring backup: {error:#}");
            }
        }
    }
}

#[cfg_attr(
    all(not(test), any(target_os = "ios", target_os = "android")),
    allow(dead_code)
)]
pub(super) fn storage_leases_ui(
    config_dir: &Path,
    previous_restore_summary: &str,
) -> UiStorageLeases {
    match load_lease_overview(config_dir) {
        Ok(overview) => {
            let mut plans = Vec::new();
            for (server_url, terms) in overview.terms_by_server {
                for plan in terms.plans {
                    plans.push(UiStorageLeasePlan {
                        server_url: server_url.clone(),
                        provider_id: terms.provider_id.clone(),
                        plan_id: plan.plan_id,
                        label: plan.label,
                        bucket: plan.bucket,
                        quota_bytes: plan.quota_bytes,
                        term_secs: plan.term_secs,
                        grace_secs: plan.restore_terms.grace_secs,
                        price_sat: plan.price_sat,
                        available_bytes: plan.available_bytes,
                        accepted_mints: terms.accepted_mints.clone(),
                    });
                }
            }
            let mut grants = Vec::new();
            for (server_url, server_grants) in overview.grants_by_server {
                for grant in server_grants {
                    grants.push(UiStorageGrant {
                        server_url: server_url.clone(),
                        grant_id: grant.grant_id,
                        bucket: grant.bucket,
                        state: grant.state,
                        quota_bytes: grant.quota_bytes,
                        used_bytes: grant.used_bytes,
                        expires_at: grant.expires_at.unwrap_or(0),
                        grace_until: grant.grace_until.unwrap_or(0),
                        grace_secs: grant.restore_terms.grace_secs,
                    });
                }
            }
            let purchases = overview
                .purchases
                .into_iter()
                .map(|rec| UiStoragePurchase {
                    purchase_id: rec.purchase_id,
                    server_url: rec.server_url,
                    plan_id: rec.plan_id,
                    grant_id: rec.grant_id.unwrap_or_default(),
                    status: match rec.status {
                        DrivePurchaseStatus::PendingSend => "pending_send",
                        DrivePurchaseStatus::TokenPrepared => "token_prepared",
                        DrivePurchaseStatus::Activated => "activated",
                        DrivePurchaseStatus::Failed => "failed",
                    }
                    .to_owned(),
                    price_sat: rec.price_sat,
                    send_fee_sat: rec.send_fee_sat,
                    quota_bytes: rec.quota_bytes.unwrap_or(0),
                    expires_at: rec.expires_at.unwrap_or(0),
                    error: rec.last_error.unwrap_or_default(),
                })
                .collect();
            UiStorageLeases {
                plans,
                grants,
                purchases,
                last_restore_summary: previous_restore_summary.to_owned(),
                error: String::new(),
            }
        }
        Err(error) => UiStorageLeases {
            last_restore_summary: previous_restore_summary.to_owned(),
            error: format!("loading storage leases: {error:#}"),
            ..UiStorageLeases::default()
        },
    }
}

#[cfg(test)]
mod tests {
    use crate::{FfiApp, NativeAppAction};

    #[test]
    fn storage_lease_ui_defaults_cleanly_and_handles_terms_action_error() {
        let dir = tempfile::tempdir().unwrap();
        let app = FfiApp::new(dir.path().display().to_string(), "test".to_owned());
        let created = app.dispatch(NativeAppAction::CreateProfile {
            app_key_label: "Lease UI test".to_owned(),
        });
        assert!(created.error.is_empty(), "{}", created.error);
        assert_eq!(created.ui.storage_leases.plans.len(), 0);
        assert_eq!(created.ui.storage_leases.grants.len(), 0);
        assert_eq!(created.ui.storage_leases.purchases.len(), 0);

        let failed = app.dispatch(NativeAppAction::RefreshStorageLeaseTerms {
            server: "http://127.0.0.1:1".to_owned(),
        });
        assert!(
            failed.error.contains("loading storage lease plans"),
            "unexpected error: {}",
            failed.error
        );
    }
}
