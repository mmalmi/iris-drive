pub mod actions;
pub mod c_abi;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub mod desktop_update;
mod device_storage_ui;
mod ffi;
mod native_link_input;
mod native_provider;
mod people;
mod presentation;
mod share_members;
pub mod state;
pub mod web_provider;

pub use actions::NativeAppAction;
pub use ffi::{
    DriveLinkForCid, FfiApp, GeneratedRecoveryKey, RecoverySecretExport, drive_link_for_cid,
    export_recovery_secret, generate_recovery_key, recovery_pubkey_for_phrase,
};
pub use iris_drive_core::updater::UpdateAutoCheckPolicy;
pub use native_link_input::{
    LinkInputClassification, classify_link_input, validate_device_approval_input,
    validate_device_invite_input, validate_link_input,
};
pub use native_provider::browser_share::search_share_people_json;
pub use people::ShareSuggestion;
pub use state::{NativeAppState, UiState};

uniffi::setup_scaffolding!();
