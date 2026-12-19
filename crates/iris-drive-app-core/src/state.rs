use serde::{Deserialize, Serialize};

/// Primary destinations, in display order. A badge counts actions available here.
#[derive(uniffi::Record, Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiDestination {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub badge: u64,
}

/// An absent action must not be offered. Authority is still checked on dispatch.
#[derive(uniffi::Record, Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiShareRow {
    pub summary: String,
    pub notice: String,
    pub open: Option<String>,
    pub add: Option<String>,
    pub remove: Option<String>,
    pub repair: Option<String>,
    pub exit: String,
}

#[derive(uniffi::Record, Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct UiState {
    #[serde(default)]
    pub navigation: Vec<UiDestination>,
    pub roots: Vec<UiSyncRoot>,
    pub shares: Vec<UiShare>,
    pub profile: Option<UiProfile>,
    pub app_actors: Vec<UiAppActor>,
    pub relays: Vec<String>,
    pub relay_statuses: Vec<UiRelayStatus>,
    pub backups: Vec<UiBackup>,
    pub friend_backups: UiFriendBackups,
    #[serde(default)]
    pub storage_leases: UiStorageLeases,
    #[serde(default)]
    pub storage_buckets: UiStorageBuckets,
    #[serde(default)]
    pub paid_cache: UiPaidCacheStatus,
    pub paths: UiPaths,
    pub sync: UiSyncStatus,
    pub fips: UiFipsStatus,
    pub setup_state: String,
    pub setup_complete: bool,
    pub awaiting_approval: bool,
    pub revoked: bool,
    pub setup_label: String,
    pub primary_status: String,
    pub primary_status_label: String,
    pub authorized_app_key_count: u64,
    pub online_app_key_count: u64,
    pub file_count: u64,
    pub visible_file_bytes: u64,
    pub provider_change_key: String,
    pub provider_directory_paths: Vec<String>,
    pub snapshot_link: String,
    pub local_nhash_resolver_enabled: bool,
    pub launch_on_startup: bool,
    pub sites_portal_url: String,
    pub caldav_url: String,
    pub last_share_invite: String,
    pub last_share_recipient_evidence: String,
    /// Folders this device asked to join from a link, still waiting.
    pub pending_share_joins: Vec<UiPendingShareJoin>,
    /// My Drive folders that can be shared: not already shared, and not
    /// inside or around a shared folder.
    pub shareable_folders: Vec<String>,
    /// What each of the profile's devices holds, for the Storage page.
    #[serde(default)]
    pub device_storage: UiDeviceStorage,
}

/// What each of the profile's devices holds of the Drive, how much room it
/// has and whether it is in sync, as Iris Drive web's Storage page shows it.
#[derive(uniffi::Record, Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiDeviceStorage {
    /// "Your Drive is 2.3 GB in 1,204 files. Every Drive file is available offline on this device."
    pub summary: String,
    /// This device first, then those that reported, holding most first.
    pub devices: Vec<UiDeviceStorageRow>,
}

#[derive(uniffi::Record, Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct UiDeviceStorageRow {
    pub pubkey: String,
    pub npub: String,
    pub name: String,
    pub is_current: bool,
    /// `web`, `macos`, `ios`, `android`, `windows`, `linux`; empty before a report.
    pub app: String,
    /// `web`, `phone`, `computer` or `drive`, for the shell's own icon.
    pub icon: String,
    pub has_report: bool,
    /// "All Drive files available offline", "1.2 GB stored · 35% of Drive", or "No report yet".
    pub held_label: String,
    pub holds_all: bool,
    /// Locally held bytes in thousandths of this device's measured Drive size.
    pub held_permille: u32,
    pub connected: bool,
    /// "Connected" or "Not connected"; empty for this device.
    pub connection_label: String,
    pub connection_detail: String,
    /// `in-sync`, `behind`, `ahead`, `apart`; empty when not known or for this device.
    pub sync_state: String,
    pub sync_label: String,
    pub sync_detail: String,
    /// "Uses 2.3 GB of 50.0 GB allowed".
    pub space_label: String,
    pub space_detail: String,
    /// "Updated 5 min ago".
    pub age_label: String,
    /// What the device holds, folder by folder.
    pub folders: Vec<UiDeviceStorageFolder>,
    /// Short lines under the folders, such as "No files yet".
    pub notes: Vec<String>,
}

#[derive(uniffi::Record, Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiDeviceStorageFolder {
    pub label: String,
    /// How far under a top-level folder it is, 0 at the top.
    pub depth: u32,
    /// "All 1.2 GB" or "300.0 MB of 1.2 GB".
    pub detail: String,
    pub held_permille: u32,
}

#[derive(uniffi::Record, Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiPendingShareJoin {
    pub share_id: String,
    pub display_name: String,
    pub role: String,
    pub role_label: String,
}

