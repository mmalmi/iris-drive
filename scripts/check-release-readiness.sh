#!/usr/bin/env bash

set -Eeuo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

# Kept as a standalone shell function because scripts/check-release-readiness.test.mjs
# exercises it directly against synthetic Cargo.lock fixtures.
require_registry_package() {
  local path="$1" package="$2" version="$3" checksum="$4" block
  if [[ "$(grep -Fxc -- "name = \"$package\"" "$ROOT/$path")" != 1 ]]; then
    echo "expected one registry $package family in $path" >&2
    exit 1
  fi
  block="$(awk -v package="$package" \
    '/^\[\[package\]\]$/ { capture = 0 } $0 == "name = \"" package "\"" { capture = 1 } capture' \
    "$ROOT/$path")"
  for needle in \
    "version = \"$version\"" \
    'source = "registry+https://github.com/rust-lang/crates.io-index"' \
    "checksum = \"$checksum\""
  do
    if ! grep -Fxq -- "$needle" <<<"$block"; then
      echo "missing registry $package $version provenance in $path" >&2
      exit 1
    fi
  done
}

python3 - "$ROOT" <<'PY'
import os
from pathlib import Path
import sys

root = Path(sys.argv[1])
cache: dict[str, str] = {}


def read_text(rel: str) -> str:
    if rel not in cache:
        path = root / rel
        if not path.is_file():
            raise SystemExit(f"missing release readiness file: {rel}")
        cache[rel] = path.read_text(encoding="utf-8")
    return cache[rel]


def require_file(rel: str) -> None:
    if not (root / rel).is_file():
        raise SystemExit(f"missing release readiness file: {rel}")


def require_executable(rel: str) -> None:
    require_file(rel)
    if not os.access(root / rel, os.X_OK):
        raise SystemExit(f"release readiness file is not executable: {rel}")


def require_contains(rel: str, needle: str) -> None:
    if needle not in read_text(rel):
        raise SystemExit(f"missing '{needle}' in {rel}")


def require_absent(rel: str, needle: str) -> None:
    if needle in read_text(rel):
        raise SystemExit(f"unexpected '{needle}' in {rel}")


for rel in (
    "scripts/release-gate.sh",
    "scripts/lib/cargo-test-bins.py",
    "scripts/lib/parallel-gate.sh",
    "scripts/test_release_workflows.py",
    "scripts/verify.sh",
    "scripts/verify_full_native.sh",
    "scripts/native_lab.py",
    "scripts/native_state_reset.sh",
    "scripts/idle-cpu-gate.sh",
    "scripts/macos-release-smoke.sh",
    "scripts/macos-vm-git-sync.sh",
    "scripts/macos-vm-smoke.sh",
    "scripts/macos-vm-idle-cpu.sh",
    "scripts/macos-idle-cpu-smoke.sh",
    "scripts/macos-vm-android-manual-link-e2e.sh",
    "scripts/macos-android-manual-link-remote.sh",
    "scripts/macos-profiles",
    "scripts/ios-build",
    "scripts/release-build-number.mjs",
    "scripts/verify-linux-deb-license.mjs",
    "scripts/ios-profiles",
    "scripts/testflight-internal",
    "scripts/testflight-public",
    "scripts/release-hosted-stage.mjs",
    "scripts/select-hosted-release-products.py",
    "scripts/release-ios-hosted.mjs",
    "scripts/release-gate-env.mjs",
    "scripts/macos-vm-release-smoke.sh",
    "scripts/release-tools.mjs",
    "scripts/zapstore-readback.mjs",
):
    require_executable(rel)

for rel in (
    "scripts/lib/cross-vm-parallel-setup.sh",
    "scripts/reset_windows_cloudfiles.ps1",
    "scripts/remove_fileprovider_domain.swift",
    "scripts/idle-cpu-gate-windows.ps1",
    "scripts/windows-idle-cpu-smoke.ps1",
    "scripts/check-idle-work-gates.sh",
    "scripts/release-build-hygiene.mjs",
    "scripts/release-build-hygiene.test.mjs",
    "scripts/release-zip.mjs",
    "scripts/local-release-android-license.test.mjs",
    "scripts/local-release-assets.test.mjs",
    "scripts/local-release-platform-license.test.mjs",
    "scripts/macos-entitlements.mjs",
    "scripts/release-android-signing.mjs",
    "scripts/lib/macos-vm-host.sh",
    "scripts/release-tools.lock.json",
    "scripts/fixtures/zapstore-readback-events.json",
    ".env.release.example",
    "release-policy.json",
    "haps.toml",
    ".env.zapstore.example",
    "zapstore.yaml",
    "LICENSE",
    *(
        f"scripts/local-release-{name}.test.mjs"
        for name in (
            "tools",
            "hosted-stage",
            "android-signing",
            "ios-hosted",
            "gate-env",
            "macos-vm-smoke",
            "zapstore-readback",
            "route",
        )
    ),
):
    require_file(rel)

CONTAINS = [
    ("haps.toml", "# https://haps.hashtree.cc"),
    ("Justfile", "release-gate *args:"),
    ("Justfile", "verify-fast:"),
    ("Justfile", "verify-full:"),
    ("Justfile", "verify-health:"),
    ("Justfile", "node scripts/local-release.mjs --build"),
    ("Justfile", "release-publish:"),
    ("Justfile", "release-final:"),
    ("scripts/verify.sh", "cargo clippy --locked --workspace --all-targets --keep-going -- -D warnings"),
    ("scripts/native_lab.py", "infrastructure_unavailable"),
    ("scripts/local-release.mjs", "--build"),
    ("scripts/local-release.mjs", "--skip-zapstore"),
    ("scripts/local-release.mjs", "publishZapstore"),
    ("scripts/local-release.mjs", "scripts', 'ios-build'"),
    ("scripts/local-release-lib.mjs", "BUILD_NUMBER_EPOCH"),
    ("scripts/local-release.mjs", "IRIS_DRIVE_IOS_TESTFLIGHT_CHANNELS"),
    ("scripts/local-release.mjs", "IRIS_DRIVE_IOS_MARKETING_VERSION"),
    ("scripts/local-release.mjs", "App Store Connect API key file"),
    ("scripts/local-release.mjs", "loadReleaseEnv("),
    ("scripts/release-env.mjs", ".env.zapstore.local"),
    ("scripts/local-release.mjs", "requireCompleteAppRelease"),
    ("scripts/local-release-lib.mjs", "validateCanonicalReleaseAssetSet"),
    ("scripts/local-release.mjs", "validateFinalReleaseBuildInputs"),
    ("scripts/local-release.mjs", "validateFinalPublishInputs"),
    ("scripts/local-release.mjs", "readProjectReleasePolicy"),
    ("scripts/local-release.mjs", "assertZipEntriesEqualFiles"),
    ("scripts/local-release.mjs", "verify-linux-deb-license.mjs"),
    ("release-policy.json", '"signing": "unsigned"'),
    ("scripts/local-release.mjs", "Missing Zapstore signing key"),
    ("scripts/local-release.mjs", "notarytool"),
    ("scripts/local-release.mjs", "stapler"),
    ("scripts/local-release.mjs", "macosReleaseSmokeCommand"),
    ("scripts/macos-release-smoke-host.mjs", "macos-release-smoke.sh"),
    ("scripts/macos-release-smoke-host.mjs", "macos-vm-release-smoke.sh"),
    ("scripts/release-hosted-stage.mjs", "verifyProductReceipt"),
    ("scripts/release-hosted-stage.mjs", "stageHostedProduct"),
    ("scripts/local-release.mjs", "releaseToolsEnv"),
    ("scripts/macos-release-smoke.sh", "verify_file_provider_contract"),
    ("scripts/macos-release-smoke.sh", "verify_embedded_license"),
    ("scripts/macos-release-smoke.sh", r"com\.apple\.security\.application-groups.0"),
    ("scripts/macos-release-smoke.sh", "REGISTERED_APP_PATHS"),
    ("scripts/macos-release-smoke.sh", '"$LSREGISTER" -u "$app"'),
    ("scripts/local-release.mjs", "IRIS_DRIVE_RELEASE_RESOLVER_REFRESH_BASE_URLS"),
    ("scripts/local-release.mjs", "api/resolve"),
    ("scripts/local-release.mjs", "IRIS_DRIVE_MACOS_KEEP_PROVISIONED_ENTITLEMENTS"),
    ("scripts/local-release.mjs", "join(distDir, 'macos', 'provisioning.env')"),
    ("scripts/local-release.mjs", "MARKETING_VERSION="),
    ("scripts/local-release.mjs", "-PirisDriveVersionName="),
    ("android/app/build.gradle.kts", "irisDriveVersionName"),
    ("android/app/build.gradle.kts", "ANDROID_KEYSTORE_PATH"),
    ("scripts/ios-build", "ios-testflight-public"),
    ("scripts/ios-build", "scripts/ios-profiles"),
    ("scripts/ios-build", 'node "$ROOT/scripts/release-build-number.mjs" "$1"'),
    ("scripts/ios-build", "testflight-internal"),
    ("scripts/ios-build", "verify_ios_export_license"),
    ("scripts/ios-build", 'FILE_PROVIDER_BUNDLE_ID="${IRIS_DRIVE_IOS_FILE_PROVIDER_BUNDLE_ID:-$BUNDLE_ID.FileProvider}"'),
    ("scripts/ios-build", "IRIS_DRIVE_IOS_APP_GROUP_IDENTIFIER"),
    ("scripts/ios-build", "IRIS_DRIVE_IOS_SIGNING_STYLE"),
    ("scripts/ios-build", "-authenticationKeyPath"),
    ("scripts/ios-build", "testFlightInternalTestingOnly"),
    ("scripts/ios-build", "iTMSTransporter"),
    ("scripts/testflight-internal", "testflight-app-store-connect.mjs"),
    ("scripts/testflight-public", "testflight-app-store-connect.mjs"),
    ("scripts/testflight-app-store-connect.mjs", "betaAppReviewSubmissions"),
    ("scripts/local-release-lib.mjs", "validateReleaseAssetSet"),
    ("scripts/local-release-lib.mjs", "plannedReleaseAssetNames"),
    ("scripts/release-gate.sh", "just structure"),
    ("scripts/release-gate.sh", "cargo test --locked --workspace --no-run"),
    ("scripts/lib/cargo-test-bins.py", "daemon_sync_matrix"),
    ("scripts/release-gate.sh", "cargo build --locked --workspace --release"),
    ("scripts/release-gate.sh", "IRIS_DRIVE_RELEASE_GATE_FULL"),
    ("scripts/release-gate.sh", "IRIS_DRIVE_RELEASE_GATE_FAST_PRECHECKED"),
    ("scripts/release-gate.sh", "IRIS_DRIVE_RELEASE_GATE_IDLE_CPU"),
    ("scripts/release-gate.sh", "just smoke-macos"),
    ("scripts/release-gate.sh", "scripts/macos-vm-smoke.sh"),
    ("scripts/release-gate.sh", "scripts/macos-vm-idle-cpu.sh"),
    ("scripts/release-gate.sh", "IRIS_DRIVE_MACOS_SSH_HOST"),
    ("scripts/release-gate.sh", "macos_vm_gate_enabled"),
    ("scripts/release-gate.sh", "IRIS_DRIVE_RELEASE_GATE_MACOS_VM"),
    ("scripts/release-gate.sh", "scripts/local-release*.test.mjs"),
    ("scripts/release-gate.sh", "scripts/release-build-hygiene.test.mjs"),
    ("scripts/release-gate.sh", "run_macos_idle_cpu_gate"),
    ("scripts/release-gate.sh", "terminate_booted_ios_simulator_instances"),
    ("scripts/release-gate.sh", "IRIS_DRIVE_IOS_FILE_PROVIDER_BUNDLE_ID"),
    ("scripts/release-gate.sh", "just ios-smoke --no-build"),
    ("scripts/release-gate.sh", "just ios-gui-smoke"),
    ("scripts/release-gate.sh", "idle-cpu-gate.sh --platform ios"),
    ("scripts/release-gate.sh", "just android-gui-smoke"),
    ("scripts/release-gate.sh", "idle-cpu-gate.sh --platform android"),
    ("scripts/release-gate.sh", "just e2e-5devices"),
    ("Cargo.toml", 'nvpn-fips-core = { version = "=0.4.134" }'),
    ("Cargo.toml", 'nvpn-fips-endpoint = { version = "=0.4.134" }'),
    ("Cargo.toml", 'nvpn-fips-tcp = { version = "=0.2.7" }'),
    ("Cargo.toml", 'nvpn-fips-tcp-endpoint = { version = "=0.2.68" }'),
    ("Cargo.toml", 'hashtree-core = "=0.3.10"'),
    ("Cargo.toml", 'hashtree-config = "=0.2.89"'),
    ("Cargo.toml", 'hashtree-embedded = "=0.4.25"'),
    ("Cargo.toml", 'hashtree-fips-transport = { version = "=0.5.14", features = ["webrtc-endpoint"] }'),
    ("Cargo.toml", 'hashtree-index = "=0.3.12"'),
    ("Cargo.toml", 'hashtree-lmdb = "=0.3.12"'),
    ("Cargo.toml", 'hashtree-merge = "=0.2.83"'),
    ("Cargo.toml", 'hashtree-network = "=0.4.9"'),
    ("Cargo.toml", 'hashtree-nostr = "=0.4.11"'),
    ("Cargo.toml", 'nostr-identity = "=0.6.0"'),
    ("Cargo.toml", 'nostr-pubsub-fips = "=0.7.5"'),
    ("crates/iris-drive-core/src/fips_bootstrap.rs", '"wss://fips1.iris.to/fips"'),
    ("crates/iris-drive-core/src/fips_bootstrap.rs", '"wss://fips2.iris.to/fips"'),
    ("crates/iris-drive-core/Cargo.toml", "nvpn-fips-core.workspace = true"),
    ("linux/Cargo.toml", 'license = "MIT"'),
    ("linux/Cargo.toml", 'authors = ["Iris Drive contributors"]'),
    ("linux/Cargo.toml", 'repository = "htree://self/iris-drive"'),
    ("linux/Cargo.toml", 'copyright = "2026 Iris Drive contributors"'),
    ("linux/Cargo.toml", 'license-file = ["../LICENSE", "0"]'),
    ("LICENSE", "Permission is hereby granted, free of charge"),
    ("LICENSE", 'THE SOFTWARE IS PROVIDED "AS IS"'),
    ("scripts/docker-cli-e2e.sh", '-v "$ROOT:/work/iris-drive:ro"'),
    ("scripts/macos-idle-cpu-smoke.sh", "macos-dev-app.sh"),
    ("scripts/macos-idle-cpu-smoke.sh", "macOS idle CPU gate"),
    ("scripts/macos-idle-cpu-smoke.sh", 'idle-cpu-gate.sh" --platform macos'),
    ("scripts/idle-cpu-gate.sh", "IRIS_DRIVE_IDLE_CPU_REQUIRED_ROLES"),
    ("scripts/idle-cpu-gate.sh", "IRIS_DRIVE_IDLE_CPU_COMMAND_MATCH"),
    ("scripts/idle-cpu-gate.sh", "cleanup_ios_idle_cpu"),
    ("scripts/idle-cpu-gate.sh", "simctl terminate"),
    ("scripts/idle-cpu-gate.sh", "/Iris Drive.app/Contents/PlugIns/IrisDriveFileProvider.appex/Contents/MacOS/IrisDriveFileProvider"),
    ("scripts/idle-cpu-gate.sh", "idle-cpu-gate-windows.ps1"),
    ("scripts/idle-cpu-gate-windows.ps1", "IRIS_DRIVE_IDLE_CPU_REQUIRED_ROLES"),
    ("scripts/idle-cpu-gate-windows.ps1", "IRIS_DRIVE_IDLE_CPU_COMMAND_MATCH"),
    ("scripts/idle-cpu-gate-windows.ps1", "IRIS_DRIVE_IDLE_CPU_WATCH_FILES"),
    ("scripts/windows-idle-cpu-smoke.ps1", "WINDOWS_IDLE_CPU_SMOKE_OK"),
    ("scripts/check-idle-work-gates.sh", "ALL_PLATFORM_IDLE_WORK_GATES_OK"),
    ("scripts/cross-vm-five-platform-e2e.sh", "IRIS_DRIVE_E2E_UBUNTU_HOST"),
    ("scripts/cross-vm-five-platform-e2e.sh", "IRIS_DRIVE_E2E_WINDOWS_HOST"),
    ("scripts/cross-vm-five-platform-e2e.sh", "IRIS_DRIVE_E2E_MACOS_HOST"),
    ("scripts/cross-vm-five-platform-e2e.sh", "IRIS_DRIVE_E2E_IOS_HOST"),
    ("scripts/cross-vm-five-platform-e2e.sh", "IRIS_DRIVE_E2E_ANDROID_HOST"),
    ("scripts/cross-vm-five-platform-e2e.sh", "scripts/ios-device-iris-apps-smoke.sh"),
    ("scripts/cross-vm-five-platform-e2e.sh", 'desktop-gui-smoke.sh" linux'),
    ("scripts/cross-vm-five-platform-e2e.sh", 'desktop-gui-smoke.sh" windows'),
    ("scripts/cross-vm-five-platform-e2e.sh", "scripts/ios-gui-linking-smoke.sh"),
    ("scripts/cross-vm-five-platform-e2e.sh", "scripts/android-gui-linking-smoke.sh"),
    ("scripts/cross-vm-five-platform-e2e.sh", "scripts/mobile-android-smoke.sh --no-build"),
    ("scripts/cross-vm-five-platform-e2e.sh", "scripts/macos-vm-android-manual-link-e2e.sh"),
    ("scripts/cross-vm-five-platform-e2e.sh", "IRIS_DRIVE_MOBILE_REUSE_ANDROID_ARTIFACTS=1"),
    ("scripts/cross-vm-e2e.sh", "IRIS_DRIVE_E2E_IDLE_CPU_GATE"),
    ("scripts/cross-vm-e2e.sh", 'SETUP_REMOTE_TIMEOUT_SECS="${IRIS_DRIVE_E2E_SETUP_REMOTE_TIMEOUT_SECS:-300}"'),
    ("scripts/cross-vm-e2e.sh", "idle daemon CPU gate"),
    ("scripts/cross-vm-e2e.sh", "idle-cpu-gate-windows.ps1"),
    ("scripts/cross-vm-e2e.sh", "IRIS_DRIVE_IDLE_CPU_REQUIRED_ROLES = 'daemon'"),
    ("scripts/cross-vm-e2e.sh", 'IRIS_DRIVE_IDLE_CPU_COMMAND_MATCH = $(ps_quote "$config")'),
    ("scripts/cross-vm-e2e.sh", r'bash \"\$sampler\" --platform auto'),
    ("scripts/cross-vm-e2e.sh", "${IRIS_DRIVE_IDLE_CPU_WARMUP_SECS:-180}"),
    ("scripts/cross-vm-e2e.sh", "https://drive.iris.to/approve-device/"),
    ("zapstore.yaml", "release_source: dist/zapstore-current-android-arm64.apk"),
    ("scripts/windows-publish.ps1", "[switch]$Installer"),
    ("scripts/windows-installer.iss", "OutputBaseFilename"),
    ("ios/project.yml", "PRODUCT_BUNDLE_IDENTIFIER: $(IRIS_DRIVE_IOS_BUNDLE_ID)"),
    ("ios/project.yml", "PRODUCT_BUNDLE_IDENTIFIER: $(IRIS_DRIVE_IOS_FILE_PROVIDER_BUNDLE_ID)"),
    ("ios/project.yml", "PRODUCT_BUNDLE_IDENTIFIER: $(IRIS_DRIVE_IOS_SHARE_EXTENSION_BUNDLE_ID)"),
    ("scripts/macos-profiles", "IRIS_DRIVE_PROFILES_PLATFORM=macos"),
    ("scripts/ios-profiles", "to.iris.drive.macos"),
    ("scripts/ios-profiles", "to.iris.drive.macos.FileProvider"),
    ("scripts/ios-profiles", "MAC_APP_DIRECT"),
    ("scripts/macos-entitlements.mjs", "com.apple.developer.associated-domains"),
    (".env.zapstore.example", "SIGN_WITH="),
    (".gitignore", ".env.zapstore.local"),
]

ABSENT = [
    ("scripts/local-release.mjs", "IRIS_DRIVE_WINDOWS_SIGNTOOL"),
    ("scripts/local-release.mjs", "IRIS_DRIVE_ALLOW_UNSIGNED_WINDOWS"),
    ("scripts/local-release.mjs", "commandExists('htree')"),
    ("Cargo.toml", "[patch.crates-io]"),
    ("Cargo.toml", "git = "),
    ("Cargo.toml", 'path = "crates/hashtree-fips-transport"'),
    ("Cargo.toml", 'path = "../nostr-social-graph'),
    ("linux/Cargo.toml", "[patch.crates-io]"),
    ("scripts/docker-cli-e2e.sh", "Missing required sibling checkout"),
    ("scripts/release-gate.sh", "just macos-build"),
    ("scripts/release-gate.sh", "just android-build"),
    ("scripts/windows-publish.ps1", "RequireSigning"),
    ("scripts/windows-publish.ps1", "signtool"),
]

for rel, needle in CONTAINS:
    require_contains(rel, needle)
for rel, needle in ABSENT:
    require_absent(rel, needle)

PINNED_PACKAGES = [
    ("negentropy", "0.5.3", "fd6f12461d14b5768028d39fab3cdfbcefb0bc7f09e95f413a00b6fdedcc9c2d"),
    ("hashtree-resolver", "0.3.8", "3d6ad1b33de1edba1af9a05e7f4e1a150fd24c71f5c7571725c0aebdb10957ab"),
    ("nvpn-fips-core", "0.4.134", "151d1408487f7f6c5863ea1e40e9afc4329c248beaf4d9ae4de5ee1290e2e421"),
    ("nvpn-fips-endpoint", "0.4.134", "befee410fe9569efd78a5d2959c9848e667eda161893cc7bc50455242ad8c944"),
    ("nvpn-fips-tcp", "0.2.7", "653a04169fbdbe996d8a0980da0a2ea4ef7d0685f3b4a90569acf5efca41b2f6"),
    ("nvpn-fips-tcp-endpoint", "0.2.68", "38f77ffd4d8412978c919d21adede5417ef5e7fce7bda3eed24776e2eb49a110"),
    ("git-remote-htree", "0.4.23", "5cfcf6a077584bc8c422c6f501276111f9c9954fe1c7a3ab4bb82f95d8fdcf00"),
    ("hashtree-blossom", "0.3.10", "c332ec2f8b8926d32c11aee06b97dbf5bcf2f5a06ddf4bf63858cb56c292cb7d"),
    ("hashtree-buckets", "0.1.5", "3e0b7c71be9195e2c49e475dad21c7ddad14d84c0b88a28a580d37255adb58ba"),
    ("hashtree-cli", "0.5.32", "471cdb773bf6975fb37fef9b32b23beacb2a1701f139f7543f217797dc8c8c68"),
    ("hashtree-updater", "0.3.15", "f483e132747a83fc48d1c6cf42cad9399f231af8f6c9da8e020593e131fa7092"),
    ("hashtree-config", "0.2.89", "cadf26341c5e15849debbc62ee4062b088908efc7efe8f85a04e759db88ec00a"),
    ("hashtree-core", "0.3.10", "cb26393abe175a36650322a48bb4d4d9a02299a6e341559b1573cbd05c8e879a"),
    ("hashtree-embedded", "0.4.25", "bf146e27b150ccbac70145ccef3d6d512deac79b3e555799fb0092aa8484b3b0"),
    ("hashtree-fips-transport", "0.5.14", "127ced1d0886a58578f1cbc1f362201ed43558341a84fbba6f8f5ed4b0c1ba22"),
    ("hashtree-fs", "0.3.13", "0f2316d9f1de2bda65ed5233be41dc31c1e4c49859a22d69dd9d18d3684b3c09"),
    ("hashtree-fuse", "0.3.6", "be19ca2e3a5ae35ccffd039ed26fcc980b105d46d5759f7a46b7b2cadc113c71"),
    ("hashtree-index", "0.3.12", "2ba7c8e2d01f0f613526102e625f99a7602f60ed62211d89b1105d014b0b82a9"),
    ("hashtree-lmdb", "0.3.12", "0a85ca624537dee62ba9e685a808d1f6c0dce4ed563cecf16590e7cf8724ec84"),
    ("hashtree-merge", "0.2.83", "e052a06fc203f30e0ae6c3c8d883df4d6792433b21a6557d22c70a157769a2e1"),
    ("hashtree-network", "0.4.9", "71b799f77a06305b2893ce00e3db41856c7c365bccf0692740f8fa4a460a89c4"),
    ("hashtree-nostr", "0.4.11", "958e63d30fe28718224024910e492585a48fde52c42480301522733c39c8a9f6"),
    ("hashtree-nostr-pubsub", "0.4.11", "45b02d8b6593c0a9d5574dd870ade3c181eb3c10c53996308a95e703ab4e61f1"),
    ("nostr-identity", "0.6.0", "c15c2feb8886d6fe7df33dbcf429f835c752cc139d30463741fa0fdd345add6f"),
    ("nostr-pubsub", "0.1.26", "2005c8d1bab241997d8638e21bfb3511e8e34640fd05d0766181d030b84f9a45"),
    ("nostr-pubsub-fips", "0.7.5", "dfce3e8d06c2ebcc53a1fb4c5f5d604e8dd3dbe93f4765592e6d02ded771a688"),
    ("nostr-pubsub-reconcile", "0.1.5", "1d6192f6f32954400cdbb998907cbb651a0d81730cb1486ba396c6b5fe994c46"),
    ("nostr-pubsub-social-graph", "0.3.5", "b302e20cef0f603be60b0b45059882036c0dd50a26bfceae5697209f028af2b9"),
    ("hashtree-nostr-social-graph-heed", "0.2.1-hashtree.5", "aecd951c827460842025ec56ad166623932af49b03949853d1bf19e225ef2efc"),
    ("nostr-social-graph", "0.2.6", "d636d95b564261965db7a577021b84808110bc6a9fdacfdbd476ae21aff546e5"),
    ("nostr-pubsub-relay", "0.1.17", "1a7d1861087b47de48ab94c8d3574335998ba41f1e726d3f295a6ca3c1411824"),
]

REGISTRY_SOURCE = 'source = "registry+https://github.com/rust-lang/crates.io-index"'
for lock_rel in ("Cargo.lock", "linux/Cargo.lock"):
    blocks: dict[str, list[set[str]]] = {}
    for section in read_text(lock_rel).split("\n[[package]]\n")[1:]:
        lines = set(section.splitlines())
        for line in lines:
            if line.startswith('name = "') and line.endswith('"'):
                blocks.setdefault(line[8:-1], []).append(lines)
                break
    for pkg, version, checksum in PINNED_PACKAGES:
        matches = blocks.get(pkg, [])
        if len(matches) != 1:
            raise SystemExit(f"expected one registry {pkg} family in {lock_rel}")
        entry = matches[0]
        for expected in (f'version = "{version}"', REGISTRY_SOURCE, f'checksum = "{checksum}"'):
            if expected not in entry:
                raise SystemExit(f"missing registry {pkg} {version} provenance in {lock_rel}")

print("RELEASE_READINESS_OK")
PY
