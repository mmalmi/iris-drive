#[allow(dead_code)]
#[path = "../../iris-drive-cli/tests/support/mod.rs"]
mod support;

use iris_drive_app_core::{FfiApp, NativeAppAction, NativeAppState, generate_recovery_key};
use iris_drive_core::{
    AppConfig, Daemon, Drive, PRIMARY_DRIVE_ID, Profile, drive_root_key_recipient_pubkeys,
    nostr_events::parse_drive_root_event_for_device,
    paths::{config_path_in, key_path_in, recovery_phrase_path_in},
    primary_merged_view,
    recovery_acceptance::queued_facet_acceptances,
    recovery_phrase::{generate_recovery_phrase, recovery_phrase_to_keys},
    relay_sync,
};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use support::{LocalBlossomServer, LocalNostrRelay, add_config_relay, configure_local_blossom};
use tempfile::tempdir;

const UNREACHABLE: &str =
    "Could not reach Drive to look for your files. Check your connection and try again.";

/// The only device with the files publishes them and is lost. A new install
/// with just the recovery phrase finds the account and gets the files back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[allow(clippy::too_many_lines)]
async fn recovery_phrase_alone_brings_back_the_files() {
    let relay = LocalNostrRelay::spawn().await;
    let blossom = LocalBlossomServer::spawn().await;
    let phrase = generate_recovery_phrase().unwrap();
    let recovery_keys = recovery_phrase_to_keys(&phrase).unwrap();

    // The lost laptop: it added the phrase and published one file.
    let laptop_dir = tempdir().unwrap();
    let mut laptop = Profile::create(laptop_dir.path(), Some("Laptop".into())).unwrap();
    laptop.add_recovery_phrase(&phrase).unwrap();
    let mut config = AppConfig {
        profile: Some(laptop.state.clone()),
        ..AppConfig::default()
    };
    config.upsert_drive(Drive::primary(laptop.state.root_scope_id()));
    config.save(config_path_in(laptop_dir.path())).unwrap();
    add_config_relay(laptop_dir.path(), &relay.url);
    configure_local_blossom(laptop_dir.path(), &blossom.url);
    let files = tempdir().unwrap();
    std::fs::write(files.path().join("notes.txt"), b"hello").unwrap();
    let mut daemon = Daemon::open(laptop_dir.path()).unwrap();
    let import = daemon.import_source_dir(files.path()).await.unwrap();
    let laptop_root = import.root_cid.clone();
    let blossom_client = iris_drive_core::blossom_sync_client(
        laptop.app_key.keys().clone(),
        std::slice::from_ref(&blossom.url),
    );
    iris_drive_core::blossom_sync::upload_tree(
        daemon.tree(),
        &hashtree_core::Cid::parse(&laptop_root).unwrap(),
        &blossom_client,
    )
    .await
    .unwrap();
    let config = AppConfig::load_or_default(config_path_in(laptop_dir.path())).unwrap();
    let drive = config.drive(PRIMARY_DRIVE_ID).unwrap();
    let client = relay_sync::connect(std::slice::from_ref(&relay.url))
        .await
        .unwrap();
    relay_sync::publish_nostr_identity_roster_ops(&client, &laptop.state.profile_roster_ops)
        .await
        .unwrap();
    relay_sync::publish_drive_root(
        laptop_dir.path(),
        &client,
        laptop.app_key.keys(),
        &laptop.state.root_scope_id(),
        PRIMARY_DRIVE_ID,
        &drive.app_key_roots[&laptop.state.app_key_pubkey],
        &drive_root_key_recipient_pubkeys(&laptop.state, drive),
    )
    .await
    .unwrap();
    drop(daemon);

    // A new phone with the phrase alone.
    let phone_dir = tempdir().unwrap();
    add_config_relay(phone_dir.path(), &relay.url);
    configure_local_blossom(phone_dir.path(), &blossom.url);
    let phone_path = phone_dir.path().to_owned();
    let restore_phrase = phrase.clone();
    let state = tokio::task::spawn_blocking(move || {
        FfiApp::new(phone_path.display().to_string(), "test".into()).dispatch(
            NativeAppAction::RestoreProfile {
                recovery_secret: restore_phrase,
                app_key_label: "Phone".into(),
            },
        )
    })
    .await
    .unwrap();
    assert!(state.error.is_empty(), "{}", state.error);
    assert!(state.ui.setup_complete);
    let config = AppConfig::load_or_default(config_path_in(phone_dir.path())).unwrap();
    let phone = config.profile.clone().unwrap();
    assert_eq!(phone.profile_id, laptop.state.profile_id);
    assert_ne!(phone.app_key_pubkey, laptop.state.app_key_pubkey);
    assert!(phone.can_write_roots());
    assert!(!recovery_phrase_path_in(phone_dir.path()).exists());
    assert_eq!(
        config.drive(PRIMARY_DRIVE_ID).unwrap().app_key_roots[&laptop.state.app_key_pubkey]
            .root_cid,
        laptop_root
    );

    // In the background the phone downloads the files and publishes its own
    // root, wrapped for itself and the phrase.
    let deadline = Instant::now() + Duration::from_secs(30);
    let phone_root = loop {
        let config = AppConfig::load_or_default(config_path_in(phone_dir.path())).unwrap();
        if let Some(root) = config
            .drive(PRIMARY_DRIVE_ID)
            .and_then(|drive| drive.app_key_roots.get(&phone.app_key_pubkey))
            .filter(|root| !root.local_only)
        {
            break root.clone();
        }
        assert!(
            Instant::now() < deadline,
            "the phone never made its own root"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let daemon = Daemon::open(phone_dir.path()).unwrap();
    let merged = primary_merged_view(daemon.tree(), daemon.config())
        .await
        .unwrap();
    let notes = merged
        .view
        .files
        .iter()
        .find(|entry| entry.path == "notes.txt")
        .expect("notes.txt came back");
    assert_eq!(notes.size, 5);

    // The background restore saves its root locally before publishing the roster and
    // root. A relay can finish an initially empty query during that interval.
    let published = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let roots = relay_sync::fetch_drive_roots(
                &client,
                &phone.root_scope_id(),
                PRIMARY_DRIVE_ID,
                std::slice::from_ref(&phone.app_key_pubkey),
                Duration::from_secs(5),
            )
            .await
            .unwrap();
            if let Some(root) = roots.into_iter().next() {
                break root;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the relay never received the restored phone's root");
    let (_, _, _, opened) = parse_drive_root_event_for_device(&published, &recovery_keys)
        .expect("the phone's root is wrapped for the phrase");
    assert_eq!(opened.root_cid, phone_root.root_cid);
    relay_sync::shutdown_client(&client).await;
}

/// A phrase no account uses still makes a new account with it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unknown_phrase_makes_a_new_account() {
    let relay = LocalNostrRelay::spawn().await;
    let dir = tempdir().unwrap();
    add_config_relay(dir.path(), &relay.url);
    let phrase = generate_recovery_phrase().unwrap();
    let path = dir.path().to_owned();
    let state = tokio::task::spawn_blocking(move || {
        FfiApp::new(path.display().to_string(), "test".into()).dispatch(
            NativeAppAction::RestoreProfile {
                recovery_secret: phrase,
                app_key_label: String::new(),
            },
        )
    })
    .await
    .unwrap();
    assert!(state.error.is_empty(), "{}", state.error);
    assert!(state.ui.setup_complete);
}

/// A loopback address where nothing listens: the server is down, or this
/// device is offline.
fn unreachable_relay() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    format!("ws://{}", listener.local_addr().unwrap())
}

fn use_relays(dir: &Path, relays: &[&str]) {
    let path = config_path_in(dir);
    let mut config = AppConfig::load_or_default(&path).unwrap();
    config.relays = relays.iter().map(ToString::to_string).collect();
    config.save(path).unwrap();
}

async fn dispatch(app: &Arc<FfiApp>, action: NativeAppAction) -> NativeAppState {
    let app = app.clone();
    tokio::task::spawn_blocking(move || app.dispatch(action))
        .await
        .unwrap()
}

async fn restore(app: &Arc<FfiApp>, phrase: &str) -> NativeAppState {
    let action = NativeAppAction::RestoreProfile {
        recovery_secret: phrase.to_owned(),
        app_key_label: "Phone".into(),
    };
    dispatch(app, action).await
}

/// Nothing was made or saved, and the person is told to try again.
fn assert_not_restored(state: &NativeAppState, dir: &Path) {
    assert!(!state.ui.setup_complete, "a new Drive was made");
    assert_eq!(state.error, UNREACHABLE);
    let config = AppConfig::load_or_default(config_path_in(dir)).unwrap();
    assert!(config.profile.is_none());
    assert!(!key_path_in(dir).exists());
    assert!(!recovery_phrase_path_in(dir).exists());
}

/// An account with this phrase, known to `relay` alone.
async fn publish_account(relay: &LocalNostrRelay, phrase: &str) -> Profile {
    let dir = tempdir().unwrap();
    let mut laptop = Profile::create(dir.path(), Some("Laptop".into())).unwrap();
    laptop.add_recovery_phrase(phrase).unwrap();
    let client = relay_sync::connect(std::slice::from_ref(&relay.url))
        .await
        .unwrap();
    relay_sync::publish_nostr_identity_roster_ops(&client, &laptop.state.profile_roster_ops)
        .await
        .unwrap();
    relay_sync::shutdown_client(&client).await;
    laptop
}

/// Offline, nobody can say whether the phrase has an account. Making a new one
/// would show an empty Drive to a person whose files are safe. The same words
/// work once a server answers.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn restoring_while_offline_makes_no_new_account() {
    let phrase = generate_recovery_phrase().unwrap();
    let dir = tempdir().unwrap();
    use_relays(dir.path(), &[&unreachable_relay(), &unreachable_relay()]);
    let app = FfiApp::new(dir.path().display().to_string(), "test".into());
    assert_not_restored(&restore(&app, &phrase).await, dir.path());

    let relay = LocalNostrRelay::spawn().await;
    let laptop = publish_account(&relay, &phrase).await;
    use_relays(dir.path(), &[&relay.url]);
    let state = restore(&app, &phrase).await;
    assert!(state.error.is_empty(), "{}", state.error);
    assert!(state.ui.setup_complete);
    let config = AppConfig::load_or_default(config_path_in(dir.path())).unwrap();
    assert_eq!(config.profile.unwrap().profile_id, laptop.state.profile_id);
}