#[derive(uniffi::Record, Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiSyncRoot {
    pub name: String,
    pub local_path: String,
}

#[derive(uniffi::Record, Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct UiShare {
    #[serde(default)]
    pub row: UiShareRow,
    pub share_id: String,
    pub display_name: String,
    pub source_path: String,
    pub shared_with_me_path: String,
    pub role: String,
    pub role_label: String,
    pub key_status: String,
    pub key_status_label: String,
    pub write_authorization: String,
    pub write_authorization_label: String,
    pub can_write: bool,
    pub can_admin: bool,
    pub current_key_epoch: Option<u64>,
    pub has_current_key_wrap: bool,
    pub key_unavailable: bool,
    pub repair_needed: bool,
    pub missing_key_wrap_count: u64,
    pub missing_key_wraps: Vec<String>,
    pub participant_count: u64,
    pub app_key_count: u64,
    pub members: Vec<UiShareMember>,
    #[serde(default)]
    pub link_contributors: Vec<UiLinkContributor>,
    pub pending_invites: Vec<UiPendingShareInvite>,
    pub shortcut_paths: Vec<String>,
    /// This profile shared the folder from its own Drive.
    pub owned: bool,
    /// Where the folder is in My Drive on this device: the owner's own path,
    /// or the shortcut a member added. Empty when it is not in My Drive.
    pub location: String,
}

/// Shared across suggestions, people with access, contributors and invitations.
#[derive(uniffi::Record, Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiPerson {
    pub avatar_png: String,
    pub badge: String,
    pub indirect: bool,
}

#[derive(uniffi::Record, Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiLinkContributor {
    #[serde(default)]
    pub person: UiPerson,
    pub profile_id: String,
    pub name: String,
    pub display_name: String,
    pub representative_npub: String,
    pub app_key_count: u64,
    pub seen_at: i64,
}

#[derive(uniffi::Record, Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiPendingShareInvite {
    #[serde(default)]
    pub person: UiPerson,
    pub representative_npub_hint: String,
    pub display_name: String,
    pub role: String,
    pub role_label: String,
    pub status: String,
    pub status_label: String,
    pub created_at: i64,
}

#[derive(uniffi::Record, Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiShareMember {
    #[serde(default)]
    pub person: UiPerson,
    pub profile_id: String,
    /// What the row shows first: the person's name, "You" for this profile,
    /// or "Someone" when no name is known. Never an id.
    pub name: String,
    /// Shown under the name: the role, and the status unless it is active.
    pub detail: String,
    pub display_name: String,
    pub representative_npub_hint: String,
    pub role: String,
    pub role_label: String,
    pub status: String,
    pub status_label: String,
    pub app_key_count: u64,
    pub can_revoke: bool,
    pub can_change_role: bool,
}

#[derive(uniffi::Record, Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct UiProfile {
    pub profile_id: String,
    pub current_app_key_pubkey: String,
    pub current_app_key_npub: String,
    pub current_app_key_label: String,
    pub app_key_label: String,
    pub authorization_state: String,
    pub can_admin_profile: bool,
    pub can_write_roots: bool,
    pub active_app_key_count: u64,
    pub profile_roster_op_count: u64,
    pub current_key_epoch: Option<u64>,
    pub recovery_phrase_facet_count: u64,
    pub nip46_facet_count: u64,
    pub social_profile_facet_count: u64,
    #[serde(default)]
    pub linked_social_npubs: Vec<String>,
    #[serde(default)]
    pub linked_social_names: std::collections::HashMap<String, String>,
    pub missing_key_wraps: Vec<String>,
    pub can_export_recovery_phrase: bool,
    pub app_key_link_request: String,
    pub app_key_link_invite: String,
    pub inbound_app_key_link_requests: Vec<UiAppKeyLinkRequest>,
    pub pending_device_approval_receipt_count: u64,
}

#[derive(uniffi::Record, Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiAppKeyLinkRequest {
    pub app_key_pubkey: String,
    pub label: String,
    pub requested_at: u64,
    pub request_link: String,
}

#[derive(uniffi::Record, Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct UiAppActor {
    pub actor_kind: String,
    pub pubkey: String,
    pub label: String,
    pub display_label: String,
    pub role: String,
    pub role_label: String,
    pub state: String,
    pub state_label: String,
    pub connection_state: String,
    pub connection_label: String,
    pub detail: String,
    pub is_current_app_key: bool,
    pub is_online: bool,
    pub can_revoke: bool,
    pub can_appoint_admin: bool,
    pub can_demote_admin: bool,
}

#[derive(uniffi::Record, Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiBackup {
    pub id: String,
    pub kind: String,
    pub target: String,
    pub label: String,
    pub configured_label: String,
    pub state: String,
    pub detail: String,
    pub enabled: bool,
}

