#[allow(clippy::wildcard_imports)]
use super::*;

mod backup_check;
pub(crate) use backup_check::{check_backup_target, check_backups};

pub(crate) fn add_relay(model: &AppRef) {
    let relay = model.ui.relay_entry.text().trim().to_string();
    if relay.is_empty() {
        return;
    }
    match dispatch_desktop_action(NativeAppAction::AddRelay { url: relay }) {
        Ok(_) => {
            model.ui.relay_entry.set_text("");
            refresh(model);
        }
        Err(error) => model.ui.notice.set_text(&error),
    }
}

pub(crate) fn add_backup_target(model: &AppRef) {
    let target = model.ui.backup_entry.text().trim().to_string();
    if target.is_empty() {
        return;
    }
    let label = model.ui.backup_label_entry.text().trim().to_string();

    match dispatch_desktop_action(NativeAppAction::AddBackupTarget { target, label }) {
        Ok(_) => {
            model.ui.backup_entry.set_text("");
            model.ui.backup_label_entry.set_text("");
            refresh(model);
        }
        Err(error) => model.ui.notice.set_text(&error),
    }
}

pub(crate) fn sync_backups(model: &AppRef) {
    match dispatch_desktop_action(NativeAppAction::SyncBackups {
        target: String::new(),
    }) {
        Ok(_) => {
            model.ui.notice.set_text("Backups synced");
            refresh(model);
        }
        Err(error) => model.ui.notice.set_text(&error),
    }
}

pub(crate) fn remove_backup_target(model: &AppRef, target: String) {
    match dispatch_desktop_action(NativeAppAction::RemoveBackupTarget { target }) {
        Ok(_) => refresh(model),
        Err(error) => model.ui.notice.set_text(&error),
    }
}

pub(crate) fn create_share(model: &AppRef) {
    let source_path = normalized_share_source_input(model.ui.share_source_entry.text().as_str());
    if source_path.is_empty() {
        model.ui.notice.set_text("Folder path is required");
        return;
    }
    let Some(source_path) = share_source_path_for_create(model, &source_path) else {
        return;
    };

    match dispatch_desktop_action(NativeAppAction::CreateShare {
        source_path,
        display_name: String::new(),
    }) {
        Ok(_) => {
            model.ui.share_source_entry.set_text("");
            model.ui.notice.set_text("Share created");
            refresh(model);
        }
        Err(error) => model.ui.notice.set_text(&error),
    }
}

fn share_source_path_for_create(model: &AppRef, source_path: &str) -> Option<String> {
    match provider_entry_kind(source_path) {
        Ok(Some(kind)) if kind == "directory" => return Some(source_path.to_string()),
        Ok(Some(_)) => {
            model.ui.notice.set_text("Share source must be a folder");
            return None;
        }
        Ok(None) => {}
        Err(error) => {
            model.ui.notice.set_text(&error);
            return None;
        }
    }

    let created_path = default_created_share_source_path(source_path);
    match provider_entry_kind(&created_path) {
        Ok(Some(kind)) if kind == "directory" => Some(created_path),
        Ok(Some(_)) => {
            model
                .ui
                .notice
                .set_text(&format!("{created_path} is not a folder"));
            None
        }
        Ok(None) => {
            let args = vec![
                "provider".to_string(),
                "mkdir".to_string(),
                created_path.clone(),
            ];
            match run_idrive_owned(&args) {
                Ok(()) => Some(created_path),
                Err(error) => {
                    model.ui.notice.set_text(&error);
                    None
                }
            }
        }
        Err(error) => {
            model.ui.notice.set_text(&error);
            None
        }
    }
}

fn provider_entry_kind(path: &str) -> Result<Option<String>, String> {
    let output = run_idrive_output(["provider", "list"])?;
    let payload: serde_json::Value = serde_json::from_str(&output)
        .map_err(|error| format!("provider list returned invalid JSON: {error}"))?;
    let Some(entries) = payload.get("entries").and_then(serde_json::Value::as_array) else {
        return Ok(None);
    };
    Ok(entries.iter().find_map(|entry| {
        let entry_path = entry.get("path").and_then(serde_json::Value::as_str)?;
        if entry_path == path {
            entry
                .get("kind")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        } else {
            None
        }
    }))
}

fn default_created_share_source_path(source_path: &str) -> String {
    if source_path == "Shared" || source_path.starts_with("Shared/") {
        source_path.to_string()
    } else {
        format!("Shared/{source_path}")
    }
}

fn normalized_share_source_input(source_path: &str) -> String {
    source_path
        .trim()
        .replace('\\', "/")
        .trim_matches('/')
        .to_string()
}

pub(crate) fn accept_share_invite(model: &AppRef) {
    let invite = model.ui.share_invite_entry.text().trim().to_string();
    if invite.is_empty() {
        model.ui.notice.set_text("Paste a share link");
        return;
    }

    match dispatch_desktop_action(NativeAppAction::AcceptShareInvite { invite }) {
        Ok(_) => {
            model.ui.share_invite_entry.set_text("");
            model.ui.notice.set_text("Opening shared item");
            refresh(model);
        }
        Err(error) => model.ui.notice.set_text(&error),
    }
}

pub(crate) fn copy_last_share_invite(model: &AppRef) {
    match desktop_state() {
        Ok(state) if !state.ui.last_share_invite.is_empty() => {
            copy_text(model, &state.ui.last_share_invite, "Share invite copied")
        }
        Ok(_) => model.ui.notice.set_text("No invite available"),
        Err(error) => model.ui.notice.set_text(&error),
    }
}

pub(crate) fn copy_share_identity(model: &AppRef) {
    let display_name = desktop_state()
        .ok()
        .and_then(|state| state.ui.profile.map(|profile| profile.app_key_label))
        .unwrap_or_default();
    match dispatch_desktop_action(NativeAppAction::ExportShareRecipientEvidence { display_name }) {
        Ok(state) if !state.ui.last_share_recipient_evidence.is_empty() => copy_text(
            model,
            &state.ui.last_share_recipient_evidence,
            "Share identity copied",
        ),
        Ok(_) => model.ui.notice.set_text("Share identity unavailable"),
        Err(error) => model.ui.notice.set_text(&error),
    }
}

