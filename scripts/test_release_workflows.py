#!/usr/bin/env python3

import ast
from concurrent.futures import ThreadPoolExecutor
import contextlib
import io
import json
import os
import plistlib
import shlex
import shutil
import subprocess
import sys
import tempfile
import textwrap
import time
import unittest
from pathlib import Path
from typing import Optional

from test_cross_vm_powershell_transport import WindowsPowerShellTransportTests
from test_idle_cpu_gate import CrossVmIdleGateTests, ProcessIdleCpuTests
from test_macos_app_registration import MacAppRegistrationTests
from test_macos_owner_link_failure import OwnerLinkFailureTests
from test_macos_finder_smoke import FinderSmokeLogs
from test_macos_smoke_profile import MacSmokeProfileTests
from test_local_blossom_server import BlossomStartupTests
from test_ios_linking_observer import IosLinkingObserverTests
from test_ios_probe_console import IosProbeConsoleTests
from test_ios_verified_prefix import VerifiedIOSPrefixTests
from test_mobile_provider_readback import MobileProviderReadbackTests


ROOT = Path(__file__).resolve().parents[1]
WORKFLOW_TIMEOUT_SECONDS = 15


class ReleaseWorkflowTests(unittest.TestCase):
    def setUp(self) -> None:
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.repo = Path(self.temp.name)
        self.scripts = self.repo / "scripts"
        self.bin = self.repo / "bin"
        self.state = self.repo / "state"
        self.scripts.mkdir()
        self.bin.mkdir()
        self.state.mkdir()

    def copy_script(self, name: str) -> Path:
        destination = self.scripts / name
        shutil.copy2(ROOT / "scripts" / name, destination)
        destination.chmod(0o755)
        for helper_name in ("parallel-gate.sh", "cargo-test-bins.py"):
            helper = ROOT / "scripts" / "lib" / helper_name
            if helper.exists():
                helper_destination = self.scripts / "lib" / helper_name
                helper_destination.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(helper, helper_destination)
        return destination

    def write_executable(self, path: Path, body: str) -> None:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("#!/usr/bin/env bash\nset -Eeuo pipefail\n" + body, encoding="utf-8")
        path.chmod(0o755)

    def environment(self, **overrides: str) -> dict[str, str]:
        environment = os.environ.copy()
        environment.update(
            {
                "PATH": f"{self.bin}:{environment['PATH']}",
                "RELEASE_WORKFLOW_TEST_STATE": str(self.state),
            }
        )
        environment.update(overrides)
        return environment

    def emitted_cross_vm_setup(self, kind: str) -> str:
        source = (ROOT / "scripts/cross-vm-e2e.sh").read_text()
        quotes = source[source.index("sh_quote() {"):source.index("windows_guest_host_for() {")]
        setup = source[source.index("setup_host() {"):source.index("idrive_cmd() {")]
        command_path = self.state / "setup-command"
        script = ("set -Eeuo pipefail\n" + quotes + setup
            + '\nhost_value() { printf %s "$KIND"; }\n'
            + "host_idrive_override() { printf %s /fixture/idrive; }\n"
            + 'remote_exec_with_timeout() { printf %s "$2" >"$COMMAND_PATH"; }\n'
            + "set_host_value() { :; }\nsetup_host fixture\n")
        result = subprocess.run(["bash", "-c", script], capture_output=True, text=True,
            env=self.environment(KIND=kind, COMMAND_PATH=str(command_path),
                RUN_ID="run-fixture", E2E_PROFILE="debug", REBUILD_IDRIVE="0",
                SETUP_REMOTE_TIMEOUT_SECS="5"), timeout=WORKFLOW_TIMEOUT_SECONDS)
        self.assertEqual(result.returncode, 0, result.stderr)
        return command_path.read_text()

    def run_posix_cross_vm_setup(self) -> subprocess.CompletedProcess:
        self.write_executable(self.repo / "src/iris-drive/scripts/build-idrive-for-e2e.sh",
            "printf %s /fixture/idrive\n")
        return subprocess.run(["bash", "-c", self.emitted_cross_vm_setup("posix")],
            env=self.environment(HOME=str(self.repo), TMPDIR=str(self.state)),
            capture_output=True, text=True, timeout=WORKFLOW_TIMEOUT_SECONDS)

    def test_cross_vm_setup_preserves_foreign_daemon_and_projection(self) -> None:
        foreign = subprocess.Popen(["sleep", "60"])
        try:
            self.write_executable(self.bin / "ps",
                f"printf '%s\\n' '{foreign.pid} /fixture/idrive --config-dir /tmp/iris-drive-e2e-run-foreign/config daemon'\n")
            sentinel = self.repo / "Iris Drive/e2e/foreign/sentinel"
            sentinel.parent.mkdir(parents=True)
            sentinel.write_text("preserve foreign work")
            result = self.run_posix_cross_vm_setup()
            self.assertEqual(result.returncode, 0, result.stderr)
            time.sleep(0.05)
            self.assertIsNone(foreign.poll(), "Setup stopped another run's daemon")
            self.assertEqual(sentinel.read_text(), "preserve foreign work")
            self.assertTrue((self.state / "iris-drive-e2e-run-fixture-fixture/config").is_dir())
        finally:
            if foreign.poll() is None:
                foreign.terminate()
            foreign.wait(timeout=2)

    def test_cross_vm_setup_refuses_existing_run_directory(self) -> None:
        base = self.state / "iris-drive-e2e-run-fixture-fixture"
        base.mkdir()
        sentinel = base / "sentinel"
        sentinel.write_text("preserve existing run")
        result = self.run_posix_cross_vm_setup()
        self.assertNotEqual(result.returncode, 0, "Setup reused an existing run directory")
        self.assertEqual(sentinel.read_text(), "preserve existing run")
        self.assertFalse((base / "config").exists())

    def test_windows_cross_vm_setup_only_creates_fresh_run_directories(self) -> None:
        command = self.emitted_cross_vm_setup("windows")
        for operation in ("Get-CimInstance", "Stop-Process", "Remove-Item", "-Force"):
            self.assertNotIn(operation, command)
        self.assertIn("New-Item -ItemType Directory -Path $base", command)
        self.assertIn("$ErrorActionPreference = 'Stop'", command)

    def test_linux_gui_cleanup_stops_children_but_preserves_unowned_lock_holder(self) -> None:
        source = (ROOT / "scripts/desktop-gui-smoke.sh").read_text()
        cleanup = source[source.index("cleanup() {"):source.index("trap cleanup EXIT")]
        for lock_state in ("pre-existing", "replacement"):
            with self.subTest(lock_state=lock_state):
                holder = subprocess.Popen(["sleep", "60"])
                child_file = self.state / f"{lock_state}.child"
                gui = subprocess.Popen(["bash", "-c",
                    'sleep 60 & child=$!; printf "%s\\n" "$child" >"$1.tmp"; mv "$1.tmp" "$1"; wait "$child"',
                    "fixture-gui", str(child_file)])
                try:
                    deadline = time.monotonic() + 2
                    while not child_file.exists() and time.monotonic() < deadline:
                        time.sleep(0.01)
                    self.assertTrue(child_file.exists(), "Owned GUI child did not start")
                    child_pid = int(child_file.read_text())
                    config = self.state / lock_state
                    config.mkdir()
                    lock = config / "daemon.lock"
                    lock.write_text(str(holder.pid if lock_state == "pre-existing" else child_pid))
                    if lock_state == "replacement":
                        lock.write_text(str(holder.pid))
                    script = self.scripts / "gui-cleanup.sh"
                    self.write_executable(script,
                        f"config_dir={shlex.quote(str(config))}\napp_pid={gui.pid}\n"
                        + "launch_link=fixture-link\nuse_xvfb=1\nwm_pid=\nxvfb_pid=\ndbus_pid=\n"
                        + cleanup + "cleanup\n")
                    result = subprocess.run(["bash", str(script)], capture_output=True, text=True,
                        timeout=WORKFLOW_TIMEOUT_SECONDS)
                    self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                    self.assertIsNone(holder.poll(), "GUI cleanup killed an unowned lock holder")
                    gui.wait(timeout=2)
                    deadline = time.monotonic() + 2
                    while time.monotonic() < deadline:
                        try:
                            os.kill(child_pid, 0)
                        except ProcessLookupError:
                            break
                        time.sleep(0.01)
                    else:
                        self.fail("Owned GUI child survived cleanup")
                finally:
                    for process in (gui, holder):
                        if process.poll() is None:
                            process.terminate()
                        process.wait(timeout=2)

    def test_desktop_gui_forwards_isolated_checkout_without_shell_expansion(self) -> None:
        script = self.copy_script("desktop-gui-smoke.sh")
        unexpected = self.state / "unexpected"
        checkout = f"/isolated/Drive's files; $(touch {unexpected})"
        self.write_executable(self.bin / "ssh", textwrap.dedent('''\
            cat >"$RELEASE_WORKFLOW_TEST_STATE/remote-input"
            if [[ "$2" == *'bash -se' ]]; then
              printf 'printf %s "$IRIS_DRIVE_REPO"\\n' | /bin/bash -c "$2"
            fi
            '''))
        for platform in ("linux", "windows"):
            with self.subTest(platform=platform):
                result = subprocess.run([str(script), platform, "fixture-host"],
                    env=self.environment(IRIS_DRIVE_REPO=checkout), capture_output=True,
                    text=True, timeout=WORKFLOW_TIMEOUT_SECONDS)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                if platform == "linux":
                    self.assertEqual(result.stdout, checkout)
                else:
                    remote = (self.state / "remote-input").read_text()
                    self.assertIn("$RepoOverride = '" + checkout.replace("'", "''") + "'\n", remote)
                    self.assertIn("$IrisRepo = Expand-RemotePath $RepoOverride", remote)
                self.assertFalse(unexpected.exists())

    def test_primary_gui_approval_restores_owner_before_original_deadline(self) -> None:
        activation_source = (ROOT / "scripts/lib/linux-approve-device.py").read_text()
        activation = next(node for node in ast.parse(activation_source).body
            if isinstance(node, ast.FunctionDef) and node.name == "activate")
        namespace = {"ACTIVATE_ACTIONS": {"activate", "click", "press"}}
        exec(compile(ast.Module(body=[activation], type_ignores=[]), "activate", "exec"), namespace)
        for activation_succeeds in (True, False):
            with self.subTest(activation_succeeds=activation_succeeds):
                flushed = []
                class Output(io.StringIO):
                    def flush(self) -> None:
                        flushed.append(True)
                output = Output()
                class Actions:
                    nActions = 1
                    def getName(self, index):
                        return "click"
                    def doAction(inner, index):
                        self.assertIn("IRIS_DRIVE_DESKTOP_GUI_APPROVAL_STARTED=1", output.getvalue())
                        self.assertTrue(flushed, "Activation marker was buffered until after the action")
                        return activation_succeeds
                class Button:
                    def queryAction(self):
                        return Actions()
                with contextlib.redirect_stdout(output):
                    self.assertEqual(namespace["activate"](Button()), activation_succeeds)
        helper = ROOT / "scripts/lib/cross-vm-device-link.sh"
        for gui_status, restore_status, submitted in ((0, 0, True), (23, 0, False), (0, 24, True), (0, 0, False)):
            with self.subTest(gui_status=gui_status, restore_status=restore_status, submitted=submitted):
                events = self.state / "events"
                events.write_text("")
                restored = self.state / "owner-restored"
                restored.unlink(missing_ok=True)
                script = self.scripts / "primary-approval.sh"
                self.write_executable(script,
                    "source " + shlex.quote(str(helper)) + "\n"
                    + "DESKTOP_GUI_LINKING=1\nowner_label=ubuntu\nwindows_label=windows\nLINK_TIMEOUT_SECS=15\n"
                    + "host_value() { echo expected; }\n"
                    + "bool_true() { [[ \"$1\" == 1 ]]; }\n"
                    + "monotonic_milliseconds() { echo 1000; }\n"
                    + textwrap.dedent('''\
                        run_desktop_gui_link_action() {
                          [[ "$4" == expected ]] || return 89
                          echo submit >>"$RELEASE_WORKFLOW_TEST_STATE/events"
                          echo IRIS_DRIVE_DESKTOP_GUI_APPROVAL_STARTED=1
                          if [[ "$FIXTURE_SUBMITTED" == 1 ]]; then
                            echo IRIS_DRIVE_DESKTOP_GUI_APPROVAL_SUBMITTED=1
                          fi
                          return "$FIXTURE_GUI_STATUS"
                        }
                        start_daemon() {
                          [[ "$1" == ubuntu ]] || return 90
                          echo restore >>"$RELEASE_WORKFLOW_TEST_STATE/events"
                          [[ "$FIXTURE_RESTORE_STATUS" == 0 ]] || return "$FIXTURE_RESTORE_STATUS"
                          touch "$RELEASE_WORKFLOW_TEST_STATE/owner-restored"
                        }
                        wait_until_before() {
                          [[ "$2" == 16000 && "$3" == all_linking_complete && "$4" == 1000 ]] || return 92
                          [[ -f "$RELEASE_WORKFLOW_TEST_STATE/owner-restored" ]] || return 91
                          echo barrier >>"$RELEASE_WORKFLOW_TEST_STATE/events"
                        }
                        status=0
                        run_timed_desktop_gui_primary_approval fixture-request || status=$?
                        if [[ "$status" == 0 ]]; then wait_for_all_linking_complete || status=$?; fi
                        exit "$status"
                        '''))
                result = subprocess.run(["bash", str(script)], capture_output=True, text=True,
                    timeout=WORKFLOW_TIMEOUT_SECONDS,
                    env=self.environment(FIXTURE_GUI_STATUS=str(gui_status),
                        FIXTURE_RESTORE_STATUS=str(restore_status), FIXTURE_SUBMITTED=str(int(submitted))))
                self.assertEqual(result.returncode, gui_status or (1 if not submitted else restore_status),
                    result.stdout + result.stderr)
                expected = ["submit"]
                if not gui_status and submitted:
                    expected.append("restore")
                    if not restore_status:
                        expected.append("barrier")
                self.assertEqual(events.read_text().splitlines(), expected)

    def test_primary_gui_approval_observes_final_marker_after_process_exit(self) -> None:
        helper = ROOT / "scripts/lib/cross-vm-device-link.sh"
        for restore_status in (0, 24):
            with self.subTest(restore_status=restore_status):
                script = self.scripts / "approval-exit-race.sh"
                self.write_executable(script,
                    "source " + shlex.quote(str(helper)) + "\n"
                    + "DESKTOP_GUI_LINKING=1\nowner_label=ubuntu\nwindows_label=windows\nLINK_TIMEOUT_SECS=15\n"
                    + "host_value() { echo expected; }\n"
                    + 'bool_true() { [[ "$1" == 1 ]]; }\n'
                    + "monotonic_milliseconds() { echo 1000; }\n"
                    + textwrap.dedent('''\
                        first_marker_probe=1
                        grep() {
                          if [[ "$*" == *IRIS_DRIVE_DESKTOP_GUI_APPROVAL_STARTED* && "$first_marker_probe" == 1 ]]; then
                            first_marker_probe=0
                            return 1
                          fi
                          command grep "$@"
                        }
                        kill() {
                          if [[ "$1" == -0 ]]; then
                            # Complete the real child after the first negative marker read.
                            wait "$2" 2>/dev/null || true
                            return 1
                          fi
                          command kill "$@"
                        }
                        run_desktop_gui_link_action() {
                          echo IRIS_DRIVE_DESKTOP_GUI_APPROVAL_STARTED=1
                          echo IRIS_DRIVE_DESKTOP_GUI_APPROVAL_SUBMITTED=1
                        }
                        start_daemon() { return "$FIXTURE_RESTORE_STATUS"; }
                        status=0
                        run_timed_desktop_gui_primary_approval fixture-request || status=$?
                        exit "$status"
                        '''))
                result = subprocess.run(["bash", str(script)], capture_output=True, text=True,
                    timeout=WORKFLOW_TIMEOUT_SECONDS,
                    env=self.environment(FIXTURE_RESTORE_STATUS=str(restore_status)))
                self.assertEqual(result.returncode, restore_status, result.stdout + result.stderr)

    def test_macos_manual_link_forwards_only_explicit_build_environment(self) -> None:
        source = (ROOT / "scripts/macos-vm-android-manual-link-e2e.sh").read_text()
        remote = source[source.index("remote() {"):source.index("\nwrite_blossom_summary() {")]
        names = ("CARGO_BUILD_JOBS", "CARGO_INCREMENTAL", "CARGO_PROFILE_DEV_DEBUG", "CARGO_PROFILE_TEST_DEBUG")
        defaults = {name: "guest-default" for name in names}
        probe = self.repo / "remote-probe"
        self.write_executable(probe, textwrap.dedent("""\
            exec python3 - "$@" <<'PY'
            import json, os, sys
            names = ['CARGO_BUILD_JOBS', 'CARGO_INCREMENTAL', 'CARGO_PROFILE_DEV_DEBUG', 'CARGO_PROFILE_TEST_DEBUG', 'CARGO_TARGET_DIR']
            print(json.dumps({'environment': {name: os.environ.get(name) for name in names}, 'arguments': sys.argv[1:]}))
            PY
            """))
        argument = "request with 'quotes' and $dollars"
        script = self.scripts / "remote-environment.sh"
        self.write_executable(script,
            "MAC_GUEST_REPO=" + shlex.quote(str(self.repo)) + "\n"
            + "MAC_HOST=fixture-host\nREMOTE_SCRIPT=./remote-probe\n"
            + "LOCAL_RELAY_URL=ws://127.0.0.1:1\nLOCAL_BLOSSOM_URL=http://127.0.0.1:2\n"
            + remote + textwrap.dedent("""\
                ssh() {
                  [[ "$#" == 4 && "$1" == -o && "$2" == BatchMode=yes && "$3" == fixture-host ]]
                  env -i "PATH=$PATH" CARGO_BUILD_JOBS=guest-default CARGO_INCREMENTAL=guest-default \
                    CARGO_PROFILE_DEV_DEBUG=guest-default CARGO_PROFILE_TEST_DEBUG=guest-default \
                    CARGO_TARGET_DIR=guest-target /bin/bash -c "$4"
                }
                """)
            + "remote prepare " + shlex.quote(argument) + "\n")
        unexpected = self.state / "unexpected-expansion"
        cases = {
            "absent": {},
            "provided": dict(zip(names, ("2", "0", "0", "0"))),
            "quoted-and-empty": {
                "CARGO_BUILD_JOBS": "2; touch " + shlex.quote(str(unexpected)) + "; $(printf unsafe) ' \"",
                "CARGO_PROFILE_TEST_DEBUG": "",
            },
        }
        for label, supplied in cases.items():
            with self.subTest(label=label):
                environment = self.environment(CARGO_TARGET_DIR="caller-target")
                for name in names:
                    environment.pop(name, None)
                environment.update(supplied)
                result = subprocess.run(["/bin/bash", str(script)], cwd=self.repo,
                    text=True, capture_output=True, timeout=WORKFLOW_TIMEOUT_SECONDS, env=environment)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                output = json.loads(result.stdout)
                self.assertEqual(output["environment"], {**defaults, **supplied, "CARGO_TARGET_DIR": "guest-target"})
                self.assertEqual(output["arguments"], ["prepare", argument])
                self.assertFalse(unexpected.exists(), "Forwarded values executed as remote shell syntax")

    def test_linux_approval_waits_for_target_and_fresh_gui_completion(self) -> None:
        helper = ROOT / "scripts/lib/linux-gui-status.sh"
        source = (ROOT / "scripts/desktop-gui-smoke.sh").read_text()
        predicate = helper.read_text() if helper.exists() else source[
            source.index("status_matches_expected() {"):source.index("\nactivate_approval_button() {")]
        # Exercise the real status command and accessibility probe with a controlled
        # AT-SPI boundary; no display, actual GUI action, or native build is needed.
        (self.bin / "pyatspi.py").write_text(textwrap.dedent('''\
            import os
            ROLE_ALERT, ROLE_DIALOG, ROLE_PUSH_BUTTON, ROLE_FRAME = range(4)
            class Node:
                def __init__(self, name, children=()): self.name, self.children = name, children
                def __iter__(self): return iter(self.children)
                def getRole(self): return ROLE_FRAME
                def get_process_id(self): return int(os.environ['NOTICE_PID'])
            class Registry:
                @staticmethod
                def getDesktop(index):
                    notice = Node('Device approved' if os.environ['NOTICE_READY'] == '1' else '')
                    return Node('desktop', [Node('Iris Drive', [notice])])
            '''))
        cli = self.bin / "idrive"
        self.write_executable(cli, 'case "$*" in\n'
            '*"app-keys list") cat "$RELEASE_WORKFLOW_TEST_STATE/roster";;\n'
            '*status) cat "$RELEASE_WORKFLOW_TEST_STATE/status";;\n*) exit 90;;\nesac\n')
        script = self.scripts / "approval-status.sh"
        self.write_executable(script, f"repo={shlex.quote(str(ROOT))}\nidrive={shlex.quote(str(cli))}\n"
            + 'config_dir=fixture\nexpected_state=approval_queued\napp_pid=123\n'
            + 'expected_app_key_npub="$TARGET"\napproval_submitted="$SUBMITTED"\n'
            + predicate + '\nif status_matches_expected; then echo cleanup; else exit 1; fi\n')
        cases = [
            ("stale", "other", True, 3, "expected", 1, 0, 123, False),
            ("persisted", "expected", True, 0, "expected", 1, 0, 123, False),
            ("complete-fast-ack", "expected", True, 0, "expected", 1, 1, 123, True),
            ("missing-target", "expected", True, 3, "", 1, 1, 123, False),
            ("wrong-target", "other", True, 3, "expected", 1, 1, 123, False),
            ("missing-wrap", "expected", False, 3, "expected", 1, 1, 123, False),
            ("failed-activation", "expected", True, 3, "expected", 0, 1, 123, False),
            ("other-gui", "expected", True, 3, "expected", 1, 1, 999, False),
        ]
        for label, actor, wrap, pending, target, submitted, notice, pid, succeeds in cases:
            with self.subTest(phase=label):
                (self.state / "status").write_text(json.dumps({"initialized": True, "profile": {
                    "authorization_state": "authorized", "pending_device_approval_receipt_count": pending}}))
                (self.state / "roster").write_text(json.dumps({"app_keys": {"app_actors": [
                    {"npub": actor, "has_dck_wrap": wrap}]}}))
                result = subprocess.run(["bash", str(script)], capture_output=True, text=True,
                    timeout=WORKFLOW_TIMEOUT_SECONDS, env=self.environment(PYTHONPATH=str(self.bin),
                        TARGET=target, SUBMITTED=str(submitted), NOTICE_READY=str(notice), NOTICE_PID=str(pid)))
                self.assertEqual(result.returncode, 0 if succeeds else 1, result.stdout + result.stderr)
                self.assertEqual("cleanup" in result.stdout, succeeds)

    def run_ios_build_fixture(self, script_name: str, configuration: str, *,
                              mode: str = "--build-only", failure: str = "",
                              target: str = "aarch64-apple-ios-sim") -> tuple[subprocess.CompletedProcess, str]:
        source = (ROOT / "scripts" / script_name).read_text(encoding="utf-8")
        settings = source[source.index('source "$ROOT/scripts/ios-simulator-signing.sh"'):source.index('OWNER_CONFIG=')]
        resolution = source[source.index("resolve_app_path() {"):source.index("assert_static_app_core_linkage() {")]
        if script_name == "ios-simulator-smoke.sh":
            parser = source[source.index("BUILD_ONLY=0"):source.index("select_simulator() {")]
            cleanup = source[source.index("cleanup() {"):source.index("BUILD_ONLY=0")]
            phase = source[source.index('DEVICE_UDID="$(select_simulator)"'):source.index('xcrun simctl uninstall "$DEVICE_UDID"')]
        else:
            parser = cleanup = ""
            phase = source[source.index("cargo build -p idrive\n"):source.index('XCTESTRUN="$(resolve_xctestrun)"')]
        # Existing archives and apps must not hide a failed fresh build.
        for profile in ("debug", "release"):
            archive = self.state / "target" / target / profile / "libiris_drive_app_core.a"
            archive.parent.mkdir(parents=True, exist_ok=True)
            archive.write_text("older archive")
        for config in ("Debug", "Release"):
            (self.state / f"derived/Build/Products/{config}-iphonesimulator/Iris Drive.app").mkdir(parents=True, exist_ok=True)
        owner = self.state / "owner"
        owner.mkdir(exist_ok=True)
        script = self.scripts / "build-phase.sh"
        self.write_executable(script,
            f"ROOT={shlex.quote(str(ROOT))}\n" + settings + resolution
            + 'DERIVED_DATA="$RELEASE_WORKFLOW_TEST_STATE/derived"\n'
            + 'PROJECT="$RELEASE_WORKFLOW_TEST_STATE/project"\n'
            + 'BUILD_LOG="$RELEASE_WORKFLOW_TEST_STATE/build.log"\n'
            + 'SMOKE_COMPLETED=0\n' + cleanup
            + 'usage() { :; }\n' + parser
            + textwrap.dedent('''\
                record() { printf '<%s>' "$@" >>"$RELEASE_WORKFLOW_TEST_STATE/events"; printf '\\n' >>"$RELEASE_WORKFLOW_TEST_STATE/events"; }
                cargo() {
                  record cargo "$@"
                  [[ "$FIXTURE_FAILURE" != cargo ]] || return 23
                  if [[ "$*" == *iris-drive-app-core* ]]; then
                    printf 'current archive' >"$RUST_STATIC_LIB"
                  fi
                }
                xcodegen() { :; }
                xcodebuild() {
                  record xcodebuild "$@"
                  [[ "$FIXTURE_FAILURE" != xcode ]] || return 24
                  [[ "$(cat "$RUST_STATIC_LIB")" == 'current archive' ]]
                }
                select_simulator() { echo fixture-device; }
                resolve_share_source_app_path() { echo "$DERIVED_DATA"; }
                assert_static_app_core_linkage() { record linkage "$@"; }
                iris_drive_ios_assert_simulator_entitlements() { record entitlements "$@"; }
                wait_for_simulator_boot() { record boot "$@"; }
                xcrun() {
                  record xcrun "$@"
                  [[ "$2" == install ]] || return 94
                  [[ "$FIXTURE_FAILURE" != install ]] || return 25
                }
                stop_ios_smoke_blossom() { [[ "$FIXTURE_FAILURE" != cleanup ]] || return 26; }
                start_ios_smoke_blossom() { echo 'unexpected fixture startup' >&2; exit 95; }
            ''') + phase + '\nSMOKE_COMPLETED=1\n')
        events = self.state / "events"
        events.unlink(missing_ok=True)
        completed = subprocess.run(["/bin/bash", str(script), mode], capture_output=True, text=True,
            timeout=WORKFLOW_TIMEOUT_SECONDS, env=self.environment(
                IRIS_DRIVE_IOS_XCODE_CONFIGURATION=configuration, IRIS_DRIVE_IOS_RUST_TARGET=target,
                CARGO_TARGET_DIR=str(self.state / "target"),
                IRIS_DRIVE_IDRIVE_BIN="/usr/bin/true", FIXTURE_FAILURE=failure,
                OWNER_CONFIG=str(owner), LOCAL_RELAY_PID="", LOCAL_RELAY_READY="", LOCAL_RELAY_LOG=""))
        return completed, events.read_text() if events.exists() else ""

    def test_ios_simulator_builds_align_rust_and_xcode_profiles(self) -> None:
        for script in ("ios-simulator-smoke.sh", "ios-gui-linking-smoke.sh"):
            for configuration, profile, target, architecture in (
                ("Debug", "debug", "aarch64-apple-ios-sim", "arm64"),
                ("Release", "release", "aarch64-apple-ios-sim", "arm64"),
                ("Release", "release", "x86_64-apple-ios", "x86_64"),
            ):
                with self.subTest(script=script, configuration=configuration, target=target):
                    completed, events = self.run_ios_build_fixture(script, configuration, target=target)
                    self.assertEqual(completed.returncode, 0, completed.stderr)
                    cargo = next(line for line in events.splitlines() if line.startswith("<cargo>") and "<iris-drive-app-core>" in line)
                    self.assertEqual("<--release>" in cargo, configuration == "Release", cargo)
                    self.assertIn("<--locked>", cargo)
                    self.assertIn(f"<--target><{target}>", cargo)
                    xcode = next(line for line in events.splitlines() if line.startswith("<xcodebuild>"))
                    library = self.state / "target" / target / profile
                    self.assertIn(f"<-configuration><{configuration}>", xcode)
                    self.assertIn(f"<ARCHS={architecture}>", xcode)
                    self.assertIn("<ONLY_ACTIVE_ARCH=YES>", xcode)
                    self.assertIn(f"<LIBRARY_SEARCH_PATHS={library}>", xcode)
                    self.assertIn(f"<OTHER_LDFLAGS={library}/libiris_drive_app_core.a>", xcode)
                    self.assertNotIn("SWIFT_ACTIVE_COMPILATION_CONDITIONS", xcode)
            for failure, status in (("cargo", 23), ("xcode", 24)):
                with self.subTest(script=script, failure=failure):
                    completed, events = self.run_ios_build_fixture(script, "Release", failure=failure)
                    self.assertEqual(completed.returncode, status, completed.stderr)
                    self.assertNotIn("<linkage>", events)
            completed, events = self.run_ios_build_fixture(script, "Release", target="aarch64-apple-ios")
            self.assertEqual(completed.returncode, 2, completed.stderr)
            self.assertIn("unsupported Rust iOS simulator target", completed.stderr)
            self.assertEqual(events, "", "device-target archive must be rejected before building")

    def test_ios_install_only_preserves_profile_and_propagates_failures(self) -> None:
        for failure, expected in (("", 0), ("cargo", 23), ("xcode", 24), ("install", 25), ("cleanup", 26)):
            with self.subTest(failure=failure):
                completed, events = self.run_ios_build_fixture("ios-simulator-smoke.sh", "Release", mode="--install-only", failure=failure)
                self.assertEqual(completed.returncode, expected, completed.stderr)
                self.assertNotIn("<idrive>", events, "install-only does not need the host CLI")
                self.assertNotIn("<uninstall>", events)
                self.assertNotIn("<launch>", events)
                self.assertNotIn("IOS_SIMULATOR_SMOKE_OK", completed.stdout)
                self.assertEqual("IOS_INSTALL_OK" in completed.stdout, failure in ("", "cleanup"))
                if failure in ("", "install", "cleanup"):
                    app = self.state / "derived/Build/Products/Release-iphonesimulator/Iris Drive.app"
                    self.assertIn(f"<xcrun><simctl><install><fixture-device><{app}>", events)
                    self.assertLess(events.index("<entitlements>"), events.index("<xcrun>"))

    def test_ios_idle_installs_release_on_the_same_unique_booted_simulator(self) -> None:
        source = (ROOT / "scripts/release-gate.sh").read_text(encoding="utf-8")
        phase = source[source.index('IOS_IDLE_CPU_PREPARED_DEVICE=""'):source.index("run_apple_idle_cpu_gates() {")]
        dispatch_start = source.index("    if idle_cpu_gate_enabled; then")
        dispatch = source[dispatch_start:source.index("    ;;\n  Linux)", dispatch_start)]
        self.write_executable(self.scripts / "ios-simulator-smoke.sh",
            'printf "install %s %s %s\\n" "$IRIS_DRIVE_IOS_XCODE_CONFIGURATION" "$IRIS_DRIVE_IOS_SIMULATOR_DEVICE" "$*" >>"$RELEASE_WORKFLOW_TEST_STATE/events"\n'
            'exit "$FIXTURE_INSTALL_STATUS"\n')
        self.write_executable(self.scripts / "idle-cpu-gate.sh",
            'printf "idle %s %s\\n" "$IRIS_DRIVE_IDLE_CPU_IOS_DEVICE" "$*" >>"$RELEASE_WORKFLOW_TEST_STATE/events"\n')
        self.write_executable(self.bin / "xcrun", 'printf "%s\\n" "$FIXTURE_DEVICES"\n')
        script = self.scripts / "idle-phase.sh"
        self.write_executable(script,
            'run() { "$@"; }; ios_gate_enabled() { return 0; }\n'
            'idle_cpu_gate_enabled() { return 0; }; macos_vm_gate_enabled() { return 0; }\n'
            'run_parallel_functions() {\n'
            '  printf "parallel %s\\n" "$1" >>"$RELEASE_WORKFLOW_TEST_STATE/events"\n'
            '  shift; while [[ $# -gt 0 ]]; do\n'
            '    if [[ "$2" == run_ios_idle_cpu_gate ]]; then "$2"; fi; shift 2\n'
            '  done\n'
            '}\n' + phase
            + 'if [[ "${1:-}" == --measurement-only ]]; then run_ios_idle_cpu_gate; exit; fi\n'
            + dispatch)
        import json
        for preferred, names, install_status, expected in (
            ("", ["Only"], 0, 0), ("Only", ["Other", "Only"], 0, 0),
            ("id-1", ["Same", "Same"], 0, 0), ("", ["A", "B"], 0, 1),
            ("Same", ["Same", "Same"], 0, 1), ("Missing", ["Other"], 0, 1),
            ("", [], 0, 1), ("Only", ["Only"], 27, 27),
        ):
            with self.subTest(preferred=preferred, names=names, install_status=install_status):
                events = self.state / "events"
                events.unlink(missing_ok=True)
                completed = subprocess.run(["/bin/bash", str(script)], cwd=self.repo, capture_output=True, text=True,
                    timeout=WORKFLOW_TIMEOUT_SECONDS, env=self.environment(
                        IRIS_DRIVE_IOS_SIMULATOR_DEVICE=preferred, IRIS_DRIVE_IOS_DEVICE="",
                        FIXTURE_INSTALL_STATUS=str(install_status), FIXTURE_DEVICES=json.dumps({"devices": {"iOS-fixture": [
                            {"name": name, "udid": f"id-{i}", "state": "Booted"} for i, name in enumerate(names)
                        ]}})))
                self.assertEqual(completed.returncode, expected, completed.stderr)
                calls = events.read_text().splitlines() if events.exists() else []
                if expected == 0:
                    udid = "id-1" if preferred in ("Only", "id-1") and len(names) == 2 else "id-0"
                    self.assertEqual(calls, [f"install Release {udid} --install-only", "parallel native-idle-cpu", f"idle {udid} --platform ios"])
                elif install_status:
                    self.assertEqual(len(calls), 1)
                else:
                    self.assertEqual(calls, [])
        events.unlink(missing_ok=True)
        completed = subprocess.run(["/bin/bash", str(script), "--measurement-only"], cwd=self.repo,
            capture_output=True, text=True, timeout=WORKFLOW_TIMEOUT_SECONDS,
            env=self.environment(IOS_IDLE_CPU_PREPARED_DEVICE="unverified-environment-value"))
        self.assertEqual(completed.returncode, 1, completed.stderr)
        self.assertIn("has not been prepared", completed.stderr)
        self.assertFalse(events.exists(), "measurement must not build or sample without preparation")

    def test_ios_gui_retries_only_unstarted_runner_install_races(self) -> None:
        source = (ROOT / "scripts/ios-gui-linking-smoke.sh").read_text()
        run_ui = source[source.index("run_ui_test() {"):source.index("reset_sim_app_group_state() {")]
        products = self.state / "Build/Products"
        products.mkdir(parents=True)
        xctestrun = products / "fixture.xctestrun"
        xctestrun.write_bytes(plistlib.dumps({}))
        (self.state / "Info.plist").write_bytes(plistlib.dumps({}))
        runner = "test.drive.UITests.xctrunner"
        busy = f'Failed to install or launch the test runner: Application "{runner}" is installing or uninstalling, and cannot be launched'
        script = self.scripts / "run-ui"
        helper = ROOT / "scripts/lib/ios-xcuitest-accessibility-session.sh"
        self.write_executable(script, f"source {shlex.quote(str(helper))}\n" + run_ui + "run_ui_test Suite/testRequired\n")
        self.write_executable(self.bin / "xcodebuild", """
[[ "$*" == *"-only-testing:Suite/testRequired"* ]]
echo test >> "$EVENTS"
if [[ $(wc -l < "$EVENTS") -eq 1 ]]; then
  echo "$DIAGNOSTIC" >&2
  exit 65
fi
exit "$SECOND_STATUS"
""")
        self.write_executable(self.bin / "xcrun", """
[[ "$*" == "simctl get_app_container simulator test.drive.UITests.xctrunner app" ]]
echo "$DERIVED_DATA"
""")
        events, log = self.state / "events", self.state / "xcode.log"
        for diagnostic, retry_status, attempts, expected in [
            (busy, 0, 2, 0),
            (busy, 65, 2, 65),
            ("ordinary assertion failure", 0, 1, 65),
            ("Test Case '-[Tests testRequired]' started.\n" + busy, 0, 1, 65),
            (busy.replace(runner, "another.application"), 0, 1, 65),
        ]:
            with self.subTest(diagnostic=diagnostic, retry_status=retry_status):
                events.unlink(missing_ok=True)
                log.write_text(busy + "\n")  # A prior invocation must not trigger a retry.
                result = subprocess.run([str(script)], capture_output=True, text=True, timeout=WORKFLOW_TIMEOUT_SECONDS,
                    env=self.environment(BUILD_LOG=str(log), XCTESTRUN=str(xctestrun), DERIVED_DATA=str(self.state),
                        SIM_APP_BASE_DIR=str(self.state), DESTINATION="fixture", DEVICE_UDID="simulator",
                        BUNDLE_ID="test.drive", EVENTS=str(events), DIAGNOSTIC=diagnostic, SECOND_STATUS=str(retry_status)))
                self.assertEqual(result.returncode, expected, result.stderr)
                self.assertEqual(events.read_text().splitlines(), ["test"] * attempts)

    def test_ios_gui_cleanup_preserves_incomplete_and_failed_journeys(self) -> None:
        source = (ROOT / "scripts/ios-gui-linking-smoke.sh").read_text(encoding="utf-8")
        cleanup = source[source.index("cleanup() {"):source.index("select_simulator() {")]
        run_ui = source[source.index("run_ui_test() {"):source.index("reset_sim_app_group_state() {")]
        completion = source[source.rindex("\nfi\n") + len("\nfi\n"):]
        products = self.state / "Build/Products"
        products.mkdir(parents=True)
        xctestrun = products / "fixture.xctestrun"
        xctestrun.write_text('<?xml version="1.0"?><plist version="1.0"><dict/></plist>')
        # Run the actual function, temporary xctestrun mutation, cleanup and
        # completion tail. Only the external Xcode process is replaced.
        for case, destination, xcode_status, cleanup_failure, expected in [
            ("nounset", False, 0, False, 1),
            ("failed_xcode", True, 23, False, 23),
            ("failed_cleanup", True, 0, True, 19),
            ("product_and_cleanup_failure", True, 23, True, 23),
            ("completed", True, 0, False, 0),
        ]:
            with self.subTest(case=case):
                owner = self.state / case
                owner.mkdir()
                script = self.scripts / (case + ".sh")
                self.write_executable(
                    script,
                    "SMOKE_COMPLETED=0\n"
                    + f"source {shlex.quote(str(ROOT / 'scripts/lib/ios-blossom-smoke.sh'))}\n"
                    + cleanup + run_ui
                    + f"xcodebuild() {{ return {xcode_status}; }}\n"
                    + "ios_xcuitest_accessibility_session_disabled_after() { return 1; }\n"
                    + "ios_xcuitest_background_assertion_timed_out_after() { return 1; }\n"
                    + ('rm() { if [[ "$1" == -rf ]]; then return 19; fi; command rm "$@"; }\n' if cleanup_failure else "")
                    + ("DESTINATION=fixture\n" if destination else "unset DESTINATION\n")
                    + "run_ui_test fixture/test\n" + completion,
                )
                environment = self.environment(
                    DERIVED_DATA=str(self.state), XCTESTRUN=str(xctestrun),
                    BUILD_LOG=str(self.state / "xcode.log"), SIM_APP_BASE_DIR=str(self.state),
                    DEVICE_UDID="fixture", OWNER_CONFIG=str(owner), LINKED_CONFIG="", MANUAL_LINKED_CONFIG="",
                    OWNER_DAEMON_PID="", LOCAL_RELAY_PID="", LINKED_SYNC_OBSERVER_PID="",
                    MANUAL_LINKED_SYNC_OBSERVER_PID="", OWNER_DAEMON_LOG="", LOCAL_RELAY_READY="",
                    LOCAL_RELAY_LOG="", LOCAL_RELAY_EVENT_LOG="", LINKED_SYNC_OBSERVATION_FILE="",
                    LINKED_ACK_OBSERVATION_FILE="", MANUAL_LINKED_SYNC_OBSERVATION_FILE="",
                    MANUAL_LINKED_ACK_OBSERVATION_FILE="",
                )
                completed = subprocess.run(
                    ["/bin/bash", str(script)], capture_output=True, text=True,
                    timeout=WORKFLOW_TIMEOUT_SECONDS, env=environment,
                )
                self.assertEqual(completed.returncode, expected, completed.stderr)
                self.assertEqual("IOS_GUI_LINKING_SMOKE_OK" in completed.stdout, destination and xcode_status == 0)
                self.assertEqual(owner.exists(), cleanup_failure, "owned fixture cleanup result differed")

    def test_ios_standalone_cleanup_preserves_incomplete_and_selected_success(self) -> None:
        source = (ROOT / "scripts/ios-simulator-smoke.sh").read_text(encoding="utf-8")
        cleanup = source[source.index("cleanup() {"):source.index("BUILD_ONLY=0")]
        removal = source[source.index("safe_remove_sim_container() {"):source.index("simulator_state() {")]
        completion = source[source.rindex("\nfi\n") + len("\nfi\n"):]
        parser = source[source.index("BUILD_ONLY=0"):source.index("select_simulator() {")]
        build_tail = source[source.index('if [[ "$BUILD_ONLY" == "1" ]]; then'):source.index('wait_for_simulator_boot "$DEVICE_UDID"')]
        for case, body, expected in [
            ("nounset", 'unset DEVICE_UDID; safe_remove_sim_container /fixture', 1),
            ("failed_command", 'false', 1),
            ("full", completion, 0),
            ("build_only", 'BUILD_ONLY=1\n' + build_tail, 0),
            ("help", 'usage() { :; }; set -- --help\n' + parser, 0),
        ]:
            with self.subTest(case=case):
                owner = self.state / case
                owner.mkdir()
                script = self.scripts / (case + ".sh")
                self.write_executable(script, "SMOKE_COMPLETED=0\n"
                    + f"source {shlex.quote(str(ROOT / 'scripts/lib/ios-blossom-smoke.sh'))}\n"
                    + cleanup + removal
                    + 'assert_ios_smoke_blossom_handoff() { :; }; approved_json="fixture"\n'
                    + body + "\n")
                completed = subprocess.run(["/bin/bash", str(script)], capture_output=True, text=True,
                    timeout=WORKFLOW_TIMEOUT_SECONDS, env=self.environment(OWNER_CONFIG=str(owner),
                        LOCAL_RELAY_PID="", LOCAL_RELAY_READY="", LOCAL_RELAY_LOG="", DEVICE_UDID="fixture", APP_PATH="fixture"))
                self.assertEqual(completed.returncode, expected, completed.stderr)
                if case == "full":
                    self.assertIn("IOS_SIMULATOR_SMOKE_OK", completed.stdout)
                elif case == "build_only":
                    self.assertIn("IOS_BUILD_OK", completed.stdout)
                self.assertFalse(owner.exists(), "production cleanup did not remove the owned fixture")

    def test_ios_approval_observes_the_running_receiver_without_restarting_it(self) -> None:
        source = (ROOT / "scripts/ios-gui-linking-smoke.sh").read_text(encoding="utf-8")
        # Execute the production approval phase with an already-running receiver.
        # Only its external CLI and simulator boundaries are fixture commands.
        start = source.index("approve_status=0\n", source.index('request_url="$(owner_inbound_request_url'))
        end = source.index('if [[ "${IRIS_DRIVE_IOS_CLI_OWNER_ACK_ONLY', start)
        wait_start = source.index("wait_for_config_status_before() {")
        wait_end = source.index("assert_config_link_state() {", wait_start)
        self.write_executable(
            self.bin / "idrive",
            'printf "%s\\n" "$3" >>"$RELEASE_WORKFLOW_TEST_STATE/events"\n'
            'case "$3" in\n'
            '  approve) printf \'{"roster_size":2,"published_approval_events":1,"approval_publish_error":null}\\n\' ;;\n'
            '  status) printf \'{"profile":{"authorization_state":"authorized"}}\\n\' ;;\n'
            '  *) exit 92 ;;\n'
            'esac\n',
        )
        script = self.scripts / "ios-approval-phase.sh"
        self.write_executable(
            script,
            f"source {shlex.quote(str(ROOT / 'scripts/lib/ios-linking-observer.sh'))}\n"
            + source[wait_start:wait_end]
            + 'assert_ios_smoke_blossom_handoff() { :; }\n'
            + 'launch_sim_app() { echo "receiver restarted during approval" >&2; exit 91; }\n'
            + 'wait_for_approval_ack() {\n'
            + '  [[ "$1" == "$OWNER_CONFIG" && "$3" == "$cli_owner_approval_deadline" ]]\n'
            + '  before_deadline "$3"\n'
            + '  printf "ack\\n" >>"$RELEASE_WORKFLOW_TEST_STATE/events"\n'
            + '}\n'
            + source[start:end],
        )
        completed = subprocess.run(
            [str(script)],
            check=False,
            capture_output=True,
            text=True,
            timeout=WORKFLOW_TIMEOUT_SECONDS,
            env=self.environment(
                IDRIVE=str(self.bin / "idrive"),
                OWNER_CONFIG=str(self.state / "owner"),
                SIM_APP_BASE_DIR=str(self.state / "receiver"),
                request_url="fixture-request",
                owner_fips_peer="fixture-peer",
            ),
        )
        self.assertEqual(completed.returncode, 0, completed.stderr)
        self.assertEqual((self.state / "events").read_text().splitlines(), ["approve", "status", "ack"])

    def test_ios_resets_route_fresh_profiles_to_local_blossom_before_launch(self) -> None:
        source = (ROOT / "scripts/ios-gui-linking-smoke.sh").read_text(encoding="utf-8")
        for function, following in [
            ("reset_sim_app_state", "clear_sim_env"),
            ("reset_sim_app_group_state", "verify_share_sheet_import"),
        ]:
            with self.subTest(function=function):
                body = source[source.index(function + "() {"):source.index(following + "() {")]
                script = self.scripts / "ios-reset.sh"
                self.write_executable(
                    script,
                    'xcrun() {\n'
                    '  if [[ "$2" == get_app_container ]]; then printf "%s/container\\n" "$RELEASE_WORKFLOW_TEST_STATE"; fi\n'
                    '  if [[ "$2" == spawn && "$4" == launchctl ]]; then [[ -f "$SIM_APP_BASE_DIR/local-blossom-configured" && -f "$SIM_APP_BASE_DIR/local-relay-configured" ]] || exit 93; fi\n'
                    '}\n'
                    'safe_remove_sim_container() { rm -rf "$1"; }\n'
                    'clear_sim_env() { [[ -f "$SIM_APP_BASE_DIR/local-blossom-configured" && -f "$SIM_APP_BASE_DIR/local-relay-configured" ]] || exit 93; }\n'
                    'configure_ios_smoke_relay() { touch \"$1/local-relay-configured\"; }\n'
                    'configure_ios_smoke_blossom() { touch "$1/local-blossom-configured"; }\n'
                    + body + function + '\n'
                    + '[[ -f "$SIM_APP_BASE_DIR/local-blossom-configured" && -f "$SIM_APP_BASE_DIR/local-relay-configured" ]]\n',
                )
                completed = subprocess.run(
                    [str(script)], capture_output=True, text=True, timeout=WORKFLOW_TIMEOUT_SECONDS,
                    env=self.environment(DEVICE_UDID="fixture", BUNDLE_ID="fixture", APP_PATH="fixture",
                                         APP_GROUP_ID="fixture", SHARE_SOURCE_BUNDLE_ID="fixture", SHARE_SOURCE_APP_PATH="fixture"),
                )
                self.assertEqual(completed.returncode, 0, completed.stderr)

    def test_ios_reverse_approval_restores_fixtures_after_files_reset(self) -> None:
        source = (ROOT / "scripts/ios-gui-linking-smoke.sh").read_text(encoding="utf-8")
        start = source.index('xcrun simctl terminate', source.index('app_invite="$(python3'))
        end = source.index('linked_json="$(', start)
        script = self.scripts / "ios-reverse-approval-setup.sh"
        self.write_executable(
            script,
            'mkdir -p "$SIM_APP_BASE_DIR" "$LINKED_CONFIG"\n'
            'xcrun() { [[ "$2" == terminate ]]; touch "$SIM_APP_BASE_DIR/stopped"; }\n'
            'configure_ios_smoke_blossom() { [[ -f "$SIM_APP_BASE_DIR/stopped" ]]; touch "$1/blossom"; }\n'
            'configure_ios_smoke_relay() { [[ -f "$SIM_APP_BASE_DIR/stopped" ]]; touch "$1/relay"; }\n'
            + source[start:end]
            + '[[ -f "$SIM_APP_BASE_DIR/blossom" && -f "$SIM_APP_BASE_DIR/relay" ]]\n',
        )
        completed = subprocess.run(
            [str(script)], capture_output=True, text=True, timeout=WORKFLOW_TIMEOUT_SECONDS,
            env=self.environment(DEVICE_UDID="fixture", BUNDLE_ID="fixture",
                                 SIM_APP_BASE_DIR=str(self.state / "owner"), LINKED_CONFIG=str(self.state / "receiver")),
        )
        self.assertEqual(completed.returncode, 0, completed.stderr)

    def test_ios_standalone_routes_fresh_link_profile_to_fixtures(self) -> None:
        source = (ROOT / "scripts/ios-simulator-smoke.sh").read_text(encoding="utf-8")
        end = source.index('SIMCTL_CHILD_IRIS_DRIVE_DEBUG_ACTION=link-device')
        start = source.rindex('safe_remove_sim_container "$SIM_APP_BASE_DIR"', 0, end)
        script = self.scripts / "ios-standalone-link-setup.sh"
        self.write_executable(
            script,
            'safe_remove_sim_container() { rm -rf "$1"; }\n'
            'configure_ios_smoke_blossom() { touch "$1/blossom"; }\n'
            'configure_ios_smoke_relay() { touch "$1/relay"; }\n'
            + source[start:end]
            + '[[ -f "$SIM_APP_BASE_DIR/blossom" && -f "$SIM_APP_BASE_DIR/relay" ]]\n',
        )
        completed = subprocess.run(
            [str(script)], capture_output=True, text=True, timeout=WORKFLOW_TIMEOUT_SECONDS,
            env=self.environment(SIM_APP_BASE_DIR=str(self.state / "receiver")),
        )
        self.assertEqual(completed.returncode, 0, completed.stderr)

    def install_parallel_lane(self, name: str, lane: Optional[str] = None, *, barrier: bool = False) -> None:
        barrier_body = ""
        if barrier:
            barrier_body = textwrap.dedent(
                """
                touch "$RELEASE_WORKFLOW_TEST_STATE/started-$lane"
                for ((attempt = 0; attempt < 100; attempt++)); do
                  started=("$RELEASE_WORKFLOW_TEST_STATE"/started-*)
                  [[ "${#started[@]}" -ge 4 ]] && break
                  sleep 0.02
                done
                [[ "${#started[@]}" -ge 4 ]] || exit 91
                """
            )
        self.write_executable(
            self.scripts / name,
            (f"lane={shlex.quote(lane)}\n" if lane is not None else 'lane="$1"\n')
            + 'printf "start %s\\n" "$lane" >>"$RELEASE_WORKFLOW_TEST_STATE/events"\n'
            + barrier_body
            + 'printf "end %s\\n" "$lane" >>"$RELEASE_WORKFLOW_TEST_STATE/events"\n',
        )

    def test_physical_pairing_with_selected_emulator(self) -> None:
        script = self.copy_script("mobile-ios-android-linking-e2e.sh")
        for helper in (
            "ios-xcuitest-accessibility-session.sh", "mobile-physical-ios-xctest.sh",
            "mobile-qr-frames.sh", "mobile-link-usb.sh",
        ):
            self.copy_script("lib/" + helper)
        self.write_executable(self.bin / "uname", "echo Darwin")
        self.write_executable(self.bin / "xcrun", "exit 71")
        sdk = self.repo / "sdk"
        self.write_executable(sdk / "platform-tools/adb", """
            case "$*" in
                devices) printf 'List of devices attached\nother-phone device\nemulator-5554 device\nvirtual-transport device\n';;
                '-s emulator-5554 get-state'|'-s virtual-transport get-state') echo device;;
                '-s emulator-5554 shell getprop ro.kernel.qemu'|'-s virtual-transport shell getprop ro.kernel.qemu') echo 1;;
                *) touch "$RELEASE_WORKFLOW_TEST_STATE/unselected-device"; exit 71;;
            esac
        """)
        for serial, mode, status, message in (
            ("emulator-5554", "auto", 0, "reason=physical_android_unavailable"),
            ("emulator-5554", "required", 1, "select exactly one online non-emulated Android device"),
            ("virtual-transport", "auto", 0, "reason=physical_android_unavailable"),
            ("missing-phone", "auto", 1, "select exactly one online non-emulated Android device"),
        ):
            with self.subTest(serial=serial, mode=mode):
                run = subprocess.run(
                    [str(script)], capture_output=True, text=True, timeout=WORKFLOW_TIMEOUT_SECONDS,
                    env=self.environment(
                        ANDROID_HOME=str(sdk), CARGO_TARGET_DIR=str(self.repo),
                        IRIS_DRIVE_ANDROID_SERIAL=serial, IRIS_DRIVE_MOBILE_PHYSICAL_LINKING=mode,
                    ),
                )
                self.assertEqual(run.returncode, status, run.stdout + run.stderr)
                self.assertIn(message, run.stdout + run.stderr)
                self.assertFalse((self.state / "unselected-device").exists())

    def install_five_platform_fixture(self) -> Path:
        script = self.copy_script("cross-vm-five-platform-e2e.sh")
        self.install_parallel_lane("ios-simulator-smoke.sh", "ios", barrier=True)
        self.install_parallel_lane("ios-gui-linking-smoke.sh", "ios-gui")
        self.install_parallel_lane("ios-device-iris-apps-smoke.sh", "ios-device")
        self.install_parallel_lane("android-gui-linking-smoke.sh", "android", barrier=True)
        self.install_parallel_lane("mobile-android-smoke.sh", "android-provider")
        self.write_executable(
            self.scripts / "mobile-ios-android-linking-e2e.sh",
            'printf "mobile-physical-link\n" >>"$RELEASE_WORKFLOW_TEST_STATE/events"\n'
            'printf "%s\n" "${IRIS_DRIVE_MOBILE_REUSE_ANDROID_ARTIFACTS-unset}" '
            '>"$RELEASE_WORKFLOW_TEST_STATE/mobile-android-artifact-reuse"\n',
        )
        self.write_executable(
            self.scripts / "macos-vm-android-manual-link-e2e.sh",
            'printf "macos-android-manual-link\n" >>"$RELEASE_WORKFLOW_TEST_STATE/events"\n'
            'printf "%s\n" "${IRIS_DRIVE_MACOS_SSH_HOST-unset}" '
            '>"$RELEASE_WORKFLOW_TEST_STATE/macos-android-host"\n'
            'printf "%s\n" "${IRIS_DRIVE_MACOS_SKIP_GIT_SYNC-unset}" '
            '>"$RELEASE_WORKFLOW_TEST_STATE/macos-android-skip-sync"\n'
            'printf "%s\n" "${IRIS_DRIVE_MOBILE_REUSE_ANDROID_ARTIFACTS-unset}" '
            '>"$RELEASE_WORKFLOW_TEST_STATE/macos-android-reuse"\n',
        )
        self.install_parallel_lane("desktop-gui-smoke.sh", barrier=True)
        self.write_executable(
            self.scripts / "cross-vm-e2e.sh",
            'printf "sync\n" >>"$RELEASE_WORKFLOW_TEST_STATE/events"\n'
            'printf "%s\n" "${IRIS_DRIVE_E2E_SIDELOAD_APPKEYS-unset}" '
            '>"$RELEASE_WORKFLOW_TEST_STATE/sideload-appkeys"\n'
            'printf "%s\n" "${IRIS_DRIVE_E2E_DESKTOP_GUI_LINKING-unset}" '
            '>"$RELEASE_WORKFLOW_TEST_STATE/desktop-gui-linking"\n',
        )
        return script

    def install_five_platform_routing_fixture(self) -> Path:
        script = self.install_five_platform_fixture()
        for name in (
            "desktop-gui-smoke.sh",
            "ios-simulator-smoke.sh",
            "ios-gui-linking-smoke.sh",
            "ios-device-iris-apps-smoke.sh",
            "android-gui-linking-smoke.sh",
            "mobile-android-smoke.sh",
            "macos-vm-android-manual-link-e2e.sh",
        ):
            self.write_executable(
                self.scripts / name,
                'touch "$RELEASE_WORKFLOW_TEST_STATE/smoke-ran"\n',
            )
        self.write_executable(self.bin / "ssh", "exit 0\n")
        return script

    def five_platform_environment(self) -> dict[str, str]:
        return self.environment(
            IRIS_DRIVE_E2E_UBUNTU_HOST="local",
            IRIS_DRIVE_E2E_WINDOWS_HOST="local",
            IRIS_DRIVE_E2E_MACOS_HOST="local",
            IRIS_DRIVE_E2E_IOS_HOST="local",
            IRIS_DRIVE_E2E_ANDROID_HOST="local",
        )

    def test_five_platform_smoke_lanes_start_in_parallel(self) -> None:
        script = self.install_five_platform_fixture()
        completed = subprocess.run(
            [str(script)],
            check=False,
            capture_output=True,
            text=True,
            env=self.five_platform_environment(),
            timeout=WORKFLOW_TIMEOUT_SECONDS,
        )

        self.assertEqual(completed.returncode, 0, completed.stderr)
        events = (self.state / "events").read_text(encoding="utf-8").splitlines()
        self.assertIn("sync", events)
        self.assertIn("mobile-physical-link", events)
        self.assertEqual((self.state / "sideload-appkeys").read_text().strip(), "0")
        self.assertEqual((self.state / "desktop-gui-linking").read_text().strip(), "1")
        self.assertEqual(
            (self.state / "mobile-android-artifact-reuse").read_text().strip(), "0"
        )
        first_end = next(index for index, event in enumerate(events) if event.startswith("end "))
        self.assertEqual(set(events[:first_end]), {"start linux", "start windows", "start ios", "start android"})

    def test_five_platform_parallel_failure_preserves_infrastructure_status(self) -> None:
        script = self.install_five_platform_fixture()
        self.write_executable(self.scripts / "desktop-gui-smoke.sh", 'exit 75\n')
        for name in (
            "ios-simulator-smoke.sh",
            "ios-gui-linking-smoke.sh",
            "ios-device-iris-apps-smoke.sh",
            "android-gui-linking-smoke.sh",
            "mobile-android-smoke.sh",
        ):
            self.write_executable(self.scripts / name, ":\n")
        completed = subprocess.run(
            [str(script)],
            check=False,
            capture_output=True,
            text=True,
            env=self.five_platform_environment(),
            timeout=WORKFLOW_TIMEOUT_SECONDS,
        )

        self.assertEqual(completed.returncode, 75, completed.stderr)
        self.assertFalse((self.state / "events").exists() and "sync" in (self.state / "events").read_text())

    def test_five_platform_reuses_local_functional_smokes_only(self) -> None:
        script = self.install_five_platform_fixture()
        for name in ("desktop-gui-smoke.sh", "ios-device-iris-apps-smoke.sh", "mobile-android-smoke.sh"):
            self.write_executable(
                self.scripts / name,
                f'printf "{name}\\n" >>"$RELEASE_WORKFLOW_TEST_STATE/events"\n',
            )
        completed = subprocess.run(
            [str(script)],
            check=False,
            capture_output=True,
            text=True,
            env=self.five_platform_environment()
            | {
                "IRIS_DRIVE_E2E_LOCAL_IOS_FUNCTIONAL_PRECHECKED": "1",
                "IRIS_DRIVE_E2E_LOCAL_ANDROID_FUNCTIONAL_PRECHECKED": "1",
                "IRIS_DRIVE_E2E_SIDELOAD_APPKEYS": "1",
            },
            timeout=WORKFLOW_TIMEOUT_SECONDS,
        )

        self.assertEqual(completed.returncode, 0, completed.stderr)
        events = (self.state / "events").read_text(encoding="utf-8")
        self.assertNotIn("start ios", events)
        self.assertNotIn("start ios-gui", events)
        self.assertNotIn("start android", events)
        self.assertIn("ios-device-iris-apps-smoke.sh", events)
        self.assertIn("mobile-android-smoke.sh", events)
        self.assertIn("mobile-physical-link", events)
        self.assertIn("sync", events)
        self.assertEqual((self.state / "sideload-appkeys").read_text().strip(), "1")
        self.assertEqual((self.state / "desktop-gui-linking").read_text().strip(), "1")
        self.assertEqual(
            (self.state / "mobile-android-artifact-reuse").read_text().strip(), "1"
        )

    def test_five_platform_records_physical_skip_when_device_hosts_differ(self) -> None:
        script = self.install_five_platform_routing_fixture()
        completed = subprocess.run(
            [str(script)],
            check=False,
            capture_output=True,
            text=True,
            env=self.five_platform_environment()
            | {"IRIS_DRIVE_E2E_ANDROID_HOST": "separate-android-host"},
            timeout=WORKFLOW_TIMEOUT_SECONDS,
        )

        self.assertEqual(completed.returncode, 0, completed.stderr)
        self.assertIn("reason=devices_not_colocated", completed.stdout)
        events = (self.state / "events").read_text(encoding="utf-8")
        self.assertNotIn("mobile-physical-link", events)
        self.assertIn("sync", events)

    def test_five_platform_requires_explicit_shared_physical_host(self) -> None:
        script = self.install_five_platform_routing_fixture()
        completed = subprocess.run(
            [str(script)],
            check=False,
            capture_output=True,
            text=True,
            env=self.five_platform_environment()
            | {
                "IRIS_DRIVE_E2E_ANDROID_HOST": "separate-android-host",
                "IRIS_DRIVE_MOBILE_PHYSICAL_LINKING": "required",
            },
            timeout=WORKFLOW_TIMEOUT_SECONDS,
        )

        self.assertEqual(completed.returncode, 1, completed.stderr)
        self.assertIn("IRIS_DRIVE_MOBILE_PHYSICAL_LINK_HOST", completed.stderr)
        self.assertFalse((self.state / "smoke-ran").exists())
        self.assertFalse((self.state / "events").exists())

    def test_five_platform_routes_manual_android_linking_to_macos_vm(self) -> None:
        script = self.install_five_platform_fixture()
        completed = subprocess.run(
            [str(script)],
            check=False,
            capture_output=True,
            text=True,
            env=self.five_platform_environment()
            | {
                "IRIS_DRIVE_MACOS_SSH_HOST": "test-macos-vm",
                "IRIS_DRIVE_MACOS_VM_FUNCTIONAL_PRECHECKED": "1",
            },
            timeout=WORKFLOW_TIMEOUT_SECONDS,
        )

        self.assertEqual(completed.returncode, 0, completed.stderr)
        events = (self.state / "events").read_text(encoding="utf-8")
        self.assertIn("macos-android-manual-link", events)
        self.assertEqual((self.state / "macos-android-host").read_text().strip(), "test-macos-vm")
        self.assertEqual((self.state / "macos-android-skip-sync").read_text().strip(), "1")
        self.assertEqual((self.state / "macos-android-reuse").read_text().strip(), "1")

    def test_android_default_smoke_uses_one_gradle_instrumentation_graph(self) -> None:
        source = (ROOT / "scripts/android-gui-linking-smoke.sh").read_text(encoding="utf-8")
        self.assertIn(":app:assembleDebug :app:connectedUiTestAndroidTest", source)

    def test_android_link_delivery_has_one_strict_clock_and_separate_sync_timeout(self) -> None:
        source = (ROOT / "scripts/android-gui-linking-smoke.sh").read_text(encoding="utf-8")
        self.assertIn(
            'AUTHORIZATION_TIMEOUT_SECS="${IRIS_DRIVE_ANDROID_AUTHORIZATION_TIMEOUT_SECS:-15}"',
            source,
        )
        self.assertIn("wait_for_android_authorized_until", source)
        self.assertIn("PROVIDER_SYNC_TIMEOUT_SECS", source)
        started = source.index('authorization_started_ms="$(monotonic_milliseconds)"')
        approved = source.index('approve "$request_url"', started)
        authorized = source.index("wait_for_android_authorized_until", approved)
        provider = source.index('wait_for_android_provider_entry "android-smoke.txt"', authorized)
        self.assertLess(started, approved)
        self.assertLess(approved, authorized)
        self.assertLess(authorized, provider)

    def test_android_rust_build_declares_gradle_inputs_and_output(self) -> None:
        source = (ROOT / "android/app/build.gradle.kts").read_text(encoding="utf-8")
        self.assertIn("inputs.files(", source)
        self.assertIn("outputs.file(", source)
        self.assertIn("libiris_drive_app_core.so", source)
        self.assertIn('"mergeDebugJniLibFolders"', source)

    def test_parallel_group_restores_existing_exit_cleanup(self) -> None:
        cleanup_marker = self.state / "cleanup"
        completed = subprocess.run(
            [
                "bash",
                "-c",
                textwrap.dedent(
                    f"""
                    set -Eeuo pipefail
                    source {ROOT / 'scripts/lib/parallel-gate.sh'}
                    trap 'touch {cleanup_marker}' EXIT
                    parallel_group_begin test
                    parallel_group_start quick true
                    parallel_group_wait
                    """
                ),
            ],
            check=False,
            capture_output=True,
            text=True,
            timeout=WORKFLOW_TIMEOUT_SECONDS,
        )

        self.assertEqual(completed.returncode, 0, completed.stderr)
        self.assertTrue(cleanup_marker.exists())

    def test_ios_idle_sample_precedes_macos_process_cleanup(self) -> None:
        source = (ROOT / "scripts/release-gate.sh").read_text(encoding="utf-8")
        idle_group = source.split("run_apple_idle_cpu_gates() {", 1)[1].split("\n}", 1)[0]
        self.assertLess(
            idle_group.index("run_ios_idle_cpu_gate"),
            idle_group.index("run run_macos_idle_cpu_gate"),
        )

    def test_release_gate_skips_only_prechecks_proven_by_fast_tier(self) -> None:
        script = self.copy_script("release-gate.sh")
        call_log = self.state / "calls"
        for name in ("core-lib", "idrive-bin", "link-input-e2e", "cli-e2e", "daemon-sync-matrix"):
            self.write_executable(
                self.bin / name,
                f'printf "test-bin {name} %s\\n" "$*" >>"$RELEASE_WORKFLOW_TEST_STATE/calls"\n',
            )
        core_manifest = self.repo / "crates" / "iris-drive-core" / "Cargo.toml"
        cli_manifest = self.repo / "crates" / "iris-drive-cli" / "Cargo.toml"
        core_manifest.parent.mkdir(parents=True, exist_ok=True)
        cli_manifest.parent.mkdir(parents=True, exist_ok=True)
        artifacts_json = "\n".join(
            json.dumps({
                "reason": "compiler-artifact",
                "profile": {"test": True},
                "manifest_path": str(manifest),
                "target": {"name": name, "kind": [kind]},
                "executable": str(self.bin / exe),
            })
            for manifest, name, kind, exe in (
                (core_manifest, "iris-drive-core", "lib", "core-lib"),
                (cli_manifest, "idrive", "bin", "idrive-bin"),
                (cli_manifest, "link_input_e2e", "test", "link-input-e2e"),
                (cli_manifest, "cli_e2e", "test", "cli-e2e"),
                (cli_manifest, "daemon_sync_matrix", "test", "daemon-sync-matrix"),
            )
        )
        (self.state / "artifacts.jsonl").write_text(artifacts_json + "\n", encoding="utf-8")
        self.write_executable(
            self.bin / "cargo",
            'printf "cargo %s\\n" "$*" >>"$RELEASE_WORKFLOW_TEST_STATE/calls"\n'
            'if [[ "$*" == *"--workspace --no-run"* ]]; then '
            'cat "$RELEASE_WORKFLOW_TEST_STATE/artifacts.jsonl"; fi\n',
        )
        self.write_executable(
            self.bin / "python3",
            f'if [[ "$*" == *"cargo-test-bins.py"* ]]; then exec {shlex.quote(sys.executable)} "$@"; fi\n'
            'printf "python3 %s\\n" "$*" >>"$RELEASE_WORKFLOW_TEST_STATE/calls"\n',
        )
        for command in ("node", "just"):
            self.write_executable(
                self.bin / command,
                f'printf "{command} %s\\n" "$*" >>"$RELEASE_WORKFLOW_TEST_STATE/calls"\n',
            )
        self.write_executable(self.bin / "git", 'printf "0\n"\n')
        self.write_executable(self.bin / "uname", 'printf "TestOS\n"\n')

        for prechecked in ("0", "1"):
            with self.subTest(prechecked=prechecked):
                call_log.write_text("", encoding="utf-8")
                completed = subprocess.run(
                    [str(script)],
                    check=False,
                    capture_output=True,
                    text=True,
                    env=self.environment(
                        IRIS_DRIVE_RELEASE_GATE_FAST_PRECHECKED=prechecked,
                        IRIS_DRIVE_DEV_LAB_ENV=str(self.state / "no-lab-env"),
                    ),
                    timeout=WORKFLOW_TIMEOUT_SECONDS,
                )

                self.assertEqual(completed.returncode, 0, completed.stderr)
                calls = call_log.read_text(encoding="utf-8")
                for fast_check in (
                    "node --test", "cargo fmt --check", "just structure",
                    "test-bin core-lib", "test-bin idrive-bin", "test-bin link-input-e2e",
                ):
                    if prechecked == "1":
                        self.assertNotIn(fast_check, calls)
                    else:
                        self.assertIn(fast_check, calls)
                self.assertIn("cargo test --locked --workspace --no-run", calls)
                self.assertIn("test-bin cli-e2e", calls)
                self.assertIn("test-bin daemon-sync-matrix --test-threads=5", calls)
                self.assertIn("cargo build --locked --workspace --release", calls)

    def test_verify_full_reuses_fast_checks_only_after_success(self) -> None:
        script = self.copy_script("verify.sh")
        call_log = self.state / "calls"
        for command in ("cargo", "node", "just", "python3"):
            self.write_executable(
                self.bin / command,
                f'printf "{command} prechecked=%s %s\\n" '
                '"${IRIS_DRIVE_RELEASE_GATE_FAST_PRECHECKED:-0}" "$*" '
                '>>"$RELEASE_WORKFLOW_TEST_STATE/calls"\n'
                + ('if [[ "$*" == *"--workspace --no-run"* ]]; then '
                   'exit "$TEST_FAST_EXIT"; fi\n' if command == "cargo" else ""),
            )
        self.write_executable(self.bin / "uname", 'printf "TestOS\\n"\n')

        for fast_exit in ("0", "42"):
            with self.subTest(fast_exit=fast_exit):
                call_log.write_text("", encoding="utf-8")
                completed = subprocess.run(
                    [str(script), "full"],
                    check=False, capture_output=True, text=True,
                    env=self.environment(
                        TEST_FAST_EXIT=fast_exit, IRIS_VERIFY_SKIP_FAST="0",
                        IRIS_DRIVE_RELEASE_GATE_FAST_PRECHECKED="0",
                        IRIS_DRIVE_E2E_IOS_HOST="local",
                    ),
                    timeout=WORKFLOW_TIMEOUT_SECONDS,
                )
                calls = call_log.read_text(encoding="utf-8")
                self.assertIn("cargo prechecked=0 test --locked --workspace --no-run", calls)
                if fast_exit == "0":
                    self.assertEqual(completed.returncode, 0, completed.stderr)
                    self.assertIn("python3 prechecked=1 scripts/native_lab.py run", calls)
                else:
                    self.assertNotEqual(completed.returncode, 0)
                    self.assertNotIn("scripts/native_lab.py run", calls)


