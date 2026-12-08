#!/usr/bin/env python3
"""Fast single-pass static architecture, ownership, and security contract checks."""

from pathlib import Path
import plistlib
import re
import sys

ROOT = Path(__file__).resolve().parents[1]
_CACHE: dict[str, str] = {}


def read_text(rel: str) -> str:
    if rel not in _CACHE:
        path = ROOT / rel
        if not path.is_file():
            raise SystemExit(f"missing required contract file: {rel}")
        _CACHE[rel] = path.read_text(encoding="utf-8")
    return _CACHE[rel]


def check_contains(rel: str, needles: tuple[str, ...]) -> list[str]:
    text = read_text(rel)
    return [f"missing {needle!r} in {rel}" for needle in needles if needle not in text]


def check_absent(rel: str, needles: tuple[str, ...]) -> list[str]:
    text = read_text(rel)
    return [f"unexpected {needle!r} in {rel}" for needle in needles if needle in text]


def check_before(rel: str, first: str, second: str) -> list[str]:
    text = read_text(rel)
    i1, i2 = text.find(first), text.find(second)
    if i1 < 0 or i2 < 0 or i1 >= i2:
        return [f"expected {first!r} before {second!r} in {rel}"]
    return []


# Core ownership: native shells must consume Rust-normalized status, provider
# entries, relay normalization, and link classification rather than reimplementing.
REQUIRED_CONTAINS: dict[str, tuple[str, ...]] = {
    "crates/iris-drive-core/src/provider.rs": (
        "pub parent_path: String",
        "pub display_name: String",
        "pub fn normalize_provider_document_path",
        "pub fn provider_path_is_child_document",
        "change_key: format!",
    ),
    "crates/iris-drive-core/src/relay_config.rs": (
        "pub fn normalize_relay_url",
        "pub fn dedupe_relay_urls",
    ),
    "crates/iris-drive-core/src/relay_status.rs": (
        "pub fn normalized_relay_statuses_for_relays",
    ),
    "crates/iris-drive-cli/src/daemon/runtime.rs": (
        "shutdown_client_for_process_exit(client).await;",
        "daemon_tasks.abort_all().await;",
        "drop(notifications);",
        "embedded_hashtree_requested",
    ),
    "crates/iris-drive-cli/src/daemon/runtime_support.rs": (
        "Arc::try_unwrap(sync)",
        "sync.shutdown().await",
    ),
    "crates/iris-drive-core/src/fips_sync.rs": (
        "pub async fn shutdown(mut self)",
    ),
    "crates/iris-drive-cli/src/daemon.rs": (
        "pub(crate) struct DaemonTaskSet",
    ),
    "macos/Sources/IrisDriveMacFileProvider.swift": (
        "irisDriveFileProviderProfile.owns(domain.identifier.rawValue)",
    ),
    "macos/idrive-helper.entitlements": (
        "com.apple.security.inherit",
    ),
    "macos/Resources/iris-drive-install-update.sh": (
        "/usr/bin/codesign --verify --deep --strict",
        "downloaded app is ad-hoc signed",
        "com\\.apple\\.security\\.application-groups.0",
        "restoring previous app",
    ),
    "macos/Sources/IrisDriveDaemonService.swift": (
        'currentProcessHasEntitlement("com.apple.security.app-sandbox")',
        "IrisDriveCodeSigning.currentTeamIdentifier() != nil",
    ),
    "android/app/src/main/java/to/iris/drive/app/AndroidDebugSupport.kt": (
        "if (!BuildConfig.DEBUG) return null",
    ),
    "android/app/src/main/java/to/iris/drive/app/MainActivity.kt": (
        "promptForApprovalBeforeNativeStart(launchIntent)",
        "deviceApprovalLaunchController.handleApprovalRequest(uri.toString())",
    ),
    "ios/Resources/PrivacyInfo.xcprivacy": ("CA92.1", "C617.1"),
    "ios/FileProvider/PrivacyInfo.xcprivacy": ("C617.1",),
    "ios/ShareExtension/PrivacyInfo.xcprivacy": ("C617.1",),
    "scripts/macos-vm-smoke.sh": (
        "if (( smoke_exit == 0 )); then rm -f '$REMOTE_PRIVATE_LOG'; fi",
    ),
}

