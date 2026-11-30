#!/usr/bin/env bash

set -Eeuo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
source "$ROOT/scripts/lib/parallel-gate.sh"

# Avoid the retired machine-wide target even when a long-lived shell still
# exports it. An explicit non-legacy target remains supported.
if [[ "${CARGO_TARGET_DIR:-}" == "$HOME/.cache/cargo-target" ]]; then
  unset CARGO_TARGET_DIR
fi
if command -v sccache >/dev/null 2>&1; then
  export SCCACHE_BASEDIRS="${SCCACHE_BASEDIRS:-$ROOT}"
fi

usage() {
  cat <<'EOF'
usage: scripts/verify.sh fast|full|health

fast   Per-change Rust/core/contract checks. No simulator, phone, VM, or GUI.
full   Fast checks plus the reserved five-platform GUI/physical-device matrix.
health Preflight the configured full-matrix resources without running tests.

Full verification requires IRIS_DRIVE_E2E_UBUNTU_HOST,
IRIS_DRIVE_E2E_WINDOWS_HOST, IRIS_DRIVE_E2E_MACOS_HOST,
IRIS_DRIVE_E2E_IOS_HOST, and IRIS_DRIVE_E2E_ANDROID_HOST. Use "local" for
mobile resources attached to this Mac. Set IRIS_NATIVE_LAB_RESET=1 only with
dedicated lab simulators/devices; destructive resets are otherwise disabled.
EOF
}

run_compiled_test_bin() {
  local manifest_dir="$1"
  local executable="$2"
  local threads="${RUST_TEST_THREADS:-}"
  if [[ -z "$threads" ]]; then
    local cpus
    cpus="$(sysctl -n hw.ncpu 2>/dev/null || nproc 2>/dev/null || echo 4)"
    threads=$(( cpus / 3 ))
    (( threads >= 2 )) || threads=2
  fi
  (cd "$manifest_dir" && CARGO_MANIFEST_DIR="$manifest_dir" RUST_TEST_THREADS="$threads" "$executable")
}

run_rust_fast() {
  local json_log
  json_log="$(mktemp -t iris-drive-verify-rust.XXXXXX)"
  trap 'rm -f "$json_log"' RETURN
  # Build the workspace once under one unified feature graph so cdylib/staticlib
  # outputs like iris-drive-app-core do not thrash Cargo fingerprints across runs.
  cargo test --locked --workspace --no-run --message-format=json-render-diagnostics >"$json_log"

  local entries=()
  local line
  while IFS= read -r line; do
    [[ -n "$line" ]] && entries+=("$line")
  done < <(python3 - "$json_log" <<'PY'
import json
from pathlib import Path
import sys

seen = set()
for raw in Path(sys.argv[1]).read_text(encoding="utf-8", errors="replace").splitlines():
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
    # Fast tier runs idrive unit tests and link_input_e2e; slower CLI/daemon
    # integration suites run in the release gate and CI journeys step.
    if kind == "test" and Path(manifest_dir).name == "iris-drive-cli" and name != "link_input_e2e":
        continue
    print(f"{name}-{kind}\t{manifest_dir}\t{exe}")
PY
  )
  rm -f "$json_log"
  trap - RETURN

  parallel_group_begin verify-fast-rust
  parallel_group_start clippy cargo clippy --locked --workspace --all-targets --keep-going -- -D warnings
  local entry label rest manifest_dir exe
  for entry in "${entries[@]:-}"; do
    [[ -n "$entry" ]] || continue
    label="${entry%%$'\t'*}"
    rest="${entry#*$'\t'}"
    manifest_dir="${rest%%$'\t'*}"
    exe="${rest#*$'\t'}"
    parallel_group_start "test-$label" run_compiled_test_bin "$manifest_dir" "$exe"
  done
  parallel_group_wait
}

