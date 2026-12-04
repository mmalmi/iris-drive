#!/usr/bin/env bash

set -Eeuo pipefail

case "$(uname -s)" in
  Darwin) ;;
  *)
    echo "iOS GUI smoke is Darwin-only; skipping on $(uname -s)"
    exit 0
    ;;
esac

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
source "$ROOT/scripts/ios-simulator-signing.sh"
source "$ROOT/scripts/lib/ios-simulator-build-profile.sh"
source "$ROOT/scripts/lib/ios-linking-observer.sh"
source "$ROOT/scripts/lib/ios-blossom-smoke.sh"
source "$ROOT/scripts/lib/ios-xcuitest-accessibility-session.sh"
PROJECT="$ROOT/ios/IrisDriveIOS.xcodeproj"
SCHEME="IrisDriveIOS"
CONFIGURATION="${IRIS_DRIVE_IOS_XCODE_CONFIGURATION:-Debug}"
DERIVED_DATA="$ROOT/ios/.build/DerivedData"
BUILD_LOG="${IRIS_DRIVE_IOS_UI_BUILD_LOG:-/tmp/iris-drive-ios-ui-tests.log}"
BUNDLE_ID="${IRIS_DRIVE_IOS_BUNDLE_ID:-fi.siriusbusiness.drive}"
SHARE_SOURCE_BUNDLE_ID="${IRIS_DRIVE_IOS_SHARE_SOURCE_BUNDLE_ID:-fi.siriusbusiness.drive.ShareSource}"
APP_GROUP_ID="${IRIS_DRIVE_IOS_APP_GROUP_IDENTIFIER:-group.fi.siriusbusiness.drive}"
SHARE_SHEET_SMOKE_FILE="Iris Drive Share Sheet Smoke.txt"
SHARE_SHEET_SMOKE_CONTENT="shared from iOS share sheet"
# Share a generated file of this many bytes instead, as a long video would be.
SHARE_SHEET_SMOKE_BYTES="${IRIS_DRIVE_IOS_SHARE_SHEET_SMOKE_BYTES:-}"
if [[ -n "$SHARE_SHEET_SMOKE_BYTES" ]]; then
  [[ "$SHARE_SHEET_SMOKE_BYTES" =~ ^[1-9][0-9]*$ ]] || {
    echo "FAIL: IRIS_DRIVE_IOS_SHARE_SHEET_SMOKE_BYTES must be a positive byte count" >&2
    exit 2
  }
  SHARE_SHEET_SMOKE_FILE="Iris Drive Share Sheet Smoke.mov"
fi
DEVICE_NAME="${IRIS_DRIVE_IOS_SIMULATOR_DEVICE:-}"
TARGET_DIR="${CARGO_TARGET_DIR:-$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')}"
IDRIVE="${IRIS_DRIVE_IDRIVE_BIN:-$TARGET_DIR/debug/idrive}"
RUST_IOS_TARGET="${IRIS_DRIVE_IOS_RUST_TARGET:-aarch64-apple-ios-sim}"
iris_drive_ios_select_build_profile
OWNER_CONFIG="$(mktemp -d -t iris-drive-ios-ui-owner)"
export HTREE_DATA_DIR="$OWNER_CONFIG/hashtree-data"
LINKED_CONFIG="$(mktemp -d -t iris-drive-ios-ui-linked)"
MANUAL_LINKED_CONFIG="$(mktemp -d -t iris-drive-ios-ui-manual-linked)"
XCTESTRUN=""
OWNER_DAEMON_PID=""
OWNER_DAEMON_LOG="$(mktemp -t iris-drive-ios-ui-owner-daemon.XXXXXX.log)"
OWNER_FIPS_PORT=""
OWNER_FIPS_OPEN_DISCOVERY_MAX_PENDING="${IRIS_DRIVE_IOS_FIPS_OPEN_DISCOVERY_MAX_PENDING:-8}"
SIM_APP_BASE_DIR=""
LOCAL_RELAY_READY="$(mktemp -t iris-drive-ios-ui-relay.XXXXXX)"
LOCAL_RELAY_LOG="$(mktemp -t iris-drive-ios-ui-relay.XXXXXX.log)"
LOCAL_RELAY_EVENT_LOG="$(mktemp -t iris-drive-ios-ui-relay-events.XXXXXX.jsonl)"
LOCAL_RELAY_PID=""
LOCAL_RELAY_URL=""
LINKED_SYNC_OBSERVER_PID=""
LINKED_SYNC_OBSERVATION_FILE=""
LINKED_ACK_OBSERVATION_FILE=""
MANUAL_LINKED_SYNC_OBSERVER_PID=""
MANUAL_LINKED_SYNC_OBSERVATION_FILE=""
MANUAL_LINKED_ACK_OBSERVATION_FILE=""

SMOKE_COMPLETED=0
cleanup() {
  local status=$? cleanup_status=0
  trap - EXIT
  set +e
  for observer_pid in "$LINKED_SYNC_OBSERVER_PID" "$MANUAL_LINKED_SYNC_OBSERVER_PID"; do
    if [[ -n "$observer_pid" ]]; then
      kill "$observer_pid" >/dev/null 2>&1 || true
      wait "$observer_pid" >/dev/null 2>&1 || true
    fi
  done
  if [[ -n "$OWNER_DAEMON_PID" ]]; then
    kill "$OWNER_DAEMON_PID" >/dev/null 2>&1 || true
    wait "$OWNER_DAEMON_PID" >/dev/null 2>&1 || true
  fi
  if [[ -n "$LOCAL_RELAY_PID" ]]; then
    kill "$LOCAL_RELAY_PID" >/dev/null 2>&1 || true
    wait "$LOCAL_RELAY_PID" >/dev/null 2>&1 || true
  fi
  rm -rf "$OWNER_CONFIG" "$LINKED_CONFIG" "$MANUAL_LINKED_CONFIG" || cleanup_status=$?
  rm -f "$OWNER_DAEMON_LOG" "$LOCAL_RELAY_READY" "$LOCAL_RELAY_LOG" \
    "$LOCAL_RELAY_EVENT_LOG" \
    "$LINKED_SYNC_OBSERVATION_FILE" "$LINKED_ACK_OBSERVATION_FILE" \
    "$MANUAL_LINKED_SYNC_OBSERVATION_FILE" "$MANUAL_LINKED_ACK_OBSERVATION_FILE" || cleanup_status=$?
  stop_ios_smoke_blossom || cleanup_status=$?
  if [[ "$status" == 0 && "$cleanup_status" != 0 ]]; then status="$cleanup_status"; fi
  # Bash 3.2 can report zero to EXIT after a nounset inside a function.
  # Only a completed selected journey may turn successful cleanup into a pass.
  if [[ "$SMOKE_COMPLETED" != 1 && "$status" == 0 ]]; then status=1; fi
  exit "$status"
}
trap cleanup EXIT

