#[allow(clippy::wildcard_imports)]
use super::*;

    thread_local! {
        static TRAY_COMMAND_QUEUE: RefCell<Option<(mpsc::Receiver<TrayCommand>, adw::ApplicationWindow)>> =
            const { RefCell::new(None) };
    }

    pub(crate) fn drain_active_tray_commands() {
        let mut commands = Vec::new();
        let window = TRAY_COMMAND_QUEUE.with(|slot| {
            let slot = slot.borrow();
            let (receiver, window) = slot.as_ref()?;
            while let Ok(command) = receiver.try_recv() {
                commands.push(command);
            }
            Some(window.clone())
        });
        let Some(window) = window else {
            return;
        };
        if commands.is_empty() {
            return;
        }
        let model = ACTIVE_MODEL.with(|slot| slot.borrow().clone());
        let Some(model) = model else {
            return;
        };
        if model.retired.get() {
            return;
        }
        for command in commands {
            handle_tray_command(&model, &window, command);
        }
    }

    #[cfg(target_os = "linux")]
    fn wake_tray_command_drain() {
        glib::MainContext::default().invoke(drain_active_tray_commands);
    }

    pub(crate) fn connect_tray(model: &AppRef, window: &adw::ApplicationWindow) {
    if tray_disabled() {
        model.tray_available.set(false);
        model.ui.tray_on_close.set_sensitive(false);
        model.ui.tray_on_close.set_active(false);
        return;
    }

    let (sender, receiver) = mpsc::channel();
    let tray = install_tray(sender, Arc::clone(&model.tray_sync_running));
    let available = tray.is_some();

    model.tray_available.set(available);
    if available && let Some(app) = window.application() {
        TRAY_APP_HOLD.with(|hold| {
            *hold.borrow_mut() = Some(app.hold());
        });
    }
    model.ui.tray_on_close.set_sensitive(available);
    model
        .ui
        .tray_on_close
        .set_active(read_close_to_tray_on_close());
    *model.tray.borrow_mut() = tray;

    if !available {
        return;
    }

    TRAY_COMMAND_QUEUE.with(|slot| {
        *slot.borrow_mut() = Some((receiver, window.clone()));
    });
}

fn tray_disabled() -> bool {
    std::env::var_os("IRIS_DRIVE_DISABLE_TRAY").is_some()
}

pub(crate) fn handle_tray_command(
    model: &AppRef,
    window: &adw::ApplicationWindow,
    command: TrayCommand,
) {
    match command {
        TrayCommand::Show => show_window(model, window),
        TrayCommand::OpenDriveFolder => open_drive_folder(model),
        TrayCommand::StartSync => {
            start_daemon(model);
            refresh(model);
        }
        TrayCommand::StopSync => {
            stop_daemon(model);
            refresh(model);
        }
        TrayCommand::Quit => quit_application(model, window),
    }
}

pub(crate) fn show_window(model: &AppRef, window: &adw::ApplicationWindow) {
    if !visible_app_window_exists().unwrap_or_else(|| {
        !model.closed_to_tray.get()
            && window.application().is_some()
            && window.is_mapped()
            && window.is_realized()
            && window.surface().is_some()
    }) {
        model.retired.set(true);
        stop_update_watch(model);
        shutdown_tray(model);
        build_ui(&model.application, true);
        return;
    }

    model.closed_to_tray.set(false);
    window.set_visible(true);
    window.unminimize();
    window.present();
    refresh(model);
}