REQUIRED_ABSENT: dict[str, tuple[str, ...]] = {
    "crates/iris-drive-app-core/src/desktop_update/install.rs": (
        "/usr/libexec/PlistBuddy",
    ),
    "macos/Resources/iris-drive-install-update.sh": (
        "/usr/libexec/PlistBuddy",
    ),
    "crates/iris-drive-app-core/src/native_provider.rs": (
        "struct ProviderListEntry",
        "fn provider_entries(",
    ),
    "crates/iris-drive-cli/src/drive.rs": (
        "struct ProviderListEntry",
        "fn provider_entries(",
        "fn provider_modified_at_index(",
    ),
    "crates/iris-drive-cli/src/drive/commands.rs": (
        "fn normalize_relay_url",
        "fn dedupe_relays",
    ),
    "crates/iris-drive-cli/src/status.rs": (
        "fn normalized_relay_statuses_for_relays",
        "let Ok(url) = normalize_relay_url",
    ),
    "macos/Sources/IrisDriveMacApp.swift": (
        '"--no-gateway"',
        'account["authorization_state"]',
        'account["roster_size"]',
        'network["published_app_key_roots"]',
        'network["authorized_device_count"]',
        "fileProviderSignalKey(",
        "externalFileProviderSignalKey(",
        "effectiveChangeKey",
        "let anchor: String?",
        'approveDevice(url.absoluteString, label: "")',
        "self.refreshExternalDaemonStatusFile(paths: paths)",
    ),
    "macos/Sources/IrisDriveStatus.swift": (
        "authorizationState",
        "rosterSize",
        "publishedAppKeyRoots",
    ),
    "macos/Sources/IrisDriveControlPanel.swift": (
        'return "Up to date"',
        'return "Paused"',
        'return "Sync failed"',
        "status.relays.map",
        "relayStatusLabel(",
        "return shareLocalGatewayLink(share, status: status)",
    ),
    "macos/Sources/IrisDriveUpdater.swift": (
        'updateStatus = "Downloading',
        'updateStatus = "Installing',
    ),
    "macos/Sources/IrisDriveMacFileProvider.swift": (
        "NSFileProviderManager.removeAllDomains",
    ),
    "macos/FileProvider/FileProviderItem.swift": (
        "static var configuredRuntime",
        "parentPath(for:",
        "fileName(for:",
        "isSafeRelativePath",
    ),
    "macos/idrive-helper.entitlements": (
        "com.apple.security.app-sandbox",
        "com.apple.security.network.client",
        "com.apple.security.network.server",
    ),
    "ios/Sources/IrisDriveMobileModel.swift": (
        'syncRunning ? "Sync on" : "Sync paused"',
        "if !relays.contains(candidate)",
        "var anchor: String?",
        "loadProviderSignalSummary",
        "applicationSupportDirectory",
        "UIDocumentPickerViewController",
    ),
    "ios/FileProvider/FileProviderStorage.swift": (
        "parentPath(for:",
        "fileName(for:",
        "isSafeRelativePath",
        "applicationSupportDirectory",
    ),
    "ios/UITests/IrisDriveIOSUITests.swift": (
        "UIPasteboard",
        'app.buttons["linkDeviceSubmit"].tap()',
    ),
    "android/app/src/main/java/to/iris/drive/app/MainActivity.kt": (
        "when (intent?.getStringExtra(AndroidDebugSupport.ACTION_EXTRA))",
    ),
    "android/app/src/main/java/to/iris/drive/app/IrisDriveMainContent.kt": (
        'val statusText = if (state.sync.running) "Up to date" else "Paused"',
        "state.sync.status.ifBlank",
    ),
    "android/app/src/main/java/to/iris/drive/app/provider/IrisDriveDocumentStore.kt": (
        "parentOf(",
        "substringAfterLast('/')",
        "path.split('/')",
    ),
    "windows/MainWindow.xaml.cs": (
        'DriveMessage.Text = syncRunning ? "Sync on" : "Paused";',
        'StatusPill.Text = syncRunning ? "On" : "Paused";',
        "status.FileCount > 0 ? status.FileCount : status.TopLevelEntries",
        'await ApproveDeviceAsync(argument, "");',
        "LogoutAsync(confirm: false)",
    ),
    "windows/IrisDriveModels.cs": (
        "public int RosterSize",
        "public int PublishedAppKeyRoots",
        "public int TopLevelEntries",
        "public int LocalBlockCount",
        "public long LocalBlockBytes",
        "JsonSetupComplete",
    ),
    "windows/MainWindowUpdates.cs": (
        'updateStatus = $"Downloading',
        'updateStatus = $"Installing',
    ),
    "linux/src/actions.rs": (
        "approve_device_values(model, request, String::new());",
    ),
    "scripts/macos-dev-app.sh": (
        'pkill -TERM -x "$APP_PROCESS_NAME"',
        'pkill -x "$APP_PROCESS_NAME"',
        'local stable_app="/Applications/Iris Drive.app"',
        'pluginkit -r "$plugin"',
    ),
    "scripts/macos-smoke.sh": (
        'pkill -TERM -x "$APP_PROCESS_NAME"',
        'pkill -x "$APP_PROCESS_NAME"',
        'SMOKE_HOME="$SMOKE_DIR/home"',
        'echo "$status_json"',
    ),
    "scripts/macos-vm-smoke.sh": (
        "scp -qr",
        "xcode-build.log",
        "tail -200",
    ),
    "scripts/ios-gui-linking-smoke.sh": (
        "simctl pbcopy",
    ),
}

