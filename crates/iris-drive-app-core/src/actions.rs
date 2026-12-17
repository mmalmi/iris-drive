use serde::{Deserialize, Serialize};

#[derive(uniffi::Enum, Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum NativeAppAction {
    Refresh,
    RefreshProfile,
    SignerApprovalLink,
    CancelSignerRecovery,
    CreateProfile {
        app_key_label: String,
    },
    RestoreProfile {
        recovery_secret: String,
        app_key_label: String,
    },
    AdmitAppKeyWithRecoveryPhrase {
        recovery_phrase: String,
        label: String,
    },
    AddRecoveryDevice {
        recovery_pubkey: String,
    },
    LinkSocialProfile {
        signer: String,
        label: String,
    },
    UnlinkSocialProfile {
        pubkey: String,
    },
    RevokeSocialProfileLink {
        signer: String,
        profile_id: String,
    },
    LinkDevice {
        link_target: String,
        app_key_label: String,
    },
    StartJoinRequest {
        app_key_label: String,
    },
    Logout,
    ApproveDevice {
        request: String,
        label: String,
    },
    RejectDevice {
        request: String,
    },
    ResetInvite,
    #[serde(alias = "delete_device")]
    RevokeDevice {
        app_key_pubkey: String,
    },
    AppointAdmin {
        app_key_pubkey: String,
    },
    DemoteAdmin {
        app_key_pubkey: String,
    },
    RenameDevice {
        app_key_pubkey: String,
        label: String,
    },
    AddRelay {
        url: String,
    },
    RemoveRelay {
        url: String,
    },
    ReplaceRelays {
        urls: Vec<String>,
    },
    ResetRelays,
    AddBackupTarget {
        target: String,
        label: String,
    },
    RemoveBackupTarget {
        target: String,
    },
    SetFriendBackupCapacity {
        capacity_bytes: u64,
    },
    AddBackupFriend {
        contact: String,
        label: String,
        quota_bytes: u64,
    },
    RemoveBackupFriend {
        npub: String,
    },
    ExportFriendBackupRecovery {
        path: String,
    },
    AddBlossomServer {
        url: String,
    },
    RemoveBlossomServer {
        url: String,
    },
    ReplaceBlossomServers {
        urls: Vec<String>,
    },
    SetLaunchOnStartup {
        enabled: bool,
    },
    SyncBackups {
        target: String,
    },
    CheckBackups {
        target: String,
    },
    RefreshStorageLeaseTerms {
        server: String,
    },
    PurchaseStorageLease {
        server: String,
        plan_id: String,
        mint_url: String,
        max_fee_sat: u64,
    },
    RenewStorageLease {
        server: String,
        grant_id: String,
        plan_id: String,
        mint_url: String,
        max_fee_sat: u64,
    },
    RefreshStorageLeases {
        server: String,
    },
    RestoreBackupTarget {
        server: String,
        root_cid: String,
        destination_path: String,
    },
    SetCacheBucketSize {
        max_bytes: u64,
    },
    UpsertStorageBucket {
        name: String,
        role: String,
        max_bytes: u64,
        read_scope: String,
        store_id: String,
    },
    RemoveStorageBucket {
        name: String,
    },
    SetPaidCacheConfig {
        enabled: bool,
        max_disk_gb: u64,
        ciphertext_only: bool,
        forward: bool,
        paying_only: bool,
        cashu_mints: Vec<String>,
        tariff_msat_per_mb: u64,
        peer_credit_sell_sat: u64,
    },
    StartSync,
    StopSync,
    SyncApprovalAcks,
    RestartSync,
    AddRoot {
        name: String,
        local_path: String,
    },
    RemoveRoot {
        name: String,
    },
    CreateShare {
        source_path: String,
        display_name: String,
    },
    DeleteShare {
        share_id: String,
    },
    InviteShareMember {
        share_id: String,
        profile_id: String,
        app_key: String,
        role: String,
        representative_npub_hint: String,
        display_name: String,
        label: String,
    },
    InviteShareMemberFromEvidence {
        share_id: String,
        evidence_json: String,
        role: String,
        display_name: String,
    },
    AddSharePerson {
        share_id: String,
        pubkey: String,
        role: String,
        display_name: String,
    },
    RecordPendingShareInvite {
        share_id: String,
        representative_npub_hint: String,
        role: String,
        display_name: String,
    },
    ExportShareRecipientEvidence {
        display_name: String,
    },
    AcceptShareInvite {
        invite: String,
    },
    RevokeShareMember {
        share_id: String,
        profile_id: String,
        reason: String,
    },
    SetShareMemberRole {
        share_id: String,
        profile_id: String,
        role: String,
    },
    AddShareShortcut {
        share_id: String,
        path: String,
        parent: String,
        target_path: String,
    },
    RepairShareWraps {
        share_id: String,
    },
    /// Take a shared folder out of My Drive on this device, keeping access.
    RemoveShareShortcuts {
        share_id: String,
    },
    /// Make (or reuse) the link that lets anyone ask to join with `role`.
    CreateShareJoinLink {
        share_id: String,
        role: String,
    },
    GetShareJoinLink {
        share_id: String,
        role: String,
    },
    RemoveShareJoinLink {
        share_id: String,
        role: String,
        #[serde(default)]
        keep_contributors: Vec<String>,
    },
    DisableShareJoinLinks {
        share_id: String,
        #[serde(default)]
        keep_contributors: Vec<String>,
    },
    PromoteLinkContributor {
        share_id: String,
        profile_id: String,
    },
    /// Stop waiting to be let into a folder this device asked to join.
    CancelShareJoin {
        share_id: String,
    },
    ImportFile {
        display_name: String,
        source_path: String,
    },
    ImportContentLink {
        link: String,
    },
}
