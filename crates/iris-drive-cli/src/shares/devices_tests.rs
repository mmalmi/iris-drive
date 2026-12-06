//! A profile's shared folders are the same on all of its devices, end to end
//! over a real relay and Blossom server: what one device shares, joins, moves
//! or leaves, the profile's other devices share, join, move or leave too.
use super::*;
use iris_drive_core::{ShareAction, ShareRole, SharedFolderView};
use std::time::Duration;
use tempfile::tempdir;

pub(super) fn new_profile(dir: &Path, label: &str) {
    let profile = Profile::create(dir, Some(label.into())).unwrap();
    AppConfig {
        profile: Some(profile.state),
        ..AppConfig::default()
    }
    .save(config_path_in(dir))
    .unwrap();
}

/// Link a new device in `dir` to the profile in `first_dir`, approved there.
pub(super) fn link_device(first_dir: &Path, dir: &Path, label: &str) {
    let mut config = AppConfig::load_or_default(config_path_in(first_dir)).unwrap();
    let mut first = Profile::load(config.profile.clone().unwrap(), first_dir).unwrap();
    let mut linked = Profile::link_to_profile(
        dir,
        first.state.profile_id,
        first.state.app_key_pubkey.clone(),
        Some(label.into()),
    )
    .unwrap();
    first
        .approve_app_key(&linked.state.app_key_pubkey, Some(label.into()))
        .unwrap();
    linked
        .state
        .profile_roster_ops
        .clone_from(&first.state.profile_roster_ops);
    let linked = Profile::load(linked.state, dir).unwrap();
    assert!(linked.state.is_authorized());
    config.profile = Some(first.state);
    config.save(config_path_in(first_dir)).unwrap();
    AppConfig {
        profile: Some(linked.state),
        ..AppConfig::default()
    }
    .save(config_path_in(dir))
    .unwrap();
}

pub(super) fn block_on<T>(future: impl std::future::Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(future)
}

pub(super) fn sync(dir: &Path) {
    block_on(iris_drive_core::network_sync::sync_once_with_options(
        dir,
        &[],
        Duration::from_secs(5),
        iris_drive_core::NetworkSyncOptions::without_direct_fips_download(),
    ))
    .unwrap();
}

/// What a running Drive does after a local change: publish its current state.
fn publish(dir: &Path) {
    block_on(async {
        let config = AppConfig::load_or_default(config_path_in(dir)).unwrap();
        let state = config.profile.clone().unwrap();
        let client = iris_drive_core::relay_sync::connect(&config.relays)
            .await
            .unwrap();
        let report = Box::pin(publish_current_state(&client, dir, &config, &state, true))
            .await
            .unwrap();
        assert!(
            report.drive_root_publish_error.is_none(),
            "publication failed: {:?}",
            report.drive_root_publish_error
        );
        iris_drive_core::relay_sync::shutdown_client(&client).await;
    });
}

fn read_in_drive(dir: &Path, path: &str) -> Option<String> {
    block_on(async {
        let config = AppConfig::load_or_default(config_path_in(dir)).unwrap();
        let daemon = iris_drive_core::Daemon::open(dir).unwrap();
        let root = iris_drive_core::primary_merged_root(daemon.tree(), &config)
            .await
            .unwrap();
        let cid = daemon.tree().resolve(&root.root_cid, path).await.unwrap()?;
        let bytes = daemon.tree().get(&cid, None).await.unwrap()?;
        Some(String::from_utf8(bytes).unwrap())
    })
}

/// Save a file the way a mounted Drive does: an edit of the visible folder.
fn write_in_drive(dir: &Path, path: &str, content: &str) {
    block_on(async {
        let config = AppConfig::load_or_default(config_path_in(dir)).unwrap();
        let mut daemon = iris_drive_core::Daemon::open(dir).unwrap();
        let base = iris_drive_core::primary_merged_root(daemon.tree(), &config)
            .await
            .unwrap()
            .root_cid;
        let (cid, size) = daemon.tree().put(content.as_bytes()).await.unwrap();
        let parts: Vec<&str> = path.split('/').collect();
        let (name, parent) = parts.split_last().unwrap();
        let edited = daemon
            .tree()
            .set_entry(
                &base,
                parent,
                name,
                &cid,
                size,
                hashtree_core::LinkType::Blob,
            )
            .await
            .unwrap();
        daemon
            .import_visible_root_with_tombstone_base(edited, Some(base))
            .await
            .unwrap();
    });
}

