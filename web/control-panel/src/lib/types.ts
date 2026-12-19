export interface DaemonRuntimeStatus {
  running: boolean;
  pid: number | null;
  managed: boolean;
  last_error: string | null;
}

export interface UiProfile {
  profile_id: string;
  current_app_key_pubkey: string;
  current_app_key_npub: string;
  current_app_key_label: string;
  app_key_label: string;
  authorization_state: string;
  can_admin_profile: boolean;
  can_write_roots: boolean;
  active_app_key_count: number;
  profile_roster_op_count: number;
  current_key_epoch: number | null;
  social_profile_facet_count?: number;
  linked_social_npubs?: string[];
  linked_social_names?: Record<string, string>;
  can_export_recovery_phrase: boolean;
  app_key_link_request: string;
  app_key_link_invite: string;
  inbound_app_key_link_requests: UiAppKeyLinkRequest[];
}

export interface UiAppKeyLinkRequest {
  app_key_pubkey: string;
  label: string;
  requested_at: number;
  request_link: string;
}

export interface UiAppActor {
  actor_kind: string;
  pubkey: string;
  label: string;
  display_label: string;
  role: string;
  role_label: string;
  state: string;
  state_label: string;
  connection_state: string;
  connection_label: string;
  detail: string;
  is_current_app_key: boolean;
  is_online: boolean;
  can_revoke: boolean;
  can_appoint_admin: boolean;
  can_demote_admin: boolean;
}

export interface UiPerson {
  avatar_png: string;
  badge: string;
  indirect: boolean;
}

export interface UiShareMember {
  person: UiPerson;
  profile_id: string;
  name: string;
  detail: string;
  display_name: string;
  role: string;
  role_label: string;
  status: string;
  status_label: string;
  can_revoke: boolean;
  can_change_role: boolean;
}

export interface UiLinkContributor {
  person: UiPerson;
  profile_id: string;
  name: string;
  display_name: string;
  representative_npub: string;
  app_key_count: number;
  seen_at: number;
}

export interface UiShare {
  row: {
    summary: string;
    notice: string;
    open: string | null;
    add: string | null;
    remove: string | null;
    repair: string | null;
    exit: string;
  };
  share_id: string;
  display_name: string;
  source_path: string;
  role: string;
  role_label: string;
  key_status_label: string;
  can_write: boolean;
  can_admin: boolean;
  repair_needed: boolean;
  participant_count: number;
  members: UiShareMember[];
  link_contributors?: UiLinkContributor[];
  shortcut_paths: string[];
  owned: boolean;
  location: string;
}

export interface UiPendingShareJoin {
  share_id: string;
  display_name: string;
  role: string;
  role_label: string;
}

export interface UiBackup {
  id: string;
  kind: string;
  target: string;
  label: string;
  configured_label: string;
  state: string;
  detail: string;
  enabled: boolean;
}

export interface UiBackupFriend {
  display_name: string;
  npub: string;
  label: string;
  quota_bytes: number;
  used_bytes: number;
  state: string;
  state_label: string;
  detail: string;
}

export interface UiFriendBackups {
  backup_npub: string;
  invite: string;
  capacity_bytes: number;
  used_bytes: number;
  physical_bytes?: number;
  friends: UiBackupFriend[];
  error: string;
}

export interface UiStorageBucket {
  name: string;
  label: string;
  role: 'cache' | 'own' | 'hosted' | string;
  read_scope: 'private' | 'allowed' | 'public' | string;
  store_id: string;
  max_bytes: number;
  logical_bytes: number;
  physical_bytes: number;
  builtin: boolean;
  editable: boolean;
  detail: string;
}

export interface UiStorageBuckets {
  cache_max_bytes: number;
  total_logical_bytes: number;
  total_physical_bytes: number;
  dedup_saved_bytes: number;
  buckets: UiStorageBucket[];
  error: string;
}

export interface UiPaidCacheStatus {
  enabled: boolean;
  active: boolean;
  max_disk_gb: number;
  ciphertext_only: boolean;
  forward: boolean;
  paying_only: boolean;
  cashu_mints: string[];
  tariff_msat_per_mb: number;
  peer_credit_sell_sat: number;
  cashu_helper_available: boolean;
  cached_hashes: number;
  cached_bytes: number;
  paid_hits: number;
  earned_msat: number;
  warning: string;
  error: string;
}