/// Issue or withdraw one permission without affecting the other links.
pub(crate) fn show_invite_share_member_dialog(
    model: &AppRef,
    share_id: String,
    share_name: String,
    location: String,
    contributors: Vec<iris_drive_app_core::state::UiLinkContributor>,
) {
    let dialog = dialog_window(&model.application, "Share", 420);

    let body = gtk::Box::new(gtk::Orientation::Vertical, 14);
    body.set_margin_top(18);
    body.set_margin_bottom(18);
    body.set_margin_start(18);
    body.set_margin_end(18);

    let title = gtk::Label::new(Some(&format!("Share “{share_name}”")));
    title.add_css_class("title-2");
    title.set_xalign(0.0);
    body.append(&title);

    let permission_row = |label: &str, role: &'static str| {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let title = gtk::Label::new(Some(label));
        title.set_xalign(0.0);
        title.set_hexpand(true);
        let copy = pill_button("Create or copy");
        let remove = pill_button("Remove");
        for (button, removing) in [(&copy, false), (&remove, true)] {
            let model = Rc::clone(model);
            let id = share_id.clone();
            button.connect_clicked(move |button| {
                button.set_sensitive(false);
                let action = if removing {
                    NativeAppAction::RemoveShareJoinLink {
                        share_id: id.clone(),
                        role: role.into(),
                        keep_contributors: Vec::new(),
                    }
                } else {
                    NativeAppAction::CreateShareJoinLink {
                        share_id: id.clone(),
                        role: role.into(),
                    }
                };
                let button = button.clone();
                let model = Rc::clone(&model);
                glib::spawn_future_local(async move {
                    let result = gtk::gio::spawn_blocking(move || {
                        dispatch_desktop_action(action).map(|state| state.ui.last_share_invite)
                    })
                    .await;
                    match result {
                        Ok(Ok(_)) if removing => model.ui.notice.set_text("Link removed"),
                        Ok(Ok(url)) if !url.is_empty() => copy_text(&model, &url, "Link copied"),
                        Ok(Err(error)) => model.ui.notice.set_text(&error),
                        _ => model.ui.notice.set_text("Link unavailable"),
                    }
                    button.set_sensitive(true);
                });
            });
        }
        row.append(&title);
        row.append(&copy);
        row.append(&remove);
        row
    };
    let path = location.to_lowercase();
    let form = path.ends_with(".irisform");
    body.append(&permission_row(
        if form { "Respond" } else { "View" },
        "reader",
    ));
    if [".irisdoc", ".irissheet", ".irisslides"]
        .iter()
        .any(|suffix| path.ends_with(suffix))
    {
        body.append(&permission_row("Comment", "commenter"));
    }
    if form {
        let collaborators = gtk::Expander::new(Some("Form collaborators"));
        collaborators.set_child(Some(&permission_row("Edit form", "editor")));
        body.append(&collaborators);
    } else {
        body.append(&permission_row("Edit", "editor"));
    }
    if !contributors.is_empty() {
        let heading = gtk::Label::new(Some("Edited via link"));
        heading.add_css_class("dim-label");
        heading.set_xalign(0.0);
        body.append(&heading);
        for contributor in &contributors {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let label = gtk::Label::new(Some(&contributor.name));
            label.set_xalign(0.0);
            label.set_hexpand(true);
            let promote = pill_button("Make editor");
            let model = Rc::clone(model);
            let id = share_id.clone();
            let profile_id = contributor.profile_id.clone();
            let contributor_name = contributor.name.clone();
            promote.connect_clicked(move |button| {
                button.set_sensitive(false);
                let action = NativeAppAction::PromoteLinkContributor {
                    share_id: id.clone(),
                    profile_id: profile_id.clone(),
                };
                let button = button.clone();
                let model = Rc::clone(&model);
                let contributor_name = contributor_name.clone();
                glib::spawn_future_local(async move {
                    let result = gtk::gio::spawn_blocking(move || dispatch_desktop_action(action))
                        .await;
                    match result {
                        Ok(Ok(_)) => {
                            model
                                .ui
                                .notice
                                .set_text(&format!("{contributor_name} is now an editor"));
                            button.set_label("Editor");
                        }
                        Ok(Err(error)) => {
                            model.ui.notice.set_text(&error);
                            button.set_sensitive(true);
                        }
                        Err(_) => button.set_sensitive(true),
                    }
                });
            });
            row.append(&label);
            row.append(&promote);
            body.append(&row);
        }
        let keep_remove = pill_button("Remove edit link & keep as editors");
        let model = Rc::clone(model);
        let id = share_id.clone();
        let keep_ids: Vec<String> = contributors.iter().map(|c| c.profile_id.clone()).collect();
        keep_remove.connect_clicked(move |button| {
            button.set_sensitive(false);
            let action = NativeAppAction::RemoveShareJoinLink {
                share_id: id.clone(),
                role: "editor".into(),
                keep_contributors: keep_ids.clone(),
            };
            let button = button.clone();
            let model = Rc::clone(&model);
            glib::spawn_future_local(async move {
                let result =
                    gtk::gio::spawn_blocking(move || dispatch_desktop_action(action)).await;
                match result {
                    Ok(Ok(_)) => model
                        .ui
                        .notice
                        .set_text("Edit link removed; contributors kept as editors"),
                    Ok(Err(error)) => {
                        model.ui.notice.set_text(&error);
                        button.set_sensitive(true);
                    }
                    Err(_) => button.set_sensitive(true),
                }
            });
        });
        body.append(&keep_remove);
    }

    let person_sep = gtk::Separator::new(gtk::Orientation::Horizontal);
    body.append(&person_sep);
    let person_heading = gtk::Label::new(Some("Invite by Nostr npub"));
    person_heading.set_xalign(0.0);
    body.append(&person_heading);
    let person_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let person_entry = gtk::Entry::new();
    person_entry.set_placeholder_text(Some("npub1... or nprofile1..."));
    person_entry.set_hexpand(true);
    let role_list = gtk::StringList::new(&["Editor", "Reader"]);
    let role_dropdown = gtk::DropDown::new(Some(role_list), gtk::Expression::NONE);
    let add_person_btn = pill_button("Add");
    {
        let model = Rc::clone(model);
        let id = share_id.clone();
        let entry = person_entry.clone();
        let dropdown = role_dropdown.clone();
        add_person_btn.connect_clicked(move |button| {
            let key = entry.text().trim().to_string();
            if key.is_empty() {
                return;
            }
            let role = if dropdown.selected() == 1 {
                "reader"
            } else {
                "editor"
            };
            button.set_sensitive(false);
            let action = NativeAppAction::AddSharePerson {
                share_id: id.clone(),
                pubkey: key,
                role: role.into(),
                display_name: String::new(),
            };
            let button = button.clone();
            let entry = entry.clone();
            let model = Rc::clone(&model);
            glib::spawn_future_local(async move {
                let result =
                    gtk::gio::spawn_blocking(move || dispatch_desktop_action(action)).await;
                match result {
                    Ok(Ok(_)) => {
                        entry.set_text("");
                        model.ui.notice.set_text("Person added to share");
                    }
                    Ok(Err(error)) => model.ui.notice.set_text(&error),
                    Err(_) => model.ui.notice.set_text("Could not add person"),
                }
                button.set_sensitive(true);
            });
        });
    }
    person_row.append(&person_entry);
    person_row.append(&role_dropdown);
    person_row.append(&add_person_btn);
    body.append(&person_row);
    let done = pill_button("Done");
    let window = dialog.clone();
    done.connect_clicked(move |_| window.close());
    body.append(&done);
    dialog.set_child(Some(&body));
    dialog.present();
}