fn shares_of(dir: &Path) -> Vec<SharedFolderView> {
    iris_drive_core::share_action_state(dir).unwrap().shares
}

pub(super) fn act(dir: &Path, action: ShareAction) -> iris_drive_core::ShareActionResult {
    dispatch_cli_share_action(dir, action).unwrap()
}

pub(super) fn join_link(
    dir: &Path,
    share_id: iris_drive_core::NostrIdentityId,
    role: ShareRole,
) -> String {
    act(dir, ShareAction::CreateShareJoinLink { share_id, role })
        .share_join_link
        .unwrap()
}

pub(super) fn only_share_id(dir: &Path) -> iris_drive_core::NostrIdentityId {
    let shares = shares_of(dir);
    assert_eq!(shares.len(), 1);
    shares[0].share_id
}

#[test]
fn offline_owner_view_and_edit_links_open_independently_and_exchange_files() {
    let services = super::sharing_test_network::SharingTestServices::new();
    let owner = tempdir().unwrap();
    new_profile(owner.path(), "Owner");
    services.prepare(owner.path());
    cmd_shares_create(owner.path(), "Projects/Alpha", None).unwrap();
    let id = only_share_id(owner.path());
    let view = join_link(owner.path(), id, ShareRole::Reader);
    let edit = join_link(owner.path(), id, ShareRole::Editor);
    assert_ne!(view, edit);

    // The owner performs no further network operations during either first open.
    let open = |invite: String, name: &str| {
        let dir = tempdir().unwrap();
        new_profile(dir.path(), name);
        services.prepare(dir.path());
        act(dir.path(), ShareAction::AcceptShareInvite { invite });
        sync(dir.path());
        assert_eq!(
            read_in_drive(dir.path(), "Alpha/Plan.txt").as_deref(),
            Some("Shared plan")
        );
        dir
    };
    let reader = open(view, "Reader");
    let first = open(edit.clone(), "First editor");
    let second = open(edit, "Second editor");
    assert!(!shares_of(reader.path())[0].can_write);
    assert!(shares_of(first.path())[0].can_write);
    write_in_drive(first.path(), "Alpha/Draft.txt", "From the first editor");
    publish(first.path());
    for visitor in [second.path(), reader.path()] {
        sync(visitor);
        assert_eq!(
            read_in_drive(visitor, "Alpha/Draft.txt").as_deref(),
            Some("From the first editor")
        );
    }
}

#[test]
fn standalone_file_links_scope_reads_and_writes_to_one_item() {
    let services = super::sharing_test_network::SharingTestServices::new();
    let owner = tempdir().unwrap();
    new_profile(owner.path(), "Owner");
    services.prepare(owner.path());
    cmd_shares_create(owner.path(), "Projects/Alpha/Plan.txt", None).unwrap();
    let id = only_share_id(owner.path());
    let reader = join_link(owner.path(), id, ShareRole::Reader);
    let editor = join_link(owner.path(), id, ShareRole::Editor);
    for (url, role) in [(reader, ShareRole::Reader), (editor, ShareRole::Editor)] {
        let link = iris_drive_core::share_join::ShareJoinLink::parse(&url).unwrap();
        assert_eq!(link.doc.as_deref(), Some("Plan.txt"));
        let visitor = tempdir().unwrap();
        new_profile(visitor.path(), "Visitor");
        services.prepare(visitor.path());
        act(
            visitor.path(),
            ShareAction::AcceptShareInvite { invite: url },
        );
        assert_eq!(
            read_in_drive(visitor.path(), "Plan.txt").as_deref(),
            Some("Shared plan")
        );
        let config = AppConfig::load_or_default(config_path_in(visitor.path())).unwrap();
        let write =
            iris_drive_core::shared_content::ensure_shared_path_writable(&config, "Plan.txt");
        assert_eq!(write.is_ok(), role == ShareRole::Editor);
        if role == ShareRole::Editor {
            write_in_drive(visitor.path(), "Plan.txt", "Scoped edit");
            publish(visitor.path());
            sync(owner.path());
            assert_eq!(
                read_in_drive(owner.path(), "Projects/Alpha/Plan.txt").as_deref(),
                Some("Scoped edit")
            );
        }
    }
}

