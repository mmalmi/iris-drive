#!/usr/bin/env bash

set -Eeuo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

accessibility_log="$(mktemp -t iris-drive-ios-ax-session.XXXXXX)"
trap 'rm -f "$accessibility_log"' EXIT
# shellcheck source=scripts/lib/ios-xcuitest-accessibility-session.sh
source "$ROOT/scripts/lib/ios-xcuitest-accessibility-session.sh"
printf '%s\n' 'Error getting main window kAXErrorAPIDisabled' >"$accessibility_log"
offset="$(wc -c <"$accessibility_log" | tr -d ' ')"
if ios_xcuitest_accessibility_session_disabled_after "$accessibility_log" "$offset"; then
  echo "stale accessibility failures from an earlier test must not trigger recovery" >&2
  exit 1
fi
printf '%s\n' 'ordinary product assertion failure' >>"$accessibility_log"
if ios_xcuitest_accessibility_session_disabled_after "$accessibility_log" "$offset"; then
  echo "ordinary product assertions must not trigger accessibility recovery" >&2
  exit 1
fi
offset="$(wc -c <"$accessibility_log" | tr -d ' ')"
printf '%s\n' 'Failed to get matching snapshots: Error getting main window kAXErrorAPIDisabled' >>"$accessibility_log"
ios_xcuitest_accessibility_session_disabled_after "$accessibility_log" "$offset" \
  || { echo "current XCUITest accessibility failure was not classified" >&2; exit 1; }
offset="$(wc -c <"$accessibility_log" | tr -d ' ')"
printf '%s\n' 'Failed to initialize for UI testing: Timed out while enabling automation mode.' >>"$accessibility_log"
ios_xcuitest_automation_mode_timed_out_after "$accessibility_log" "$offset" \
  || { echo "current XCUITest automation-mode timeout was not classified" >&2; exit 1; }
background_assertion="<unknown>:0: error: -[IrisDriveIOSUITests.IrisDriveIOSUITests testCancelSignInRequestRequiresConfirmation] : Failed to get background assertion for target app with pid 19985: Timed out while acquiring background assertion."
offset="$(wc -c <"$accessibility_log" | tr -d ' ')"
printf '%s\n' "$background_assertion" >>"$accessibility_log"
ios_xcuitest_background_assertion_timed_out_after "$accessibility_log" "$offset" \
  || { echo "current XCUITest background-assertion timeout was not classified" >&2; exit 1; }
offset="$(wc -c <"$accessibility_log" | tr -d ' ')"
if ios_xcuitest_background_assertion_timed_out_after "$accessibility_log" "$offset"; then
  echo "stale background-assertion timeouts from an earlier test must not trigger a retry" >&2
  exit 1
fi
printf '%s\n' "$background_assertion" \
  '/ios/UITests/IrisDriveIOSUITests.swift:120: error: -[IrisDriveIOSUITests.IrisDriveIOSUITests testCancelSignInRequestRequiresConfirmation] : XCTAssertTrue failed' \
  >>"$accessibility_log"
if ios_xcuitest_background_assertion_timed_out_after "$accessibility_log" "$offset"; then
  echo "a product assertion beside a background-assertion timeout must not trigger a retry" >&2
  exit 1
fi
rm -f "$accessibility_log"
trap - EXIT

python3 - "$ROOT" <<'PY'
import contextlib
import copy
import io
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

root = Path(sys.argv[1])

# Critical packaging, ATS, privacy-manifest, and deployment-target invariants.
for rel, needles in (
    ("ios/Info.plist", ("CFBundleURLSchemes", "iris-drive", "NSAllowsLocalNetworking", "ITSAppUsesNonExemptEncryption")),
    ("ios/Resources/PrivacyInfo.xcprivacy", ("NSPrivacyAccessedAPICategoryUserDefaults", "CA92.1", "NSPrivacyAccessedAPICategoryFileTimestamp", "C617.1")),
    ("ios/FileProvider/PrivacyInfo.xcprivacy", ("NSPrivacyAccessedAPICategoryFileTimestamp", "C617.1")),
    ("ios/ShareExtension/PrivacyInfo.xcprivacy", ("NSPrivacyAccessedAPICategoryFileTimestamp", "C617.1")),
    ("scripts/ios-build", ('RUST_IOS_DEPLOYMENT_TARGET="${IRIS_DRIVE_IOS_DEPLOYMENT_TARGET:-17.0}"', 'IPHONEOS_DEPLOYMENT_TARGET="$RUST_IOS_DEPLOYMENT_TARGET"')),
    ("scripts/ios-device-smoke.sh", ('IPHONEOS_DEPLOYMENT_TARGET="$RUST_IOS_DEPLOYMENT_TARGET"',)),
    ("scripts/ios-app-store-screenshots.sh", ('IPHONEOS_DEPLOYMENT_TARGET="$RUST_IOS_DEPLOYMENT_TARGET"',)),
):
    text = (root / rel).read_text(encoding="utf-8")
    for needle in needles:
        if needle not in text:
            raise SystemExit(f"missing '{needle}' in {rel}")