pub(crate) fn repair_share_wraps(model: &AppRef, share_id: String) {
    match dispatch_desktop_action(NativeAppAction::RepairShareWraps { share_id }) {
        Ok(_) => {
            model.ui.notice.set_text("Share wraps repaired");
            refresh(model);
        }
        Err(error) => model.ui.notice.set_text(&error),
    }
}

pub(crate) fn add_share_shortcut(model: &AppRef, share_id: String) {
    match dispatch_desktop_action(NativeAppAction::AddShareShortcut {
        share_id,
        path: String::new(),
        parent: String::new(),
        target_path: String::new(),
    }) {
        Ok(_) => {
            model.ui.notice.set_text("Added to My Drive");
            refresh(model);
        }
        Err(error) => model.ui.notice.set_text(&error),
    }
}

pub(crate) fn cancel_share_join(model: &AppRef, share_id: String) {
    match dispatch_desktop_action(NativeAppAction::CancelShareJoin { share_id }) {
        Ok(_) => {
            model.ui.notice.set_text("No longer waiting to join");
            refresh(model);
        }
        Err(error) => model.ui.notice.set_text(&error),
    }
}

pub(crate) fn remove_share_from_my_drive(model: &AppRef, share_id: String) {
    match dispatch_desktop_action(NativeAppAction::RemoveShareShortcuts { share_id }) {
        Ok(_) => {
            model
                .ui
                .notice
                .set_text("Removed from My Drive. It stays under Shares.");
            refresh(model);
        }
        Err(error) => model.ui.notice.set_text(&error),
    }
}

pub(crate) fn open_share_folder(model: &AppRef, provider_path: String) {
    if !ensure_daemon_running(model) {
        model.ui.notice.set_text("Could not start sync");
        return;
    }

    let Some(folder) = wait_for_mounted_dir(Duration::from_secs(3)) else {
        model.ui.notice.set_text("Drive mount unavailable");
        return;
    };
    let local_path = provider_path
        .split('/')
        .filter(|segment| !segment.is_empty())
        .fold(folder, |path, segment| path.join(segment));
    open_path(&local_path);
}

pub(crate) fn show_delete_share_dialog(
    model: &AppRef,
    share_id: String,
    display_name: String,
    owned: bool,
) {
    let (heading, confirm, detail) = if owned {
        (
            "Stop sharing?",
            "Stop Sharing",
            format!(
                "“{display_name}” stays in your My Drive. People you shared it with keep what they have and get no further changes."
            ),
        )
    } else {
        (
            "Leave shared folder?",
            "Leave",
            format!(
                "“{display_name}” is removed from this computer. You can join again with a link."
            ),
        )
    };
    let dialog = dialog_window(&model.application, confirm, 380);

    let body = gtk::Box::new(gtk::Orientation::Vertical, 14);
    body.set_margin_top(18);
    body.set_margin_bottom(18);
    body.set_margin_start(18);
    body.set_margin_end(18);

    let title = gtk::Label::new(Some(heading));
    title.add_css_class("title-2");
    title.set_xalign(0.0);
    body.append(&title);

    let message = gtk::Label::new(Some(&detail));
    message.add_css_class("iris-muted");
    message.set_xalign(0.0);
    message.set_wrap(true);
    body.append(&message);

    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    buttons.set_halign(gtk::Align::End);
    let cancel = pill_button("Cancel");
    let delete = pill_button(confirm);
    delete.add_css_class("destructive-action");
    buttons.append(&cancel);
    buttons.append(&delete);
    body.append(&buttons);

    {
        let dialog = dialog.clone();
        cancel.connect_clicked(move |_| dialog.close());
    }
    {
        let model = Rc::clone(model);
        let dialog = dialog.clone();
        delete.connect_clicked(move |_| {
            match dispatch_desktop_action(NativeAppAction::DeleteShare {
                share_id: share_id.clone(),
            }) {
                Ok(_) => {
                    model.ui.notice.set_text("Share deleted");
                    refresh(&model);
                    dialog.close();
                }
                Err(error) => model.ui.notice.set_text(&error),
            }
        });
    }

    dialog.set_child(Some(&body));
    dialog.present();
}

