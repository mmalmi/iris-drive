use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::thread;

use iris_drive_app_core::desktop_update::{
    ACTION_VIEW, DesktopUpdateView, UpdateRequest, desktop_update,
};
use iris_drive_core::updater::{
    ProductUpdateMode, check_product_update_blocking, product_update_config_for_dir,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadedUpdate {
    pub asset_name: String,
    pub source: String,
    pub path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdatePreferences {
    pub auto_check: bool,
    pub auto_download: bool,
    pub downloaded: Option<DownloadedUpdate>,
}

impl Default for UpdatePreferences {
    fn default() -> Self {
        Self {
            auto_check: true,
            auto_download: false,
            downloaded: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct UpdateState {
    pub checking: bool,
    pub available: bool,
    pub auto_check: bool,
    pub auto_download: bool,
    pub version: String,
    pub status: String,
    pub asset: Option<ReleaseAsset>,
    pub downloaded: Option<DownloadedUpdate>,
    /// The install step after a press, worded by the core.
    pub view: DesktopUpdateView,
}

impl Default for UpdateState {
    fn default() -> Self {
        Self {
            checking: false,
            available: false,
            auto_check: true,
            auto_download: false,
            version: String::new(),
            status: String::new(),
            asset: None,
            downloaded: None,
            view: desktop_update(ACTION_VIEW, &UpdateRequest::default()),
        }
    }
}

impl UpdateState {
    pub fn downloaded_path(&self) -> Option<&Path> {
        let asset = self.asset.as_ref()?;
        self.downloaded
            .as_ref()
            .filter(|download| download.matches(asset))
            .map(|download| download.path.as_path())
    }

    pub fn should_auto_download(&self) -> bool {
        self.auto_download
            && self.available
            && !self.checking
            && !self.view.busy
            && self.asset.as_ref().is_some_and(|asset| asset.verified)
            && self.downloaded_path().is_none()
    }
}

impl DownloadedUpdate {
    fn matches(&self, asset: &ReleaseAsset) -> bool {
        asset.verified
            && self.asset_name == asset.name
            && self.source == asset.source
            && self.path.is_file()
    }
}

#[derive(Clone, Debug)]
pub struct ReleaseAsset {
    pub name: String,
    pub source: String,
    pub verified: bool,
}

#[derive(Debug)]
pub enum UpdateEvent {
    Checked {
        manual: bool,
        result: Result<UpdateCheck, String>,
    },
}

#[derive(Debug)]
pub struct UpdateCheck {
    pub tag: String,
    pub asset: Option<ReleaseAsset>,
    pub newer: bool,
}

pub fn check(
    current_version: String,
    config_dir: PathBuf,
    manual: bool,
    sender: Sender<UpdateEvent>,
    on_done: impl FnOnce() + Send + 'static,
) {
    thread::spawn(move || {
        let result = check_blocking(&current_version, &config_dir);
        let _ = sender.send(UpdateEvent::Checked { manual, result });
        on_done();
    });
}

fn check_blocking(current_version: &str, config_dir: &Path) -> Result<UpdateCheck, String> {
    let result = check_product_update_blocking(
        current_version,
        ProductUpdateMode::App,
        product_update_config_for_dir(config_dir),
    )
    .map_err(|error| format!("{error:#}"))?;
    let asset = (!result.asset.trim().is_empty()).then_some(ReleaseAsset {
        name: result.asset,
        source: result.source,
        verified: result.verified,
    });
    Ok(UpdateCheck {
        tag: result.tag,
        asset,
        newer: result.available,
    })
}

pub fn load_preferences(path: &Path) -> UpdatePreferences {
    let Ok(raw) = fs::read_to_string(path) else {
        return UpdatePreferences::default();
    };
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw)
        && value.is_object()
    {
        let auto_check = value
            .get("auto_check")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true);
        let auto_download = value
            .get("auto_download")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let downloaded = value.get("downloaded").and_then(|entry| {
            Some(DownloadedUpdate {
                asset_name: entry.get("asset_name")?.as_str()?.to_string(),
                source: entry.get("source")?.as_str()?.to_string(),
                path: PathBuf::from(entry.get("path")?.as_str()?),
            })
        });
        return UpdatePreferences {
            auto_check,
            auto_download,
            downloaded,
        };
    }

    // Earlier versions stored key=value lines and called auto-download "auto_install".
    let mut prefs = UpdatePreferences::default();
    for line in raw.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let enabled = value.trim() == "true";
        match key.trim() {
            "auto_check" => prefs.auto_check = enabled,
            "auto_install" | "auto_download" => prefs.auto_download = enabled,
            _ => {}
        }
    }
    prefs
}

pub fn save_preferences(path: &Path, state: &UpdateState) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let downloaded = state.downloaded.as_ref().map(|entry| {
        serde_json::json!({
            "asset_name": entry.asset_name,
            "source": entry.source,
            "path": entry.path.display().to_string(),
        })
    });
    let payload = serde_json::json!({
        "auto_check": state.auto_check,
        "auto_download": state.auto_download,
        "downloaded": downloaded,
    });
    let raw = serde_json::to_vec_pretty(&payload).map_err(|error| error.to_string())?;
    fs::write(path, raw).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completed_downloads_survive_restart_and_legacy_preferences_migrate() {
        let dir = std::env::temp_dir().join(format!(
            "iris-drive-linux-updater-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("iris-drive-v0.1.55-linux-x64.deb");
        let prefs_path = dir.join("linux-update-preferences");
        fs::write(&file, b"!<arch>\n").unwrap();
        fs::write(&prefs_path, "auto_check=false\nauto_install=true\n").unwrap();

        let legacy = load_preferences(&prefs_path);
        assert!(!legacy.auto_check);
        assert!(legacy.auto_download);

        let mut state = UpdateState {
            auto_check: false,
            auto_download: true,
            available: true,
            asset: Some(ReleaseAsset {
                name: "iris-drive-v0.1.55-linux-x64.deb".into(),
                source: "signed-release".into(),
                verified: true,
            }),
            ..UpdateState::default()
        };
        assert!(state.should_auto_download());

        state.downloaded = Some(DownloadedUpdate {
            asset_name: "iris-drive-v0.1.55-linux-x64.deb".into(),
            source: "signed-release".into(),
            path: file.clone(),
        });
        save_preferences(&prefs_path, &state).unwrap();
        let reloaded = load_preferences(&prefs_path);
        state.auto_check = reloaded.auto_check;
        state.auto_download = reloaded.auto_download;
        state.downloaded = reloaded.downloaded;
        assert!(!state.should_auto_download());

        state.asset.as_mut().unwrap().name = "iris-drive-v0.1.56-linux-x64.deb".into();
        assert!(state.should_auto_download());
        state.asset.as_mut().unwrap().name = "iris-drive-v0.1.55-linux-x64.deb".into();
        fs::remove_file(&file).unwrap();
        assert!(state.should_auto_download());
        state.asset.as_mut().unwrap().verified = false;
        assert!(!state.should_auto_download());

        fs::remove_dir_all(dir).unwrap();
    }
}
