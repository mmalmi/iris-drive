#!/usr/bin/env python3
"""Exercise process samplers through their shell entry point with controlled observations."""

import base64
from concurrent.futures import ThreadPoolExecutor
import json
import os
import plistlib
import re
import shutil
import subprocess
import sys
import tempfile
import textwrap
import unittest
from pathlib import Path


SCRIPTS = Path(__file__).resolve().parent
POWERSHELL = shutil.which("pwsh") or shutil.which("powershell")


class CrossVmIdleGateTests(unittest.TestCase):
    source = (SCRIPTS / "cross-vm-e2e.sh").read_text()

    def emitted_command(self, kind, config):
        quotes = self.source[self.source.index("sh_quote() {"):
                             self.source.index("windows_guest_host_for() {")]
        gate = self.source[self.source.index("idle_cpu_remote_timeout_secs() {"):
                           self.source.index("write_initial_seed_files() {")]
        script = ("set -euo pipefail\n" + quotes + gate + "\n"
                  + 'host_value() { case $2 in kind) printf %s "$KIND";; '
                  + 'config) printf %s "$CONFIG";; ssh) printf %s fixture;; esac; }\n'
                  + "remote_exec_with_timeout() { printf %s \"$2\"; }\n"
                  + "idle_cpu_gate_label fixture\n")
        result = subprocess.run(["bash", "-c", script], text=True, capture_output=True,
                                env=dict(os.environ, ROOT=str(SCRIPTS.parent),
                                         KIND=kind, CONFIG=config), timeout=5)
        self.assertEqual(result.returncode, 0, result.stderr)
        return result.stdout

    def test_posix_invokes_exact_checkout_sampler_in_owned_config(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            config = root / "owned config's data"
            config.mkdir()
            command = self.emitted_command("posix", str(config))
            # Execute the generated transfer and environment setup. Replace only
            # the sampler invocation, so no real processes or clocks are sampled.
            wrapper = root / "bash"
            wrapper.write_text(f"#!{sys.executable}\n" + textwrap.dedent("""\
                import json, os, sys
                print(json.dumps({'path': sys.argv[1], 'args': sys.argv[2:],
                    'match': os.environ['IRIS_DRIVE_IDLE_CPU_COMMAND_MATCH'],
                    'roles': os.environ['IRIS_DRIVE_IDLE_CPU_REQUIRED_ROLES']}))
                """))
            wrapper.chmod(0o755)
            result = subprocess.run(["/bin/bash", "-c", command], text=True, capture_output=True,
                                    env=dict(os.environ, PATH=f"{root}{os.pathsep}{os.environ['PATH']}"),
                                    timeout=5)
            self.assertEqual(result.returncode, 0, result.stderr)
            invocation = json.loads(result.stdout)
            sampler = Path(invocation["path"])
            self.assertEqual(sampler.parent, config)
            self.assertEqual(sampler.read_bytes(), (SCRIPTS / "idle-cpu-gate.sh").read_bytes())
            self.assertEqual(invocation["match"], str(config))
            self.assertEqual(invocation["roles"], "daemon")
            self.assertEqual(invocation["args"], ["--platform", "auto"])

    def test_windows_transfers_exact_sampler_and_uses_owned_config_filter(self):
        config = r"C:\fixtures\owned config's data"
        command = self.emitted_command("windows", config)
        payload = re.search(r"FromBase64String\('([A-Za-z0-9+/=]+)'\)", command)
        self.assertIsNotNone(payload, "Sampler must come from the invoking checkout")
        self.assertEqual(base64.b64decode(payload.group(1)),
                         (SCRIPTS / "idle-cpu-gate-windows.ps1").read_bytes())
        quoted_config = "'" + config.replace("'", "''") + "'"
        self.assertIn("Join-Path " + quoted_config, command)
        self.assertIn("IRIS_DRIVE_IDLE_CPU_COMMAND_MATCH = " + quoted_config, command)
        self.assertNotIn("$repo", command)

    def test_final_idle_gates_overlap_without_losing_failures_or_cleanup(self):
        gate = self.source[self.source.rindex("if idle_cpu_gate_enabled; then"):
                           self.source.rindex('\necho\necho "cross-vm e2e passed')]
        helper = (SCRIPTS / "lib/parallel-gate.sh").read_text()
        for failing in ("", "windows"):
            with self.subTest(failing=failing), tempfile.TemporaryDirectory() as directory:
                script = ("set -Eeuo pipefail\n" + helper + "\n" + textwrap.dedent("""\
                    LABELS=(ubuntu windows macos ios android)
                    trap 'printf "cleanup\\n" >> "$STATE_DIR/cleanup"' EXIT
                    idle_cpu_gate_enabled() { return 0; }
                    run_step() { shift; "$@"; }
                    idle_cpu_gate_label() {
                      local label="$1" end=$((SECONDS+3))
                      touch "$STATE_DIR/start-$label"
                      while [[ "$(find "$STATE_DIR" -name 'start-*' | wc -l | tr -d ' ')" != 5 ]]; do
                        [[ "$SECONDS" -lt "$end" ]] || return 8
                        sleep .01
                      done
                      touch "$STATE_DIR/done-$label"
                      [[ "$label" != "$FAIL_LABEL" ]]
                    }
                    """) + gate + "\n")
                result = subprocess.run(["bash", "-c", script], text=True, capture_output=True,
                    env=dict(os.environ, STATE_DIR=directory, FAIL_LABEL=failing), timeout=6)
                self.assertEqual(result.returncode, 1 if failing else 0, result.stderr)
                state = Path(directory)
                self.assertEqual(len(list(state.glob("start-*"))), 5)
                self.assertEqual(len(list(state.glob("done-*"))), 5,
                                 "Every sampler must finish before cleanup, including after failure")
                self.assertEqual((state / "cleanup").read_text().splitlines(), ["cleanup"],
                                 "Only the owning parent may clean up the daemon fixtures")


class ProcessIdleCpuTests(unittest.TestCase):
    @unittest.skipUnless(sys.platform == "darwin", "Requires the actual Darwin mktemp")
    def test_macos_smoke_allocates_profile_inside_supplied_tmpdir(self):
        self.assert_macos_smoke_profile_parent(False)

    @unittest.skipUnless(sys.platform == "darwin", "Requires the actual Darwin mktemp")
    def test_signed_macos_smoke_allocates_profile_inside_entitled_group(self):
        self.assert_macos_smoke_profile_parent(True)

    def assert_macos_smoke_profile_parent(self, sandboxed):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            scripts = root / "scripts"
            scripts.mkdir()
            shutil.copyfile(SCRIPTS / "macos-idle-cpu-smoke.sh",
                            scripts / "macos-idle-cpu-smoke.sh")
            (scripts / "lib").mkdir()
            shutil.copyfile(SCRIPTS / "lib/macos-smoke-profile.sh",
                            scripts / "lib/macos-smoke-profile.sh")
            app = root / "Signed App.app"
            helper = app / "Contents" / "MacOS" / "idrive"
            helper.parent.mkdir(parents=True)
            observed = root / "observed-config"
            helper.write_text(f"#!{sys.executable}\n" + textwrap.dedent("""\
                import os, sys
                from pathlib import Path
                if 'init' in sys.argv:
                    Path(os.environ['OBSERVED_CONFIG']).write_text(sys.argv[2])
                    sys.exit(73)  # Stop production setup before any app launch.
                """))
            helper.chmod(0o755)
            mocks = root / "bin"
            mocks.mkdir()
            entitlements = {"com.apple.security.app-sandbox": True,
                            "com.apple.security.application-groups": ["TEST.to.iris.drive"]} if sandboxed else {}
            (root / "entitlements.plist").write_bytes(plistlib.dumps(entitlements))
            signer = mocks / "codesign"
            signer.write_text('#!/bin/sh\ncat "$TEST_ENTITLEMENTS"\n')
            signer.chmod(0o755)
            for command in ("pkill", "osascript"):
                tool = mocks / command
                tool.write_text("#!/bin/sh\nexit 0\n")
                tool.chmod(0o755)
            owned_tmp = root / "entitled group with spaces"
            owned_tmp.mkdir()
            result = subprocess.run(
                ["/bin/bash", str(scripts / "macos-idle-cpu-smoke.sh")],
                env=dict(os.environ, TMPDIR=str(owned_tmp), HOME=str(root),
                         TEST_ENTITLEMENTS=str(root / "entitlements.plist"),
                         PATH=f"{mocks}:/usr/bin:/bin:/usr/sbin:/sbin",
                         IRIS_DRIVE_MACOS_IDLE_APP_PATH=str(app),
                         OBSERVED_CONFIG=str(observed)),
                text=True, capture_output=True, timeout=5)
            self.assertEqual(result.returncode, 73, result.stderr)
            profile = Path(observed.read_text()).parent
            expected = root / "Library/Group Containers/TEST.to.iris.drive/Iris Drive Smoke" if sandboxed else owned_tmp
            self.assertEqual(profile.parent.resolve(), expected.resolve())
            self.assertFalse(profile.exists(), "Stock cleanup must remove the task profile")

    def test_ios_launch_clears_stale_profile_but_preserves_explicit_override(self):
        source = (SCRIPTS / "idle-cpu-gate.sh").read_text()
        helper = source[source.index("    launch_ios_app() {"):
                        source.index("    run_ios_host_process_sampler() {")]
        for override in (None, "/owned/explicit profile"):
            with self.subTest(override=override), tempfile.TemporaryDirectory() as directory:
                observed = Path(directory) / "profile"
                environment = dict(os.environ, OBSERVED_PROFILE=str(observed))
                environment.pop("SIMCTL_CHILD_IRIS_DRIVE_UI_TEST_BASE_DIR", None)
                if override is not None:
                    environment["SIMCTL_CHILD_IRIS_DRIVE_UI_TEST_BASE_DIR"] = override
                script = ("set -euo pipefail\n"
                          + 'xcrun() { printf %s "${SIMCTL_CHILD_IRIS_DRIVE_UI_TEST_BASE_DIR-stale-deleted-container}" > "$OBSERVED_PROFILE"; }\n'
                          + "ios_device=owned; bundle_id=fixture; ios_launch_kind=\n"
                          + helper + "\nlaunch_ios_app\n")
                result = subprocess.run(["bash", "-c", script], env=environment,
                                        text=True, capture_output=True, timeout=5)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(observed.read_text(), override or "")

    def run_sampler(self, platform, scenario):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            # Only the sampler's clock is virtual; its shell entry point and
            # process parsing/aggregation are the production implementations.
            wrapper = root / "python3"
            wrapper.write_text(f"#!{sys.executable}\n" + textwrap.dedent("""\
                import builtins, io, json, os, re, sys, time
                from pathlib import Path
                real_open = builtins.open
                def open_fixture(path, *args, **kwargs):
                    match = re.fullmatch(r'/proc/(\\d+)/stat', str(path))
                    if os.environ['IDLE_TEST_PLATFORM'] == 'linux' and match:
                        records = json.loads(Path(os.environ['IDLE_TEST_STATE'] + '.stat').read_text())
                        record = records[match.group(1)]
                        if record is None:
                            raise PermissionError('fixture proc counter unreadable')
                        return io.StringIO(record)
                    return real_open(path, *args, **kwargs)
                builtins.open = open_fixture
                real_sysconf = os.sysconf
                os.sysconf = lambda key: 100 if key == 'SC_CLK_TCK' else real_sysconf(key)
                clock = [0.0]
                time.monotonic = lambda: clock[0]
                def sleep(seconds):
                    clock[0] += seconds
                time.sleep = sleep
                sys.argv = sys.argv[1:]
                source = sys.argv[1] if sys.argv[0] == '-c' else sys.stdin.read()
                exec(compile(source, '<idle-cpu-gate>', 'exec'))
                """))
            process_reader = root / "ps"
            process_reader.write_text(f"#!{sys.executable}\n" + textwrap.dedent("""\
                import json, os, sys
                from pathlib import Path
                state = Path(os.environ['IDLE_TEST_STATE'])
                sample = int(state.read_text()) if state.exists() else 0
                state.write_text(str(sample + 1))
                scenario = os.environ['IDLE_TEST_SCENARIO']
                roles = ('app', 'provider') if os.environ['IDLE_TEST_PLATFORM'] == 'ios' else ('daemon',)
                if scenario.startswith('linux-'):
                    roles = ('app',)
                records = {}
                for index, role in enumerate(roles):
                    affected = role == ('provider' if scenario.startswith('provider-') else roles[0])
                    change = scenario.removeprefix('provider-') if affected else 'stable'
                    if change == 'disappear' and sample >= 2:
                        continue
                    pid = 101 + index * 10 + (1 if change == 'restart' and sample >= 2 else 0)
                    cpu = sample if change == 'busy' else 1.0
                    if change == 'host-budget':
                        cpu = sample * 0.2
                    if change == 'counter-reset' and sample >= 2:
                        cpu = 0.0
                    if change == 'linux-low':
                        cpu = sample * 0.01
                    if change == 'linux-near-bound':
                        cpu = (sample * 59 // 2) / 100
                    ticks = round(cpu * 100)
                    fields = ['R'] + ['0'] * 49
                    fields[11:15] = [str(ticks // 2), str(ticks - ticks // 2), '90000', '90000']
                    record = f'{pid} (ird ) (worker)) ' + ' '.join(fields)
                    if scenario == 'linux-unreadable' and sample >= 2:
                        record = None
                    if scenario == 'linux-corrupt' and sample >= 2:
                        record = f'{pid} malformed stat'
                    if scenario == 'linux-invalid-ticks' and sample >= 2:
                        fields[11] = 'NaN'
                        record = f'{pid} (ird ) (worker)) ' + ' '.join(fields)
                    records[str(pid)] = record
                    if os.environ['IDLE_TEST_PLATFORM'] == 'linux':
                        cpu = int(cpu)  # Linux ps time loses the subsecond tick data.
                    command = '/fixture/iris-drive' if role == 'app' else '/fixture/idrive daemon'
                    if os.environ['IDLE_TEST_PLATFORM'] == 'ios':
                        base = '/fixture/CoreSimulator/Devices/owned-simulator/data/Iris Drive.app/'
                        command = base + ('Iris Drive' if role == 'app' else 'PlugIns/IrisDriveFileProvider.appex/IrisDriveFileProvider')
                    parent = '1 ' if 'ppid=' in sys.argv[-1] else ''
                    print(f'{pid} {parent}{cpu:.2f} {command}')
                state.with_suffix('.stat').write_text(json.dumps(records))
                if os.environ['IDLE_TEST_PLATFORM'] == 'ios':
                    # Unrelated simulator activity must never enter this sample.
                    parent = '1 ' if 'ppid=' in sys.argv[-1] else ''
                    print(f'999 {parent}{sample * 100:.2f} /fixture/CoreSimulator/Devices/other/data/Iris Drive.app/Iris Drive')
                """))
            wrapper.chmod(0o755)
            process_reader.chmod(0o755)
            environment = {key: value for key, value in os.environ.items()
                           if not key.startswith('IRIS_DRIVE_IDLE_CPU_')}
            environment.update(
                PATH=f"{root}{os.pathsep}{os.environ['PATH']}",
                IDLE_TEST_STATE=str(root / "samples"),
                IDLE_TEST_SCENARIO=scenario,
                IDLE_TEST_PLATFORM=platform,
                IRIS_DRIVE_IDLE_CPU_WARMUP_SECS="0",
                IRIS_DRIVE_IDLE_CPU_DURATION_SECS="20",
                IRIS_DRIVE_IDLE_CPU_INTERVAL_SECS="5",
                IRIS_DRIVE_IDLE_CPU_REQUIRED_ROLES="daemon",
            )
            if scenario.startswith("linux-"):
                environment.update(IRIS_DRIVE_IDLE_CPU_REQUIRED_ROLES="app",
                                   IRIS_DRIVE_IDLE_CPU_DURATION_SECS="60",
                                   IRIS_DRIVE_IDLE_CPU_APP_MAX="5")
            if platform == "ios":
                environment.pop("IRIS_DRIVE_IDLE_CPU_REQUIRED_ROLES")
                environment.update(IRIS_DRIVE_IDLE_CPU_IOS_DEVICE="owned-simulator",
                                   IRIS_DRIVE_IDLE_CPU_IOS_LAUNCH="0",
                                   IRIS_DRIVE_IDLE_CPU_APP_MAX="1",
                                   IRIS_DRIVE_IDLE_CPU_IOS_HOST_APP_MAX="7")
                for name, body in {"uname": "echo Darwin\n", "xcrun":
                        'printf "%s\\n" "$*" >> "$IDLE_TEST_STATE.xcrun"\nexit 1\n'}.items():
                    tool = root / name
                    tool.write_text("#!/bin/sh\n" + body)
                    tool.chmod(0o755)
            if platform == "android":
                adb = root / "sdk" / "platform-tools" / "adb"
                adb.parent.mkdir(parents=True)
                adb.write_text(f"#!{sys.executable}\n" + textwrap.dedent("""\
                    import os, sys
                    from pathlib import Path
                    assert sys.argv[1:4] == ['-s', 'owned-emulator', 'shell'], sys.argv
                    if sys.argv[4:] == ['getconf', 'CLK_TCK']:
                        print(250 if os.environ['IDLE_TEST_SCENARIO'] == 'raw-intervals' else 100)
                        sys.exit(0)
                    assert len(sys.argv) == 5 and 'pidof owned.package' in sys.argv[4], sys.argv
                    state = Path(os.environ['IDLE_TEST_STATE'])
                    sample = int(state.read_text()) if state.exists() else 0
                    state.write_text(str(sample + 1))
                    scenario = os.environ['IDLE_TEST_SCENARIO']
                    if scenario == 'raw-intervals':
                        uptime, first, second = [
                            (100, 1000, 2000), (105, 1100, 2050),
                            (115, 1100, 2050), (120, 1150, 2150),
                            (130, 1150, 2150),
                        ][sample]
                        print(101, first)
                        print(202, second)
                        print('uptime', uptime)
                        sys.exit(0)
                    if scenario != 'disappear' or sample < 2:
                        pid = 102 if scenario == 'restart' and sample >= 2 else 101
                        ticks = sample * 100 if scenario == 'busy' else 100
                        if scenario == 'counter-reset' and sample >= 2:
                            ticks = 0
                        print(pid, ticks)
                    if scenario != 'missing-uptime' or sample < 2:
                        uptime = 90 if scenario == 'uptime-reset' and sample >= 2 else 100 + sample * 5
                        print('uptime', uptime)
                    """))
                adb.chmod(0o755)
                environment.update(ANDROID_HOME=str(root / "sdk"),
                                   IRIS_DRIVE_ANDROID_DEVICE="owned-emulator",
                                   IRIS_DRIVE_IDLE_CPU_ANDROID_PACKAGE="owned.package",
                                   IRIS_DRIVE_IDLE_CPU_ANDROID_LAUNCH="0",
                                   IRIS_DRIVE_IDLE_CPU_REQUIRED_ROLES="app")
            result = subprocess.run(
                ["bash", str(SCRIPTS / "idle-cpu-gate.sh"), "--platform", platform],
                env=environment, capture_output=True, text=True, timeout=10,
            )
            if platform == "ios":
                calls = (root / "samples.xcrun").read_text().splitlines()
                self.assertEqual(len(calls), 1, calls)
                self.assertTrue(calls[0].startswith("xctrace record "), calls)
                self.assertIn("trying host process sampler", result.stderr)
            return result

    def run_samplers(self, cases):
        with ThreadPoolExecutor(max_workers=min(8, len(cases))) as pool:
            return list(pool.map(lambda pair: (pair, self.run_sampler(*pair)), cases))

    @unittest.skipIf(os.name == "nt", "POSIX shell sampler")
    def test_posix_required_process_survives_entire_sample(self):
        cases = [
            (platform, scenario)
            for platform in ("linux", "macos")
            for scenario in ("stable", "busy", "disappear", "restart", "counter-reset")
        ]
        for (platform, scenario), result in self.run_samplers(cases):
            with self.subTest(platform=platform, scenario=scenario):
                self.assertEqual(result.returncode == 0, scenario == "stable",
                                 result.stdout + result.stderr)
                if scenario in ("disappear", "restart", "counter-reset"):
                    self.assertIn("during idle sample", result.stderr)

    @unittest.skipIf(os.name == "nt", "POSIX shell sampler")
    def test_linux_counts_subsecond_proc_ticks_and_rejects_bad_counters(self):
        cases = [
            ("linux", scenario)
            for scenario in ("linux-low", "linux-near-bound", "linux-unreadable",
                             "linux-corrupt", "linux-invalid-ticks")
        ]
        for (_, scenario), result in self.run_samplers(cases):
            with self.subTest(scenario=scenario):
                self.assertEqual(result.returncode == 0, scenario == "linux-low",
                                 result.stdout + result.stderr)
                if scenario in ("linux-low", "linux-near-bound"):
                    summary = json.loads(result.stdout)["roles"]["app"]
                    self.assertAlmostEqual(summary["avg_cpu"], 0.2 if scenario == "linux-low" else 5.9)
                    self.assertEqual(summary["limit"], 5)
                else:
                    self.assertIn("CPU counter unavailable or malformed", result.stderr)

    @unittest.skipIf(os.name == "nt", "POSIX shell sampler")
    def test_ios_fallback_required_processes_survive_entire_sample(self):
        cases = [
            ("ios", scenario)
            for scenario in ("stable", "host-budget", "busy", "disappear", "restart", "counter-reset",
                             "provider-disappear", "provider-restart", "provider-counter-reset")
        ]
        for (_, scenario), result in self.run_samplers(cases):
            with self.subTest(scenario=scenario):
                self.assertEqual(result.returncode == 0, scenario in ("stable", "host-budget"),
                                 result.stdout + result.stderr)
                summary = json.loads(result.stdout)
                self.assertEqual(summary["platform"], "ios")
                self.assertEqual(summary["method"], "host-process-delta")
                self.assertEqual(summary["required_roles"], ["app", "provider"])
                if scenario in ("stable", "host-budget"):
                    self.assertEqual(summary["roles"]["app"]["limit"], 7)
                    self.assertEqual(summary["roles"]["provider"]["limit"], 3)
                elif scenario != "busy":
                    self.assertIn("during idle sample", result.stderr)

    @unittest.skipIf(os.name == "nt", "POSIX shell sampler")
    def test_android_raw_intervals_preserve_unweighted_budget_failure(self):
        result = self.run_sampler("android", "raw-intervals")
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        summary = json.loads(result.stdout)
        # Two short 12% intervals and two longer idle intervals still use
        # the established 6% interval mean, not the 4% duration-weighted mean.
        self.assertEqual(summary["roles"]["app"],
                         {"avg_cpu": 6, "peak_cpu": 12, "samples": 4, "limit": 5})
        self.assertIn("avg CPU 6.00% > 5.00%", result.stderr)
        sampling = summary["sampling"]
        self.assertEqual(sampling["clk_tck"], 250)
        self.assertEqual(sampling["pids"], [101, 202])
        self.assertEqual(len(sampling["intervals"]), 4)
        expected = [
            (100, 105, 5, {"101": 1000, "202": 2000}, {"101": 1100, "202": 2050}, 12),
            (105, 115, 10, {"101": 1100, "202": 2050}, {"101": 1100, "202": 2050}, 0),
            (115, 120, 5, {"101": 1100, "202": 2050}, {"101": 1150, "202": 2150}, 12),
            (120, 130, 10, {"101": 1150, "202": 2150}, {"101": 1150, "202": 2150}, 0),
        ]
        for actual, (before, after, elapsed, ticks_before, ticks_after, cpu) in zip(
                sampling["intervals"], expected):
            self.assertEqual(actual, {
                "uptime_before_seconds": before, "uptime_after_seconds": after,
                "elapsed_seconds": elapsed, "ticks_before": ticks_before,
                "ticks_after": ticks_after, "cpu_percent": cpu,
            })

    @unittest.skipIf(os.name == "nt", "POSIX shell sampler")
    def test_android_required_process_survives_entire_sample(self):
        cases = [
            ("android", scenario)
            for scenario in ("stable", "busy", "disappear", "restart", "counter-reset",
                             "missing-uptime", "uptime-reset")
        ]
        for (_, scenario), result in self.run_samplers(cases):
            with self.subTest(scenario=scenario):
                self.assertEqual(result.returncode == 0, scenario == "stable",
                                 result.stdout + result.stderr)
                if scenario == "stable":
                    summary = json.loads(result.stdout)
                    self.assertEqual(summary["roles"]["app"]["limit"], 5)
                elif scenario != "busy":
                    self.assertIn("during idle sample", result.stderr)

    @unittest.skipUnless(POWERSHELL, "PowerShell is required for the Windows sampler")
    def test_windows_required_process_survives_entire_sample(self):
        for scenario in ("stable", "busy", "disappear", "restart", "missing-counter", "null-counter"):
            with self.subTest(scenario=scenario), tempfile.TemporaryDirectory() as directory:
                fixture = Path(directory) / "sample.ps1"
                fixture.write_text(textwrap.dedent("""\
                    param([string]$Gate, [string]$Scenario)
                    $script:Tick = 0
                    $script:Sample = 0
                    function Get-Date {
                        $script:Tick += 1
                        return [datetime]::new(2026, 1, 1).AddSeconds($script:Tick)
                    }
                    function Start-Sleep { param($Seconds) }
                    function Get-CimInstance {
                        param([string]$ClassName)
                        if ($ClassName -eq 'Win32_Process') { $script:Sample += 1 }
                        if ($Scenario -eq 'disappear' -and $script:Sample -ge 2) { return }
                        $processId = if ($Scenario -eq 'restart' -and $script:Sample -ge 2) { 102 } else { 101 }
                        if ($ClassName -eq 'Win32_Process') {
                            [pscustomobject]@{ ProcessId = $processId; Name = 'idrive.exe'; CommandLine = 'idrive.exe daemon' }
                        } elseif ($Scenario -ne 'missing-counter' -or $script:Sample -lt 2) {
                            $cpu = if ($Scenario -eq 'busy') { 50 } else { 0 }
                            if ($Scenario -eq 'null-counter' -and $script:Sample -ge 2) { $cpu = $null }
                            [pscustomobject]@{ IDProcess = $processId; PercentProcessorTime = $cpu }
                        }
                    }
                    $env:IRIS_DRIVE_IDLE_CPU_REQUIRED_ROLES = 'daemon'
                    $env:IRIS_DRIVE_IDLE_CPU_DAEMON_MAX = '10'
                    $env:IRIS_DRIVE_IDLE_CPU_COMMAND_MATCH = ''
                    & $Gate -WarmupSecs 0 -DurationSecs 3 -IntervalSecs 1
                    exit $LASTEXITCODE
                    """))
                result = subprocess.run(
                    [POWERSHELL, "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass",
                     "-File", str(fixture), str(SCRIPTS / "idle-cpu-gate-windows.ps1"), scenario],
                    capture_output=True, text=True, timeout=15,
                )
                self.assertEqual(result.returncode == 0, scenario == "stable",
                                 result.stdout + result.stderr)
                if scenario in ("disappear", "restart", "missing-counter", "null-counter"):
                    self.assertIn("during idle sample", result.stderr)

    @unittest.skipIf(os.name == "nt", "POSIX shell sampler")
    def test_posix_watch_files_catches_idle_state_file_churn(self):
        for mutate in (False, True):
            with self.subTest(mutate=mutate), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                watched = root / "config.toml"
                watched.write_text("schema_version = 1\n")
                wrapper = root / "python3"
                wrapper.write_text(f"#!{sys.executable}\n" + textwrap.dedent("""\
                    import os, sys, time
                    from pathlib import Path
                    clock = [0.0]
                    tick = [0]
                    time.monotonic = lambda: clock[0]
                    def sleep(seconds):
                        clock[0] += seconds
                        tick[0] += 1
                        if os.environ.get('IDLE_TEST_MUTATE') == '1' and tick[0] == 2:
                            target = Path(os.environ['IRIS_DRIVE_IDLE_CPU_WATCH_FILES'])
                            target.write_text(target.read_text() + '# churn\\n')
                    time.sleep = sleep
                    sys.argv = sys.argv[1:]
                    source = sys.argv[1] if sys.argv[0] == '-c' else sys.stdin.read()
                    exec(compile(source, '<idle-cpu-gate>', 'exec'))
                    """))
                process_reader = root / "ps"
                process_reader.write_text(f"#!{sys.executable}\n" + textwrap.dedent("""\
                    import sys
                    parent = '1 ' if 'ppid=' in sys.argv[-1] else ''
                    print(f'101 {parent}1.00 /fixture/idrive daemon')
                    """))
                wrapper.chmod(0o755)
                process_reader.chmod(0o755)
                environment = {k: v for k, v in os.environ.items() if not k.startswith("IRIS_DRIVE_IDLE_CPU_")}
                environment.update(
                    PATH=f"{root}{os.pathsep}{os.environ['PATH']}",
                    IDLE_TEST_MUTATE="1" if mutate else "0",
                    IRIS_DRIVE_IDLE_CPU_WARMUP_SECS="0",
                    IRIS_DRIVE_IDLE_CPU_DURATION_SECS="10",
                    IRIS_DRIVE_IDLE_CPU_INTERVAL_SECS="5",
                    IRIS_DRIVE_IDLE_CPU_REQUIRED_ROLES="daemon",
                    IRIS_DRIVE_IDLE_CPU_WATCH_FILES=str(watched),
                    IRIS_DRIVE_IDLE_CPU_MAX_STATE_WRITES="0",
                )
                result = subprocess.run(
                    ["bash", str(SCRIPTS / "idle-cpu-gate.sh"), "--platform", "macos"],
                    env=environment, capture_output=True, text=True, timeout=10,
                )
                self.assertEqual(result.returncode == 0, not mutate, result.stdout + result.stderr)
                summary = json.loads(result.stdout)
                self.assertEqual(summary["file_writes"][str(watched)], 1 if mutate else 0)
                if mutate:
                    self.assertIn("file_writes:", result.stderr)

    @unittest.skipUnless(POWERSHELL, "PowerShell is required for the Windows sampler")
    def test_windows_cumulative_cpu_delta_and_file_write_churn(self):
        for scenario in ("stable", "cumulative-burst", "file-churn"):
            with self.subTest(scenario=scenario), tempfile.TemporaryDirectory() as directory:
                watched = Path(directory) / "windows-cloud-local-state.json"
                watched.write_text("[]")
                fixture = Path(directory) / "sample.ps1"
                fixture.write_text(textwrap.dedent("""\
                    param([string]$Gate, [string]$Scenario, [string]$Watched)
                    $script:Tick = 0
                    $script:Sample = 0
                    function Get-Date {
                        $script:Tick += 1
                        return [datetime]::new(2026, 1, 1).AddSeconds($script:Tick * 5)
                    }
                    function Start-Sleep { param($Seconds) }
                    function Get-CimInstance {
                        param([string]$ClassName)
                        if ($ClassName -eq 'Win32_Process') {
                            $script:Sample += 1
                            if ($Scenario -eq 'file-churn' -and $script:Sample -eq 2) {
                                [IO.File]::WriteAllText($Watched, '[{"path":"a"}]')
                            }
                            $userTicks = if ($Scenario -eq 'cumulative-burst') { $script:Sample * 25000000 } else { 100000 }
                            [pscustomobject]@{
                                ProcessId = 101
                                Name = 'idrive.exe'
                                CommandLine = 'idrive.exe daemon'
                                KernelModeTime = 0
                                UserModeTime = $userTicks
                            }
                        } else {
                            # Instantaneous counter reads 0% so only cumulative delta catches the burst.
                            [pscustomobject]@{ IDProcess = 101; PercentProcessorTime = 0 }
                        }
                    }
                    $env:IRIS_DRIVE_IDLE_CPU_REQUIRED_ROLES = 'daemon'
                    $env:IRIS_DRIVE_IDLE_CPU_DAEMON_MAX = '10'
                    $env:IRIS_DRIVE_IDLE_CPU_COMMAND_MATCH = ''
                    $env:IRIS_DRIVE_IDLE_CPU_WATCH_FILES = $Watched
                    $env:IRIS_DRIVE_IDLE_CPU_MAX_STATE_WRITES = '0'
                    & $Gate -WarmupSecs 0 -DurationSecs 15 -IntervalSecs 5
                    exit $LASTEXITCODE
                    """))
                result = subprocess.run(
                    [POWERSHELL, "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass",
                     "-File", str(fixture), str(SCRIPTS / "idle-cpu-gate-windows.ps1"),
                     scenario, str(watched)],
                    capture_output=True, text=True, timeout=15,
                )
                self.assertEqual(result.returncode == 0, scenario == "stable",
                                 result.stdout + result.stderr)
                if scenario == "cumulative-burst":
                    self.assertIn("avg CPU", result.stderr)
                elif scenario == "file-churn":
                    self.assertIn("file_writes:", result.stderr)


if __name__ == "__main__":
    unittest.main()