/// On a phone, signing in first asks another device for approval, and the app
/// then refreshes itself every few seconds. The reason must stay on screen.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_waiting_phone_keeps_showing_why_the_restore_failed() {
    let phrase = generate_recovery_phrase().unwrap();
    let dir = tempdir().unwrap();
    use_relays(dir.path(), &[&unreachable_relay()]);
    let open = || FfiApp::new(dir.path().display().to_string(), "test".into());
    let app = open();
    let join = NativeAppAction::StartJoinRequest {
        app_key_label: "Phone".into(),
    };
    let request = dispatch(&app, join).await.ui.profile.unwrap();
    assert_ne!(request.app_key_link_request, "");

    let mut states = vec![restore(&app, &phrase).await];
    states.push(dispatch(&app, NativeAppAction::RefreshProfile).await);
    states.push(dispatch(&app, NativeAppAction::Refresh).await);
    for state in states {
        assert_eq!(state.error, UNREACHABLE);
        assert!(state.ui.awaiting_approval);
        let profile = state.ui.profile.unwrap();
        assert_eq!(profile.app_key_link_request, request.app_key_link_request);
    }

    let relay = LocalNostrRelay::spawn().await;
    use_relays(dir.path(), &[&relay.url]);
    let mistyped = phrase.replacen(' ', "x ", 1);
    for (words, reason) in [
        (
            &mistyped,
            "These recovery words are not valid. Check their spelling and order.",
        ),
        (
            &phrase,
            "No Drive was found for these recovery words. Check them and try again.",
        ),
    ] {
        let state = restore(&app, words).await;
        assert_eq!(state.error, reason);
        assert!(state.ui.awaiting_approval);
    }

    // Once this device is set up another way, the reason no longer matters.
    publish_account(&relay, &phrase).await;
    let state = restore(&open(), &phrase).await;
    assert!(state.ui.setup_complete, "{}", state.error);
    let state = dispatch(&app, NativeAppAction::RefreshProfile).await;
    assert!(state.ui.setup_complete);
    assert_eq!(state.error, "");
}