pub(crate) fn visible_app_window_exists() -> Option<bool> {
    std::env::var_os("DISPLAY")?;

    let status = Command::new("xdotool")
        .args(["search", "--onlyvisible", "--name", "^Iris Drive$"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .ok()?;
    Some(status.success())
}

pub(crate) fn quit_application(model: &AppRef, window: &adw::ApplicationWindow) {
    model.quit_requested.set(true);
    window.set_hide_on_close(false);
    shutdown_tray(model);
    stop_daemon(model);

    if let Some(app) = window.application() {
        TRAY_APP_HOLD.with(|hold| {
            hold.borrow_mut().take();
        });
        app.quit();
    } else {
        window.close();
    }
}

pub(crate) fn shutdown_tray(model: &AppRef) {
    TRAY_COMMAND_QUEUE.with(|slot| {
        *slot.borrow_mut() = None;
    });
    let tray = model.tray.borrow_mut().take();
    model.tray_available.set(false);
    model.ui.tray_on_close.set_sensitive(false);
    if let Some(tray) = tray {
        shutdown_tray_handle(tray);
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn shutdown_tray_handle(tray: TrayServiceHandle) {
    tray.shutdown().wait();
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn shutdown_tray_handle(_tray: TrayServiceHandle) {}

#[cfg(target_os = "linux")]
pub(crate) fn install_tray(
    sender: mpsc::Sender<TrayCommand>,
    sync_running: Arc<AtomicBool>,
) -> Option<TrayServiceHandle> {
    use ksni::blocking::TrayMethods;

    let tray = IrisDriveTray {
        sender,
        sync_running,
    };
    match tray.spawn() {
        Ok(handle) => Some(handle),
        Err(error) => {
            eprintln!("Could not start system tray: {error}");
            None
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn install_tray(
    _sender: mpsc::Sender<TrayCommand>,
    _sync_running: Arc<AtomicBool>,
) -> Option<TrayServiceHandle> {
    None
}

#[cfg(target_os = "linux")]
pub(crate) struct IrisDriveTray {
    sender: mpsc::Sender<TrayCommand>,
    sync_running: Arc<AtomicBool>,
}

#[cfg(target_os = "linux")]
impl IrisDriveTray {
    fn send(&self, command: TrayCommand) {
        let _ = self.sender.send(command);
        wake_tray_command_drain();
    }
}

#[cfg(target_os = "linux")]
impl ksni::Tray for IrisDriveTray {
    fn id(&self) -> String {
        APP_ID.to_string()
    }

    fn title(&self) -> String {
        "Iris Drive".to_string()
    }

    fn icon_name(&self) -> String {
        "iris-drive".to_string()
    }

    fn icon_theme_path(&self) -> String {
        if let Some(path) = std::env::var_os("XDG_DATA_HOME") {
            return PathBuf::from(path).join("icons").display().to_string();
        }
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home)
                .join(".local/share/icons")
                .display()
                .to_string();
        }
        String::new()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            icon_name: "iris-drive".to_string(),
            title: "Iris Drive".to_string(),
            description: "Sync on".to_string(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.send(TrayCommand::Show);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        vec![
            tray_menu_item(
                &self.sender,
                TrayCommand::Show,
                "Show Iris Drive",
                "window-new",
            ),
            tray_menu_item(
                &self.sender,
                TrayCommand::OpenDriveFolder,
                "Open Drive Folder",
                "folder-open",
            ),
            ksni::MenuItem::Separator,
            tray_sync_menu_item(&self.sender, self.sync_running.load(Ordering::Relaxed)),
            ksni::MenuItem::Separator,
            tray_menu_item(&self.sender, TrayCommand::Quit, "Quit", "application-exit"),
        ]
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn tray_sync_menu_item(
    sender: &mpsc::Sender<TrayCommand>,
    sync_running: bool,
) -> ksni::MenuItem<IrisDriveTray> {
    if sync_running {
        tray_menu_item(
            sender,
            TrayCommand::StopSync,
            "Pause Sync",
            "media-playback-pause",
        )
    } else {
        tray_menu_item(
            sender,
            TrayCommand::StartSync,
            "Resume Sync",
            "media-playback-start",
        )
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn tray_menu_item(
    sender: &mpsc::Sender<TrayCommand>,
    command: TrayCommand,
    label: &str,
    icon_name: &str,
) -> ksni::MenuItem<IrisDriveTray> {
    let sender = sender.clone();
    ksni::menu::StandardItem {
        label: label.to_string(),
        icon_name: icon_name.to_string(),
        activate: Box::new(move |_| {
            let _ = sender.send(command);
            wake_tray_command_drain();
        }),
        ..Default::default()
    }
    .into()
}
