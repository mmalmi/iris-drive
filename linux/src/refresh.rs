#[allow(clippy::wildcard_imports)]
use super::*;

fn file_stamp_token(path: &Path) -> String {
    match std::fs::metadata(path) {
        Ok(meta) => {
            let modified = meta
                .modified()
                .ok()
                .and_then(|ts| ts.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            format!("{}:{modified}", meta.len())
        }
        Err(_) => "missing".to_string(),
    }
}

fn strip_volatile_status_fields(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (key, entry) in map {
                if matches!(
                    key.as_str(),
                    "updated_at"
                        | "bytes_recv"
                        | "bytes_sent"
                        | "connection_label"
                        | "packets_recv"
                        | "packets_sent"
                        | "ping_ms"
                        | "srtt_ms"
                ) {
                    continue;
                }
                if key == "event" && entry.as_str() == Some("heartbeat") {
                    continue;
                }
                out.insert(key, strip_volatile_status_fields(entry));
            }
            serde_json::Value::Object(out)
        }
        serde_json::Value::Array(items) => serde_json::Value::Array(
            items
                .into_iter()
                .map(strip_volatile_status_fields)
                .collect(),
        ),
        other => other,
    }
}

fn periodic_refresh_stamp(model: &AppRef) -> String {
    let dir = app_config_dir();
    let watched = [
        "config.toml",
        "profile-roster-events.json",
        "share-joins.json",
        "share-index.json",
        "provider-root.changed",
        "daemon.lock",
    ];
    let mut parts = watched
        .into_iter()
        .map(|name| format!("{name}={}", file_stamp_token(&dir.join(name))))
        .collect::<Vec<_>>();
    let running = daemon_is_running(model) || daemon_lock_is_running();
    parts.push(format!("running={running}"));
    let status_path = dir.join("daemon-status.json");
    let status_token = std::fs::read_to_string(&status_path)
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .map(strip_volatile_status_fields)
        .map(|val| val.to_string())
        .unwrap_or_else(|| file_stamp_token(&status_path));
    parts.push(format!("status={status_token}"));
    parts.join("|")
}

pub(crate) fn refresh_periodic(model: &AppRef) {
    let stamp = periodic_refresh_stamp(model);
    if model.last_periodic_refresh_stamp.borrow().as_deref() == Some(stamp.as_str())
        && model.last_rendered_state.borrow().is_some()
    {
        return;
    }
    refresh(model);
}