def _flatten_tests(suite: unittest.TestSuite) -> list[unittest.TestCase]:
    tests: list[unittest.TestCase] = []
    for item in suite:
        if isinstance(item, unittest.TestSuite):
            tests.extend(_flatten_tests(item))
        else:
            tests.append(item)
    return tests


def _run_parallel() -> int:
    suite = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])
    all_tests = _flatten_tests(suite)
    serial_names = {
        "test_primary_gui_approval_restores_owner_before_original_deadline",
    }
    serial: list[unittest.TestCase] = []
    parallel: list[unittest.TestCase] = []
    for test in all_tests:
        if isinstance(test, BlossomStartupTests) or test._testMethodName in serial_names:
            serial.append(test)
        else:
            parallel.append(test)

    def run_one(case: unittest.TestCase) -> unittest.TestResult:
        res = unittest.TestResult()
        case.run(res)
        return res

    started = time.monotonic()
    results = [run_one(case) for case in serial]
    max_workers = min(12, os.cpu_count() or 4, max(1, len(parallel)))
    with ThreadPoolExecutor(max_workers=max_workers) as pool:
        results.extend(pool.map(run_one, parallel))
    elapsed = time.monotonic() - started

    failures = [item for res in results for item in res.failures]
    errors = [item for res in results for item in res.errors]
    skipped = sum(len(res.skipped) for res in results)
    for label, entries in (("ERROR", errors), ("FAIL", failures)):
        for test, trace in entries:
            print(f"{'=' * 70}\n{label}: {test}\n{'-' * 70}\n{trace}", file=sys.stderr)
    print(f"Ran {len(all_tests)} tests in {elapsed:.3f}s", file=sys.stderr)
    if failures or errors:
        print(f"FAILED (failures={len(failures)}, errors={len(errors)})", file=sys.stderr)
        return 1
    suffix = f" (skipped={skipped})" if skipped else ""
    print(f"OK{suffix}", file=sys.stderr)
    return 0


if __name__ == "__main__":
    if len(sys.argv) > 1:
        unittest.main()
    else:
        raise SystemExit(_run_parallel())