pub(crate) fn show_revoke_share_member_dialog(
    model: &AppRef,
    share_id: String,
    profile_id: String,
    member_name: &str,
    share_name: &str,
) {
    let dialog = dialog_window(&model.application, "Remove access", 380);

    let body = gtk::Box::new(gtk::Orientation::Vertical, 14);
    body.set_margin_top(18);
    body.set_margin_bottom(18);
    body.set_margin_start(18);
    body.set_margin_end(18);

    let title = gtk::Label::new(Some("Remove access?"));
    title.add_css_class("title-2");
    title.set_xalign(0.0);
    body.append(&title);

    let message = gtk::Label::new(Some(&format!(
        "{member_name} will no longer get changes to \u{201c}{share_name}\u{201d}."
    )));
    message.add_css_class("iris-muted");
    message.set_xalign(0.0);
    message.set_wrap(true);
    body.append(&message);

    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    buttons.set_halign(gtk::Align::End);
    let cancel = pill_button("Cancel");
    let revoke = pill_button("Remove");
    revoke.add_css_class("destructive-action");
    buttons.append(&cancel);
    buttons.append(&revoke);
    body.append(&buttons);

    {
        let dialog = dialog.clone();
        cancel.connect_clicked(move |_| dialog.close());
    }
    {
        let model = Rc::clone(model);
        let dialog = dialog.clone();
        revoke.connect_clicked(move |_| {
            match dispatch_desktop_action(NativeAppAction::RevokeShareMember {
                share_id: share_id.clone(),
                profile_id: profile_id.clone(),
                reason: String::new(),
            }) {
                Ok(_) => {
                    model.ui.notice.set_text("Access removed");
                    refresh(&model);
                    dialog.close();
                }
                Err(error) => model.ui.notice.set_text(&error),
            }
        });
    }

    dialog.set_child(Some(&body));
    dialog.present();
}

pub(crate) fn set_local_nhash_resolver(model: &AppRef, enabled: bool) {
    let command = if enabled { "enable" } else { "disable" };
    match run_idrive(["nhash-resolver", command]) {
        Ok(()) => {
            restart_daemon(model);
            model.ui.notice.set_text(if enabled {
                "Local resolver enabled"
            } else {
                "Local resolver disabled"
            });
            refresh(model);
        }
        Err(error) => model.ui.notice.set_text(&error),
    }
}

pub(crate) fn set_launch_on_startup(model: &AppRef, enabled: bool) {
    match configure_launch_on_startup(enabled) {
        Ok(()) => match dispatch_desktop_action(NativeAppAction::SetLaunchOnStartup { enabled }) {
            Ok(_) => {
                model.launch_on_startup_synced.set(Some(enabled));
                model.ui.notice.set_text(if enabled {
                    "Launch on startup enabled"
                } else {
                    "Launch on startup disabled"
                });
                refresh(model);
            }
            Err(error) => model.ui.notice.set_text(&error),
        },
        Err(error) => model.ui.notice.set_text(&error),
    }
}

pub(crate) fn reset_relays(model: &AppRef) {
    match dispatch_desktop_action(NativeAppAction::ResetRelays) {
        Ok(_) => refresh(model),
        Err(error) => model.ui.notice.set_text(&error),
    }
}

pub(crate) enum LogoutPrompt {
    Profile,
    PendingRequest,
}

pub(crate) fn confirm_logout(model: &AppRef, prompt: LogoutPrompt) {
    let Some(window) = model.application.active_window() else {
        return;
    };
    let (heading, body, cancel, confirm) = match prompt {
        LogoutPrompt::Profile => (
            "Log out of Iris Drive?",
            "This removes your local Drive profile from this computer.",
            "Cancel",
            "Log out",
        ),
        LogoutPrompt::PendingRequest => (
            "Cancel this sign-in request?",
            "You’ll need a new request to link this device.",
            "Keep waiting",
            "Cancel request",
        ),
    };
    let dialog = adw::AlertDialog::builder()
        .heading(heading)
        .body(body)
        .close_response("cancel")
        .default_response("cancel")
        .build();
    dialog.add_responses(&[("cancel", cancel), ("confirm", confirm)]);
    dialog.set_response_appearance("confirm", adw::ResponseAppearance::Destructive);
    let model = Rc::clone(model);
    dialog.choose(&window, None::<&gio::Cancellable>, move |response| {
        if response == "confirm" {
            logout(&model);
        }
    });
}

fn logout(model: &AppRef) {
    stop_daemon(model);
    match dispatch_desktop_action(NativeAppAction::Logout) {
        Ok(_) => {
            *model.setup_screen.borrow_mut() = SetupScreen::Welcome;
            model.ui.notice.set_text("Logged out");
            refresh(model);
        }
        Err(error) => model.ui.notice.set_text(&error),
    }
}

pub(crate) fn show_add_recovery_key_dialog(model: &AppRef) {
    let dialog = dialog_window(&model.application, "Add Recovery Key", 420);

    let body = gtk::Box::new(gtk::Orientation::Vertical, 14);
    body.set_margin_top(18);
    body.set_margin_bottom(18);
    body.set_margin_start(18);
    body.set_margin_end(18);

    let notice = gtk::Label::new(None);
    notice.add_css_class("iris-muted");
    notice.set_xalign(0.0);
    notice.set_wrap(true);

    render_recovery_key_choices(model, &dialog, &body, &notice);
    dialog.set_child(Some(&body));
    dialog.present();
}