select_simulator() {
  local devices_json
  devices_json="$(mktemp -t iris-drive-ios-simulators.XXXXXX.json)"
  xcrun simctl list devices available --json >"$devices_json"
  python3 - "$DEVICE_NAME" "$devices_json" <<'PY'
import json
import sys

preferred = sys.argv[1]
with open(sys.argv[2], "r", encoding="utf-8") as handle:
    data = json.load(handle)
booted = []
available = []
for runtime, devices in data.get("devices", {}).items():
    if "iOS" not in runtime:
        continue
    for device in devices:
        if not device.get("isAvailable"):
            continue
        if preferred and preferred not in (device.get("name"), device.get("udid")):
            continue
        if "iPhone" not in device.get("name", ""):
            continue
        if device.get("state") == "Booted":
            booted.append(device)
        available.append(device)

choices = booted or available
if not choices:
    raise SystemExit("no available iPhone simulator found")
print(choices[0]["udid"])
PY
  rm -f "$devices_json"
}

safe_remove_sim_container() {
  local container="$1"

  if [[ -z "$container" ]]; then
    return 0
  fi
  if [[ "$container" != *"/CoreSimulator/Devices/$DEVICE_UDID/"* ]]; then
    echo "FAIL: refusing to remove unexpected simulator container path: $container" >&2
    exit 1
  fi
  rm -rf "$container"
}

reset_sim_app_state() {
  local data_container group_container

  xcrun simctl uninstall "$DEVICE_UDID" "$BUNDLE_ID" >/dev/null 2>&1 || true
  xcrun simctl install "$DEVICE_UDID" "$APP_PATH" >/dev/null
  data_container="$(xcrun simctl get_app_container "$DEVICE_UDID" "$BUNDLE_ID" data 2>/dev/null || true)"
  group_container="$(xcrun simctl get_app_container "$DEVICE_UDID" "$BUNDLE_ID" "$APP_GROUP_ID" 2>/dev/null || true)"
  if [[ -z "$data_container" ]]; then
    echo "FAIL: simulator app data container was not created." >&2
    exit 1
  fi
  if [[ -z "$group_container" ]]; then
    echo "FAIL: simulator app group container was not created." >&2
    exit 1
  fi
  xcrun simctl terminate "$DEVICE_UDID" "$BUNDLE_ID" >/dev/null 2>&1 || true
  safe_remove_sim_container "$data_container/Library/Application Support/IrisDrive"
  SIM_APP_BASE_DIR="$group_container/IrisDrive"
  safe_remove_sim_container "$SIM_APP_BASE_DIR"
  mkdir -p "$SIM_APP_BASE_DIR"
  configure_ios_smoke_blossom "$SIM_APP_BASE_DIR"
  configure_ios_smoke_relay "$SIM_APP_BASE_DIR"
  clear_sim_env \
    IRIS_DRIVE_DEBUG_ACTION \
    IRIS_DRIVE_DEBUG_OWNER \
    IRIS_DRIVE_FIPS_STATIC_PEERS \
    IRIS_DRIVE_FIPS_ENABLE_BOOTSTRAP \
    IRIS_DRIVE_FIPS_ENABLE_WEBRTC \
    IRIS_DRIVE_FIPS_UDP_BIND_ADDR \
    IRIS_DRIVE_FIPS_UDP_EXTERNAL_ADDR
  xcrun simctl spawn "$DEVICE_UDID" launchctl setenv \
    IRIS_DRIVE_UI_TEST_BASE_DIR "$SIM_APP_BASE_DIR" >/dev/null
}

clear_sim_env() {
  local key
  for key in "$@"; do
    xcrun simctl spawn "$DEVICE_UDID" launchctl unsetenv "$key" >/dev/null 2>&1 || true
  done
}

set_sim_env() {
  local assignment key value
  for assignment in "$@"; do
    key="${assignment%%=*}"
    value="${assignment#*=}"
    xcrun simctl spawn "$DEVICE_UDID" launchctl setenv "$key" "$value" >/dev/null
  done
}

launch_sim_app() {
  xcrun simctl terminate "$DEVICE_UDID" "$BUNDLE_ID" >/dev/null 2>&1 || true
  clear_sim_env IRIS_DRIVE_DEBUG_ACTION IRIS_DRIVE_DEBUG_OWNER
  set_sim_env "$@"
  xcrun simctl launch "$DEVICE_UDID" "$BUNDLE_ID" >/dev/null
}

wait_for_debug_state() {
  local state_file="$1"
  local jq_expr="$2"
  local seconds="$3"
  for _ in $(seq 1 "$((seconds * 5))"); do
    if [[ -f "$state_file" ]] && python3 -c "$jq_expr" <"$state_file" >/dev/null 2>&1; then
      return 0
    fi
    sleep 0.2
  done
  return 1
}

wait_for_config_status() {
  local config_dir="$1"
  local jq_expr="$2"
  local seconds="$3"
  for _ in $(seq 1 "$((seconds * 5))"); do
    if "$IDRIVE" --config-dir "$config_dir" status 2>/dev/null \
      | python3 -c "$jq_expr" >/dev/null 2>&1; then
      return 0
    fi
    sleep 0.2
  done
  return 1
}

wait_for_config_status_before() {
  local config_dir="$1"
  local jq_expr="$2"
  local deadline="$3"
  while before_deadline "$deadline"; do
    if "$IDRIVE" --config-dir "$config_dir" status 2>/dev/null \
      | python3 -c "$jq_expr" >/dev/null 2>&1; then
      before_deadline "$deadline" && return 0
      return 1
    fi
    sleep 0.2
  done
  return 1
}