/// A server that takes the question and never answers has not said no.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_that_never_answers_makes_no_new_account() {
    let relay = LocalNostrRelay::spawn().await;
    let silent = relay.pause_relay_queries();
    let dir = tempdir().unwrap();
    use_relays(dir.path(), &[&relay.url]);
    let app = FfiApp::new(dir.path().display().to_string(), "test".into());
    let state = restore(&app, &generate_recovery_phrase().unwrap()).await;
    assert_not_restored(&state, dir.path());
    drop(silent);
}

/// One empty answer out of three says too little; two of three are enough, so
/// one server that is down keeps nobody out.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn most_servers_must_know_nothing_before_a_new_account() {
    let phrase = generate_recovery_phrase().unwrap();
    let first = LocalNostrRelay::spawn().await;
    let second = LocalNostrRelay::spawn().await;
    let dir = tempdir().unwrap();
    let app = FfiApp::new(dir.path().display().to_string(), "test".into());
    use_relays(
        dir.path(),
        &[&first.url, &unreachable_relay(), &unreachable_relay()],
    );
    assert_not_restored(&restore(&app, &phrase).await, dir.path());

    use_relays(dir.path(), &[&first.url, &second.url, &unreachable_relay()]);
    let state = restore(&app, &phrase).await;
    assert!(state.error.is_empty(), "{}", state.error);
    assert!(state.ui.setup_complete);
}