fn reset_recovery_key_dialog_body(body: &gtk::Box, notice: &gtk::Label, title: &str) {
    clear_box(body);
    let header = gtk::Label::new(Some(title));
    header.add_css_class("title-2");
    header.set_xalign(0.0);
    body.append(&header);
    body.append(notice);
}

fn dialog_button_row(buttons: &[gtk::Button]) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.set_halign(gtk::Align::End);
    for button in buttons {
        row.append(button);
    }
    row
}

fn render_recovery_key_choices(
    model: &AppRef,
    dialog: &gtk::Window,
    body: &gtk::Box,
    notice: &gtk::Label,
) {
    reset_recovery_key_dialog_body(body, notice, "Add Recovery Key");
    notice.set_text("");

    let generate = primary_button("Generate New");
    let import = pill_button("Import Existing");
    let cancel = pill_button("Cancel");

    {
        let model = Rc::clone(model);
        let dialog = dialog.clone();
        let body = body.clone();
        let notice = notice.clone();
        generate.connect_clicked(move |_| {
            render_generated_recovery_key(&model, &dialog, &body, &notice);
        });
    }
    {
        let model = Rc::clone(model);
        let dialog = dialog.clone();
        let body = body.clone();
        let notice = notice.clone();
        import.connect_clicked(move |_| {
            render_import_recovery_key(&model, &dialog, &body, &notice);
        });
    }
    {
        let dialog = dialog.clone();
        cancel.connect_clicked(move |_| dialog.close());
    }

    body.append(&generate);
    body.append(&import);
    body.append(&dialog_button_row(&[cancel]));
}

fn render_generated_recovery_key(
    model: &AppRef,
    dialog: &gtk::Window,
    body: &gtk::Box,
    notice: &gtk::Label,
) {
    let generated = Rc::new(iris_drive_app_core::generate_recovery_key());
    if !generated.error.trim().is_empty()
        || generated.words.len() != RECOVERY_PHRASE_WORD_COUNT
        || generated.recovery_pubkey.trim().is_empty()
    {
        reset_recovery_key_dialog_body(body, notice, "Generate Recovery Key");
        notice.set_text(if generated.error.trim().is_empty() {
            "Recovery key generation failed"
        } else {
            generated.error.trim()
        });
        let back = pill_button("Back");
        let close = pill_button("Close");
        {
            let model = Rc::clone(model);
            let dialog = dialog.clone();
            let body = body.clone();
            let notice = notice.clone();
            back.connect_clicked(move |_| {
                render_recovery_key_choices(&model, &dialog, &body, &notice);
            });
        }
        {
            let dialog = dialog.clone();
            close.connect_clicked(move |_| dialog.close());
        }
        body.append(&dialog_button_row(&[back, close]));
        return;
    }

    reset_recovery_key_dialog_body(body, notice, "Generate Recovery Key");
    notice.set_text("Write down each word. Iris Drive will only save the public recovery key.");

    let word_index = Rc::new(Cell::new(0_usize));
    let word_label = gtk::Label::new(None);
    word_label.add_css_class("iris-field-name");
    word_label.set_xalign(0.0);
    body.append(&word_label);

    let word_value = gtk::Label::new(None);
    word_value.add_css_class("title-1");
    word_value.set_halign(gtk::Align::Center);
    word_value.set_margin_top(4);
    word_value.set_margin_bottom(10);
    body.append(&word_value);

    let cancel = pill_button("Cancel");
    let back = pill_button("Back");
    let next = primary_button("Next");
    body.append(&dialog_button_row(&[
        cancel.clone(),
        back.clone(),
        next.clone(),
    ]));

    let update = {
        let generated = Rc::clone(&generated);
        let word_index = Rc::clone(&word_index);
        let word_label = word_label.clone();
        let word_value = word_value.clone();
        let back = back.clone();
        let next = next.clone();
        move || {
            let index = word_index.get().min(RECOVERY_PHRASE_WORD_COUNT - 1);
            word_label.set_text(&format!(
                "Word {} of {}",
                index + 1,
                RECOVERY_PHRASE_WORD_COUNT
            ));
            word_value.set_text(generated.words.get(index).map_or("", String::as_str));
            back.set_sensitive(index > 0);
            next.set_label(if index == RECOVERY_PHRASE_WORD_COUNT - 1 {
                "Add Recovery Key"
            } else {
                "Next"
            });
        }
    };
    update();

    {
        let dialog = dialog.clone();
        cancel.connect_clicked(move |_| dialog.close());
    }
    {
        let word_index = Rc::clone(&word_index);
        let update = update.clone();
        back.connect_clicked(move |_| {
            word_index.set(word_index.get().saturating_sub(1));
            update();
        });
    }
    {
        let model = Rc::clone(model);
        let dialog = dialog.clone();
        let notice = notice.clone();
        let generated = Rc::clone(&generated);
        let word_index = Rc::clone(&word_index);
        next.connect_clicked(move |button| {
            if word_index.get() >= RECOVERY_PHRASE_WORD_COUNT - 1 {
                button.set_sensitive(false);
                match add_recovery_device_pubkey(&model, &generated.recovery_pubkey) {
                    Ok(()) => {
                        model.ui.notice.set_text("Recovery key added");
                        refresh(&model);
                        dialog.close();
                    }
                    Err(error) => {
                        notice.set_text(&error);
                        button.set_sensitive(true);
                    }
                }
            } else {
                word_index.set((word_index.get() + 1).min(RECOVERY_PHRASE_WORD_COUNT - 1));
                update();
            }
        });
    }
}