run_fast() {
  parallel_group_begin verify-fast
  parallel_group_start native-lab-tests python3 scripts/test_native_lab.py
  parallel_group_start release-workflow-tests python3 scripts/test_release_workflows.py
  parallel_group_start ios-locking-tests python3 scripts/test_ios_lmdb_locking.py
  parallel_group_start ios-distribution-tests python3 scripts/test_ios_distribution_entitlements.py
  parallel_group_start fmt cargo fmt --all --check
  parallel_group_start structure just structure
  parallel_group_start local-release-tests node --test \
    scripts/local-release*.test.mjs scripts/release-build-hygiene.test.mjs
  parallel_group_start rust-checks run_rust_fast
  parallel_group_wait
  export IRIS_DRIVE_RELEASE_GATE_FAST_PRECHECKED=1
}

required_lab_env=(
  IRIS_DRIVE_E2E_UBUNTU_HOST
  IRIS_DRIVE_E2E_WINDOWS_HOST
  IRIS_DRIVE_E2E_MACOS_HOST
  IRIS_DRIVE_E2E_IOS_HOST
  IRIS_DRIVE_E2E_ANDROID_HOST
)

build_health_args() {
  HEALTH_ARGS=(--health command:ssh --health command:python3)
  ALLOCATION_ARGS=()
  local variable value
  for variable in "${required_lab_env[@]}"; do
    HEALTH_ARGS+=(--health "env:${variable}")
    value="${!variable:-}"
    if [[ -n "$value" && "$value" != "local" ]]; then
      HEALTH_ARGS+=(--health "ssh:${value}")
    fi
  done
  if [[ "${IRIS_DRIVE_E2E_IOS_HOST:-}" == "local" ]]; then
    HEALTH_ARGS+=(
      --health "ios-simulator:${IRIS_DRIVE_LAB_IOS_SIMULATOR:-auto}"
      --health "ios-device:${IRIS_DRIVE_LAB_IOS_DEVICE:-auto}"
    )
    ALLOCATION_ARGS+=(
      --allocation-env ios-simulator=IRIS_DRIVE_LAB_ALLOCATED_IOS_SIMULATOR
      --allocation-env ios-device=IRIS_DRIVE_LAB_ALLOCATED_IOS_DEVICE
    )
  elif [[ -n "${IRIS_DRIVE_E2E_IOS_HOST:-}" ]]; then
    HEALTH_ARGS+=(
      --health env:IRIS_DRIVE_LAB_IOS_SIMULATOR
      --health env:IRIS_DRIVE_LAB_IOS_DEVICE
    )
  fi
  if [[ "${IRIS_DRIVE_E2E_ANDROID_HOST:-}" == "local" ]]; then
    HEALTH_ARGS+=(--health "android:${IRIS_DRIVE_LAB_ANDROID_SERIAL:-auto}")
    ALLOCATION_ARGS+=(--allocation-env android=IRIS_DRIVE_LAB_ALLOCATED_ANDROID)
  elif [[ -n "${IRIS_DRIVE_E2E_ANDROID_HOST:-}" ]]; then
    HEALTH_ARGS+=(--health env:IRIS_DRIVE_LAB_ANDROID_SERIAL)
  fi
  if [[ "$(uname -s)" == "Darwin" ]]; then
    HEALTH_ARGS+=(--health local:macos)
  fi
}

run_managed_full() {
  build_health_args
  result="${IRIS_DRIVE_VERIFY_RESULT:-$ROOT/artifacts/verification/full-native-result.json}"
  python3 scripts/native_lab.py run \
    --resource "iris-drive-five-platform-native-matrix" \
    --result "$result" \
    "${HEALTH_ARGS[@]}" \
    "${ALLOCATION_ARGS[@]}" \
    -- scripts/verify_full_native.sh
}

case "${1:-}" in
  fast)
    run_fast
    ;;
  full)
    if [[ "${IRIS_VERIFY_SKIP_FAST:-0}" != "1" ]]; then
      run_fast
    fi
    run_managed_full
    ;;
  health)
    build_health_args
    python3 scripts/native_lab.py health "${HEALTH_ARGS[@]}"
    ;;
  *)
    usage >&2
    exit 2
    ;;
esac