# Linking smoke observer ordering contract.
main_source = (root / "scripts/ios-gui-linking-smoke.sh").read_text(encoding="utf-8")
observer_source = (root / "scripts/lib/ios-linking-observer.sh").read_text(encoding="utf-8")
source = observer_source + "\n" + main_source

initial_mobile_local_relay = source.index('configure_ios_smoke_relay "$SIM_APP_BASE_DIR"')
awaiting_approval_ui = source.index('"IrisDriveIOSUITests/IrisDriveIOSUITests/testAwaitingApprovalViewVisible"')
if initial_mobile_local_relay > awaiting_approval_ui:
    raise SystemExit("the initial iOS linked profile must use the local relay before XCTest teardown")

keepalive_function = source.index("keep_owner_exchange_running() {")
keepalive_pending = source.index(
    'owner_has_pending_receipt "$owner_config_dir" "$expected_owner_roster" pending',
    keepalive_function,
)
keepalive_launch = source.index('xcrun simctl launch "$DEVICE_UDID" "$BUNDLE_ID"', keepalive_pending)
observer_function = source.index("start_linked_device_sync_observer() {")
observer_assertion = source.index("assert_linked_device_exchange_observed_before() {", observer_function)
linked_daemon = source.index('"$IDRIVE" --config-dir "$linked_config_dir" daemon', observer_function, observer_assertion)
local_relay_daemon = source.index('--relay "$LOCAL_RELAY_URL" --watch-interval 0 --no-gateway', linked_daemon, observer_assertion)
background_keepalive = source.index("keep_owner_exchange_running", local_relay_daemon, observer_assertion)
observation_loop = source.index("while before_deadline", background_keepalive, observer_assertion)
linked_status = source.index('linked_device_is_authorized "$linked_config_dir"', observation_loop, observer_assertion)
owner_ack_status = source.index(
    'owner_has_pending_receipt "$owner_config_dir" "$expected_owner_roster" consumed',
    linked_status,
    observer_assertion,
)
product_ack_poll = source.index('product_ack_persisted_at="$(approval_receipt_consumed_at', observer_assertion)
observer_body = source[observer_function:observer_assertion]
if "xcrun simctl" in observer_body or '"$linked_config_dir" sync' in observer_body:
    raise SystemExit(
        "the approval observation loop must not relaunch the owner or poll one-shot syncs"
    )
if not (
    keepalive_function < keepalive_pending < keepalive_launch < observer_function
    and source[background_keepalive:observation_loop].count("&") >= 1
    and observer_function
    < linked_daemon
    < local_relay_daemon
    < background_keepalive
    < observation_loop
    < linked_status
    < owner_ack_status
    < observer_assertion
    < product_ack_poll
):
    raise SystemExit(
        "linked CLI observer ordering violated in ios-gui-linking-smoke.sh / ios-linking-observer.sh"
    )


def require_ordered_flow(config, expected_owner_roster, test_name, deadline_assignment, phase):
    test = source.index(test_name)
    observer = source.rfind("start_linked_device_sync_observer", 0, test)
    observer_config = source.index(f'"${config}"', observer, test)
    owner_config = source.index('"$SIM_APP_BASE_DIR"', observer_config, test)
    expected_roster = source.index(f"\n  {expected_owner_roster} {chr(92)}\n", owner_config, test)
    deadline = source.index(deadline_assignment, test)
    assertion = source.index('assert_linked_device_exchange_observed_before \\', deadline)
    cleanup = source.index('SYNC_OBSERVER_PID=""', assertion)
    if observer < 0 or not (
        observer < observer_config < owner_config < expected_roster < test < deadline < assertion < cleanup
    ):
        raise SystemExit(
            f"{phase} approval must start its linked-CLI observer before the UI tap"
        )


