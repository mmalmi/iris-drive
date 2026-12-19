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
LINK_FLAGS=()
RUNTIME_INPUTS=()
if [[ $# -gt 0 ]]; then
  FRAMEWORKS="$(cd "$(dirname "$1")/../Frameworks" && pwd)"
  RUNTIME_INPUTS+=("$FRAMEWORKS/libiris_drive_macos_core.dylib")
  INPUTS+=(
    "$ROOT/apple/IrisDrivePerson.swift"
    "$ROOT/macos/FileProvider/FileProviderNativeBridge.swift"
    "$ROOT/macos/Sources/IrisDriveDesktopCore.swift"
    "$ROOT/macos/Sources/IrisDriveUpdateCheck.swift"
  )
  LINK_FLAGS+=(-D PACKAGED_DRIVE_RUNTIME -L "$FRAMEWORKS" -liris_drive_macos_core -Xlinker -rpath -Xlinker "$FRAMEWORKS")
fi
CACHE_DIR="${CARGO_TARGET_DIR:-$ROOT/target}/swift-check-cache"
mkdir -p "$CACHE_DIR"
KEY=$({ xcrun swiftc --version 2>&1; shasum -a 256 "${INPUTS[@]}" ${RUNTIME_INPUTS[@]+"${RUNTIME_INPUTS[@]}"}; } | shasum -a 256 | awk '{print $1}')
BIN="$CACHE_DIR/profile-tests-$KEY"
if [[ ! -x "$BIN" ]]; then
  TMP="$BIN.$$"
  trap 'rm -f "$TMP"' EXIT
  xcrun swiftc -swift-version 5 "${INPUTS[@]}" ${LINK_FLAGS[@]+"${LINK_FLAGS[@]}"} -o "$TMP"
  mv -f "$TMP" "$BIN"
  trap - EXIT
  find "$CACHE_DIR" -maxdepth 1 -name 'profile-tests-*' ! -name "profile-tests-$KEY" -delete 2>/dev/null || true
fi
if [[ $# -gt 0 ]]; then
  # The synthetic old service must never change this user's launchd state.
  /usr/bin/sandbox-exec -p '(version 1)(allow default)(deny process-exec (literal "/bin/launchctl"))(deny network-outbound (remote ip "*:*"))' \
    "$BIN" "$ROOT/macos/FileProvider/Info.plist" "$@"
else
  "$BIN" "$ROOT/macos/FileProvider/Info.plist"
fi