export interface UiStorageLeasePlan {
  server_url: string;
  provider_id: string;
  plan_id: string;
  label: string;
  bucket: string;
  quota_bytes: number;
  term_secs: number;
  grace_secs: number;
  price_sat: number;
  available_bytes: number;
  accepted_mints: string[];
}

export interface UiStorageGrant {
  server_url: string;
  grant_id: string;
  bucket: string;
  state: string;
  quota_bytes: number;
  used_bytes: number;
  expires_at: number;
  grace_until: number;
  grace_secs: number;
}

export interface UiStoragePurchase {
  purchase_id: string;
  server_url: string;
  plan_id: string;
  grant_id: string;
  status: string;
  price_sat: number;
  send_fee_sat: number;
  quota_bytes: number;
  expires_at: number;
  error: string;
}

export interface UiStorageLeases {
  plans: UiStorageLeasePlan[];
  grants: UiStorageGrant[];
  purchases: UiStoragePurchase[];
  last_restore_summary: string;
  error: string;
}

export interface UiRelayStatus {
  url: string;
  status: string;
  status_label: string;
  health: string;
}

export interface UiDeviceStorageFolder {
  label: string;
  depth: number;
  detail: string;
  held_permille: number;
}

export interface UiDeviceStorageRow {
  pubkey: string;
  npub: string;
  name: string;
  is_current: boolean;
  app: string;
  icon: string;
  has_report: boolean;
  held_label: string;
  holds_all: boolean;
  held_permille: number;
  connected: boolean;
  connection_label: string;
  sync_state: string;
  sync_label: string;
  space_label: string;
  age_label: string;
  folders: UiDeviceStorageFolder[];
  notes: string[];
}

export interface UiDeviceStorage {
  summary: string;
  devices: UiDeviceStorageRow[];
}

export interface UiFipsStatus {
  enabled: boolean;
  running: boolean;
  fresh: boolean;
  state: string;
  state_label: string;
  endpoint_npub: string;
  roster_label: string;
  online_device_count: number;
  direct_device_count: number;
  mesh_device_count: number;
  error: string;
}

export interface DriveDestination {
  id: 'drive' | 'devices' | 'shares' | 'backups' | 'settings';
  title: string;
  summary: string;
  badge: number;
}

export interface UiState {
  navigation: DriveDestination[];
  shares: UiShare[];
  profile: UiProfile | null;
  app_actors: UiAppActor[];
  relays: string[];
  relay_statuses: UiRelayStatus[];
  backups: UiBackup[];
  friend_backups: UiFriendBackups;
  storage_leases?: UiStorageLeases;
  storage_buckets?: UiStorageBuckets;
  paid_cache?: UiPaidCacheStatus;
  paths: { data_dir: string; config_path: string; blocks_dir: string };
  sync: { running: boolean; status: string; status_label: string };
  fips: UiFipsStatus;
  setup_state: string;
  setup_complete: boolean;
  awaiting_approval: boolean;
  revoked: boolean;
  setup_label: string;
  primary_status: string;
  primary_status_label: string;
  authorized_app_key_count: number;
  online_app_key_count: number;
  file_count: number;
  visible_file_bytes: number;
  last_share_invite: string;
  pending_share_joins: UiPendingShareJoin[];
  shareable_folders: string[];
  device_storage: UiDeviceStorage;
}

export interface NativeAppState {
  ui: UiState;
  error: string;
}

export interface StateEnvelope {
  state: NativeAppState;
  daemon: DaemonRuntimeStatus;
  version: string;
  default_device_label: string;
}

export interface FileEntry {
  path: string;
  parent_path: string;
  display_name: string;
  kind: 'file' | 'directory';
  size: number;
  version: string;
  modified_at?: number;
}

export interface FileListResponse {
  path: string;
  entries: FileEntry[];
  writable: boolean;
}

export interface QrMatrixResponse {
  size: number;
  rows: boolean[][];
}

export interface RecoverySecretExport {
  can_export: boolean;
  recovery_phrase: string;
  words: string[];
  secret_key: string;
  error: string;
}

export interface ShareSearchContact {
  person: UiPerson;
  pubkey: string;
  npub: string;
  display_name: string;
  subtitle: string;
  nip05?: string;
  follow_distance?: number;
  followed_by_friends: number;
  score: number;
}

export interface ShareSearchResponse {
  contacts: ShareSearchContact[];
  error?: string;
}

export type SettingsAction = (action: Record<string, unknown>, notice?: string) => Promise<boolean>;