#[test]
fn a_folder_shared_on_one_device_is_shared_on_the_profiles_other_devices() {
    let services = super::sharing_test_network::SharingTestServices::new();
    let laptop = tempdir().unwrap();
    new_profile(laptop.path(), "Laptop");
    services.prepare(laptop.path());
    cmd_shares_create(laptop.path(), "Projects/Alpha", None).unwrap();
    let share_id = only_share_id(laptop.path());

    // A phone linked afterwards is let into the folder by the laptop.
    let phone = tempdir().unwrap();
    link_device(laptop.path(), phone.path(), "Phone");
    services.prepare(phone.path());
    sync(laptop.path());
    sync(phone.path());

    let shares = shares_of(phone.path());
    assert_eq!(shares.len(), 1);
    assert_eq!(shares[0].share_id, share_id);
    assert_eq!(shares[0].source_path, "Projects/Alpha");
    assert!(shares[0].can_admin && shares[0].can_write);
    assert_eq!(
        read_in_drive(phone.path(), "Projects/Alpha/Plan.txt").as_deref(),
        Some("Shared plan")
    );

    // A guest joins by the laptop's link.
    let guest = tempdir().unwrap();
    new_profile(guest.path(), "Guest");
    services.prepare(guest.path());
    let link = join_link(laptop.path(), share_id, ShareRole::Editor);
    act(
        guest.path(),
        ShareAction::AcceptShareInvite { invite: link },
    );
    sync(laptop.path());
    sync(guest.path());
    assert_eq!(
        read_in_drive(guest.path(), "Alpha/Plan.txt").as_deref(),
        Some("Shared plan")
    );

    // What the phone saves inside the folder reaches the guest.
    sync(phone.path());
    write_in_drive(phone.path(), "Projects/Alpha/Notes.txt", "From the phone");
    publish(phone.path());
    sync(guest.path());
    assert_eq!(
        read_in_drive(guest.path(), "Alpha/Notes.txt").as_deref(),
        Some("From the phone")
    );

    // The laptop stops sharing: the phone stops sharing too and keeps the folder.
    act(laptop.path(), ShareAction::DeleteShare { share_id });
    sync(laptop.path());
    sync(phone.path());
    assert_eq!(shares_of(phone.path()), Vec::new());
    assert_eq!(
        read_in_drive(phone.path(), "Projects/Alpha/Plan.txt").as_deref(),
        Some("Shared plan")
    );
}

