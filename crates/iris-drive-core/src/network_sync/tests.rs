use super::{
    DirectFipsDownloadDecision, NetworkSyncOptions, direct_fips_download_decision,
    drive_root_recipient_app_key_pubkeys, should_materialize_after_sync,
};
use crate::config::{AppConfig, Drive};
use crate::profile::Profile;
use nostr_sdk::Keys;
use tempfile::tempdir;

#[test]
fn default_sync_options_preserve_existing_temporary_fips_download() {
    assert!(NetworkSyncOptions::default().start_direct_fips_download);
    assert_eq!(
        direct_fips_download_decision(false, NetworkSyncOptions::default()),
        DirectFipsDownloadDecision::StartTemporary
    );
}

#[test]
fn sync_options_can_skip_only_temporary_direct_fips_download() {
    let options = NetworkSyncOptions::without_direct_fips_download();

    assert_eq!(
        direct_fips_download_decision(false, options),
        DirectFipsDownloadDecision::SkipTemporary
    );
    assert_eq!(
        direct_fips_download_decision(true, options),
        DirectFipsDownloadDecision::UseSupplied
    );
}

#[test]
fn applied_remote_roots_request_materialization_even_without_peer_root() {
    let config = AppConfig::default();

    assert!(should_materialize_after_sync(&config, &[], true));
    assert!(!should_materialize_after_sync(&config, &[], false));
}

#[test]
fn drive_root_recipients_use_full_cached_app_key_projection() {
    let dir = tempdir().unwrap();
    let mut profile = Profile::create(dir.path(), Some("Owner".into())).unwrap();
    let phone = Keys::generate().public_key().to_hex();
    let tablet = Keys::generate().public_key().to_hex();
    profile
        .approve_app_key(&phone, Some("Phone".into()))
        .unwrap();
    profile
        .approve_app_key(&tablet, Some("Tablet".into()))
        .unwrap();
    let expected = profile
        .state
        .current_app_keys_projection()
        .unwrap()
        .app_actors
        .iter()
        .map(|actor| actor.pubkey.clone())
        .collect::<Vec<_>>();

    let mut partial_state = profile.state.clone();
    partial_state.profile_roster_ops.truncate(1);
    partial_state.profile_roster_projection = None;
    assert_eq!(
        partial_state
            .current_app_keys_projection()
            .unwrap()
            .app_actors
            .len(),
        expected.len()
    );

    let drive = Drive::primary(partial_state.root_scope_id());
    let recipients = drive_root_recipient_app_key_pubkeys(&partial_state, &drive);

    assert_eq!(recipients, expected);
}

#[test]
fn sync_once_and_materialize_futures_stay_within_ios_worker_stack_budget() {
    let dir = tempdir().unwrap();
    let _profile = Profile::create(dir.path(), Some("Owner".into())).unwrap();
    let sync_size = std::mem::size_of_val(&super::sync_once_inner(
        dir.path(),
        &[],
        std::time::Duration::from_secs(1),
        None,
        NetworkSyncOptions::default(),
    ));
    let mut daemon = crate::Daemon::open(dir.path()).unwrap();
    let materialize_size = std::mem::size_of_val(&daemon.materialize_primary_merged_root());
    eprintln!("sync_once_inner={sync_size}B materialize_primary_merged_root={materialize_size}B");
    // iOS GCD worker threads have a 512 KiB stack; keep the unboxed future
    // state machines well below that even in unoptimized Debug builds.
    assert!(
        sync_size < 6 * 1024,
        "sync_once_inner future is {sync_size} bytes (too large for 512 KiB iOS GCD worker stack)"
    );
    assert!(
        materialize_size < 4 * 1024,
        "materialize_primary_merged_root future is {materialize_size} bytes (too large for 512 KiB iOS GCD worker stack)"
    );
}
