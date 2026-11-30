#!/bin/bash
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
inputs=(
  "$root/ios/Sources/IrisDriveDeviceModel.swift"
  "$root/macos/Sources/IrisDriveUpdateCheck.swift"
  "$root/scripts/apple-status-tests/main.swift"
)
cache_dir="${CARGO_TARGET_DIR:-$root/target}/swift-check-cache"
mkdir -p "$cache_dir"
key=$({ xcrun swiftc --version 2>&1; shasum -a 256 "${inputs[@]}"; } | shasum -a 256 | awk '{print $1}')
bin="$cache_dir/status-tests-$key"
if [[ ! -x "$bin" ]]; then
  tmp="$bin.$$"
  trap 'rm -f "$tmp"' EXIT
  xcrun swiftc -swift-version 5 "${inputs[@]}" -o "$tmp"
  mv -f "$tmp" "$bin"
  trap - EXIT
  find "$cache_dir" -maxdepth 1 -name 'status-tests-*' ! -name "status-tests-$key" -delete 2>/dev/null || true
fi
"$bin"