#[test]
fn a_folder_joined_on_one_device_appears_on_the_profiles_other_devices() {
    let services = super::sharing_test_network::SharingTestServices::new();
    let owner = tempdir().unwrap();
    new_profile(owner.path(), "Owner");
    services.prepare(owner.path());
    cmd_shares_create(owner.path(), "Projects/Alpha", None).unwrap();
    let share_id = only_share_id(owner.path());
    let link = join_link(owner.path(), share_id, ShareRole::Editor);

    let laptop = tempdir().unwrap();
    new_profile(laptop.path(), "Laptop");
    let phone = tempdir().unwrap();
    link_device(laptop.path(), phone.path(), "Phone");
    services.prepare(laptop.path());
    services.prepare(phone.path());

    // The laptop joins; the phone never saw the link.
    act(
        laptop.path(),
        ShareAction::AcceptShareInvite { invite: link },
    );
    sync(owner.path());
    sync(laptop.path());
    assert_eq!(shares_of(laptop.path())[0].shortcut_paths, ["Alpha"]);
    // The second device opens the profile's link while the owner is offline.
    sync(phone.path());
    let shares = shares_of(phone.path());
    assert_eq!(shares.len(), 1);
    assert_eq!(shares[0].share_id, share_id);
    assert_eq!(shares[0].local_role, ShareRole::Editor);
    assert_eq!(shares[0].shortcut_paths, ["Alpha"]);
    assert_eq!(
        read_in_drive(phone.path(), "Alpha/Plan.txt").as_deref(),
        Some("Shared plan")
    );

    assert_eq!(
        iris_drive_core::share_action_state(phone.path())
            .unwrap()
            .pending_joins,
        Vec::new()
    );

    // What the phone saves inside reaches the owner.
    write_in_drive(phone.path(), "Alpha/Notes.txt", "From the phone");
    publish(phone.path());
    sync(owner.path());
    assert_eq!(
        read_in_drive(owner.path(), "Projects/Alpha/Notes.txt").as_deref(),
        Some("From the phone")
    );

    // "Remove from My Drive" on the laptop takes it out of the phone's too.
    act(
        laptop.path(),
        ShareAction::RemoveShareShortcuts { share_id },
    );
    sync(laptop.path());
    sync(phone.path());
    let shares = shares_of(phone.path());
    assert_eq!(shares.len(), 1);
    assert_eq!(shares[0].shortcut_paths, Vec::<String>::new());
    assert_eq!(read_in_drive(phone.path(), "Alpha/Plan.txt"), None);

    // Added back somewhere else, it sits in the same place on the phone.
    act(
        laptop.path(),
        ShareAction::AddShareShortcut {
            share_id,
            path: Some("Work/Alpha".into()),
            parent: None,
            target_path: None,
        },
    );
    sync(laptop.path());
    sync(phone.path());
    assert_eq!(shares_of(phone.path())[0].shortcut_paths, ["Work/Alpha"]);
    assert_eq!(
        read_in_drive(phone.path(), "Work/Alpha/Plan.txt").as_deref(),
        Some("Shared plan")
    );

    // The laptop leaves: the phone leaves too.
    act(laptop.path(), ShareAction::DeleteShare { share_id });
    sync(laptop.path());
    sync(phone.path());
    assert_eq!(shares_of(phone.path()), Vec::new());
    assert_eq!(read_in_drive(phone.path(), "Work/Alpha/Plan.txt"), None);
}

#[test]
fn a_device_linked_later_opens_the_profiles_link_without_approval() {
    let services = super::sharing_test_network::SharingTestServices::new();
    let owner = tempdir().unwrap();
    new_profile(owner.path(), "Owner");
    services.prepare(owner.path());
    cmd_shares_create(owner.path(), "Projects/Alpha", None).unwrap();
    let share_id = only_share_id(owner.path());
    let link = join_link(owner.path(), share_id, ShareRole::Reader);

    let laptop = tempdir().unwrap();
    new_profile(laptop.path(), "Laptop");
    services.prepare(laptop.path());
    act(
        laptop.path(),
        ShareAction::AcceptShareInvite { invite: link },
    );
    sync(owner.path());
    sync(laptop.path());
    assert_eq!(only_share_id(laptop.path()), share_id);

    // The owner let in only the laptop: the phone did not exist yet.
    let phone = tempdir().unwrap();
    link_device(laptop.path(), phone.path(), "Phone");
    services.prepare(phone.path());
    sync(laptop.path());
    sync(phone.path());
    let shares = shares_of(phone.path());
    assert_eq!(shares.len(), 1);
    assert_eq!(shares[0].share_id, share_id);
    assert_eq!(shares[0].local_role, ShareRole::Reader);
    assert_eq!(shares[0].shortcut_paths, ["Alpha"]);
    assert_eq!(
        read_in_drive(phone.path(), "Alpha/Plan.txt").as_deref(),
        Some("Shared plan")
    );
}

/// Write the device's config back as it was at `saved`, the way a process
/// holding an old copy of it does.
fn restore_config(dir: &Path, saved: &AppConfig) {
    saved.save(config_path_in(dir)).unwrap();
}

