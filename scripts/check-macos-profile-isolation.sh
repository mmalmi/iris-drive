#!/bin/bash
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
if [[ $(uname -s) != Darwin ]]; then
  echo "macOS profile isolation requires the macOS SDK"
  exit 1
fi
INPUTS=(
  "$ROOT/macos/Shared/IrisDriveRuntimeSupport.swift"
  "$ROOT/macos/Shared/IrisDriveFileProviderProfile.swift"
  "$ROOT/macos/Shared/IrisDriveFinderShare.swift"
  "$ROOT/macos/FileProvider/FileProviderItem.swift"
  "$ROOT/macos/FileProvider/FileProviderEnumerator.swift"
  "$ROOT/macos/FileProvider/FileProviderExtension.swift"
  "$ROOT/macos/Sources/DriveHomeActions.swift"
  "$ROOT/macos/Sources/StartupLoadingPanelView.swift"
  "$ROOT/scripts/macos-profile-tests/HomePanels.swift"
  "$ROOT/scripts/macos-profile-tests/MigratedDrive.swift"
  "$ROOT/scripts/macos-profile-tests/main.swift"
)
CACHE_DIR="${CARGO_TARGET_DIR:-$ROOT/target}/swift-check-cache"
mkdir -p "$CACHE_DIR"
KEY=$({ xcrun swiftc --version 2>&1; shasum -a 256 "${INPUTS[@]}"; } | shasum -a 256 | awk '{print $1}')
BIN="$CACHE_DIR/profile-tests-$KEY"
if [[ ! -x "$BIN" ]]; then
  TMP="$BIN.$$"
  trap 'rm -f "$TMP"' EXIT
  xcrun swiftc -swift-version 5 "${INPUTS[@]}" -o "$TMP"
  mv -f "$TMP" "$BIN"
  trap - EXIT
  find "$CACHE_DIR" -maxdepth 1 -name 'profile-tests-*' ! -name "profile-tests-$KEY" -delete 2>/dev/null || true
fi
"$BIN" "$ROOT/macos/FileProvider/Info.plist" "$@"
