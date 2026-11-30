#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ALLOWLIST="${SOURCE_FILE_SIZE_ALLOWLIST:-$ROOT/scripts/source-file-size-allowlist.txt}"

exec python3 - "$ROOT" "$ALLOWLIST" <<'PY'
import os
from pathlib import Path
import subprocess
import sys

root = Path(sys.argv[1])
allowlist_path = Path(sys.argv[2])
default_limit = int(os.environ.get("SOURCE_FILE_LINE_LIMIT", "1000"))

ext_env = {
    ".rs": ("RUST_FILE_LINE_LIMIT",),
    ".swift": ("SWIFT_FILE_LINE_LIMIT",),
    ".kt": ("KOTLIN_FILE_LINE_LIMIT",),
    ".kts": ("KOTLIN_FILE_LINE_LIMIT",),
    ".java": ("JAVA_FILE_LINE_LIMIT", "KOTLIN_FILE_LINE_LIMIT"),
    ".cs": ("CS_FILE_LINE_LIMIT",),
    ".sh": ("SHELL_FILE_LINE_LIMIT",),
    ".js": ("JS_FILE_LINE_LIMIT",),
    ".mjs": ("JS_FILE_LINE_LIMIT",),
    ".ts": ("JS_FILE_LINE_LIMIT",),
    ".tsx": ("JS_FILE_LINE_LIMIT",),
    ".ps1": ("POWERSHELL_FILE_LINE_LIMIT",),
    ".xaml": ("XML_FILE_LINE_LIMIT",),
    ".xml": ("XML_FILE_LINE_LIMIT",),
    ".yml": ("CONFIG_FILE_LINE_LIMIT",),
    ".yaml": ("CONFIG_FILE_LINE_LIMIT",),
    ".toml": ("CONFIG_FILE_LINE_LIMIT",),
    ".gradle": ("CONFIG_FILE_LINE_LIMIT",),
}


def line_limit_for(rel: str) -> int:
    suffix = Path(rel).suffix
    for key in ext_env.get(suffix, ()):
        if key in os.environ and os.environ[key]:
            return int(os.environ[key])
    return default_limit


failed = False
allowlist: dict[str, int] = {}
seen: set[str] = set()

if allowlist_path.is_file():
    for raw in allowlist_path.read_text(encoding="utf-8").splitlines():
        stripped = raw.strip()
        if not stripped or stripped.startswith("#"):
            continue
        parts = stripped.split(None, 2)
        if len(parts) < 2 or not parts[1].isdigit():
            print(
                f"{allowlist_path}: invalid allowlist entry: {parts[0]} {parts[1] if len(parts) > 1 else ''}",
                file=sys.stderr,
            )
            failed = True
            continue
        allowlist[parts[0]] = int(parts[1])

patterns = [f"*{ext}" for ext in ext_env]
tracked = subprocess.check_output(
    ["git", "-C", str(root), "ls-files", "-z", "--", *patterns]
).split(b"\0")

for raw_path in tracked:
    if not raw_path:
        continue
    rel = raw_path.decode("utf-8")
    full = root / rel
    if not full.is_file():
        continue
    base_limit = line_limit_for(rel)
    if rel in allowlist:
        limit = allowlist[rel]
        seen.add(rel)
    else:
        limit = base_limit
    # Match `wc -l` semantics: count newline bytes.
    lines = full.read_bytes().count(b"\n")
    if lines > limit:
        if limit != base_limit:
            print(
                f"{rel} has {lines} lines; allowlisted limit is {limit} (default {base_limit})",
                file=sys.stderr,
            )
        else:
            print(f"{rel} has {lines} lines; limit is {limit}", file=sys.stderr)
        failed = True

for rel in allowlist:
    if rel not in seen:
        print(
            f"{allowlist_path}: stale allowlist entry for missing or untracked file: {rel}",
            file=sys.stderr,
        )
        failed = True

if failed:
    print(
        f"\nSource file size guard failed. Split large files, or add a narrow, explained entry to {allowlist_path}.",
        file=sys.stderr,
    )
    raise SystemExit(1)
PY
