#!/usr/bin/env bash

set -Eeuo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
LAUNCH_LIFECYCLE="$ROOT/scripts/lib/macos-app-launch-smoke.sh"

bash - "$LAUNCH_LIFECYCLE" <<'BASH'
set -Eeuo pipefail
source "$1"
app_is_running() { return 0; }
app_process_pids() { printf '123\n'; }
macos_app_has_product_log() { return 1; }
macos_appintents_linkd_stall_for_pid() { [[ "$1" == 123 ]]; }
macos_launch_stall_is_retryable
macos_app_has_product_log() { return 0; }
if macos_launch_stall_is_retryable; then
  echo "product startup output must forbid AppIntents relaunch" >&2
  exit 1
fi
macos_app_has_product_log() { return 1; }
app_is_running() { return 1; }
if macos_launch_stall_is_retryable; then
  echo "app crash must forbid AppIntents relaunch" >&2
  exit 1
fi
BASH

python3 - "$ROOT" <<'PY'
from concurrent.futures import ThreadPoolExecutor
import copy
import json
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

root = Path(sys.argv[1])
launch_src = (root / "scripts/lib/macos-app-launch-smoke.sh").read_text()
body = launch_src.split("launch_macos_smoke_app_with_targeted_recovery() {", 1)[1]
if body.count("launch_macos_smoke_app_once") != 2:
    raise SystemExit("targeted launch recovery must allow exactly one relaunch")
if body.index("macos_launch_stall_is_retryable") > body.index("terminate_app_process"):
    raise SystemExit("launch recovery must prove the AppIntents stall before termination")

cross_vm_src = (root / "scripts/cross-vm-e2e.sh").read_text()
markers = [
    'desktop_gui_primary_request_url="$request_url"',
    "configure_fips_static_hints",
    'start_daemon "$label"',
    'run_timed_desktop_gui_primary_approval "$desktop_gui_primary_request_url"',
    "wait_for_all_linking_complete",
]
positions = [cross_vm_src.rindex(marker) for marker in markers]
if positions != sorted(positions):
    raise SystemExit(
        "desktop GUI link timing must start after peer setup/daemon startup and "
        "immediately before owner approval"
    )

device_link = str(root / "scripts/lib/cross-vm-device-link.sh")

# 1. Deadline regression cases (run in parallel).
poll_prefix = r'''
source "$1"
POLL_SECS=3
print_statuses() { :; }
started_at="$(monotonic_milliseconds)"
'''
poll_cases = [
    ("ready-before-deadline", r'''
ready_at=$((started_at + 120))
ready() { (( $(monotonic_milliseconds) >= ready_at )); }
wait_until_before ready-before-deadline "$((started_at + 800))" ready "$started_at" 0.05
''', 0, "ok: ready-before-deadline", 2),
    ("false-check-crosses-deadline", r'''
slow_false() { sleep 0.15; return 1; }
wait_until_before false-check-crosses-deadline "$((started_at + 80))" slow_false "$started_at"
''', 1, "timed out after 80ms", 2),
    ("late-success", r'''
late_success() { sleep 0.15; }
wait_until_before late-success "$((started_at + 80))" late_success "$started_at" 0.05
''', 1, "late success after", 2),
]

# 2. Reverse-approval status matrix (15 cases, run in parallel).
labels = ["owner", "windows", "macos", "ios", "android"]
authorized = {"profile": {"authorization_state": "authorized", "pending_device_approval_receipt_count": 0}}
direct = lambda peer: {"app_key_npub": peer, "fips_online": True, "fips_direct_online": True}
baseline = {label: copy.deepcopy(authorized) for label in labels}
baseline["windows"]["peers"] = [direct("aux-key")]
baseline["aux"] = {
    **copy.deepcopy(authorized),
    "network": {"fips": {"running": True, "fresh": True}},
    "peers": [direct("windows-key")],
}
status_cases = [("ready", None, None), ("missing-windows", None, None), ("failed-windows-query", None, None)]
for label, path, value in [
    ("owner", ("profile", "authorization_state"), "awaiting_approval"),
    ("android", ("profile", "pending_device_approval_receipt_count"), 1),
    ("aux", ("profile", "authorization_state"), "awaiting_approval"),
    ("aux", ("profile", "pending_device_approval_receipt_count"), 1),
    ("aux", ("network", "fips", "running"), False),
    ("aux", ("network", "fips", "fresh"), False),
    ("aux", ("peers", 0, "fips_online"), False),
    ("aux", ("peers", 0, "fips_direct_online"), False),
    ("aux", ("peers", 0, "app_key_npub"), "wrong"),
    ("windows", ("peers", 0, "fips_online"), False),
    ("windows", ("peers", 0, "fips_direct_online"), False),
    ("windows", ("peers", 0, "app_key_npub"), "wrong"),
]:
    status_cases.append((f"{label}-{path[-1]}", (label, path), value))

