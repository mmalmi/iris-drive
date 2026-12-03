use std::ffi::c_char;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, ensure};
use serde_json::json;

use super::{c_string_lossy, json_string};

/// Files selected in NSOpenPanel are accessible to the app process. Keep the
/// copy here; the helper only retires the service identified by the old path.
#[unsafe(no_mangle)]
pub extern "C" fn iris_drive_adopt_previous_app_data_json(
    from: *const c_char,
    to: *const c_char,
) -> *mut c_char {
    let source = c_string_lossy(from);
    let target = c_string_lossy(to);
    let source = Path::new(&source);
    let target = Path::new(&target);
    if !source.is_absolute() || !target.is_absolute() || source == target {
        return json_string(&json!({"error": "Invalid Drive migration folders"}));
    }
    let result = crate::app_data::adopt(source, target, retire_service);
    match result {
        Ok(_) => json_string(&json!({"success": true})),
        Err(error) => json_string(&json!({"error": format!("{error:#}")})),
    }
}

fn retire_service(config: &Path) -> Result<()> {
    let helper = std::env::current_exe()?.with_file_name("idrive");
    let output = Command::new(helper)
        .arg("--config-dir")
        .arg(config)
        .args(["service", "uninstall", "--json"])
        .output()
        .context("stopping the previous Drive service")?;
    ensure!(
        output.status.success(),
        "Could not stop the previous Drive service: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::ffi::{CStr, CString};
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use serde_json::Value;

    fn migrate(source: &Path, target: &Path) -> Value {
        let source = CString::new(source.as_os_str().as_encoded_bytes()).unwrap();
        let target = CString::new(target.as_os_str().as_encoded_bytes()).unwrap();
        let result = iris_drive_adopt_previous_app_data_json(source.as_ptr(), target.as_ptr());
        let reply = unsafe { CStr::from_ptr(result) };
        let value = serde_json::from_slice(reply.to_bytes()).unwrap();
        unsafe { super::super::iris_drive_string_free(result) };
        value
    }

    #[test]
    fn mac_app_reports_denied_access_and_only_accepts_a_confirmed_absence() {
        let fixture = tempfile::tempdir().unwrap();
        let source = fixture.path().join("previous");
        let target = fixture.path().join("current");
        fs::create_dir(&source).unwrap();
        fs::set_permissions(&source, fs::Permissions::from_mode(0)).unwrap();
        let denied = migrate(&source, &target);
        fs::set_permissions(&source, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(denied["error"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(!target.exists());
        assert_eq!(migrate(&source, &target)["success"], true);
    }
}
