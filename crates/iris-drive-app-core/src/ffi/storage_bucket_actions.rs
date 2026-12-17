//! Local storage bucket configuration actions and UI view builders shared
//! across Iris Drive native shells and the web control panel.

use std::path::Path;

use iris_drive_core::paid_cache::{
    PaidCacheConfig, paid_cache_overview, save_paid_cache_config,
};
use iris_drive_core::storage_buckets::{
    CustomStorageBucket, StorageBucketRole, StorageReadScope, remove_custom_bucket,
    set_cache_bucket_size, storage_buckets_overview, upsert_custom_bucket,
};

use super::NativeAppRuntime;
use crate::actions::NativeAppAction;
use crate::state::{UiPaidCacheStatus, UiStorageBucket, UiStorageBuckets};

impl NativeAppRuntime {
    pub(super) fn handle_storage_action(&mut self, action: NativeAppAction) {
        match action {
            NativeAppAction::RefreshStorageLeaseTerms { server } => {
                self.refresh_storage_lease_terms(&server);
            }
            NativeAppAction::PurchaseStorageLease {
                server,
                plan_id,
                mint_url,
                max_fee_sat,
            } => {
                self.purchase_storage_lease(&server, &plan_id, &mint_url, max_fee_sat);
            }
            NativeAppAction::RenewStorageLease {
                server,
                grant_id,
                plan_id,
                mint_url,
                max_fee_sat,
            } => {
                self.renew_storage_lease(&server, &grant_id, &plan_id, &mint_url, max_fee_sat);
            }
            NativeAppAction::RefreshStorageLeases { server } => {
                self.refresh_storage_leases(&server);
            }
            NativeAppAction::RestoreBackupTarget {
                server,
                root_cid,
                destination_path,
            } => {
                self.restore_backup_target(&server, &root_cid, &destination_path);
            }
            NativeAppAction::SetCacheBucketSize { max_bytes } => {
                if let Err(error) = set_cache_bucket_size(Path::new(&self.data_dir), max_bytes) {
                    self.state.error = format!("updating cache bucket limit: {error:#}");
                }
            }
            NativeAppAction::UpsertStorageBucket {
                name,
                role,
                max_bytes,
                read_scope,
                store_id,
            } => {
                let result = StorageBucketRole::parse(&role).and_then(|parsed_role| {
                    StorageReadScope::parse(&read_scope).and_then(|parsed_scope| {
                        upsert_custom_bucket(
                            Path::new(&self.data_dir),
                            &CustomStorageBucket {
                                name,
                                role: parsed_role,
                                max_bytes,
                                read_scope: parsed_scope,
                                store_id,
                            },
                        )
                    })
                });
                if let Err(error) = result {
                    self.state.error = format!("saving storage bucket: {error:#}");
                }
            }
            NativeAppAction::RemoveStorageBucket { name } => {
                if let Err(error) = remove_custom_bucket(Path::new(&self.data_dir), &name) {
                    self.state.error = format!("removing storage bucket: {error:#}");
                }
            }
            NativeAppAction::SetPaidCacheConfig {
                enabled,
                max_disk_gb,
                ciphertext_only,
                forward,
                paying_only,
                cashu_mints,
                tariff_msat_per_mb,
                peer_credit_sell_sat,
            } => {
                let next = PaidCacheConfig {
                    enabled,
                    max_disk_gb,
                    ciphertext_only,
                    forward,
                    paying_only,
                    cashu_mints,
                    tariff_msat_per_mb,
                    peer_credit_sell_sat: (peer_credit_sell_sat > 0)
                        .then_some(peer_credit_sell_sat),
                };
                if let Err(error) = save_paid_cache_config(Path::new(&self.data_dir), next) {
                    self.state.error = format!("updating paid cache settings: {error:#}");
                }
            }
            _ => {}
        }
    }
}

#[cfg_attr(
    all(not(test), any(target_os = "ios", target_os = "android")),
    allow(dead_code)
)]
pub(super) fn storage_buckets_ui(config_dir: &Path, visible_drive_bytes: u64) -> UiStorageBuckets {
    match storage_buckets_overview(config_dir, visible_drive_bytes) {
        Ok(overview) => UiStorageBuckets {
            cache_max_bytes: overview.cache_max_bytes,
            total_logical_bytes: overview.total_logical_bytes,
            total_physical_bytes: overview.total_physical_bytes,
            dedup_saved_bytes: overview.dedup_saved_bytes,
            buckets: overview
                .buckets
                .into_iter()
                .map(|bucket| UiStorageBucket {
                    name: bucket.name,
                    label: bucket.label,
                    role: bucket.role.as_str().to_owned(),
                    read_scope: bucket.read_scope.as_str().to_owned(),
                    store_id: bucket.store_id,
                    max_bytes: bucket.max_bytes,
                    logical_bytes: bucket.logical_bytes,
                    physical_bytes: bucket.physical_bytes,
                    builtin: bucket.builtin,
                    editable: bucket.editable,
                    detail: bucket.detail,
                })
                .collect(),
            error: String::new(),
        },
        Err(error) => UiStorageBuckets {
            error: format!("loading storage buckets: {error:#}"),
            ..UiStorageBuckets::default()
        },
    }
}

