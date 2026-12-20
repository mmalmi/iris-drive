use std::cell::{Cell, RefCell};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, mpsc};
use std::time::Duration;

use adw::prelude::*;
use gtk::{gio, glib};
use iris_drive_app_core::desktop_update::{
    ACTION_INSTALL, ACTION_VIEW, DesktopUpdateView, UpdateRequest, desktop_update,
    desktop_update_restore_download,
};
use iris_drive_app_core::{
    LinkInputClassification, NativeAppAction, NativeAppState, UiState, classify_link_input,
};

mod actions;
mod daemon_control;
mod data;
mod device_storage;
mod dialogs;
mod platform;
mod refresh;
mod render;
mod setup;
mod tray;
mod ui;
mod updater;
mod widgets;

use actions::*;
use daemon_control::*;
use data::*;
use device_storage::*;
use dialogs::*;
use platform::*;
use refresh::*;
use render::*;
use setup::*;
use tray::*;
use ui::*;
use widgets::*;

const APP_ID: &str = "to.iris.drive";
const RECOVERY_PHRASE_WORD_COUNT: usize = 12;

thread_local! {
    static TRAY_APP_HOLD: RefCell<Option<gio::ApplicationHoldGuard>> = const { RefCell::new(None) };
    static APP_INSTANCE_LOCK: RefCell<Option<AppInstanceLock>> = const { RefCell::new(None) };
    static ACTIVE_MODEL: RefCell<Option<AppRef>> = const { RefCell::new(None) };
    static PENDING_LAUNCH_INPUTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

#[derive(Clone)]
struct Ui {
    sidebar: gtk::Box,
    update_bar: gtk::Box,
    update_auto_check: gtk::CheckButton,
    update_auto_download: gtk::CheckButton,
    update_download_button: gtk::Button,
    update_check_button: gtk::Button,
    update_settings_progress: gtk::Box,
    update_status: gtk::Label,
    setup: gtk::Box,
    stack: gtk::Stack,
    sidebar_online: gtk::Label,
    main_view: gtk::ScrolledWindow,
    main: gtk::Box,
    drive_title: gtk::Label,
    drive_message: gtk::Label,
    status_pill: gtk::Label,
    nav_badges: Vec<(String, gtk::Label, gtk::Label)>,
    status: gtk::Label,
    folder: gtk::Label,
    snapshot: gtk::Label,
    files: gtk::Label,
    storage: gtk::Label,
    devices: gtk::Label,
    account_device: gtk::Label,
    account_authorization: gtk::Label,
    approve_box: gtk::Box,
    add_device_expander: gtk::Expander,
    add_device_requests: gtk::ListBox,
    add_device_entry: gtk::Entry,
    add_recovery_key_button: gtk::Button,
    notice: gtk::Label,
    drives: gtk::ListBox,
    peers: gtk::ListBox,
    device_storage: DeviceStorageSection,
    backups: gtk::ListBox,
    shares: gtk::ListBox,
    share_pages: gtk::Stack,
    share_people: gtk::ListBox,
    last_invite_grid: gtk::Grid,
    fips: gtk::ListBox,
    relays: gtk::ListBox,
    blossom: gtk::ListBox,
    tray_on_close: gtk::CheckButton,
    launch_on_startup: gtk::CheckButton,
    local_nhash_resolver: gtk::CheckButton,
    open_sites_portal_button: gtk::Button,
    caldav_url: gtk::Label,
    caldav_server_path: gtk::Label,
    caldav_port: gtk::Label,
    copy_caldav_url_button: gtk::Button,
    recovery_phrase_button: gtk::Button,
    logout_button: gtk::Button,
    relay_entry: gtk::Entry,
    backup_entry: gtk::Entry,
    backup_label_entry: gtk::Entry,
    share_source_entry: gtk::Entry,
    share_invite_entry: gtk::Entry,
    create_share_button: gtk::Button,
    accept_share_invite_button: gtk::Button,
    last_share_invite: gtk::Label,
    copy_last_share_invite_button: gtk::Button,
    copy_share_identity_button: gtk::Button,
    init_button: gtk::Button,
    folder_button: gtk::Button,
    copy_snapshot_button: gtk::Button,
    open_snapshot_button: gtk::Button,
    start_button: gtk::Button,
    stop_button: gtk::Button,
}

struct AppModel {
    application: adw::Application,
    ui: Ui,
    daemon: RefCell<Option<Child>>,
    setup_screen: RefCell<SetupScreen>,
    setup_username: RefCell<String>,
    setup_recovery_words: RefCell<Vec<String>>,
    setup_recovery_word_index: Cell<usize>,
    tray: RefCell<Option<TrayServiceHandle>>,
    tray_available: Cell<bool>,
    settings_refreshing: Cell<bool>,
    update: RefCell<updater::UpdateState>,
    update_watch: RefCell<Option<iris_drive_core::updater::AppUpdateWatch>>,
    update_generation: Cell<u64>,
    update_sender: mpsc::Sender<updater::UpdateEvent>,
    update_receiver: RefCell<mpsc::Receiver<updater::UpdateEvent>>,
    backup_check_sender: mpsc::Sender<BackupCheckEvent>,
    backup_check_receiver: RefCell<mpsc::Receiver<BackupCheckEvent>>,
    backup_checking: Cell<bool>,
    tray_sync_running: Arc<AtomicBool>,
    closed_to_tray: Cell<bool>,
    launch_on_startup_synced: Cell<Option<bool>>,
    selected_share: RefCell<String>,
    last_rendered_state: RefCell<Option<(NativeAppState, bool)>>,
    last_periodic_refresh_stamp: RefCell<Option<String>>,
    update_progress_polling: Cell<bool>,
    retired: Cell<bool>,
    quit_requested: Cell<bool>,
}

type AppRef = Rc<AppModel>;

enum BackupCheckEvent {
    Progress { checked: usize, total: usize },
    Finished(Result<String, String>),
}

#[cfg(target_os = "linux")]
type TrayServiceHandle = ksni::blocking::Handle<IrisDriveTray>;

#[cfg(not(target_os = "linux"))]
type TrayServiceHandle = ();

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SetupScreen {
    Welcome,
    Create,
    CreatePhoto,
    RestoreOptions,
    RestorePhrase,
    RestoreSecretKey,
    RemoteSigner,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TrayCommand {
    Show,
    OpenDriveFolder,
    StartSync,
    StopSync,
    Quit,
}

fn main() -> glib::ExitCode {
    if idrive::invoked_as_idrive(std::env::args_os().next().as_deref()) {
        idrive::mark_bundled_runtime();
        return glib::ExitCode::from(i32::from(idrive::main_entry_status()));
    }

    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_OPEN | gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();
    app.connect_startup(|app| {
        match AppInstanceLock::acquire() {
            Ok(lock) => {
                APP_INSTANCE_LOCK.with(|slot| {
                    *slot.borrow_mut() = Some(lock);
                });
            }
            Err(error) => {
                eprintln!("{error}");
                app.quit();
                return;
            }
        }
        gtk::Window::set_default_icon_name("iris-drive");
        install_css();
    });
    app.connect_activate(|app| {
        if let Some(window) = app.active_window() {
            window.present();
            return;
        }
        build_ui(app, true);
    });
    app.connect_open(|app, files, _hint| {
        if app.active_window().is_none() {
            build_ui(app, true);
        }
        for file in files {
            handle_launch_input(&file.uri());
        }
        if let Some(window) = app.active_window() {
            window.present();
        }
    });
    app.connect_command_line(|app, command_line| {
        let mut present = true;
        for arg in command_line.arguments() {
            let arg = arg.to_string_lossy();
            if arg == HIDDEN_LAUNCH_ARG {
                present = false;
                continue;
            }
            if arg.starts_with("iris-drive://") || arg.starts_with("https://drive.iris.to/") {
                handle_launch_input(&arg);
                present = true;
            }
        }
        if let Some(window) = app.active_window() {
            if present {
                window.present();
            }
        } else {
            build_ui(app, present);
        }
        glib::ExitCode::SUCCESS.into()
    });
    app.run()
}

fn register_active_model(model: &AppRef) {
    ACTIVE_MODEL.with(|slot| {
        *slot.borrow_mut() = Some(Rc::clone(model));
    });
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LaunchInputDelivery {
    Apply,
    Queue,
}

fn launch_input_delivery(has_active_model: bool, has_active_window: bool) -> LaunchInputDelivery {
    if has_active_model && has_active_window {
        LaunchInputDelivery::Apply
    } else {
        LaunchInputDelivery::Queue
    }
}

fn push_pending_launch_input(pending: &mut Vec<String>, input: &str) {
    if !pending.iter().any(|queued| queued == input) {
        pending.push(input.to_owned());
    }
}

fn queue_launch_input(input: &str) {
    PENDING_LAUNCH_INPUTS.with(|slot| {
        push_pending_launch_input(&mut slot.borrow_mut(), input);
    });
}

fn drain_pending_launch_inputs(model: &AppRef) {
    let pending = PENDING_LAUNCH_INPUTS.with(|slot| slot.take());
    for input in pending {
        apply_launch_input(model, &input);
    }
}

fn handle_launch_input(input: &str) {
    let delivery = ACTIVE_MODEL.with(|slot| {
        let model = slot.borrow();
        let delivery = launch_input_delivery(
            model.is_some(),
            model
                .as_ref()
                .is_some_and(|model| model.application.active_window().is_some()),
        );
        if delivery == LaunchInputDelivery::Apply
            && let Some(model) = model.as_ref()
        {
            apply_launch_input(model, input);
        }
        delivery
    });
    if delivery == LaunchInputDelivery::Queue {
        queue_launch_input(input);
    }
}

fn apply_launch_input(model: &AppRef, input: &str) {
    let classification = classify_link_input(input.to_owned());
    if classification.kind == "share_dialog" {
        apply_share_dialog_link(model, &classification);
    } else if classification.kind == "nhash_file" || classification.kind == "mutable_file" {
        open_content_link(model, &classification);
    } else if classification.kind == "iris_web" && classification.is_valid {
        open_uri(&classification.local_open_url);
    } else if matches!(classification.kind.as_str(), "share_join" | "share_invite") {
        prompt_to_join_share(model, input, &classification);
    } else if classification.kind == "invite" {
        apply_invite_link(model, input, &classification);
    } else if classification.kind == "app_key_approval" {
        apply_app_key_approval_link(model, input, &classification);
    }
}

fn prompt_to_join_share(model: &AppRef, input: &str, classification: &LinkInputClassification) {
    if !classification.is_valid {
        model.ui.notice.set_text(&classification.error);
        return;
    }
    model.ui.stack.set_visible_child_name("shares");
    let Some(window) = model.application.active_window() else {
        return;
    };
    let name = classification.share_display_name.trim();
    let heading = if name.is_empty() {
        "Join shared folder?".to_owned()
    } else {
        format!("Join “{name}”?")
    };
    let dialog = adw::AlertDialog::builder()
        .heading(heading)
        .close_response("cancel")
        .default_response("join")
        .build();
    dialog.add_responses(&[("cancel", "Cancel"), ("join", "Join")]);
    let model = model.clone();
    let link = input.to_owned();
    dialog.choose(&window, None::<&gio::Cancellable>, move |response| {
        if response == "join" {
            model.ui.share_invite_entry.set_text(&link);
            accept_share_invite(&model);
        }
    });
}

fn apply_app_key_approval_link(
    model: &AppRef,
    input: &str,
    classification: &LinkInputClassification,
) {
    if !classification.is_valid {
        model
            .ui
            .notice
            .set_text(if classification.error.trim().is_empty() {
                "Invalid device request"
            } else {
                classification.error.trim()
            });
        return;
    }
    confirm_approve_device(model, input.to_string());
}

fn apply_invite_link(model: &AppRef, input: &str, classification: &LinkInputClassification) {
    if !classification.is_valid {
        model
            .ui
            .notice
            .set_text(if classification.error.trim().is_empty() {
                "Could not open invite link"
            } else {
                classification.error.trim()
            });
        return;
    }
    match relink_device(input) {
        Ok(()) => refresh(model),
        Err(error) => model.ui.notice.set_text(&error),
    }
}

fn open_content_link(model: &AppRef, classification: &LinkInputClassification) {
    let display_name = classification.open_display_name.trim();
    let label = if display_name.is_empty() {
        "file"
    } else {
        display_name
    };
    if !classification.is_valid || classification.local_open_url.trim().is_empty() {
        model
            .ui
            .notice
            .set_text(if classification.error.trim().is_empty() {
                "Could not open content link"
            } else {
                classification.error.trim()
            });
        return;
    }
    let Some(window) = model.application.active_window() else {
        model.ui.notice.set_text(&format!("Opening {label}"));
        open_uri(classification.local_open_url.trim());
        return;
    };
    let dialog = adw::AlertDialog::builder()
        .heading(format!("Open {label}?"))
        .body("Open it now or save a copy to Iris Drive.")
        .close_response("cancel")
        .default_response("open")
        .build();
    dialog.add_responses(&[
        ("cancel", "Cancel"),
        ("save", "Save to Drive"),
        ("open", "Open"),
    ]);
    let model = model.clone();
    let classification = classification.clone();
    let label = label.to_owned();
    dialog.choose(&window, None::<&gio::Cancellable>, move |response| {
        if response == "open" {
            model.ui.notice.set_text(&format!("Opening {label}"));
            open_uri(classification.local_open_url.trim());
        } else if response == "save" {
            save_content_link(&model, &classification, &label);
        }
    });
}

fn save_content_link(model: &AppRef, classification: &LinkInputClassification, label: &str) {
    let link = classification.normalized_input.trim();
    if link.is_empty() {
        model.ui.notice.set_text(&format!("Could not save {label}"));
        return;
    }
    model.ui.notice.set_text(&format!("Saving {label}"));
    match dispatch_desktop_action(NativeAppAction::ImportContentLink {
        link: link.to_owned(),
    }) {
        Ok(_state) => {
            model
                .ui
                .notice
                .set_text(&format!("Saved {label} to Iris Drive"));
            refresh(model);
        }
        Err(error) => {
            model.ui.notice.set_text(&error);
        }
    }
}

fn apply_share_dialog_link(model: &AppRef, classification: &LinkInputClassification) {
    model.ui.stack.set_visible_child_name("shares");
    if !classification.is_valid || classification.share_source_path.trim().is_empty() {
        model
            .ui
            .notice
            .set_text(if classification.error.trim().is_empty() {
                "Share folder path is required."
            } else {
                classification.error.trim()
            });
        return;
    }

    model.ui.share_pages.set_visible_child_name("create");
    model
        .ui
        .share_source_entry
        .set_text(classification.share_source_path.trim());

    if let Some(recipient) =
        iris_drive_core::display_names::readable_name(&classification.share_recipient_display_name)
    {
        model
            .ui
            .notice
            .set_text(&format!("Share folder selected for {recipient}"));
    } else {
        model.ui.notice.set_text("Share folder selected");
    }
}

fn clear_gtk_box(container: &gtk::Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

/// A determinate bar while the size is known, otherwise a spinner.
fn update_progress_widget(view: &DesktopUpdateView) -> gtk::Widget {
    if let Some(progress) = view.progress {
        let bar = gtk::ProgressBar::new();
        bar.set_fraction(progress);
        bar.set_valign(gtk::Align::Center);
        bar.set_hexpand(true);
        bar.set_size_request(140, -1);
        bar.upcast()
    } else {
        let spinner = gtk::Spinner::new();
        spinner.start();
        spinner.set_halign(gtk::Align::Start);
        spinner.set_hexpand(true);
        spinner.upcast()
    }
}

/// The core's fallback and primary buttons (Retry, Show download, Download page).
fn append_update_actions(model: &AppRef, row: &gtk::Box, update: &updater::UpdateState) {
    let view = &update.view;
    if !view.secondary_action.is_empty() {
        let secondary = gtk::Button::with_label(&view.secondary_label);
        let model = Rc::clone(model);
        let action = view.secondary_action.clone();
        secondary.connect_clicked(move |_| run_update_action(&model, &action));
        row.append(&secondary);
    }
    if view.busy || view.primary_action.is_empty() {
        return;
    }
    let icon = if view.active {
        "view-refresh-symbolic"
    } else {
        "folder-download-symbolic"
    };
    let primary = action_button(icon, &view.primary_label, &view.primary_label);
    primary.set_sensitive(!update.checking && (view.active || update.available));
    if view.step == "failed" {
        primary.add_css_class("suggested-action");
    }
    let model = Rc::clone(model);
    let action = view.primary_action.clone();
    primary.connect_clicked(move |_| run_update_action(&model, &action));
    row.append(&primary);
}

/// The install step, its detail and actions, as the core words them.
fn populate_update_progress_row(model: &AppRef, column: &gtk::Box, update: &updater::UpdateState) {
    let view = &update.view;
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    if view.step == "failed" {
        let icon = gtk::Image::from_icon_name("dialog-warning-symbolic");
        icon.add_css_class("warning");
        row.append(&icon);
    } else if view.step == "updated" || view.step == "up_to_date" {
        let icon = gtk::Image::from_icon_name("emblem-ok-symbolic");
        row.append(&icon);
    }
    let title = gtk::Label::new(Some(&view.title));
    title.set_xalign(0.0);
    title.set_wrap(true);
    title.set_hexpand(!view.busy);
    row.append(&title);
    if view.busy {
        row.append(&update_progress_widget(view));
    }
    append_update_actions(model, &row, update);
    column.append(&row);
    if !view.detail.is_empty() {
        let detail = gtk::Label::new(Some(&view.detail));
        detail.add_css_class("caption");
        detail.add_css_class("dim-label");
        detail.set_xalign(0.0);
        detail.set_wrap(true);
        detail.set_selectable(true);
        column.append(&detail);
    }
}

fn render_update_state(model: &AppRef) {
    let update = model.update.borrow().clone();
    let view = &update.view;

    clear_gtk_box(&model.ui.update_bar);
    let show_bar = update.available || view.active;
    model.ui.update_bar.set_visible(show_bar);
    if show_bar {
        if view.step == "failed" {
            let icon = gtk::Image::from_icon_name("dialog-warning-symbolic");
            icon.add_css_class("warning");
            model.ui.update_bar.append(&icon);
        } else if view.step == "updated" || view.step == "up_to_date" {
            let icon = gtk::Image::from_icon_name("emblem-ok-symbolic");
            model.ui.update_bar.append(&icon);
        }
        let text = if view.active {
            view.title.clone()
        } else {
            update_stripe_text(&update.version, env!("CARGO_PKG_VERSION"))
        };
        let title = gtk::Label::new(Some(&text));
        title.set_xalign(0.0);
        title.set_hexpand(!view.busy);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        if !view.detail.is_empty() {
            title.set_tooltip_text(Some(&view.detail));
        }
        model.ui.update_bar.append(&title);
        if view.busy {
            model.ui.update_bar.append(&update_progress_widget(view));
        }
        if !view.active {
            let auto_download = gtk::CheckButton::with_label("Download automatically");
            auto_download.set_active(update.auto_download);
            let model_for_toggle = Rc::clone(model);
            auto_download.connect_toggled(move |button| {
                set_auto_download_updates(&model_for_toggle, button.is_active());
            });
            model.ui.update_bar.append(&auto_download);
        }
        append_update_actions(model, &model.ui.update_bar, &update);
    }

    let button = &model.ui.update_check_button;
    button.set_sensitive(!view.busy);
    if let Some(content) = button.child().and_downcast::<adw::ButtonContent>() {
        let label = if update.checking {
            "Cancel Check"
        } else {
            "Check Updates"
        };
        content.set_label(label);
        button.set_tooltip_text(Some(label));
    }
    model.ui.update_download_button.set_visible(!view.active);
    model
        .ui
        .update_download_button
        .set_sensitive(update.available && !update.checking && !view.busy);

    clear_gtk_box(&model.ui.update_settings_progress);
    model.ui.update_settings_progress.set_visible(view.active);
    if view.active {
        populate_update_progress_row(model, &model.ui.update_settings_progress, &update);
    }
    model
        .ui
        .update_status
        .set_visible(!view.active && !update.status.is_empty());
    model.ui.update_status.set_text(&update.status);

    model.settings_refreshing.set(true);
    model.ui.update_auto_check.set_active(update.auto_check);
    model
        .ui
        .update_auto_download
        .set_active(update.auto_download);
    model.settings_refreshing.set(false);
}

fn save_update_preferences(update: &mut updater::UpdateState) {
    if let Err(error) = updater::save_preferences(&update_preferences_path(), update) {
        update.status = format!("Could not save update preferences: {error}");
    }
}

fn set_auto_check_updates(model: &AppRef, enabled: bool) {
    {
        let mut update = model.update.borrow_mut();
        update.auto_check = enabled;
        save_update_preferences(&mut update);
    }
    stop_update_watch(model);
    if enabled {
        check_updates(model, false);
    } else {
        render_update_state(model);
    }
}

fn set_auto_download_updates(model: &AppRef, enabled: bool) {
    let should_download = {
        let mut update = model.update.borrow_mut();
        update.auto_download = enabled;
        save_update_preferences(&mut update);
        update.should_auto_download()
    };
    if should_download {
        run_update_action(model, ACTION_INSTALL);
    } else {
        render_update_state(model);
    }
}

fn stop_update_watch(model: &AppRef) {
    model.update_watch.borrow_mut().take();
    model
        .update_generation
        .set(model.update_generation.get().wrapping_add(1));
    let mut update = model.update.borrow_mut();
    update.checking = false;
    if !update.available {
        update.status.clear();
    }
}

fn check_updates(model: &AppRef, manual: bool) {
    if model.retired.get() || (!manual && !model.update.borrow().auto_check) {
        return;
    }
    let cancel = manual && model.update.borrow().checking;
    stop_update_watch(model);
    if !cancel {
        let mut update = model.update.borrow_mut();
        match updater::watch(
            app_config_dir(),
            model.update_generation.get(),
            model.update_sender.clone(),
        ) {
            Ok(watch) => {
                *model.update_watch.borrow_mut() = Some(watch);
                update.checking = !update.auto_check;
                update.status = "Listening for updates…".to_owned();
            }
            Err(error) => update.status = error,
        }
    }
    render_update_state(model);
}

fn update_request() -> UpdateRequest {
    UpdateRequest {
        current_version: env!("CARGO_PKG_VERSION").to_string(),
        data_dir: app_config_dir().display().to_string(),
    }
}

/// Run an install step or fallback in the core and show the result.
fn run_update_action(model: &AppRef, action: &str) {
    let view = desktop_update(action, &update_request());
    apply_update_view(model, view);
}

fn apply_update_view(model: &AppRef, view: DesktopUpdateView) {
    {
        let mut update = model.update.borrow_mut();
        if update.view == view {
            return;
        }
        if view.step == "downloaded"
            && !view.download_path.is_empty()
            && let Some(asset) = update.asset.clone()
        {
            update.downloaded = Some(updater::DownloadedUpdate {
                asset_name: asset.name,
                source: asset.source,
                path: PathBuf::from(&view.download_path),
            });
            save_update_preferences(&mut update);
        }
        update.view = view;
    }
    let is_busy = model.update.borrow().view.busy;
    render_update_state(model);
    if is_busy {
        ensure_update_progress_timer(model);
    }
}

pub(crate) fn wake_update_event_drain() {
    glib::MainContext::default().invoke(|| {
        let model = ACTIVE_MODEL.with(|slot| slot.borrow().clone());
        if let Some(model) = model
            && !model.retired.get()
        {
            drain_update_events(&model);
        }
    });
}

pub(crate) fn wake_backup_check_drain() {
    glib::MainContext::default().invoke(|| {
        let model = ACTIVE_MODEL.with(|slot| slot.borrow().clone());
        if let Some(model) = model
            && !model.retired.get()
        {
            drain_backup_check_events(&model);
        }
    });
}

fn ensure_update_progress_timer(model: &AppRef) {
    if model.update_progress_polling.replace(true) {
        return;
    }
    let model = Rc::clone(model);
    glib::timeout_add_local(Duration::from_millis(250), move || {
        if model.retired.get() {
            model.update_progress_polling.set(false);
            return glib::ControlFlow::Break;
        }
        drain_update_events(&model);
        if !model.update.borrow().view.busy {
            model.update_progress_polling.set(false);
            return glib::ControlFlow::Break;
        }
        glib::ControlFlow::Continue
    });
}

fn drain_update_events(model: &AppRef) {
    let polling = model.update.borrow().view.busy;
    if polling {
        run_update_action(model, ACTION_VIEW);
    }
    let events = {
        let receiver = model.update_receiver.borrow();
        receiver.try_iter().collect::<Vec<_>>()
    };
    if events.is_empty() {
        return;
    }

    let mut auto_download = false;
    let mut restored_download: Option<(String, PathBuf)> = None;
    {
        let mut update = model.update.borrow_mut();
        for event in events {
            match event {
                updater::UpdateEvent::Checked { generation, result } => {
                    if generation != model.update_generation.get()
                        || model.update_watch.borrow().is_none()
                    {
                        continue;
                    }
                    match result {
                        Ok(check) => {
                            update.checking = false;
                            if !update.auto_check {
                                model.update_watch.borrow_mut().take();
                            }
                            update.available = check.newer;
                            update.version = check.tag.clone();
                            update.asset = if check.newer { check.asset } else { None };
                            if check.newer {
                                update.status = if update.asset.is_some() {
                                    format!("Update {} available", check.tag)
                                } else {
                                    format!(
                                        "Update {} found without a Linux desktop asset",
                                        check.tag
                                    )
                                };
                                if let Some(path) = update.downloaded_path() {
                                    restored_download = Some((check.tag, path.to_path_buf()));
                                } else {
                                    auto_download = update.should_auto_download();
                                }
                            } else {
                                update.status = "Up to date".to_string();
                            }
                        }
                        Err(error) => update.status = error,
                    }
                }
            }
        }
    }

    if let Some((tag, path)) = restored_download {
        apply_update_view(model, desktop_update_restore_download(&tag, &path));
    } else if auto_download {
        run_update_action(model, ACTION_INSTALL);
    } else {
        render_update_state(model);
    }
}

fn drain_backup_check_events(model: &AppRef) {
    let events = {
        let receiver = model.backup_check_receiver.borrow();
        receiver.try_iter().collect::<Vec<_>>()
    };
    if events.is_empty() {
        return;
    }

    for event in events {
        match event {
            BackupCheckEvent::Progress { checked, total } => {
                model
                    .ui
                    .notice
                    .set_text(&format!("Checking {checked} of {total}"));
            }
            BackupCheckEvent::Finished(result) => {
                model.backup_checking.set(false);
                match result {
                    Ok(message) => model.ui.notice.set_text(&message),
                    Err(error) => model.ui.notice.set_text(&error),
                }
                refresh(model);
            }
        }
    }
}

fn update_stripe_text(version: &str, current: &str) -> String {
    let version = version.trim();
    let current = current.trim();
    if current.is_empty() {
        format!("Update available: {version}")
    } else {
        format!("Update available: {version} (you're on {current})")
    }
}

fn update_preferences_path() -> PathBuf {
    app_config_dir().join("linux-update-preferences")
}

#[cfg(test)]
mod launch_input_tests {
    use super::*;

    #[test]
    fn launch_input_without_active_window_waits_for_ui() {
        assert_eq!(
            launch_input_delivery(true, false),
            LaunchInputDelivery::Queue
        );
        assert_eq!(
            launch_input_delivery(true, true),
            LaunchInputDelivery::Apply
        );
    }

    #[test]
    fn repeated_pending_launch_input_is_presented_once() {
        let mut pending = Vec::new();
        push_pending_launch_input(&mut pending, "https://drive.iris.to/approve-device/request");
        push_pending_launch_input(&mut pending, "https://drive.iris.to/approve-device/request");

        assert_eq!(pending.len(), 1);
    }
}