DISCONNECT_RE = re.compile(r"(^|[^A-Za-z0-9_])(client|relay_client)\.disconnect\(\)\.await")


def check_nostr_disconnect() -> list[str]:
    errors: list[str] = []
    for rs_file in sorted((ROOT / "crates").rglob("*.rs")):
        for lineno, line in enumerate(rs_file.read_text(encoding="utf-8").splitlines(), 1):
            if DISCONNECT_RE.search(line):
                rel = rs_file.relative_to(ROOT)
                errors.append(
                    f"{rel}:{lineno}: use iris_drive_core::relay_sync::shutdown_client "
                    "instead of plain nostr client disconnect"
                )
    return errors


def check_plists() -> list[str]:
    plist_path = ROOT / "macos/FileProvider/Info.plist"
    with plist_path.open("rb") as fh:
        actual = plistlib.load(fh).get("CFBundleSymbolName", "")
    if actual != "smallcircle.filled.circle":
        return [
            f"expected CFBundleSymbolName in macos/FileProvider/Info.plist to be "
            f"'smallcircle.filled.circle', got {actual!r}"
        ]
    return []


def check_macos_external_daemon_restart() -> list[str]:
    source = read_text("macos/Sources/IrisDriveMacApp.swift")
    try:
        restart = source.split("if restartSyncAfterSuccess {", 1)[1].split("completion?()", 1)[0]
        external = restart.split("if self.externalDaemonMode {", 1)[1].split("} else if", 1)[0]
    except IndexError:
        return ["could not locate externalDaemonMode restart branch in IrisDriveMacApp.swift"]
    if "self.startDaemon(" not in external:
        return ["external-daemon profile setup does not start its status watcher"]
    return []


def main() -> int:
    errors: list[str] = []
    for rel, needles in REQUIRED_CONTAINS.items():
        errors.extend(check_contains(rel, needles))
    for rel, needles in REQUIRED_ABSENT.items():
        errors.extend(check_absent(rel, needles))
    errors.extend(
        check_before(
            "android/app/src/main/java/to/iris/drive/app/MainActivity.kt",
            "promptForApprovalBeforeNativeStart(launchIntent)",
            "NativeCore.appNew(",
        )
    )
    errors.extend(check_nostr_disconnect())
    errors.extend(check_plists())
    errors.extend(check_macos_external_daemon_restart())
    if errors:
        for error in errors:
            print(error, file=sys.stderr)
        return 1
    print("STRUCTURE_CONTRACTS_OK")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