fn render_import_recovery_key(
    model: &AppRef,
    dialog: &gtk::Window,
    body: &gtk::Box,
    notice: &gtk::Label,
) {
    reset_recovery_key_dialog_body(body, notice, "Import Recovery Key");
    notice.set_text("Enter the recovery phrase one word at a time.");

    let words = Rc::new(RefCell::new(vec![
        String::new();
        RECOVERY_PHRASE_WORD_COUNT
    ]));
    let word_index = Rc::new(Cell::new(0_usize));
    let word_label = gtk::Label::new(None);
    word_label.add_css_class("iris-field-name");
    word_label.set_xalign(0.0);
    body.append(&word_label);

    let word_entry = setup_entry("Word");
    body.append(&word_entry);

    let cancel = pill_button("Cancel");
    let back = pill_button("Back");
    let next = primary_button("Next");
    body.append(&dialog_button_row(&[
        cancel.clone(),
        back.clone(),
        next.clone(),
    ]));

    let update_buttons = {
        let words = Rc::clone(&words);
        let word_index = Rc::clone(&word_index);
        let word_label = word_label.clone();
        let word_entry = word_entry.clone();
        let back = back.clone();
        let next = next.clone();
        move || {
            let index = word_index.get().min(RECOVERY_PHRASE_WORD_COUNT - 1);
            word_label.set_text(&format!(
                "Word {} of {}",
                index + 1,
                RECOVERY_PHRASE_WORD_COUNT
            ));
            back.set_sensitive(index > 0);
            next.set_label(if index == RECOVERY_PHRASE_WORD_COUNT - 1 {
                "Add Recovery Key"
            } else {
                "Next"
            });
            let current = word_entry.text().trim().to_string();
            let complete = if index < RECOVERY_PHRASE_WORD_COUNT - 1 {
                !current.is_empty()
            } else {
                let words = words.borrow();
                words.iter().enumerate().all(|(word_i, word)| {
                    if word_i == index {
                        !current.is_empty()
                    } else {
                        !word.trim().is_empty()
                    }
                })
            };
            next.set_sensitive(complete);
        }
    };

    let render_word = {
        let words = Rc::clone(&words);
        let word_index = Rc::clone(&word_index);
        let word_entry = word_entry.clone();
        let update_buttons = update_buttons.clone();
        move || {
            let index = word_index.get().min(RECOVERY_PHRASE_WORD_COUNT - 1);
            let word = words.borrow().get(index).cloned().unwrap_or_default();
            word_entry.set_text(&word);
            update_buttons();
        }
    };
    render_word();

    {
        let dialog = dialog.clone();
        cancel.connect_clicked(move |_| dialog.close());
    }
    {
        let words = Rc::clone(&words);
        let word_index = Rc::clone(&word_index);
        let word_entry = word_entry.clone();
        let render_word = render_word.clone();
        back.connect_clicked(move |_| {
            let index = word_index.get().min(RECOVERY_PHRASE_WORD_COUNT - 1);
            words.borrow_mut()[index] = word_entry.text().trim().to_lowercase();
            word_index.set(index.saturating_sub(1));
            render_word();
            word_entry.grab_focus();
        });
    }
    {
        let words = Rc::clone(&words);
        let word_index = Rc::clone(&word_index);
        let word_entry = word_entry.clone();
        let update_buttons = update_buttons.clone();
        word_entry.connect_changed(move |entry| {
            let index = word_index.get().min(RECOVERY_PHRASE_WORD_COUNT - 1);
            words.borrow_mut()[index] = entry.text().trim().to_lowercase();
            update_buttons();
        });
    }
    {
        let model = Rc::clone(model);
        let dialog = dialog.clone();
        let notice = notice.clone();
        let words = Rc::clone(&words);
        let word_index = Rc::clone(&word_index);
        let word_entry = word_entry.clone();
        let word_entry_for_submit = word_entry.clone();
        let render_word = render_word.clone();
        let submit = move |button: &gtk::Button| {
            let index = word_index.get().min(RECOVERY_PHRASE_WORD_COUNT - 1);
            words.borrow_mut()[index] = word_entry_for_submit.text().trim().to_lowercase();
            if words.borrow()[index].trim().is_empty() {
                render_word();
                return;
            }
            if index < RECOVERY_PHRASE_WORD_COUNT - 1 {
                word_index.set((index + 1).min(RECOVERY_PHRASE_WORD_COUNT - 1));
                render_word();
                word_entry_for_submit.grab_focus();
                return;
            }

            let phrase = words
                .borrow()
                .iter()
                .map(|word| word.trim().to_lowercase())
                .collect::<Vec<_>>()
                .join(" ");
            let recovery = iris_drive_app_core::recovery_pubkey_for_phrase(phrase);
            if !recovery.error.trim().is_empty() || recovery.recovery_pubkey.trim().is_empty() {
                notice.set_text(if recovery.error.trim().is_empty() {
                    "Recovery key import failed"
                } else {
                    recovery.error.trim()
                });
                return;
            }

            button.set_sensitive(false);
            match add_recovery_device_pubkey(&model, &recovery.recovery_pubkey) {
                Ok(()) => {
                    model.ui.notice.set_text("Recovery key added");
                    refresh(&model);
                    dialog.close();
                }
                Err(error) => {
                    notice.set_text(&error);
                    button.set_sensitive(true);
                }
            }
        };
        let submit = Rc::new(submit);
        {
            let submit = Rc::clone(&submit);
            next.connect_clicked(move |button| submit(button));
        }
        {
            let submit = Rc::clone(&submit);
            let next = next.clone();
            word_entry.connect_activate(move |_| submit(&next));
        }
    }

    word_entry.grab_focus();
}

fn add_recovery_device_pubkey(model: &AppRef, recovery_pubkey: &str) -> Result<(), String> {
    if recovery_pubkey.trim().is_empty() {
        return Err("Recovery key is required".to_string());
    }
    dispatch_desktop_action(NativeAppAction::AddRecoveryDevice {
        recovery_pubkey: recovery_pubkey.trim().to_string(),
    })?;
    restart_daemon(model);
    Ok(())
}

