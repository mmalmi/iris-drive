#!/usr/bin/env python3
"""Parse `cargo test --no-run --message-format=json*` into runnable test binaries.

Outputs tab-separated lines: `<label>\t<manifest_dir>\t<executable>\t<threads>`
where `<threads>` is `1` for serial suites and empty for parallel suites.
"""

import json
from pathlib import Path
import sys

MODES = {"fast", "release-gate", "release-gate-prechecked"}
RELEASE_GATE_CLI_TESTS = {"cli_e2e", "daemon_sync_matrix", "link_input_e2e"}
PRECHECKED_CLI_TESTS = {"cli_e2e", "daemon_sync_matrix"}
BOUNDED_TESTS = {"daemon_sync_matrix": "5"}


def select(mode: str, manifest_dir: str, kind: str, name: str) -> bool:
    is_cli = Path(manifest_dir).name == "iris-drive-cli"
    if mode == "fast":
        return not (is_cli and kind == "test" and name != "link_input_e2e")
    if mode == "release-gate-prechecked":
        return is_cli and kind == "test" and name in PRECHECKED_CLI_TESTS
    # release-gate: all non-CLI workspace tests + CLI unit tests + selected CLI e2e
    return not (is_cli and kind == "test" and name not in RELEASE_GATE_CLI_TESTS)


def main() -> int:
    if len(sys.argv) != 3 or sys.argv[1] not in MODES:
        raise SystemExit(f"usage: {sys.argv[0]} <{'|'.join(sorted(MODES))}> <cargo-json-log>")
    mode, log_path = sys.argv[1], Path(sys.argv[2])
    seen: set[str] = set()
    for raw in log_path.read_text(encoding="utf-8", errors="replace").splitlines():
        if not raw.startswith("{"):
            continue
        try:
            msg = json.loads(raw)
        except json.JSONDecodeError:
            continue
        if msg.get("reason") != "compiler-artifact" or not (msg.get("profile") or {}).get("test"):
            continue
        exe = msg.get("executable")
        if not exe or exe in seen:
            continue
        seen.add(exe)
        target = msg.get("target") or {}
        name = target.get("name") or "test"
        kind = (target.get("kind") or ["test"])[0]
        manifest_path = msg.get("manifest_path") or ""
        manifest_dir = str(Path(manifest_path).parent) if manifest_path else ""
        if not select(mode, manifest_dir, kind, name):
            continue
        threads = BOUNDED_TESTS.get(name, "") if kind == "test" else ""
        print(f"{name}-{kind}\t{manifest_dir}\t{exe}\t{threads}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
