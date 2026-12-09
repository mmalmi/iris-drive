#!/usr/bin/env bash
# Static regression gates for idle resource invariants across all platforms.
set -Eeuo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

"$ROOT/scripts/check-ios-idle-work-gates.sh"

python3 - "$ROOT" <<'PY'
from pathlib import Path
import re
import sys

root = Path(sys.argv[1])
failures = []

def read(rel: str) -> str:
    return (root / rel).read_text(encoding="utf-8")

def require(rel: str, needle: str, reason: str) -> None:
    if needle not in read(rel):
        failures.append(f"{rel}: {reason} (missing {needle!r})")

def forbid(rel: str, needle: str, reason: str) -> None:
    if needle in read(rel):
        failures.append(f"{rel}: {reason} (found forbidden {needle!r})")

# Shared desktop daemon
require("crates/iris-drive-cli/src/daemon/windows_cloud_watch.rs",
        "WindowsCloudIdleValidationCache",
        "Windows Cloud Files periodic rescans must fast-skip unchanged idle ticks")
require("crates/iris-drive-cli/src/daemon/windows_cloud_state.rs",
        "Some(raw.as_str())",
        "Windows Cloud Files local state writer must skip identical disk writes")
require("crates/iris-drive-cli/src/daemon.rs",
        "DesktopFipsStatusWriteCache",
        "Desktop FIPS status probe must suppress volatile-only status rewrites")
require("crates/iris-drive-cli/src/publish.rs",
        "fn daemon_heartbeat_write_due",
        "Daemon heartbeat must skip redundant daemon-status.json rewrites")
require("crates/iris-drive-cli/src/profile.rs",
        "CONFIG_FINGERPRINT_SETTLE_WINDOW",
        "Config load cache must avoid re-reading settled config files every second")
require("crates/iris-drive-cli/src/daemon/app_key_link_subscriptions.rs",
        "AppKeyLinkSubscriptionStamp",
        "App-key link subscription tick must fast-skip unchanged config/share stamps")

# macOS shell
require("macos/Sources/IrisDriveMacApp.swift",
        "externalDaemonStatusDigest",
        "macOS LaunchAgent/external mode must check in-process digest before spawning idrive status")
require("macos/Sources/IrisDriveMacApp.swift",
        "lastAppliedNativeStateJson",
        "macOS shell must skip redundant native state SwiftUI re-applies")
require("macos/Sources/IrisDriveMacApp.swift",
        "lastPreparedFileProviderRuntimeKey",
        "macOS shell must not rewrite/log FileProvider runtime on every refresh")
forbid("macos/Sources/IrisDriveDaemonService.swift",
       "startStatusRefreshTimer(interval: 5.0)",
       "macOS LaunchAgent service must not poll idrive status every 5 seconds")
forbid("macos/Sources/IrisDriveMacApp.swift",
       "now.timeIntervalSince(lastExternalFileProviderSignalAt) >= irisDriveProviderSignalRepeatInterval",
       "macOS shell must not re-signal FileProvider every 60s when changeKey is unchanged")
require("macos/Sources/FolderMirrors.swift",
        "if folders.isEmpty",
        "macOS FolderMirrors must stop its timer when no mirrored folders are configured")

# Windows shell
require("windows/MainWindowStatusWatcher.cs",
        "IsNoOpDaemonStatusWrite",
        "Windows shell watcher must ignore heartbeat-only daemon-status.json writes")
require("windows/MainWindow.xaml.cs",
        "deferredRenderWhileHidden",
        "Windows shell must defer WPF list rebuilds while hidden in the tray")
require("windows/MainWindow.xaml.cs",
        "lastRenderedStatusKey",
        "Windows shell must skip redundant WPF RenderStatus passes when state is unchanged")

# Linux shell
require("linux/src/daemon_control.rs",
        'Path::new("/proc")',
        "Linux process_is_running must use /proc instead of forking /bin/kill")
require("linux/src/refresh.rs",
        "fn refresh_periodic",
        "Linux periodic timer must skip full refresh when config/status stamps are unchanged")
forbid("linux/src/ui.rs",
       "Duration::from_millis(150)",
       "Linux UI must not keep a permanent 150ms polling timer running while idle")
forbid("linux/src/tray.rs",
       "Duration::from_millis(150)",
       "Linux tray must deliver commands event-driven instead of polling every 150ms")

# Android shell
require("android/app/src/main/java/to/iris/drive/app/sync/IrisDriveBackgroundSync.kt",
        "NativeActions.refreshProfile()",
        "Android background sync must precheck with lightweight refreshProfile before restartSync")

# Populated-drive idle gates
require("scripts/macos-idle-cpu-smoke.sh",
        "IRIS_DRIVE_IDLE_CPU_SEED_FILES",
        "macOS idle CPU smoke must seed a populated Drive")
require("scripts/check-hosted-linux.mjs",
        "seed-drive",
        "Linux hosted idle CPU gate must seed a populated Drive")
require("scripts/cross-vm-e2e.sh",
        "windows-cloud-local-state.json",
        "Cross-VM Windows idle CPU gate must assert zero idle Cloud Files state churn")
require("scripts/windows-idle-cpu-smoke.ps1",
        "IRIS_DRIVE_IDLE_CPU_WATCH_FILES",
        "Windows idle CPU smoke must check both CPU and zero idle state-file churn")

if failures:
    print("IDLE_WORK_GATES_FAILED:", file=sys.stderr)
    for item in failures:
        print(f"  - {item}", file=sys.stderr)
    sys.exit(1)

print("ALL_PLATFORM_IDLE_WORK_GATES_OK")
PY