assert_config_link_state() {
  local config_dir="$1"
  local expected_roster="$2"
  local expected_pending="$3"
  local phase="$4"
  local status

  status="$("$IDRIVE" --config-dir "$config_dir" status)"
  if ! python3 -c 'import json,sys; s=json.load(sys.stdin); p=s.get("profile") or {}; expected_roster=int(sys.argv[1]); expected_pending=sys.argv[2]; actual_roster=int(p.get("roster_size") or 0); actual_pending=int(p.get("pending_device_approval_receipt_count") or 0); ok=actual_roster == expected_roster and (expected_pending == "any" or actual_pending == int(expected_pending)); raise SystemExit(0 if ok else 1)' \
    "$expected_roster" "$expected_pending" <<<"$status"; then
    echo "FAIL: $phase changed the owner link state unexpectedly." >&2
    echo "$status" >&2
    exit 1
  fi
}

unused_loopback_port() {
  python3 - <<'PY'
import socket

with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
    sock.bind(("127.0.0.1", 0))
    print(sock.getsockname()[1])
PY
}

base64_value() {
  python3 -c 'import base64,sys; print(base64.b64encode(sys.stdin.buffer.read()).decode("ascii"))'
}

wait_for_owner_fips() {
  local seconds="$1"
  for _ in $(seq 1 "$((seconds * 5))"); do
    if "$IDRIVE" --config-dir "$OWNER_CONFIG" status 2>/dev/null \
      | python3 -c 'import json,sys; s=json.load(sys.stdin); f=((s.get("network") or {}).get("fips") or {}); raise SystemExit(0 if f.get("running") and f.get("endpoint_npub") else 1)' >/dev/null 2>&1; then
      return 0
    fi
    sleep 0.2
  done
  return 1
}

start_local_relay() {
  if [[ -n "$LOCAL_RELAY_URL" ]]; then
    return 0
  fi
  python3 "$ROOT/scripts/local-nostr-relay.py" --ready-file "$LOCAL_RELAY_READY" \
    --event-log "$LOCAL_RELAY_EVENT_LOG" \
    >"$LOCAL_RELAY_LOG" 2>&1 &
  LOCAL_RELAY_PID="$!"
  for _ in $(seq 1 100); do
    if [[ -s "$LOCAL_RELAY_READY" ]]; then
      LOCAL_RELAY_URL="$(cat "$LOCAL_RELAY_READY")"
      return 0
    fi
    if ! kill -0 "$LOCAL_RELAY_PID" >/dev/null 2>&1; then
      echo "FAIL: local Nostr relay exited before becoming ready" >&2
      cat "$LOCAL_RELAY_LOG" >&2 || true
      exit 1
    fi
    sleep 0.1
  done
  echo "FAIL: local Nostr relay did not become ready" >&2
  cat "$LOCAL_RELAY_LOG" >&2 || true
  exit 1
}

configure_owner_local_relay() {
  start_local_relay
  configure_ios_smoke_relay "$OWNER_CONFIG"
}

wait_for_owner_inbound_request() {
  local expected_device="$1"
  local seconds="$2"
  for _ in $(seq 1 "$((seconds * 5))"); do
    if "$IDRIVE" --config-dir "$OWNER_CONFIG" status 2>/dev/null \
      | python3 -c 'import json,sys; s=json.load(sys.stdin); expected=sys.argv[1]; prefix="https://drive.iris.to/approve-device/"; reqs=((s.get("profile") or {}).get("inbound_app_key_link_requests") or []); raise SystemExit(0 if any(r.get("app_key_npub") == expected and str(r.get("url") or "").startswith(prefix) for r in reqs) else 1)' "$expected_device" >/dev/null 2>&1; then
      return 0
    fi
    sleep 0.2
  done
  return 1
}

owner_inbound_request_url() {
  local expected_device="$1"
  "$IDRIVE" --config-dir "$OWNER_CONFIG" status \
    | python3 -c 'import json,sys; s=json.load(sys.stdin); expected=sys.argv[1]; prefix="https://drive.iris.to/approve-device/"; reqs=((s.get("profile") or {}).get("inbound_app_key_link_requests") or []); print(next(r["url"] for r in reqs if r.get("app_key_npub") == expected and str(r.get("url") or "").startswith(prefix)))' "$expected_device"
}

resolve_xctestrun() {
  find "$DERIVED_DATA/Build/Products" \
    -maxdepth 1 \
    -name "${SCHEME}_*.xctestrun" \
    -type f \
    -print \
    -quit 2>/dev/null
}

resolve_app_path() {
  find "$DERIVED_DATA/Build/Products" \
    -path "*/$CONFIGURATION-iphonesimulator/Iris Drive.app" \
    -type d \
    -print \
    -quit 2>/dev/null
}

resolve_share_source_app_path() {
  find "$DERIVED_DATA/Build/Products" \
    -path "*/$CONFIGURATION-iphonesimulator/Iris Drive Share Source.app" \
    -type d \
    -print \
    -quit 2>/dev/null
}

assert_static_app_core_linkage() {
  local app_path="$1"
  local offenders

  offenders="$(
    find "$app_path" -type f -perm -111 -print 2>/dev/null |
      while IFS= read -r binary; do
        if otool -L "$binary" 2>/dev/null | grep -F "libiris_drive_app_core.dylib" >/dev/null; then
          printf '%s\n' "$binary"
        fi
      done
  )"
  if [[ -n "$offenders" ]]; then
    echo "FAIL: iOS app links iris-drive app-core dynamically; physical devices cannot load host build paths." >&2
    echo "$offenders" >&2
    exit 1
  fi
}