pub(crate) fn approve_device_values(model: &AppRef, device: String, label: String) -> bool {
    if device.trim().is_empty() {
        model.ui.notice.set_text("Device ID is required");
        return false;
    }

    let label = label.trim().to_string();

    match dispatch_desktop_action(NativeAppAction::ApproveDevice {
        request: device,
        label,
    }) {
        Ok(_) => {
            restart_daemon(model);
            model.ui.notice.set_text("Device approved");
            refresh(model);
            true
        }
        Err(error) => {
            model.ui.notice.set_text(&error);
            false
        }
    }
}

pub(crate) fn confirm_approve_device(model: &AppRef, request: String) {
    let request = request.trim().to_string();
    if request.is_empty() {
        model.ui.notice.set_text("Device request is required");
        return;
    }
    if !iris_drive_app_core::validate_device_approval_input(request.clone()).is_complete {
        model
            .ui
            .notice
            .set_text("Enter a complete request link or device ID.");
        return;
    }
    let Some(window) = model.application.active_window() else {
        queue_launch_input(&request);
        return;
    };
    let dialog = adw::AlertDialog::builder()
        .heading("Approve this device?")
        .body("This will add the joining device to Iris Drive.")
        .close_response("cancel")
        .default_response("approve")
        .build();
    dialog.add_responses(&[("cancel", "Cancel"), ("approve", "Approve")]);
    let model = Rc::clone(model);
    dialog.choose(&window, None::<&gio::Cancellable>, move |response| {
        if response == "approve" {
            approve_device_values(&model, request.clone(), String::new());
            model.ui.add_device_entry.set_text("");
        }
    });
}

pub(crate) fn show_delete_device_dialog(model: &AppRef, device_npub: String, label: String) {
    let dialog = dialog_window(&model.application, "Remove Device", 360);

    let body = gtk::Box::new(gtk::Orientation::Vertical, 14);
    body.set_margin_top(18);
    body.set_margin_bottom(18);
    body.set_margin_start(18);
    body.set_margin_end(18);

    let title = gtk::Label::new(Some("Remove Device?"));
    title.add_css_class("title-2");
    title.set_xalign(0.0);
    body.append(&title);

    let message = gtk::Label::new(Some(&format!(
        "Remove {label} from Iris Drive? This removes its access to future syncs."
    )));
    message.add_css_class("iris-muted");
    message.set_xalign(0.0);
    message.set_wrap(true);
    body.append(&message);

    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    buttons.set_halign(gtk::Align::End);
    let cancel = pill_button("Cancel");
    let delete = pill_button("Remove");
    delete.add_css_class("destructive-action");
    buttons.append(&cancel);
    buttons.append(&delete);
    body.append(&buttons);

    {
        let dialog = dialog.clone();
        cancel.connect_clicked(move |_| dialog.close());
    }
    {
        let model = Rc::clone(model);
        let dialog = dialog.clone();
        delete.connect_clicked(move |_| match delete_device(&device_npub) {
            Ok(()) => {
                restart_daemon(&model);
                model.ui.notice.set_text("Device removed");
                refresh(&model);
                dialog.close();
            }
            Err(error) => model.ui.notice.set_text(&error),
        });
    }

    dialog.set_child(Some(&body));
    dialog.present();
}

pub(crate) fn show_rename_device_dialog(model: &AppRef, device_npub: String, label: String) {
    let dialog = dialog_window(&model.application, "Rename Device", 360);

    let body = gtk::Box::new(gtk::Orientation::Vertical, 14);
    body.set_margin_top(18);
    body.set_margin_bottom(18);
    body.set_margin_start(18);
    body.set_margin_end(18);

    let title = gtk::Label::new(Some("Rename Device"));
    title.add_css_class("title-2");
    title.set_xalign(0.0);
    body.append(&title);

    let name = setup_entry("Device name");
    name.set_text(&label);
    body.append(&name);

    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    buttons.set_halign(gtk::Align::End);
    let cancel = pill_button("Cancel");
    let save = primary_button("Save");
    buttons.append(&cancel);
    buttons.append(&save);
    body.append(&buttons);

    {
        let dialog = dialog.clone();
        cancel.connect_clicked(move |_| dialog.close());
    }

    let save_action = Rc::new({
        let model = Rc::clone(model);
        let dialog = dialog.clone();
        let device_npub = device_npub.clone();
        let name = name.clone();
        move || match rename_device(&device_npub, name.text().trim()) {
            Ok(()) => {
                model.ui.notice.set_text("Device renamed");
                refresh(&model);
                dialog.close();
            }
            Err(error) => model.ui.notice.set_text(&error),
        }
    });

    {
        let save_action = Rc::clone(&save_action);
        save.connect_clicked(move |_| save_action());
    }
    {
        let save_action = Rc::clone(&save_action);
        name.connect_activate(move |_| save_action());
    }

    dialog.set_child(Some(&body));
    dialog.present();
}

pub(crate) fn open_drive_folder(model: &AppRef) {
    if !ensure_daemon_running(model) {
        model.ui.notice.set_text("Could not start sync");
        return;
    }

    let Some(folder) = wait_for_mounted_dir(Duration::from_secs(3)) else {
        model.ui.notice.set_text("Drive mount unavailable");
        return;
    };
    open_path(&folder);
}