#[cfg_attr(
    all(not(test), any(target_os = "ios", target_os = "android")),
    allow(dead_code)
)]
pub(super) fn paid_cache_ui(config_dir: &Path) -> UiPaidCacheStatus {
    match paid_cache_overview(config_dir) {
        Ok(overview) => UiPaidCacheStatus {
            enabled: overview.config.enabled,
            active: overview.active,
            max_disk_gb: overview.config.max_disk_gb,
            ciphertext_only: overview.config.ciphertext_only,
            forward: overview.config.forward,
            paying_only: overview.config.paying_only,
            cashu_mints: overview.config.cashu_mints,
            tariff_msat_per_mb: overview.config.tariff_msat_per_mb,
            peer_credit_sell_sat: overview.config.peer_credit_sell_sat.unwrap_or(0),
            cashu_helper_available: overview.cashu_helper_available,
            cached_hashes: overview.stats.cached_hashes,
            cached_bytes: overview.stats.cached_bytes,
            paid_hits: overview.stats.paid_hits,
            earned_msat: overview.stats.earned_msat,
            warning: overview.warning.unwrap_or_default(),
            error: String::new(),
        },
        Err(error) => UiPaidCacheStatus {
            error: format!("loading paid cache settings: {error:#}"),
            ..UiPaidCacheStatus::default()
        },
    }
}

#[cfg(test)]
mod tests {
    use crate::{FfiApp, NativeAppAction};
    use iris_drive_core::paths::config_path_in;

    #[test]
    fn storage_bucket_actions_persist_and_preserve_main_config() {
        let dir = tempfile::tempdir().unwrap();
        let app = FfiApp::new(dir.path().display().to_string(), "test".to_owned());
        let created = app.dispatch(NativeAppAction::CreateProfile {
            app_key_label: "Bucket test".to_owned(),
        });
        assert!(created.error.is_empty(), "{}", created.error);
        assert_eq!(created.ui.storage_buckets.buckets.len(), 3);
        let main_config = std::fs::read(config_path_in(dir.path())).unwrap();

        let resized = app.dispatch(NativeAppAction::SetCacheBucketSize {
            max_bytes: 4_000_000_000,
        });
        assert!(resized.error.is_empty(), "{}", resized.error);
        assert_eq!(resized.ui.storage_buckets.cache_max_bytes, 4_000_000_000);

        let added = app.dispatch(NativeAppAction::UpsertStorageBucket {
            name: "backups-archive".to_owned(),
            role: "hosted".to_owned(),
            max_bytes: 15_000_000_000,
            read_scope: "allowed".to_owned(),
            store_id: "default".to_owned(),
        });
        assert!(added.error.is_empty(), "{}", added.error);
        assert_eq!(added.ui.storage_buckets.buckets.len(), 4);
        assert!(
            added
                .ui
                .storage_buckets
                .buckets
                .iter()
                .any(|b| b.name == "backups-archive" && b.max_bytes == 15_000_000_000)
        );
        assert_eq!(
            std::fs::read(config_path_in(dir.path())).unwrap(),
            main_config,
            "storage bucket edits must not alter existing config.toml schema"
        );

        let rejected = app.dispatch(NativeAppAction::RemoveStorageBucket {
            name: "cache".to_owned(),
        });
        assert_ne!(rejected.error, "");

        let removed = app.dispatch(NativeAppAction::RemoveStorageBucket {
            name: "backups-archive".to_owned(),
        });
        assert!(removed.error.is_empty(), "{}", removed.error);
        assert_eq!(removed.ui.storage_buckets.buckets.len(), 3);
    }

    #[test]
    fn paid_cache_action_persists_settings_and_validates_mints() {
        let dir = tempfile::tempdir().unwrap();
        let app = FfiApp::new(dir.path().display().to_string(), "test".to_owned());
        let created = app.dispatch(NativeAppAction::CreateProfile {
            app_key_label: "Paid cache test".to_owned(),
        });
        assert!(created.error.is_empty(), "{}", created.error);
        assert!(!created.ui.paid_cache.enabled);
        assert!(created.ui.paid_cache.ciphertext_only);

        let updated = app.dispatch(NativeAppAction::SetPaidCacheConfig {
            enabled: true,
            max_disk_gb: 40,
            ciphertext_only: true,
            forward: true,
            paying_only: false,
            cashu_mints: vec!["https://mint.minibits.cash/Bitcoin".to_owned()],
            tariff_msat_per_mb: 150,
            peer_credit_sell_sat: 1,
        });
        assert!(updated.error.is_empty(), "{}", updated.error);
        assert!(updated.ui.paid_cache.enabled);
        assert_eq!(updated.ui.paid_cache.max_disk_gb, 40);
        assert!(updated.ui.paid_cache.ciphertext_only);
        assert_eq!(
            updated.ui.paid_cache.cashu_mints,
            vec!["https://mint.minibits.cash/Bitcoin".to_owned()]
        );
        assert_eq!(updated.ui.paid_cache.tariff_msat_per_mb, 150);
        assert_eq!(updated.ui.paid_cache.peer_credit_sell_sat, 1);

        let invalid = app.dispatch(NativeAppAction::SetPaidCacheConfig {
            enabled: true,
            max_disk_gb: 10,
            ciphertext_only: true,
            forward: true,
            paying_only: false,
            cashu_mints: vec!["ftp://invalid.example".to_owned()],
            tariff_msat_per_mb: 100,
            peer_credit_sell_sat: 0,
        });
        assert_ne!(invalid.error, "");
    }
}
