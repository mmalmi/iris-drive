//! Navigation, summaries and share actions for every native shell and the
//! control panel. Platform code handles icons, pickers and opening a location.
use iris_drive_core::SharedFolderView;
use iris_drive_core::device_storage::view::format_bytes;

use crate::state::{UiDestination, UiShareRow, UiState};

fn count(n: u64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

impl UiState {
    #[must_use]
    pub fn primary_navigation(&self) -> Vec<UiDestination> {
        let approvals = self
            .profile
            .as_ref()
            .map_or(0, |p| p.inbound_app_key_link_requests.len());
        let repairs = self
            .shares
            .iter()
            .filter(|s| s.row.repair.is_some())
            .count();
        let online = format!(
            "{} of {} online",
            self.online_app_key_count, self.authorized_app_key_count
        );
        let folders = count(self.shares.len() as u64, "shared folder", "shared folders");
        let shares = match self.pending_share_joins.len() {
            0 => folders,
            n => format!("{folders} · {n} waiting for access"),
        };
        let backups = self.backups.iter().filter(|b| b.enabled).count();
        let drive = format!(
            "{} · {} used · {online}",
            count(self.file_count, "file", "files"),
            format_bytes(self.visible_file_bytes)
        );
        [
            ("drive", "My Drive", drive, 0),
            ("devices", "Devices", online, approvals),
            ("shares", "Shares", shares, repairs),
            (
                "backups",
                "Backups",
                count(backups as u64, "active destination", "active destinations"),
                0,
            ),
            ("settings", "Settings", String::new(), 0),
        ]
        .into_iter()
        .map(|(id, title, summary, badge)| UiDestination {
            id: id.into(),
            title: title.into(),
            summary,
            badge: badge as u64,
        })
        .collect()
    }
}

pub(crate) fn share_row(share: &SharedFolderView, owned: bool, location: &str) -> UiShareRow {
    let in_drive = !location.is_empty();
    let place = if in_drive {
        format!("My Drive/{location}")
    } else {
        "Not in My Drive".into()
    };
    let people = count(share.participant_count as u64, "person", "people");
    let notice = if share.can_repair {
        match share.missing_key_wrap_count {
            1 => "1 device needs access".into(),
            n => format!("{n} devices need access"),
        }
    } else if !share.has_current_key_wrap {
        "This device is waiting for access".into()
    } else if share.repair_needed {
        "Access needs repair on another device".into()
    } else {
        String::new()
    };
    UiShareRow {
        summary: format!("{} · {people} · {place}", share.local_role.label()),
        notice,
        open: in_drive.then(|| "Open".into()),
        add: (!in_drive && !owned).then(|| "Add to My Drive".into()),
        remove: (in_drive && !owned).then(|| "Remove from My Drive".into()),
        repair: share.can_repair.then(|| "Repair access".into()),
        exit: if owned { "Stop sharing" } else { "Leave" }.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        FfiApp, NativeAppAction,
        state::{UiAppKeyLinkRequest, UiPendingShareJoin},
    };

    #[test]
    fn navigation_reflects_live_state_without_changing_destinations() {
        let dir = tempfile::tempdir().unwrap();
        let app = FfiApp::new(dir.path().display().to_string(), "test".into());
        let mut profile = app
            .dispatch(NativeAppAction::CreateProfile {
                app_key_label: "Laptop".into(),
            })
            .ui
            .profile
            .unwrap();
        profile
            .inbound_app_key_link_requests
            .push(UiAppKeyLinkRequest {
                app_key_pubkey: "key".into(),
                label: "Phone".into(),
                requested_at: 1,
                request_link: "link".into(),
            });
        let mut ui = UiState {
            file_count: 1,
            visible_file_bytes: 1536,
            authorized_app_key_count: 3,
            online_app_key_count: 2,
            profile: Some(profile),
            pending_share_joins: vec![UiPendingShareJoin {
                share_id: "id".into(),
                display_name: "Trip".into(),
                role: "editor".into(),
                role_label: "Editor".into(),
            }],
            ..UiState::default()
        };
        let pages = ui.primary_navigation();
        assert_eq!(
            pages.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            ["drive", "devices", "shares", "backups", "settings"]
        );
        assert_eq!(pages[0].summary, "1 file · 1.5 KB used · 2 of 3 online");
        assert_eq!(pages[1].badge, 1);
        assert_eq!(pages[2].summary, "0 shared folders · 1 waiting for access");
        ui.profile = None;
        ui.pending_share_joins.clear();
        let next = ui.primary_navigation();
        assert_eq!(next[1].badge, 0);
        assert_eq!(next[2].summary, "0 shared folders");
    }
}