# 3. Reverse-action lifecycle cases (5 cases, run in parallel with tight timeouts).
cleanup = "cleanup() {" + cross_vm_src.split("\ncleanup() {", 1)[1].split("\ntrap cleanup EXIT", 1)[0]
lifecycle_prefix = r'''
set -Eeuo pipefail
source "$1"
cd "$2"
owner_label=owner windows_label=windows owner_profile_id=profile
LABELS=(owner windows)
DESKTOP_GUI_LINKING=1 LINK_TIMEOUT_SECS=1 POLL_SECS=0.05 TIMEOUT_SECS=1 RUN_ID=fixture KEEP=0
bool_true() { return 0; }
host_value() { case "$2" in app_key_npub) echo windows-key;; base) echo /unused-fixture;; *) echo posix;; esac; }
idrive_cmd() { [[ "$2" != app-keys || "$3" != invite ]] || echo '{"url":"https://drive.iris.to/invite/fixture","admin_app_key_npub":"windows-key"}'; }
wait_until_for() { :; }
remote_exec() { :; }
sh_quote() { printf '%q' "$1"; }
run_desktop_gui_link_action_at() { :; }
desktop_gui_aux_idrive() { echo '{"profile":{"current_app_key_npub":"aux-key","app_key_link_request":{"url":"fixture","profile_id":"profile","admin_app_key_npub":"windows-key"}}}'; }
is_app_key_request_url() { return 0; }
start_desktop_gui_aux_daemon() { :; }
stop_desktop_gui_aux_daemon() { :; }
print_statuses() { :; }
write_desktop_gui_reverse_file() { [[ -f action-done ]]; touch file-reached; echo fixture-sha; }
wait_until() { :; }
stop_daemon() { [[ -f action-done ]]; touch cleanup-after-action; }
assert_local_shared_store_removed() { :; }
'''
lifecycle_cases = [
    ("observe-during-action", r'''
run_desktop_gui_link_action() { sleep 0.12; touch action-done; }
desktop_gui_reverse_link_complete() { [[ ! -f action-done ]] && touch observed-during-action; return 0; }
run_bidirectional_desktop_gui_linking
[[ -f observed-during-action ]] || { echo "predicate never ran while action was active" >&2; exit 1; }
[[ -f file-reached && -z "$DESKTOP_GUI_REVERSE_ACTION_PID" ]]
join_desktop_gui_reverse_action
''', 0),
    ("action-failure", r'''
run_desktop_gui_link_action() { sleep 0.05; touch action-done; echo action-failed >&2; return 7; }
desktop_gui_reverse_link_complete() { return 0; }
trap 'cleanup; [[ ! -f file-reached && -f cleanup-after-action ]]' EXIT
run_bidirectional_desktop_gui_linking
''', 7),
    ("predicate-timeout-joins-action", r'''
run_desktop_gui_link_action() { sleep 1.15; touch action-done; }
desktop_gui_reverse_link_complete() { return 1; }
trap 'cleanup; [[ ! -f file-reached && -f cleanup-after-action ]]' EXIT
run_bidirectional_desktop_gui_linking
''', 1),
    ("late-action-rejected", r'''
run_desktop_gui_link_action() { sleep 1.15; touch action-done; }
desktop_gui_reverse_link_complete() { return 0; }
trap 'cleanup; [[ ! -f file-reached && -f cleanup-after-action ]]' EXIT
run_bidirectional_desktop_gui_linking
''', 1),
    ("early-exit-joins-only-owned-action", r'''
(sleep 3) & foreign_pid=$!
run_desktop_gui_link_action() { sleep 0.08; touch action-done; }
run_desktop_gui_link_action &
DESKTOP_GUI_REVERSE_ACTION_PID=$!
trap 'cleanup; cleanup; [[ -f cleanup-after-action && -z "$DESKTOP_GUI_REVERSE_ACTION_PID" ]]; kill -0 "$foreign_pid" && touch foreign-preserved; kill "$foreign_pid"; wait "$foreign_pid" || true' EXIT
exit 9
''', 9),
]


def run_poll(case):
    name, body, status, marker, timeout = case
    result = subprocess.run(["bash", "-c", poll_prefix + body, "bash", device_link],
                            capture_output=True, text=True, timeout=timeout)
    output = result.stdout + result.stderr
    if result.returncode != status or marker not in output:
        raise RuntimeError(f"{name} failed: status={result.returncode} {output}")
    return f"deadline regression passed: {name}"