#[test]
fn a_stale_config_neither_leaves_nor_rejoins_a_folder_for_the_profile() {
    let services = super::sharing_test_network::SharingTestServices::new();
    let laptop = tempdir().unwrap();
    new_profile(laptop.path(), "Laptop");
    services.prepare(laptop.path());
    cmd_shares_create(laptop.path(), "Projects/Alpha", None).unwrap();
    let share_id = only_share_id(laptop.path());
    let phone = tempdir().unwrap();
    link_device(laptop.path(), phone.path(), "Phone");
    services.prepare(phone.path());
    sync(laptop.path());
    let without_folder = AppConfig::load_or_default(config_path_in(phone.path())).unwrap();
    sync(phone.path());
    assert_eq!(only_share_id(phone.path()), share_id);
    let with_folder = AppConfig::load_or_default(config_path_in(phone.path())).unwrap();

    // An old copy of the phone's config, from before it had the folder, is
    // written over the new one. Nobody left: the phone adds the folder again
    // and the laptop keeps it.
    restore_config(phone.path(), &without_folder);
    assert_eq!(shares_of(phone.path()), Vec::new());
    sync(phone.path());
    assert_eq!(only_share_id(phone.path()), share_id);
    sync(laptop.path());
    assert_eq!(only_share_id(laptop.path()), share_id);

    // The laptop stops sharing, and the phone follows.
    act(laptop.path(), ShareAction::DeleteShare { share_id });
    sync(laptop.path());
    sync(phone.path());
    assert_eq!(shares_of(phone.path()), Vec::new());

    // An old copy of the phone's config that still has the folder is written
    // back. Nobody shared it again: it goes again, on the phone only.
    restore_config(phone.path(), &with_folder);
    assert_eq!(only_share_id(phone.path()), share_id);
    sync(phone.path());
    assert_eq!(shares_of(phone.path()), Vec::new());
    sync(laptop.path());
    assert_eq!(shares_of(laptop.path()), Vec::new());
}

#[test]
fn guest_editor_upload_survives_removing_the_edit_link() {
    let services = super::sharing_test_network::SharingTestServices::new();
    let owner = tempdir().unwrap();
    new_profile(owner.path(), "Owner");
    services.prepare(owner.path());
    cmd_shares_create(owner.path(), "Projects/Alpha", None).unwrap();
    let share_id = only_share_id(owner.path());
    let edit = join_link(owner.path(), share_id, ShareRole::Editor);
    let view = join_link(owner.path(), share_id, ShareRole::Reader);
    let guest = tempdir().unwrap();
    // Only local test relay and Blossom URLs: this install has no Drive identity.
    let mut guest_config = AppConfig::default();
    let owner_config = AppConfig::load_or_default(config_path_in(owner.path())).unwrap();
    guest_config.relays = owner_config.relays;
    guest_config.blossom_servers = owner_config.blossom_servers;
    guest_config.save(config_path_in(guest.path())).unwrap();
    act(
        guest.path(),
        ShareAction::AcceptShareInvite {
            invite: edit.clone(),
        },
    );
    sync(owner.path());
    sync(guest.path());
    assert_eq!(
        read_in_drive(guest.path(), "Alpha/Plan.txt").as_deref(),
        Some("Shared plan")
    );
    act(
        guest.path(),
        ShareAction::AcceptShareInvite { invite: view },
    );
    sync(owner.path());
    write_in_drive(guest.path(), "Alpha/Guest.txt", "Kept across removal");
    publish(guest.path());
    sync(owner.path());
    assert_eq!(
        read_in_drive(owner.path(), "Projects/Alpha/Guest.txt").as_deref(),
        Some("Kept across removal")
    );
    act(
        owner.path(),
        ShareAction::RemoveShareJoinLink {
            share_id,
            role: ShareRole::Editor,
            keep_contributors: Vec::new(),
        },
    );
    sync(guest.path());
    assert_eq!(
        read_in_drive(guest.path(), "Alpha/Guest.txt").as_deref(),
        Some("Kept across removal")
    );
    let cfg = AppConfig::load_or_default(config_path_in(guest.path())).unwrap();
    let folder = cfg.shared_folder(share_id).unwrap();
    let visitor = &cfg.profile.as_ref().unwrap().app_key_pubkey;
    assert!(folder.active_member_for_app_key(visitor).is_none());
    assert_eq!(
        iris_drive_core::guest_room::held_role(folder, visitor),
        Some(ShareRole::Reader)
    );
}