pub(crate) fn refresh(model: &AppRef) {
    *model.last_periodic_refresh_stamp.borrow_mut() = Some(periodic_refresh_stamp(model));
    match desktop_state() {
        Ok(state) => {
            let initialized = state.ui.profile.is_some();
            let revoked = initialized && is_revoked(&state);
            let awaiting_link_approval =
                initialized && !revoked && is_awaiting_link_approval(&state);
            let sync_running = initialized && !revoked && ensure_daemon_running(model);
            sync_launch_on_startup_if_needed(model, launch_on_startup_enabled(&state));
            set_view_mode(
                model,
                initialized && !awaiting_link_approval && !revoked,
                sync_running,
            );
            if !initialized {
                *model.last_rendered_state.borrow_mut() = None;
                render_setup(model);
                return;
            }
            if revoked {
                *model.last_rendered_state.borrow_mut() = None;
                stop_daemon_processes(model);
                render_revoked_device(model, &state);
                return;
            }
            if awaiting_link_approval {
                *model.last_rendered_state.borrow_mut() = None;
                if matches!(
                    *model.setup_screen.borrow(),
                    SetupScreen::RestorePhrase
                        | SetupScreen::RestoreSecretKey
                        | SetupScreen::RemoteSigner
                ) {
                    render_setup(model);
                    return;
                }
                render_awaiting_approval(model, &state, sync_running);
                return;
            }
            if model.last_rendered_state.borrow().as_ref().is_some_and(
                |(prev_state, prev_running)| *prev_running == sync_running && *prev_state == state,
            ) {
                return;
            }
            *model.last_rendered_state.borrow_mut() = Some((state.clone(), sync_running));
            for (id, label, subtitle) in &model.ui.nav_badges {
                if let Some(page) = state.ui.navigation.iter().find(|p| p.id == *id) {
                    label.set_text(&page.badge.to_string());
                    label.set_visible(page.badge > 0);
                    subtitle.set_text(&page.summary);
                    subtitle.set_visible(!page.summary.is_empty());
                }
            }
            model.ui.drive_title.set_text(&drive_name(&state));
            let primary_status_label = primary_status_label_value(&state);
            let shell_status_label = if sync_running {
                primary_status_label
            } else {
                "Daemon offline"
            };
            let pill_status_label = if sync_running {
                primary_status_label
            } else {
                "Offline"
            };
            model.ui.status_pill.set_text(pill_status_label);
            model.ui.status.set_text(shell_status_label);
            model.ui.folder.set_text(&drive_mount_text(&state));
            let account = profile(&state);
            let label = account
                .map(|account| account.current_app_key_label.as_str())
                .and_then(iris_drive_core::display_names::readable_name)
                .unwrap_or("This device");
            model.ui.account_device.set_text(label);
            model
                .ui
                .account_authorization
                .set_text(setup_label_value(&state));
            model
                .ui
                .approve_box
                .set_visible(account.is_some_and(|account| account.can_admin_profile));
            render_add_device_section(model, &state);
            model.ui.snapshot.set_text(&snapshot_value(&state));
            model.ui.files.set_text(&file_count_value(&state));
            model.ui.storage.set_text(&storage_value(&state));
            model.ui.devices.set_text(&app_key_count_value(&state));
            model
                .ui
                .sidebar_online
                .set_text(&sidebar_online_value(&state));
            model.settings_refreshing.set(true);
            model
                .ui
                .launch_on_startup
                .set_active(launch_on_startup_enabled(&state));
            model
                .ui
                .local_nhash_resolver
                .set_active(local_nhash_resolver_enabled(&state));
            model.settings_refreshing.set(false);
            model
                .ui
                .open_sites_portal_button
                .set_sensitive(sites_portal_url(&state).is_some());
            let caldav_url = caldav_url(&state);
            model.ui.caldav_url.set_text(if caldav_url.is_some() {
                "Available"
            } else {
                "Unavailable"
            });
            let caldav_server_path = caldav_server_path(&state);
            model
                .ui
                .caldav_server_path
                .set_text(if caldav_server_path.is_some() {
                    "Available"
                } else {
                    "Unavailable"
                });
            let caldav_port = caldav_port(&state);
            model
                .ui
                .caldav_port
                .set_text(&short_value(caldav_port.as_deref()));
            model
                .ui
                .copy_caldav_url_button
                .set_sensitive(caldav_url.is_some());
            model
                .ui
                .recovery_phrase_button
                .set_visible(account.is_some_and(|account| account.can_export_recovery_phrase));
            let has_snapshot = snapshot_link(&state).is_some();
            model.ui.copy_snapshot_button.set_sensitive(has_snapshot);
            model.ui.open_snapshot_button.set_sensitive(has_snapshot);
            model
                .ui
                .copy_share_identity_button
                .set_sensitive(state.ui.profile.is_some());
            if !sync_running && !model.ui.notice.text().starts_with("Could not start sync") {
                model.ui.notice.set_text("daemon not running");
            }
            model
                .ui
                .last_invite_grid
                .set_visible(!state.ui.last_share_invite.is_empty());
            if state.ui.last_share_invite.is_empty() {
                model.ui.last_share_invite.set_text("-");
                model.ui.copy_last_share_invite_button.set_sensitive(false);
            } else {
                model
                    .ui
                    .last_share_invite
                    .set_text(&state.ui.last_share_invite);
                model.ui.copy_last_share_invite_button.set_sensitive(true);
            }
            render_drives(&model.ui.drives, &state);
            render_peers(model, &state);
            render_device_storage(&model.ui.device_storage, &state);
            render_backups(model, &state);
            render_shares(model, &state);
            render_network(&model.ui.fips, &model.ui.relays, &model.ui.blossom, &state);
            render_update_state(model);
        }
        Err(error) => {
            *model.last_rendered_state.borrow_mut() = None;
            set_view_mode(model, true, daemon_is_running(model));
            model.ui.drive_title.set_text("My Drive");
            model.ui.drive_message.set_text("Unavailable");
            model.ui.status_pill.set_text("Paused");
            model.ui.status.set_text("Unavailable");
            model
                .ui
                .folder
                .set_text(&default_drive_dir().display().to_string());
            model.ui.account_device.set_text("-");
            model.ui.account_authorization.set_text("-");
            model.ui.approve_box.set_visible(false);
            model.ui.snapshot.set_text("-");
            model.ui.files.set_text("0");
            model.ui.storage.set_text("0 B");
            model.ui.devices.set_text("0/0");
            model.ui.sidebar_online.set_text("0/0 online");
            model.ui.copy_snapshot_button.set_sensitive(false);
            model.ui.open_snapshot_button.set_sensitive(false);
            model.ui.open_sites_portal_button.set_sensitive(false);
            model.ui.caldav_url.set_text("-");
            model.ui.caldav_server_path.set_text("-");
            model.ui.caldav_port.set_text("-");
            model.ui.copy_caldav_url_button.set_sensitive(false);
            model.ui.last_invite_grid.set_visible(false);
            model.ui.last_share_invite.set_text("-");
            model.ui.copy_last_share_invite_button.set_sensitive(false);
            model.ui.recovery_phrase_button.set_visible(false);
            model.ui.notice.set_text(&error);
            clear_list(&model.ui.drives);
            clear_list(&model.ui.peers);
            clear_device_storage(&model.ui.device_storage);
            clear_list(&model.ui.backups);
            clear_list(&model.ui.shares);
            clear_list(&model.ui.share_people);
            model.ui.share_pages.set_visible_child_name("list");
            clear_list(&model.ui.relays);
            clear_list(&model.ui.blossom);
            render_update_state(model);
        }
    }
}

fn sync_launch_on_startup_if_needed(model: &AppRef, enabled: bool) {
    if model.launch_on_startup_synced.get() == Some(enabled) {
        return;
    }
    match configure_launch_on_startup(enabled) {
        Ok(()) => model.launch_on_startup_synced.set(Some(enabled)),
        Err(error) => model.ui.notice.set_text(&error),
    }
}

pub(crate) fn set_view_mode(model: &AppRef, initialized: bool, sync_running: bool) {
    model
        .tray_sync_running
        .store(sync_running, Ordering::Relaxed);
    model.ui.sidebar.set_visible(initialized);
    model.ui.setup.set_visible(!initialized);
    model.ui.main_view.set_visible(initialized);
    model.ui.main.set_visible(initialized);
    model.ui.init_button.set_visible(false);
    model.ui.folder_button.set_visible(initialized);
    model.ui.copy_snapshot_button.set_visible(initialized);
    model.ui.open_snapshot_button.set_visible(initialized);
    model
        .ui
        .start_button
        .set_visible(initialized && !sync_running);
    model
        .ui
        .start_button
        .set_sensitive(initialized && !sync_running);
    model
        .ui
        .stop_button
        .set_visible(initialized && sync_running);
    model
        .ui
        .stop_button
        .set_sensitive(initialized && sync_running);
}