run_ui_test() {
  local use_app_group=0
  if [[ "${1:-}" == "--app-group" ]]; then
    use_app_group=1
    shift
  fi
  local only_testing="$1"
  shift
  local run_stem
  local run_file
  local env_updates=()
  local -a python_args
  local -a test_command
  while [[ $# -gt 0 ]]; do
    env_updates+=("$1")
    shift
  done
  run_stem="$(mktemp "$DERIVED_DATA/Build/Products/IrisDriveIOS-ui.XXXXXX")"
  run_file="$run_stem.xctestrun"
  mv "$run_stem" "$run_file"
  cp "$XCTESTRUN" "$run_file"

  if [[ "$use_app_group" != "1" ]]; then
    if [[ "${#env_updates[@]}" -gt 0 ]]; then
      env_updates=("IRIS_DRIVE_UI_TEST_BASE_DIR=$SIM_APP_BASE_DIR" "${env_updates[@]}")
    else
      env_updates=("IRIS_DRIVE_UI_TEST_BASE_DIR=$SIM_APP_BASE_DIR")
    fi
  fi

  python_args=("$run_file")
  if [[ "${#env_updates[@]}" -gt 0 ]]; then
    python_args+=("${env_updates[@]}")
  fi

  python3 - "${python_args[@]}" <<'PY'
import plistlib
import sys

path = sys.argv[1]
updates = {}
for assignment in sys.argv[2:]:
    key, separator, value = assignment.partition("=")
    if not separator:
        raise SystemExit(f"invalid environment assignment: {assignment}")
    updates[key] = value

with open(path, "rb") as handle:
    data = plistlib.load(handle)

for target in data.values():
    if not isinstance(target, dict) or "TestBundlePath" not in target:
        continue
    if target.get("IsUITestBundle"):
        for env_key in ("EnvironmentVariables", "TestingEnvironmentVariables", "UITargetAppEnvironmentVariables"):
            target.setdefault(env_key, {}).update(updates)
    else:
        fixtures = {key: value for key, value in updates.items() if key.startswith("IRIS_DRIVE_TEST_SHARE_")}
        for env_key in ("EnvironmentVariables", "TestingEnvironmentVariables"):
            target.setdefault(env_key, {}).update(fixtures)

with open(path, "wb") as handle:
    plistlib.dump(data, handle)
PY

  local status=0 build_log_offset=0
  [[ ! -f "$BUILD_LOG" ]] || build_log_offset="$(wc -c <"$BUILD_LOG" | tr -d ' ')"
  test_command=(xcodebuild \
    -xctestrun "$run_file" \
    -destination "$DESTINATION" \
    -only-testing:"$only_testing" \
    test-without-building)
  "${test_command[@]}" >>"$BUILD_LOG" 2>&1 || status=$?
  if [[ "$status" == 65 ]] \
    && ios_xcuitest_runner_install_busy_after "$BUILD_LOG" "$build_log_offset" "$BUNDLE_ID.UITests.xctrunner"; then
    echo "[ios-gui-smoke] waiting for the XCTest runner installation before retrying $only_testing" >&2
    if wait_for_ios_simulator_test_runner "$DEVICE_UDID" "$BUNDLE_ID.UITests.xctrunner"; then
      status=0
      "${test_command[@]}" >>"$BUILD_LOG" 2>&1 || status=$?
    fi
  elif [[ "$status" != 0 ]] \
    && ios_xcuitest_accessibility_session_disabled_after "$BUILD_LOG" "$build_log_offset"; then
    echo "[ios-gui-smoke] resetting disabled simulator accessibility session once" >&2
    restart_ios_simulator_accessibility_session "$DEVICE_UDID"
    status=0
    "${test_command[@]}" >>"$BUILD_LOG" 2>&1 || status=$?
  elif [[ "$status" != 0 ]] \
    && ios_xcuitest_background_assertion_timed_out_after "$BUILD_LOG" "$build_log_offset"; then
    echo "[ios-gui-smoke] retrying $only_testing once after the app launch timed out acquiring its background assertion" >&2
    xcrun simctl terminate "$DEVICE_UDID" "$BUNDLE_ID" >/dev/null 2>&1 || true
    status=0
    "${test_command[@]}" >>"$BUILD_LOG" 2>&1 || status=$?
  fi
  if [[ "$status" != 0 ]]; then
    echo "[ios-gui-smoke] $only_testing failed (Xcode $status). See $BUILD_LOG" >&2
  fi
  rm -f "$run_file"
  return "$status"
}

reset_sim_app_group_state() {
  local data_container group_container

  xcrun simctl uninstall "$DEVICE_UDID" "$BUNDLE_ID" >/dev/null 2>&1 || true
  xcrun simctl uninstall "$DEVICE_UDID" "$SHARE_SOURCE_BUNDLE_ID" >/dev/null 2>&1 || true
  xcrun simctl install "$DEVICE_UDID" "$APP_PATH" >/dev/null
  xcrun simctl install "$DEVICE_UDID" "$SHARE_SOURCE_APP_PATH" >/dev/null
  data_container="$(xcrun simctl get_app_container "$DEVICE_UDID" "$BUNDLE_ID" data 2>/dev/null || true)"
  group_container="$(xcrun simctl get_app_container "$DEVICE_UDID" "$BUNDLE_ID" "$APP_GROUP_ID" 2>/dev/null || true)"
  if [[ -z "$data_container" ]]; then
    echo "FAIL: simulator app data container was not created for share-sheet smoke." >&2
    exit 1
  fi
  if [[ -z "$group_container" ]]; then
    echo "FAIL: simulator app group container was not created for share-sheet smoke." >&2
    exit 1
  fi
  xcrun simctl terminate "$DEVICE_UDID" "$BUNDLE_ID" >/dev/null 2>&1 || true
  xcrun simctl terminate "$DEVICE_UDID" "$SHARE_SOURCE_BUNDLE_ID" >/dev/null 2>&1 || true
  safe_remove_sim_container "$data_container/Library/Application Support/IrisDrive"
  safe_remove_sim_container "$group_container/IrisDrive"
  SIM_APP_BASE_DIR="$group_container/IrisDrive"
  mkdir -p "$SIM_APP_BASE_DIR"
  configure_ios_smoke_blossom "$SIM_APP_BASE_DIR"
  configure_ios_smoke_relay "$SIM_APP_BASE_DIR"
  clear_sim_env IRIS_DRIVE_DEBUG_ACTION IRIS_DRIVE_DEBUG_OWNER IRIS_DRIVE_UI_TEST_BASE_DIR
}

verify_share_sheet_import() {
  local provider_json
  local output

  provider_json="$("$IDRIVE" --config-dir "$SIM_APP_BASE_DIR" provider list)"
  if ! PROVIDER_JSON="$provider_json" python3 - "$SHARE_SHEET_SMOKE_FILE" "$SHARE_SHEET_SMOKE_CONTENT" "$SHARE_SHEET_SMOKE_BYTES" <<'PY'; then
import json
import os
import sys

expected_name = sys.argv[1]
expected_size = int(sys.argv[3]) if sys.argv[3] else len(sys.argv[2].encode("utf-8"))
provider = json.loads(os.environ["PROVIDER_JSON"])
entries = provider.get("entries") or []
ok = (
    provider.get("file_count") == 1
    and any(
        entry.get("path") == expected_name
        and entry.get("kind") == "file"
        and entry.get("size") == expected_size
        for entry in entries
    )
)
raise SystemExit(0 if ok else 1)
PY
    echo "FAIL: iOS share-sheet import did not produce the expected provider entry." >&2
    echo "$provider_json" >&2
    exit 1
  fi

  output="$(mktemp -t iris-drive-ios-share-sheet.XXXXXX)"
  "$IDRIVE" --config-dir "$SIM_APP_BASE_DIR" provider read "$SHARE_SHEET_SMOKE_FILE" "$output" >/dev/null
  if ! python3 - "$output" "$SHARE_SHEET_SMOKE_CONTENT" "$SHARE_SHEET_SMOKE_BYTES" <<'PY'; then
import array
import hashlib
import pathlib
import sys

path, content, size = sys.argv[1], sys.argv[2], sys.argv[3]
if not size:
    raise SystemExit(0 if pathlib.Path(path).read_text(encoding="utf-8") == content else 1)
# The share source app writes the little-endian sequence i * 2654435761 (mod 2^32).
size = int(size)
words = array.array("I", ((i * 2654435761) & 0xFFFFFFFF for i in range(1, size // 4 + 2)))
if sys.byteorder != "little":
    words.byteswap()
expected = hashlib.sha256(words.tobytes()[:size]).hexdigest()
digest = hashlib.sha256()
with open(path, "rb") as stored:
    for block in iter(lambda: stored.read(1 << 20), b""):
        digest.update(block)
raise SystemExit(0 if digest.hexdigest() == expected else 1)
PY
    echo "FAIL: iOS share-sheet import bytes did not match expected content." >&2
    exit 1
  fi
  rm -f "$output"
}

cargo build -p idrive

iris_drive_ios_build_app_core

if command -v xcodegen >/dev/null 2>&1; then
  (cd "$ROOT/ios" && xcodegen generate)
elif [[ ! -d "$PROJECT" ]]; then
  echo "FAIL: $PROJECT is missing and xcodegen is not installed" >&2
  exit 1
fi

DEVICE_UDID="$(select_simulator)"
DESTINATION="platform=iOS Simulator,id=$DEVICE_UDID"

xcodebuild \
  -project "$PROJECT" \
  -scheme "$SCHEME" \
  -configuration "$CONFIGURATION" \
  -derivedDataPath "$DERIVED_DATA" \
  -destination "$DESTINATION" \
  CODE_SIGNING_ALLOWED=YES \
  CODE_SIGNING_REQUIRED=YES \
  CODE_SIGN_IDENTITY="${IRIS_DRIVE_IOS_CODE_SIGN_IDENTITY:--}" \
  PROVISIONING_PROFILE_SPECIFIER= \
  ARCHS="$RUST_IOS_ARCH" \
  ONLY_ACTIVE_ARCH=YES \
  LIBRARY_SEARCH_PATHS="$RUST_LIB_DIR" \
  OTHER_LDFLAGS="$RUST_STATIC_LIB" \
  build-for-testing >"$BUILD_LOG"

APP_PATH="$(resolve_app_path)"
if [[ -z "$APP_PATH" || ! -d "$APP_PATH" ]]; then
  echo "FAIL: built iOS app not found. Build log: $BUILD_LOG" >&2
  exit 1
fi
SHARE_SOURCE_APP_PATH="$(resolve_share_source_app_path)"
if [[ -z "$SHARE_SOURCE_APP_PATH" || ! -d "$SHARE_SOURCE_APP_PATH" ]]; then
  echo "FAIL: built iOS share source app not found. Build log: $BUILD_LOG" >&2
  exit 1
fi
iris_drive_ios_assert_build_configuration "$APP_PATH"
assert_static_app_core_linkage "$APP_PATH"
iris_drive_ios_assert_simulator_entitlements "$DERIVED_DATA" "$CONFIGURATION"

XCTESTRUN="$(resolve_xctestrun)"
if [[ -z "$XCTESTRUN" || ! -f "$XCTESTRUN" ]]; then
  echo "FAIL: iOS UI test run file not found. Build log: $BUILD_LOG" >&2
  exit 1
fi

xcrun simctl boot "$DEVICE_UDID" >/dev/null 2>&1 || true
xcrun simctl bootstatus "$DEVICE_UDID" -b >/dev/null

start_local_relay
start_ios_smoke_blossom
run_ui_test "IrisDriveIOSShareExtensionTests" \
  "IRIS_DRIVE_TEST_SHARE_RELAY=${LOCAL_RELAY_URL:?Missing local relay fixture}" \
  "IRIS_DRIVE_TEST_SHARE_BLOSSOM=${IOS_SMOKE_BLOSSOM_URL:?Missing local storage fixture}"
if ! grep -q "DriveBrowserFolderTests testFolderPublishesIndependentGuestLinksAndSavesSnapshot].* passed (" "$BUILD_LOG"; then
  echo "FAIL: iOS did not complete the folder sharing and snapshot test" >&2
  exit 1
fi

reset_sim_app_state
run_ui_test "IrisDriveIOSUITests/IrisDriveIOSUITests/testWelcomeRoutesWithoutSetupTitle"

reset_sim_app_state
run_ui_test "IrisDriveIOSUITests/IrisDriveIOSUITests/testCancelSignInRequestRequiresConfirmation"

reset_sim_app_state
run_ui_test "IrisDriveIOSUITests/IrisDriveIOSUITests/testSettingsLogoutRequiresConfirmation"

reset_sim_app_state
run_ui_test "IrisDriveIOSUITests/IrisDriveIOSUITests/testLinkThisDeviceFromWelcome"

reset_sim_app_group_state
run_ui_test \
  --app-group \
  "IrisDriveIOSUITests/IrisDriveIOSUITests/testShareSheetImportsFileFromExternalSender" \
  "IRIS_DRIVE_UI_TEST_SHARE_SHEET_FILE=$SHARE_SHEET_SMOKE_FILE" \
  "IRIS_DRIVE_UI_TEST_SHARE_SHEET_CONTENT=$SHARE_SHEET_SMOKE_CONTENT" \
  ${SHARE_SHEET_SMOKE_BYTES:+"IRIS_DRIVE_UI_TEST_SHARE_SHEET_BYTES=$SHARE_SHEET_SMOKE_BYTES"}
verify_share_sheet_import

configure_ios_smoke_blossom "$OWNER_CONFIG"
owner_json="$("$IDRIVE" --config-dir "$OWNER_CONFIG" init --force --label "CLI owner")"
configure_owner_local_relay
owner_invite="$(python3 -c 'import json,sys; print(json.load(sys.stdin)["app_key_link_invite"]["url"])' <<<"$owner_json")"
owner_app_key_npub="$(python3 -c 'import json,sys; print(json.load(sys.stdin)["current_app_key_npub"])' <<<"$owner_json")"
OWNER_FIPS_PORT="$(unused_loopback_port)"
owner_fips_peer="$owner_app_key_npub=127.0.0.1:$OWNER_FIPS_PORT"
IRIS_DRIVE_FIPS_UDP_BIND_ADDR="127.0.0.1:$OWNER_FIPS_PORT" \
  IRIS_DRIVE_FIPS_UDP_EXTERNAL_ADDR="127.0.0.1:$OWNER_FIPS_PORT" \
  IRIS_DRIVE_FIPS_UDP_PUBLIC=false \
  IRIS_DRIVE_FIPS_ENABLE_BOOTSTRAP=false \
  IRIS_DRIVE_FIPS_ENABLE_WEBRTC=false \
  IRIS_DRIVE_FIPS_OPEN_DISCOVERY_MAX_PENDING="$OWNER_FIPS_OPEN_DISCOVERY_MAX_PENDING" \
  "$IDRIVE" --config-dir "$OWNER_CONFIG" daemon --watch-interval 0 --no-gateway \
  >"$OWNER_DAEMON_LOG" 2>&1 &
OWNER_DAEMON_PID="$!"
if ! wait_for_owner_fips 20; then
  echo "FAIL: owner daemon did not start FIPS for iOS GUI link delivery." >&2
  cat "$OWNER_DAEMON_LOG" >&2 || true
  exit 1
fi

reset_sim_app_state
launch_sim_app \
  "IRIS_DRIVE_FIPS_STATIC_PEERS=$owner_fips_peer" \
  "IRIS_DRIVE_FIPS_ENABLE_BOOTSTRAP=false" \
  "IRIS_DRIVE_FIPS_ENABLE_WEBRTC=false" \
  "IRIS_DRIVE_FIPS_UDP_BIND_ADDR=127.0.0.1:0" \
  "IRIS_DRIVE_FIPS_UDP_EXTERNAL_ADDR=" \
  "IRIS_DRIVE_DEBUG_ACTION=link-device" \
  "IRIS_DRIVE_DEBUG_OWNER=$owner_invite"

STATE_FILE="$SIM_APP_BASE_DIR/debug-state.json"
if ! wait_for_config_status \
  "$SIM_APP_BASE_DIR" \
  'import json,sys; s=json.load(sys.stdin); a=s.get("profile") or {}; raise SystemExit(0 if a.get("authorization_state") == "awaiting_approval" and a.get("app_key_link_request") else 1)' \
  15; then
  echo "FAIL: iOS owner invite did not create an awaiting linked-device profile." >&2
  [[ -f "$STATE_FILE" ]] && cat "$STATE_FILE" >&2
  exit 1
fi
run_ui_test \
  "IrisDriveIOSUITests/IrisDriveIOSUITests/testAwaitingApprovalViewVisible" \
  "IRIS_DRIVE_FIPS_STATIC_PEERS=$owner_fips_peer" \
  "IRIS_DRIVE_FIPS_ENABLE_BOOTSTRAP=false" \
  "IRIS_DRIVE_FIPS_ENABLE_WEBRTC=false" \
  "IRIS_DRIVE_FIPS_UDP_BIND_ADDR=127.0.0.1:0" \
  "IRIS_DRIVE_FIPS_UDP_EXTERNAL_ADDR="
launch_sim_app \
  "IRIS_DRIVE_FIPS_STATIC_PEERS=$owner_fips_peer" \
  "IRIS_DRIVE_FIPS_ENABLE_BOOTSTRAP=false" \
  "IRIS_DRIVE_FIPS_ENABLE_WEBRTC=false" \
  "IRIS_DRIVE_FIPS_UDP_BIND_ADDR=127.0.0.1:0" \
  "IRIS_DRIVE_FIPS_UDP_EXTERNAL_ADDR="
linked_device="$("$IDRIVE" --config-dir "$SIM_APP_BASE_DIR" status \
  | python3 -c 'import json,sys; print(json.load(sys.stdin)["profile"]["current_app_key_npub"])')"
if ! wait_for_owner_inbound_request "$linked_device" 30; then
  echo "FAIL: owner did not receive the iOS GUI app-key-link request over FIPS." >&2
  "$IDRIVE" --config-dir "$OWNER_CONFIG" status >&2 || true
  cat "$OWNER_DAEMON_LOG" >&2 || true
  exit 1
fi
request_url="$(owner_inbound_request_url "$linked_device")"
approve_status=0
cli_owner_approval_started="$(date +%s)"
cli_owner_approval_deadline=$((cli_owner_approval_started + 15))
approved_json="$("$IDRIVE" --config-dir "$OWNER_CONFIG" approve "$request_url" --label "iOS UI linked")" || approve_status="$?"
python3 - "$cli_owner_approval_started" "$cli_owner_approval_deadline" "$approved_json" <<'PY'
import json, sys, time
try:
    result = json.loads(sys.argv[3])
except json.JSONDecodeError:
    result = {}
if not isinstance(result, dict):
    result = {}
print("IOS_CLI_OWNER_APPROVAL_COMMAND " + json.dumps({
    "started_at": int(sys.argv[1]), "deadline": int(sys.argv[2]),
    "command_finished_at": time.time(), "clock": "unix_seconds",
    "published_approval_events": result.get("published_approval_events"),
    "approval_publish_error": result.get("approval_publish_error"),
}, separators=(",", ":"), sort_keys=True))
PY
if [[ "$approve_status" != "0" ]]; then
  echo "FAIL: CLI owner could not approve the inbound iOS UI request." >&2
  echo "request_url_length=${#request_url}" >&2
  echo "request_url_prefix=${request_url:0:96}" >&2
  "$IDRIVE" --config-dir "$OWNER_CONFIG" status >&2 || true
  cat "$OWNER_DAEMON_LOG" >&2 || true
  exit "$approve_status"
fi
roster_size="$(python3 -c 'import json,sys; print(json.load(sys.stdin)["roster_size"])' <<<"$approved_json")"
if [[ "$roster_size" != "2" ]]; then
  echo "FAIL: CLI owner did not approve the inbound iOS UI link request." >&2
  echo "$approved_json" >&2
  exit 1
fi
if ! before_deadline "$cli_owner_approval_deadline"; then
  echo "FAIL: CLI owner approval command exceeded the 15-second iOS delivery budget." >&2
  exit 1
fi

# The receiver is already running with these FIPS settings. Restarting it here
# interrupts the exchange and spends the delivery budget on simulator lifecycle.
STATE_FILE="$SIM_APP_BASE_DIR/debug-state.json"
if ! wait_for_config_status_before \
  "$SIM_APP_BASE_DIR" \
  'import json,sys; s=json.load(sys.stdin); a=s.get("profile") or {}; raise SystemExit(0 if a.get("authorization_state") == "authorized" else 1)' \
  "$cli_owner_approval_deadline"; then
  echo "FAIL: iOS GUI authorization was not observed within 15 seconds of starting the approval command." >&2
  print_cli_owner_ack_diagnostics "CLI-owner-to-iOS-ingestion" >&2 || true
  [[ -f "$STATE_FILE" ]] && cat "$STATE_FILE" >&2
  "$IDRIVE" --config-dir "$OWNER_CONFIG" status >&2 || true
  cat "$OWNER_DAEMON_LOG" >&2 || true
  exit 1
fi
echo "IOS_CLI_OWNER_AUTHORIZATION_OBSERVED host_observed_at=$(python3 -c 'import time; print(time.time())') deadline=$cli_owner_approval_deadline"
wait_for_approval_ack "$OWNER_CONFIG" "CLI-owner-to-iOS" "$cli_owner_approval_deadline"
assert_ios_smoke_blossom_handoff "$approved_json"
if [[ "${IRIS_DRIVE_IOS_CLI_OWNER_ACK_ONLY:-0}" == "1" ]]; then
  SMOKE_COMPLETED=1
  echo "IOS_CLI_OWNER_ACK_SMOKE_OK"
  exit 0
fi

run_ui_test \
  "IrisDriveIOSUITests/IrisDriveIOSUITests/testApprovedLinkedDeviceLeavesWaiting" \
  "IRIS_DRIVE_FIPS_STATIC_PEERS=$owner_fips_peer" \
  "IRIS_DRIVE_FIPS_ENABLE_BOOTSTRAP=false" \
  "IRIS_DRIVE_FIPS_ENABLE_WEBRTC=false" \
  "IRIS_DRIVE_FIPS_UDP_BIND_ADDR=127.0.0.1:0" \
  "IRIS_DRIVE_FIPS_UDP_EXTERNAL_ADDR="

STATE_FILE="$SIM_APP_BASE_DIR/debug-state.json"
if ! wait_for_debug_state \
  "$STATE_FILE" \
  'import json,sys; s=json.load(sys.stdin); ui=s.get("ui",{}); a=ui.get("profile") or {}; current=a.get("current_app_key_npub") or a.get("device_pubkey"); devices=ui.get("app_actors") or ui.get("devices") or []; ok=ui.get("setup_complete") and not ui.get("awaiting_approval") and a.get("authorization_state") == "authorized" and any(d.get("pubkey") == current and (d.get("is_current_app_key") or d.get("is_current_device")) and d.get("state") == "Linked" for d in devices); raise SystemExit(0 if ok else 1)' \
  45; then
  echo "FAIL: iOS GUI device did not show linked/authorized after the owner approved its FIPS request." >&2
  [[ -f "$STATE_FILE" ]] && cat "$STATE_FILE" >&2
  "$IDRIVE" --config-dir "$OWNER_CONFIG" status >&2 || true
  cat "$OWNER_DAEMON_LOG" >&2 || true
  exit 1
fi

reset_sim_app_state
run_ui_test "IrisDriveIOSUITests/IrisDriveIOSUITests/testCreateProfileFromWelcome"
reset_sim_app_state
run_ui_test "IrisDriveIOSUITests/IrisDriveIOSUITests/testCreateProfileWithUsernameCanSkipProfilePhoto"
run_ui_test "IrisDriveIOSUITests/IrisDriveIOSUITests/testOpenIrisAppsLoadsBrowserWithoutConnectionError"
run_ui_test "IrisDriveIOSUITests/IrisDriveIOSUITests/testMyDriveShowsSyncStatusWithoutMobilePauseControls"
run_ui_test "IrisDriveIOSUITests/IrisDriveIOSUITests/testOpenDriveFolderInFilesApp"

STATE_FILE="$SIM_APP_BASE_DIR/debug-state.json"
if ! wait_for_debug_state \
  "$STATE_FILE" \
  'import json,sys; s=json.load(sys.stdin); a=s.get("ui",{}).get("profile") or {}; raise SystemExit(0 if a.get("authorization_state") == "authorized" and a.get("app_key_link_invite") else 1)' \
  15; then
  echo "FAIL: iOS Create profile UI did not initialize an owner profile." >&2
  [[ -f "$STATE_FILE" ]] && cat "$STATE_FILE" >&2
  exit 1
fi
app_invite="$(python3 -c 'import json,sys; print(json.load(sys.stdin)["ui"]["profile"]["app_key_link_invite"])' <"$STATE_FILE")"
xcrun simctl terminate "$DEVICE_UDID" "$BUNDLE_ID" >/dev/null 2>&1 || true
# The Files-app test resets and seeds native state, including network defaults.
# Restore fixture routes while its owner is stopped, preserving its profile.
configure_ios_smoke_blossom "$SIM_APP_BASE_DIR"
configure_ios_smoke_relay "$SIM_APP_BASE_DIR"
configure_ios_smoke_blossom "$LINKED_CONFIG"
configure_ios_smoke_relay "$LINKED_CONFIG"
linked_json="$("$IDRIVE" --config-dir "$LINKED_CONFIG" link "$app_invite" --label "iOS UI linked")"
linked_request="$(python3 -c 'import json,sys; print(json.load(sys.stdin)["app_key_link_request"]["url"])' <<<"$linked_json")"
linked_request_b64="$(printf '%s' "$linked_request" | base64_value)"

assert_config_link_state "$SIM_APP_BASE_DIR" 1 0 "link request setup"
run_ui_test \
  "IrisDriveIOSUITests/IrisDriveDeviceApprovalUITests/testDeviceApprovalUniversalLinkCancelDoesNotApprove" \
  "IRIS_DRIVE_UI_TEST_DEEP_LINK_REQUEST_B64=$linked_request_b64" \
  "IRIS_DRIVE_UI_TEST_LINKED_DEVICE_LABEL=iOS UI linked"
assert_config_link_state "$SIM_APP_BASE_DIR" 1 0 "canceling the universal-link confirmation"

LINKED_SYNC_OBSERVATION_FILE="$(mktemp -t iris-drive-ios-ui-linked-observed.XXXXXX)"
LINKED_ACK_OBSERVATION_FILE="$(mktemp -t iris-drive-ios-ui-linked-ack-observed.XXXXXX)"
start_linked_device_sync_observer \
  "$LINKED_CONFIG" \
  "$SIM_APP_BASE_DIR" \
  2 \
  "$LINKED_SYNC_OBSERVATION_FILE" \
  "$LINKED_ACK_OBSERVATION_FILE" \
  LINKED_SYNC_OBSERVER_PID
run_ui_test \
  "IrisDriveIOSUITests/IrisDriveDeviceApprovalUITests/testDeviceApprovalUniversalLinkApprovesOnlyAfterTap" \
  "IRIS_DRIVE_UI_TEST_DEEP_LINK_REQUEST_B64=$linked_request_b64" \
  "IRIS_DRIVE_UI_TEST_LINKED_DEVICE_LABEL=iOS UI linked"
assert_config_link_state "$SIM_APP_BASE_DIR" 2 any "explicit universal-link approval"
linked_deadline="$(approval_deadline "$STATE_FILE")"

if ! assert_linked_device_exchange_observed_before \
  "$LINKED_SYNC_OBSERVER_PID" \
  "$LINKED_SYNC_OBSERVATION_FILE" \
  "$LINKED_ACK_OBSERVATION_FILE" \
  "$STATE_FILE" \
  "$linked_deadline" \
  "universal-link"; then
  "$IDRIVE" --config-dir "$LINKED_CONFIG" status >&2 || true
  "$IDRIVE" --config-dir "$SIM_APP_BASE_DIR" status >&2 || true
  exit 1
fi
LINKED_SYNC_OBSERVER_PID=""
rm -f "$LINKED_SYNC_OBSERVATION_FILE" "$LINKED_ACK_OBSERVATION_FILE"
LINKED_SYNC_OBSERVATION_FILE=""
LINKED_ACK_OBSERVATION_FILE=""

configure_ios_smoke_blossom "$MANUAL_LINKED_CONFIG"
configure_ios_smoke_relay "$MANUAL_LINKED_CONFIG"
manual_linked_json="$("$IDRIVE" --config-dir "$MANUAL_LINKED_CONFIG" link "$app_invite" --label "iOS UI manual")"
manual_linked_device="$(python3 -c 'import json,sys; print(json.load(sys.stdin)["current_app_key_npub"])' <<<"$manual_linked_json")"
manual_linked_request="$(python3 -c 'import json,sys; print(json.load(sys.stdin)["app_key_link_request"]["url"])' <<<"$manual_linked_json")"
manual_linked_request_b64="$(printf '%s' "$manual_linked_request" | base64_value)"
MANUAL_LINKED_SYNC_OBSERVATION_FILE="$(mktemp -t iris-drive-ios-ui-manual-linked-observed.XXXXXX)"
MANUAL_LINKED_ACK_OBSERVATION_FILE="$(mktemp -t iris-drive-ios-ui-manual-linked-ack-observed.XXXXXX)"
start_linked_device_sync_observer \
  "$MANUAL_LINKED_CONFIG" \
  "$SIM_APP_BASE_DIR" \
  3 \
  "$MANUAL_LINKED_SYNC_OBSERVATION_FILE" \
  "$MANUAL_LINKED_ACK_OBSERVATION_FILE" \
  MANUAL_LINKED_SYNC_OBSERVER_PID
run_ui_test \
  "IrisDriveIOSUITests/IrisDriveIOSUITests/testAddLinkedDeviceFromDevices" \
  "IRIS_DRIVE_UI_TEST_LINKED_DEVICE=$manual_linked_device" \
  "IRIS_DRIVE_UI_TEST_LINKED_DEVICE_REQUEST_B64=$manual_linked_request_b64" \
  "IRIS_DRIVE_UI_TEST_LINKED_DEVICE_LABEL=iOS UI manual"
assert_config_link_state "$SIM_APP_BASE_DIR" 3 any "explicit manual approval"
manual_linked_deadline="$(approval_deadline "$STATE_FILE")"

if ! assert_linked_device_exchange_observed_before \
  "$MANUAL_LINKED_SYNC_OBSERVER_PID" \
  "$MANUAL_LINKED_SYNC_OBSERVATION_FILE" \
  "$MANUAL_LINKED_ACK_OBSERVATION_FILE" \
  "$STATE_FILE" \
  "$manual_linked_deadline" \
  "manual-link"; then
  "$IDRIVE" --config-dir "$MANUAL_LINKED_CONFIG" status >&2 || true
  "$IDRIVE" --config-dir "$SIM_APP_BASE_DIR" status >&2 || true
  exit 1
fi
MANUAL_LINKED_SYNC_OBSERVER_PID=""
rm -f "$MANUAL_LINKED_SYNC_OBSERVATION_FILE" "$MANUAL_LINKED_ACK_OBSERVATION_FILE"
MANUAL_LINKED_SYNC_OBSERVATION_FILE=""
MANUAL_LINKED_ACK_OBSERVATION_FILE=""

STATE_FILE="$SIM_APP_BASE_DIR/debug-state.json"
if ! wait_for_debug_state \
  "$STATE_FILE" \
  'import json,sys; s=json.load(sys.stdin); ui=s.get("ui",{}); devices=ui.get("app_actors") or ui.get("devices") or []; raise SystemExit(0 if any(d.get("role") == "member" and d.get("state") == "Linked" and d.get("display_label") == "iOS UI linked" for d in devices) and len(devices) >= 2 else 1)' \
  15; then
  echo "FAIL: iOS Add Device UI did not add the linked device." >&2
  [[ -f "$STATE_FILE" ]] && cat "$STATE_FILE" >&2
  exit 1
fi

SMOKE_COMPLETED=1
echo "IOS_GUI_LINKING_SMOKE_OK"
echo "device=$DEVICE_UDID"
echo "build_log=$BUILD_LOG"