#[test]
fn guest_editor_promoted_to_permanent_editor_when_removing_edit_link() {
    let services = super::sharing_test_network::SharingTestServices::new();
    let owner = tempdir().unwrap();
    new_profile(owner.path(), "Owner");
    services.prepare(owner.path());
    cmd_shares_create(owner.path(), "Projects/Alpha", None).unwrap();
    let share_id = only_share_id(owner.path());
    let edit = join_link(owner.path(), share_id, ShareRole::Editor);

    // Alice edits via the link; Bob opens the edit link without editing.
    let alice = tempdir().unwrap();
    new_profile(alice.path(), "Alice");
    services.prepare(alice.path());
    let alice_state = AppConfig::load_or_default(config_path_in(alice.path()))
        .unwrap()
        .profile
        .unwrap();
    let bob = tempdir().unwrap();
    new_profile(bob.path(), "Bob");
    services.prepare(bob.path());
    let bob_state = AppConfig::load_or_default(config_path_in(bob.path()))
        .unwrap()
        .profile
        .unwrap();

    act(
        alice.path(),
        ShareAction::AcceptShareInvite {
            invite: edit.clone(),
        },
    );
    act(
        bob.path(),
        ShareAction::AcceptShareInvite { invite: edit },
    );
    sync(owner.path());
    // Neither has published an edit yet -> zero link contributors exposed to owner.
    let before_edit = iris_drive_core::share_action_state(owner.path()).unwrap();
    assert_eq!(
        before_edit
            .shares
            .iter()
            .find(|s| s.share_id == share_id)
            .unwrap()
            .link_contributors
            .len(),
        0
    );

    // Alice writes and publishes an edit; Bob does not edit.
    write_in_drive(alice.path(), "Alpha/Alice.txt", "Edited via link");
    publish(alice.path());
    sync(owner.path());
    sync(bob.path());

    // Owner sees ONLY Alice as a verified link contributor (Bob never edited).
    let owner_state = iris_drive_core::share_action_state(owner.path()).unwrap();
    let owner_view = owner_state
        .shares
        .iter()
        .find(|s| s.share_id == share_id)
        .unwrap();
    assert_eq!(owner_view.link_contributors.len(), 1);
    assert_eq!(
        owner_view.link_contributors[0].profile_id,
        alice_state.profile_id
    );

    // Bob (another link visitor, not admin) sees NO link contributors.
    let bob_state_view = iris_drive_core::share_action_state(bob.path()).unwrap();
    assert_eq!(
        bob_state_view
            .shares
            .iter()
            .find(|s| s.share_id == share_id)
            .unwrap()
            .link_contributors
            .len(),
        0
    );

    // Owner removes the edit link AND keeps Alice as a permanent direct Editor.
    act(
        owner.path(),
        ShareAction::RemoveShareJoinLink {
            share_id,
            role: ShareRole::Editor,
            keep_contributors: vec![alice_state.profile_id],
        },
    );
    sync(alice.path());
    sync(bob.path());

    // Alice is now a permanent direct Editor and can keep editing after the link is gone.
    let alice_cfg = AppConfig::load_or_default(config_path_in(alice.path())).unwrap();
    let alice_folder = alice_cfg.shared_folder(share_id).unwrap();
    assert_eq!(
        alice_folder
            .active_member_for_app_key(&alice_state.app_key_pubkey)
            .map(|m| m.role),
        Some(ShareRole::Editor)
    );
    assert!(iris_drive_core::guest_room::held_role(
        alice_folder,
        &alice_state.app_key_pubkey
    )
    .is_none());
    write_in_drive(alice.path(), "Alpha/AfterRemoval.txt", "Direct editor write");
    publish(alice.path());
    sync(owner.path());
    assert_eq!(
        read_in_drive(owner.path(), "Projects/Alpha/AfterRemoval.txt").as_deref(),
        Some("Direct editor write")
    );

    // Bob lost access completely when the edit link was removed.
    let bob_cfg = AppConfig::load_or_default(config_path_in(bob.path())).unwrap();
    let bob_folder = bob_cfg.shared_folder(share_id).unwrap();
    assert!(
        bob_folder
            .active_member_for_app_key(&bob_state.app_key_pubkey)
            .is_none()
    );
    assert!(
        iris_drive_core::guest_room::held_role(bob_folder, &bob_state.app_key_pubkey)
            .is_none()
    );
}