#[derive(uniffi::Record, Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiFriendBackups {
    pub backup_npub: String,
    pub invite: String,
    pub capacity_bytes: u64,
    pub used_bytes: u64,
    #[serde(default)]
    pub physical_bytes: u64,
    pub friends: Vec<UiBackupFriend>,
    pub error: String,
}

#[derive(uniffi::Record, Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiBackupFriend {
    pub npub: String,
    #[serde(default)]
    pub display_name: String,
    pub label: String,
    pub quota_bytes: u64,
    pub used_bytes: u64,
    pub state: String,
    pub state_label: String,
    pub detail: String,
}

#[derive(uniffi::Record, Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiStorageLeases {
    pub plans: Vec<UiStorageLeasePlan>,
    pub grants: Vec<UiStorageGrant>,
    pub purchases: Vec<UiStoragePurchase>,
    pub last_restore_summary: String,
    pub error: String,
}

#[derive(uniffi::Record, Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiStorageLeasePlan {
    pub server_url: String,
    pub provider_id: String,
    pub plan_id: String,
    pub label: String,
    pub bucket: String,
    pub quota_bytes: u64,
    pub term_secs: u64,
    pub grace_secs: u64,
    pub price_sat: u64,
    pub available_bytes: u64,
    pub accepted_mints: Vec<String>,
}

#[derive(uniffi::Record, Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiStorageGrant {
    pub server_url: String,
    pub grant_id: String,
    pub bucket: String,
    pub state: String,
    pub quota_bytes: u64,
    pub used_bytes: u64,
    pub expires_at: u64,
    pub grace_until: u64,
    pub grace_secs: u64,
}

#[derive(uniffi::Record, Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiStoragePurchase {
    pub purchase_id: String,
    pub server_url: String,
    pub plan_id: String,
    pub grant_id: String,
    pub status: String,
    pub price_sat: u64,
    pub send_fee_sat: u64,
    pub quota_bytes: u64,
    pub expires_at: u64,
    pub error: String,
}

#[derive(uniffi::Record, Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiStorageBuckets {
    pub cache_max_bytes: u64,
    pub total_logical_bytes: u64,
    pub total_physical_bytes: u64,
    pub dedup_saved_bytes: u64,
    pub buckets: Vec<UiStorageBucket>,
    pub error: String,
}

#[derive(uniffi::Record, Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiStorageBucket {
    pub name: String,
    pub label: String,
    pub role: String,
    pub read_scope: String,
    pub store_id: String,
    pub max_bytes: u64,
    pub logical_bytes: u64,
    pub physical_bytes: u64,
    pub builtin: bool,
    pub editable: bool,
    pub detail: String,
}

#[derive(uniffi::Record, Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct UiPaidCacheStatus {
    pub enabled: bool,
    pub active: bool,
    pub max_disk_gb: u64,
    pub ciphertext_only: bool,
    pub forward: bool,
    pub paying_only: bool,
    pub cashu_mints: Vec<String>,
    pub tariff_msat_per_mb: u64,
    pub peer_credit_sell_sat: u64,
    pub cashu_helper_available: bool,
    pub cached_hashes: u64,
    pub cached_bytes: u64,
    pub paid_hits: u64,
    pub earned_msat: u64,
    pub warning: String,
    pub error: String,
}

#[derive(uniffi::Record, Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiRelayStatus {
    pub url: String,
    pub status: String,
    pub status_label: String,
    pub health: String,
}

#[derive(uniffi::Record, Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiPaths {
    pub data_dir: String,
    pub config_path: String,
    pub blocks_dir: String,
}

#[derive(uniffi::Record, Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiSyncStatus {
    pub running: bool,
    pub status: String,
    pub status_label: String,
}

#[derive(uniffi::Record, Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiFipsStatus {
    pub enabled: bool,
    pub running: bool,
    pub fresh: bool,
    pub state: String,
    pub state_label: String,
    pub endpoint_npub: String,
    pub discovery_scope: String,
    pub roster_label: String,
    pub roster_peer_count: u64,
    pub roster_online_device_count: u64,
    pub roster_direct_device_count: u64,
    pub online_device_count: u64,
    pub direct_device_count: u64,
    pub mesh_device_count: u64,
    pub other_peer_count: u64,
    pub online_devices: Vec<String>,
    pub direct_devices: Vec<String>,
    pub mesh_devices: Vec<String>,
    pub peer_statuses: Vec<UiFipsPeerStatus>,
    pub error: String,
}

#[derive(uniffi::Record, Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiFipsPeerStatus {
    #[serde(default)]
    pub display_name: String,
    pub npub: String,
    pub transport_type: String,
    pub srtt_ms: Option<u64>,
    pub connection_label: String,
}

#[derive(uniffi::Record, Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct NativeAppState {
    /// Only populated on an explicit user request to open the signer's approval page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signer_approval_url: Option<String>,
    pub ui: UiState,
    pub error: String,
}