pub(crate) fn wait_for_mounted_dir(timeout: Duration) -> Option<PathBuf> {
    let deadline = std::time::Instant::now() + timeout;
    while std::time::Instant::now() < deadline {
        if let Ok(state) = desktop_state()
            && let Some(folder) = mounted_dir(&state)
        {
            return Some(folder);
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    None
}

pub(crate) fn copy_snapshot_link(model: &AppRef) {
    match current_snapshot_link() {
        Ok(link) => copy_text(model, &link, "drive.iris.to link copied"),
        Err(error) => model.ui.notice.set_text(&error),
    }
}

pub(crate) fn copy_caldav_url(model: &AppRef) {
    match current_caldav_url() {
        Ok(link) => copy_text(model, &link, "CalDAV URL copied"),
        Err(error) => model.ui.notice.set_text(&error),
    }
}

pub(crate) fn copy_account_key(model: &AppRef, key: &str) {
    match current_account_value(key) {
        Ok(value) => {
            copy_text(model, &value, "Device ID copied");
        }
        Err(error) => model.ui.notice.set_text(&error),
    }
}

pub(crate) fn copy_text(model: &AppRef, value: &str, message: &str) {
    if let Some(display) = gtk::gdk::Display::default() {
        display.clipboard().set_text(value);
        model.ui.notice.set_text(message);
    } else {
        model.ui.notice.set_text("Clipboard unavailable");
    }
}

pub(crate) fn show_recovery_phrase_dialog(model: &AppRef) {
    let export =
        iris_drive_app_core::export_recovery_secret(app_config_dir().display().to_string());
    let dialog = dialog_window(&model.application, "Recovery phrase", 420);

    let body = gtk::Box::new(gtk::Orientation::Vertical, 14);
    body.set_margin_top(18);
    body.set_margin_bottom(18);
    body.set_margin_start(18);
    body.set_margin_end(18);

    let title = gtk::Label::new(Some("Recovery phrase"));
    title.add_css_class("title-2");
    title.set_xalign(0.0);
    body.append(&title);

    if !export.error.trim().is_empty() {
        let error = gtk::Label::new(Some(&export.error));
        error.add_css_class("iris-muted");
        error.set_xalign(0.0);
        error.set_wrap(true);
        body.append(&error);
    } else {
        let word_index = Rc::new(Cell::new(0_usize));
        let word_label =
            gtk::Label::new(Some(&format!("Word 1 of {}", RECOVERY_PHRASE_WORD_COUNT)));
        word_label.add_css_class("iris-field-name");
        word_label.set_xalign(0.0);
        body.append(&word_label);

        let word_value = gtk::Label::new(Some(export.words.first().map_or("", String::as_str)));
        word_value.add_css_class("title-1");
        word_value.set_halign(gtk::Align::Center);
        word_value.set_margin_top(4);
        word_value.set_margin_bottom(10);
        body.append(&word_value);

        let nav = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        nav.set_halign(gtk::Align::End);
        let back = pill_button("Back");
        let next = primary_button("Next");
        nav.append(&back);
        nav.append(&next);
        body.append(&nav);

        let copy_buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let copy_phrase = pill_button("Copy recovery phrase");
        let copy_key = pill_button("Copy secret key");
        copy_buttons.append(&copy_phrase);
        copy_buttons.append(&copy_key);
        body.append(&copy_buttons);

        let update = {
            let export = export.clone();
            let word_index = Rc::clone(&word_index);
            let word_label = word_label.clone();
            let word_value = word_value.clone();
            let back = back.clone();
            let next = next.clone();
            move || {
                let index = word_index.get().min(RECOVERY_PHRASE_WORD_COUNT - 1);
                word_label.set_text(&format!(
                    "Word {} of {}",
                    index + 1,
                    RECOVERY_PHRASE_WORD_COUNT
                ));
                word_value.set_text(export.words.get(index).map_or("", String::as_str));
                back.set_sensitive(index > 0);
                next.set_label(if index == RECOVERY_PHRASE_WORD_COUNT - 1 {
                    "Done"
                } else {
                    "Next"
                });
            }
        };
        update();

        {
            let word_index = Rc::clone(&word_index);
            let update = update.clone();
            back.connect_clicked(move |_| {
                word_index.set(word_index.get().saturating_sub(1));
                update();
            });
        }
        {
            let dialog = dialog.clone();
            let word_index = Rc::clone(&word_index);
            let update = update.clone();
            next.connect_clicked(move |_| {
                if word_index.get() >= RECOVERY_PHRASE_WORD_COUNT - 1 {
                    dialog.close();
                } else {
                    word_index.set((word_index.get() + 1).min(RECOVERY_PHRASE_WORD_COUNT - 1));
                    update();
                }
            });
        }
        {
            let model = Rc::clone(model);
            let phrase = export.recovery_phrase.clone();
            copy_phrase.connect_clicked(move |_| {
                copy_text(&model, &phrase, "Recovery phrase copied");
            });
        }
        {
            let model = Rc::clone(model);
            let secret_key = export.secret_key.clone();
            copy_key.connect_clicked(move |_| {
                copy_text(&model, &secret_key, "Secret key copied");
            });
        }
    }

    dialog.set_child(Some(&body));
    dialog.present();
}

pub(crate) fn open_snapshot_link(model: &AppRef) {
    match current_snapshot_link() {
        Ok(link) => open_uri(&link),
        Err(error) => model.ui.notice.set_text(&error),
    }
}

pub(crate) fn open_sites_portal(model: &AppRef) {
    match current_sites_portal_url() {
        Ok(link) => open_uri(&link),
        Err(error) => model.ui.notice.set_text(&error),
    }
}

pub(crate) fn current_snapshot_link() -> Result<String, String> {
    let state = desktop_state()?;
    snapshot_link(&state)
        .map(str::to_string)
        .ok_or_else(|| "No snapshot available".to_string())
}

pub(crate) fn current_sites_portal_url() -> Result<String, String> {
    let state = desktop_state()?;
    sites_portal_url(&state)
        .map(str::to_string)
        .ok_or_else(|| "Local resolver is disabled".to_string())
}

pub(crate) fn current_caldav_url() -> Result<String, String> {
    let state = desktop_state()?;
    caldav_url(&state)
        .map(str::to_string)
        .ok_or_else(|| "CalDAV URL unavailable".to_string())
}

pub(crate) fn current_account_value(key: &str) -> Result<String, String> {
    let state = desktop_state()?;
    let account = profile(&state).ok_or_else(|| "No account key available".to_string())?;
    match key {
        "app_key_npub" | "current_app_key_npub" => Ok(account.current_app_key_npub.clone()),
        "device_npub" => Ok(account.current_app_key_npub.clone()),
        _ => Err("No account key available".to_string()),
    }
}
