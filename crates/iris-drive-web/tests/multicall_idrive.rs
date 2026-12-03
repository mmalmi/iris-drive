#[cfg(unix)]
#[test]
fn idrive_symlink_dispatches_to_cli_without_starting_web_server() {
    use std::os::unix::fs::symlink;
    use std::process::Command;

    let dir = tempfile::tempdir().expect("tempdir");
    let link = dir.path().join("idrive");
    symlink(env!("CARGO_BIN_EXE_idrive-web"), &link).expect("create idrive symlink");

    let version = Command::new(&link)
        .arg("--version")
        .output()
        .expect("run idrive --version via symlink");
    assert!(
        version.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&version.stderr)
    );
    let stdout = String::from_utf8_lossy(&version.stdout);
    assert!(
        stdout.contains("idrive "),
        "expected idrive version output, got: {stdout}"
    );

    let config_dir = dir.path().join("config");
    let init = Command::new(&link)
        .args([
            "--config-dir",
            config_dir.to_str().expect("utf8 config path"),
            "init",
            "--label",
            "Umbrel Multicall Test",
        ])
        .output()
        .expect("run idrive init via symlink");
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    let status = Command::new(&link)
        .args([
            "--config-dir",
            config_dir.to_str().expect("utf8 config path"),
            "status",
        ])
        .output()
        .expect("run idrive status via symlink");
    assert!(
        status.status.success(),
        "status failed: {}",
        String::from_utf8_lossy(&status.stderr)
    );
    let status_json: serde_json::Value =
        serde_json::from_slice(&status.stdout).expect("valid status JSON");
    assert_eq!(status_json["initialized"], true);
    assert_eq!(
        status_json["profile"]["current_app_key_label"],
        "Umbrel Multicall Test"
    );

    // Verify bundled `install-cli` installs a symlink rather than a broken standalone copy.
    let installed = dir.path().join("installed").join("idrive");
    let install = Command::new(&link)
        .args([
            "install-cli",
            "--path",
            installed.to_str().expect("utf8 install path"),
        ])
        .output()
        .expect("run install-cli via bundled symlink");
    assert!(
        install.status.success(),
        "install-cli failed: {}",
        String::from_utf8_lossy(&install.stderr)
    );
    assert!(
        std::fs::symlink_metadata(&installed)
            .expect("installed symlink metadata")
            .file_type()
            .is_symlink(),
        "bundled install-cli should install a symlink"
    );
    let installed_version = Command::new(&installed)
        .arg("--version")
        .output()
        .expect("run installed idrive --version");
    assert!(installed_version.status.success());
    assert!(String::from_utf8_lossy(&installed_version.stdout).contains("idrive "));
}