def run_status(case):
    name, mutation, value = case
    with tempfile.TemporaryDirectory() as directory:
        d = Path(directory)
        snapshots = copy.deepcopy(baseline)
        if mutation:
            label, path = mutation
            item = snapshots[label]
            for key in path[:-1]:
                item = item[key]
            item[path[-1]] = value
        for label, snapshot in snapshots.items():
            (d / label).write_text(json.dumps(snapshot))
        (d / "calls").write_text("")
        selected = [label for label in labels if name != "missing-windows" or label != "windows"]
        script = f'''source {shlex.quote(device_link)}
cd {shlex.quote(directory)}
LABELS=({' '.join(selected)})
windows_label=windows
DESKTOP_GUI_AUX_NPUB=aux-key
host_value() {{ echo windows-key; }}
desktop_gui_aux_idrive() {{ cat aux; }}
idrive_cmd() {{ echo "$1" >>calls; cat "$1"; [[ "$1" != windows || {shlex.quote(name)} != failed-windows-query ]]; }}
desktop_gui_reverse_link_complete
'''
        result = subprocess.run(["bash", "-c", script], capture_output=True, text=True, timeout=5)
        expected = 0 if name == "ready" else 1
        assert result.returncode == expected, (name, result.returncode, result.stderr)
        calls = (d / "calls").read_text().splitlines()
        assert calls.count("windows") <= 1, (name, "duplicate Windows status query", calls)
        if name == "ready":
            assert sorted(calls) == sorted(labels), ("missing readiness check", calls)


def run_primary_snapshot():
    with tempfile.TemporaryDirectory() as directory:
        d = Path(directory)
        for label in labels:
            status = copy.deepcopy(authorized)
            if label in ("owner", "windows"):
                status["peers"] = [direct("windows-key" if label == "owner" else "owner-key")]
            (d / label).write_text(json.dumps(status))
        script = r'''
source "$1"
cd "$2"
LABELS=(owner windows macos ios android)
owner_label=owner windows_label=windows DESKTOP_GUI_LINKING=1
bool_true() { return 0; }
host_value() { echo "$1-key"; }
idrive_cmd() {
    mkdir "started-$1" || return 1
    for _ in {1..100}; do
        if [[ -d started-owner && -d started-windows && -d started-macos && -d started-ios && -d started-android ]]; then
            cat "$1"
            return
        fi
        sleep 0.02
    done
    return 1
}
all_linking_complete
'''
        def sample():
            for marker in d.glob("started-*"):
                marker.rmdir()
            return subprocess.run(["bash", "-c", script, "bash", device_link, directory],
                                  capture_output=True, text=True, timeout=5).returncode

        assert sample() == 0, "primary approval did not sample all peers once concurrently"
        for label in ("owner", "windows"):
            path = d / label
            original = path.read_text()
            status = json.loads(original)
            status["peers"][0]["fips_direct_online"] = False
            path.write_text(json.dumps(status))
            assert sample() == 1, f"primary approval accepted missing {label} direct link"
            path.write_text(original)
        return "PRIMARY_APPROVAL_SINGLE_CONCURRENT_SAMPLE_OK"


def run_lifecycle(case):
    name, body, expected = case
    with tempfile.TemporaryDirectory() as directory:
        result = subprocess.run(
            ["bash", "-c", lifecycle_prefix + cleanup + "\n" + body, "bash", device_link, directory],
            capture_output=True, text=True, timeout=4,
        )
        if result.returncode != expected:
            raise RuntimeError(f"{name}: expected={expected} actual={result.returncode}\n{result.stdout}{result.stderr}")
        state = Path(directory)
        assert (state / "action-done").exists(), (name, "action not joined")
        assert (state / "file-reached").exists() == (expected == 0), (name, "invalid post-link file acceptance")
        if expected:
            assert (state / "cleanup-after-action").exists(), (name, "cleanup ran before action completed")
        if name == "action-failure":
            assert "action-failed" in result.stderr, "action error output was lost"
        if name == "early-exit-joins-only-owned-action":
            assert (state / "foreign-preserved").exists(), "cleanup affected unrelated child"
    return f"reverse action lifecycle passed: {name}"


with ThreadPoolExecutor(max_workers=8) as pool:
    primary_sample = pool.submit(run_primary_snapshot)
    poll_futs = [pool.submit(run_poll, c) for c in poll_cases]
    status_futs = [pool.submit(run_status, c) for c in status_cases]
    life_futs = [pool.submit(run_lifecycle, c) for c in lifecycle_cases]
    print(primary_sample.result())
    for fut in poll_futs:
        print(fut.result())
    for fut in status_futs:
        fut.result()
    print(f"REVERSE_APPROVAL_STATUS_CASES_OK count={len(status_cases)}")
    for fut in life_futs:
        print(fut.result())
PY

echo "DESKTOP_GUI_E2E_KIT_OK"