/// One server that knows the account is enough, whatever the others do.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_server_that_knows_the_account_is_enough() {
    let phrase = generate_recovery_phrase().unwrap();
    let relay = LocalNostrRelay::spawn().await;
    let laptop = publish_account(&relay, &phrase).await;
    // The laptop is the account's only device and never published any files, so
    // most servers must confirm that there are none.
    let empty = LocalNostrRelay::spawn().await;
    let dir = tempdir().unwrap();
    use_relays(dir.path(), &[&unreachable_relay(), &relay.url, &empty.url]);
    let app = FfiApp::new(dir.path().display().to_string(), "test".into());
    let state = restore(&app, &phrase).await;
    assert!(state.error.is_empty(), "{}", state.error);
    let config = AppConfig::load_or_default(config_path_in(dir.path())).unwrap();
    assert_eq!(config.profile.unwrap().profile_id, laptop.state.profile_id);
}

/// Adding a phrase the app just showed signs the acceptance the web's phrase
/// sign-in looks for.
#[test]
fn adding_a_shown_phrase_queues_its_acceptance() {
    let dir = tempdir().unwrap();
    let app = FfiApp::new(dir.path().display().to_string(), "test".into());
    let created = app.dispatch(NativeAppAction::CreateProfile {
        app_key_label: "Laptop".into(),
    });
    assert!(created.error.is_empty(), "{}", created.error);
    let shown = generate_recovery_key();
    let phrase = shown.words.join(" ");
    let added = app.dispatch(NativeAppAction::AddRecoveryDevice {
        recovery_pubkey: shown.recovery_pubkey.clone(),
    });
    assert!(added.error.is_empty(), "{}", added.error);
    let queued = queued_facet_acceptances(dir.path());
    assert_eq!(queued.len(), 1);
    assert_eq!(
        queued[0].pubkey,
        recovery_phrase_to_keys(&phrase).unwrap().public_key()
    );
    let acceptance =
        iris_drive_core::parse_nostr_identity_facet_acceptance_event(&queued[0]).unwrap();
    let profile = AppConfig::load_or_default(config_path_in(dir.path()))
        .unwrap()
        .profile
        .unwrap();
    assert!(acceptance.is_active_in_roster(&profile.profile_projection()));
}
