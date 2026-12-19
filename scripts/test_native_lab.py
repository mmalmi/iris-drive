#!/usr/bin/env python3

import hashlib
import json
import os
import platform
import socket
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from typing import Optional
from unittest import mock


ROOT = Path(__file__).resolve().parent
LAB = ROOT / "native_lab.py"
sys.path.insert(0, str(ROOT))
import native_lab  # noqa: E402


class NativeLabTests(unittest.TestCase):
    def test_mobile_builds_resolve_their_own_sdk_instead_of_the_python_host_sdk(self):
        simulator = [{"spec": "ios-simulator:test", "available": True, "allocation": "test"}]
        for host in ("/SDKs/MacOSX.sdk", "/SDKs/MacOSX27.2.sdk"):
            with self.subTest(host=host), mock.patch.dict(os.environ, SDKROOT=host):
                self.assertNotIn("SDKROOT", native_lab.allocation_environment(simulator, []))
                self.assertEqual(native_lab.allocation_environment([], [])["SDKROOT"], host)
                self.assertEqual(os.environ["SDKROOT"], host)
        target = "/SDKs/iPhoneSimulator27.3.sdk"
        with mock.patch.dict(os.environ, SDKROOT=target):
            self.assertEqual(native_lab.allocation_environment(simulator, [])["SDKROOT"], target)

    def run_lab(self, *args: str) -> subprocess.CompletedProcess:
        environment = os.environ.copy()
        environment["IRIS_NATIVE_LAB_STATE_DIR"] = self.state_dir
        return subprocess.run(
            [sys.executable, str(LAB), *args],
            check=False,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            env=environment,
        )

    def setUp(self) -> None:
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.state_dir = str(Path(self.temp.name) / "state")

    def test_health_distinguishes_available_and_missing_commands(self) -> None:
        available = self.run_lab("health", "--health", f"command:{Path(sys.executable).name}")
        self.assertEqual(available.returncode, 0, available.stderr)
        self.assertEqual(json.loads(available.stdout)["status"], "available")

        missing = self.run_lab("health", "--health", "command:definitely-not-a-real-tool")
        self.assertEqual(missing.returncode, 75)
        self.assertEqual(json.loads(missing.stdout)["status"], "infrastructure_unavailable")

    def test_run_classifies_product_and_infrastructure_failures(self) -> None:
        product = self.run_lab(
            "run",
            "--resource",
            "test-device",
            "--",
            sys.executable,
            "-c",
            "raise SystemExit(7)",
        )
        self.assertEqual(product.returncode, 7)
        self.assertEqual(json.loads(product.stdout)["status"], "product_failure")

        infra = self.run_lab(
            "run",
            "--resource",
            "test-device",
            "--",
            sys.executable,
            "-c",
            "raise SystemExit(75)",
        )
        self.assertEqual(infra.returncode, 75)
        self.assertEqual(json.loads(infra.stdout)["status"], "infrastructure_unavailable")

    def test_run_writes_machine_readable_result(self) -> None:
        result = Path(self.temp.name) / "result.json"
        completed = self.run_lab(
            "run",
            "--resource",
            "test-device",
            "--result",
            str(result),
            "--",
            sys.executable,
            "-c",
            "raise SystemExit(0)",
        )
        self.assertEqual(completed.returncode, 0, completed.stderr)
        self.assertEqual(json.loads(result.read_text(encoding="utf-8"))["status"], "passed")

    def test_run_exports_the_selected_health_allocation(self) -> None:
        variable = "IRIS_NATIVE_LAB_TEST_DEVICE"
        previous = os.environ.get(variable)
        os.environ[variable] = "known-device"
        self.addCleanup(
            lambda: os.environ.pop(variable, None)
            if previous is None
            else os.environ.__setitem__(variable, previous)
        )
        completed = self.run_lab(
            "run",
            "--resource",
            "allocation-export",
            "--health",
            f"env:{variable}",
            "--allocation-env",
            "env=ALLOCATED_DEVICE",
            "--",
            sys.executable,
            "-c",
            "import os; raise SystemExit(0 if os.environ.get('ALLOCATED_DEVICE') == 'known-device' else 9)",
        )
        self.assertEqual(completed.returncode, 0, completed.stderr)
        self.assertEqual(json.loads(completed.stdout)["status"], "passed")

    def test_run_rejects_a_busy_named_host_allocation(self) -> None:
        system = platform.system().lower()
        label = {"darwin": "macos", "windows": "windows", "linux": "linux"}[system]
        resource = f"host:local:{socket.gethostname()}"
        digest = hashlib.sha256(resource.encode("utf-8")).hexdigest()[:12]
        readable = "".join(character if character.isalnum() else "-" for character in resource)[:40]
        lock = Path(self.state_dir) / "locks" / f"{readable}-{digest}"
        lock.mkdir(parents=True)
        (lock / "owner.json").write_text(
            json.dumps({"resource": resource, "pid": os.getpid(), "host": socket.gethostname()}),
            encoding="utf-8",
        )
        completed = self.run_lab(
            "run",
            "--resource",
            "unrelated-matrix",
            "--health",
            f"local:{label}",
            "--",
            sys.executable,
            "-c",
            "raise SystemExit(0)",
        )
        report = json.loads(completed.stdout)
        self.assertEqual(completed.returncode, 75)
        self.assertEqual(report["category"], "resource_busy")
        self.assertEqual(report["busy_resource"], resource)

    def ios_health(
        self,
        *,
        pairing: str = "paired",
        tunnel: str = "connected",
        online: bool = True,
        malformed: bool = False,
        xctrace_output: Optional[str] = None,
    ) -> dict:
        device = {
            "identifier": "core-device-id",
            "deviceProperties": {"name": "Test iPhone"},
            "hardwareProperties": {"productType": "iPhone99,1"},
            "connectionProperties": {
                "pairingState": pairing,
                "tunnelState": tunnel,
            },
        }
        devicectl = "not-json" if malformed else json.dumps({"result": {"devices": [device]}})
        xctrace = (
            "== Devices ==\nTest iPhone (26.5) (hardware-id)\n\n== Devices Offline ==\n"
            if online
            else "== Devices ==\n\n== Devices Offline ==\nTest iPhone (26.5) (hardware-id)\n"
        )
        if xctrace_output is not None:
            xctrace = xctrace_output

        def probe(command: list[str], timeout: int = 15) -> tuple[bool, str]:
            del timeout
            if "xctrace" in command:
                return True, xctrace
            self.fail(f"unexpected probe: {command}")

        with (
            mock.patch.object(native_lab.platform, "system", return_value="Darwin"),
            mock.patch.object(native_lab.shutil, "which", return_value="/usr/bin/xcrun"),
            mock.patch.object(
                native_lab, "run_json_output_probe", return_value=(True, devicectl)
            ),
            mock.patch.object(native_lab, "run_probe", side_effect=probe),
        ):
            return native_lab.check_health("ios-device:auto")

    def test_ios_device_health_accepts_paired_online_connected_or_available(self) -> None:
        for tunnel in ("connected", "available"):
            with self.subTest(tunnel=tunnel):
                health = self.ios_health(tunnel=tunnel)
                self.assertTrue(health["available"])
                self.assertEqual(health["allocation"], "core-device-id")

    def test_ios_device_health_rejects_offline_unpaired_or_unknown_tunnel(self) -> None:
        cases = (
            {"online": False},
            {"pairing": "unpaired"},
            {"tunnel": "unavailable"},
            {"tunnel": "unknown"},
        )
        for case in cases:
            with self.subTest(case=case):
                self.assertFalse(self.ios_health(**case)["available"])

    def test_ios_device_health_accepts_output_without_offline_devices(self) -> None:
        health = self.ios_health(xctrace_output=(
            "== Devices ==\nTest iPhone (26.5) (hardware-id)\n\n"
            "== Simulators ==\nOther iPhone Simulator\n"
        ))
        self.assertTrue(health["available"])
        self.assertEqual(health["allocation"], "core-device-id")

    def test_ios_device_health_does_not_treat_simulator_as_online_phone(self) -> None:
        health = self.ios_health(xctrace_output=(
            "== Devices ==\nTest Mac\n\n"
            "== Simulators ==\nTest iPhone (26.5) (simulator-id)\n"
        ))
        self.assertFalse(health["available"])

    def test_ios_device_health_rejects_malformed_json(self) -> None:
        health = self.ios_health(malformed=True)
        self.assertFalse(health["available"])
        self.assertIn("json", health["detail"].lower())


if __name__ == "__main__":
    unittest.main()