require_ordered_flow(
    "LINKED_CONFIG",
    2,
    "testDeviceApprovalUniversalLinkApprovesOnlyAfterTap",
    'linked_deadline="$(approval_deadline "$STATE_FILE")"',
    "universal-link",
)
require_ordered_flow(
    "MANUAL_LINKED_CONFIG",
    3,
    "testAddLinkedDeviceFromDevices",
    'manual_linked_deadline="$(approval_deadline "$STATE_FILE")"',
    "manual-link",
)

# Verify xcodebuild destination flags and select_device() behavior in-process.
phone = {
    "identifier": "core-device-id",
    "hardwareProperties": {"productType": "iPhone17,1", "udid": "hardware-device-udid"},
    "deviceProperties": {"name": "Test iPhone"},
    "connectionProperties": {
        "pairingState": "paired",
        "tunnelState": "connected",
        "potentialHostnames": ["test-phone.local"],
    },
}
saved_argv = sys.argv
for name in ("ios-device-smoke.sh", "ios-device-iris-apps-smoke.sh"):
    script_source = (root / "scripts" / name).read_text(encoding="utf-8")
    commands = re.findall(r"(?m)^ *(?:if ! )?(xcodebuild \\\n(?:.*\\\n)*.*)", script_source)
    actions = []
    for command in commands:
        result = subprocess.run(
            ["bash", "-eu", "-c", "xcodebuild() { printf '%s\\n' \"$@\"; }\n" + command.removesuffix("; then")],
            env=dict(
                os.environ,
                PROJECT="fixture.xcodeproj",
                SCHEME="IrisDriveIOS",
                CONFIGURATION="Release",
                DERIVED_DATA="fixture-derived",
                DEVICE_UDID="hardware-device-udid",
                device_udid="hardware-device-udid",
                DEVELOPMENT_TEAM="fixture-team",
                CODE_SIGN_IDENTITY="Apple Development",
                RUST_LIB_DIR="fixture-lib",
                RUST_STATIC_LIB="fixture-lib/app-core.a",
                BUILD_LOG="/dev/stdout",
            ),
            text=True,
            capture_output=True,
            check=True,
            timeout=5,
        )
        args = result.stdout.splitlines()
        action = args[-1]
        actions.append(action)
        assert args.count("-destination") == 1, (name, args)
        expected = "generic/platform=iOS" if action == "build" else "platform=iOS,id=hardware-device-udid"
        assert args[args.index("-destination") + 1] == expected, (name, action, args)
    assert actions == (["test", "build"] if name == "ios-device-smoke.sh" else ["build"]), (name, actions)

    function = script_source.split("select_device() {\n", 1)[1].split("\n}", 1)[0]
    selector = compile(function.split("<<'PY'\n", 1)[1].split("\nPY", 1)[0], f"{name}:select_device", "exec")
    with tempfile.TemporaryDirectory(prefix="iris-ios-device-selection-") as directory:
        fixture = Path(directory) / "devices.json"

        def check(devices, preferred, expected):
            fixture.write_text(json.dumps({"result": {"devices": devices}}), encoding="utf-8")
            stdout = io.StringIO()
            returncode = 0
            sys.argv = ["select_device", preferred, str(fixture)]
            try:
                with contextlib.redirect_stdout(stdout):
                    exec(selector, {"__name__": "__main__"})
            except SystemExit as exc:
                returncode = exc.code if isinstance(exc.code, int) else 1
            finally:
                sys.argv = saved_argv
            output = stdout.getvalue()
            if expected is None:
                assert returncode != 0 and not output, (name, preferred, returncode, output)
            else:
                assert returncode == 0 and output == expected + "\n", (name, preferred, returncode, output)

        for preferred in ("core-device-id", "hardware-device-udid", "Test iPhone", "test-phone.local", ""):
            check([phone], preferred, "hardware-device-udid")
        check([phone], "unknown-device", None)
        check([], "", None)
        for section, field, value in (
            ("hardwareProperties", "productType", "iPad17,1"),
            ("connectionProperties", "pairingState", "unpaired"),
            ("connectionProperties", "tunnelState", "unavailable"),
        ):
            unusable = copy.deepcopy(phone)
            unusable[section][field] = value
            check([unusable], "core-device-id", None)
            check([unusable, phone], "", "hardware-device-udid")
        for missing in (None, "", "   "):
            invalid = copy.deepcopy(phone)
            invalid["hardwareProperties"]["udid"] = missing
            for preferred in ("core-device-id", ""):
                check([invalid, phone], preferred, None)
        del invalid["hardwareProperties"]["udid"]
        check([invalid, phone], "", None)
PY

echo "IOS_E2E_KIT_OK"
