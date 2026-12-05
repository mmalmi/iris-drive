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
    ("Cargo.toml", 'nvpn-fips-core = { version = "=0.4.129" }'),
    ("Cargo.toml", 'nvpn-fips-endpoint = { version = "=0.4.129" }'),
    ("Cargo.toml", 'nvpn-fips-tcp = { version = "=0.2.7" }'),
    ("Cargo.toml", 'nvpn-fips-tcp-endpoint = { version = "=0.2.63" }'),
    ("Cargo.toml", 'hashtree-core = "=0.3.6"'),
    ("Cargo.toml", 'hashtree-config = "=0.2.86"'),
    ("Cargo.toml", 'hashtree-embedded = "=0.4.12"'),
    ("Cargo.toml", 'hashtree-fips-transport = { version = "=0.5.7", features = ["webrtc-endpoint"] }'),
    ("Cargo.toml", 'hashtree-lmdb = "=0.3.9"'),
    ("Cargo.toml", 'hashtree-network = "=0.4.4"'),
    ("Cargo.toml", 'hashtree-nostr = "=0.4.8"'),
    ("Cargo.toml", 'nostr-identity = "=0.6.0"'),
    ("Cargo.toml", 'nostr-pubsub-fips = "=0.7.0"'),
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
    ("hashtree-resolver", "0.3.5", "eb6fb4d83b0bc90e6aabbdf9103ac5eb89abe85dc83ef5113480c671dd46d98b"),
    ("nvpn-fips-core", "0.4.129", "43717ba924236fa156ad36ac53d8423ff4451baa03d1810a59b391638199fc28"),
    ("nvpn-fips-endpoint", "0.4.129", "8cce43a33a7bb462660cc4573e7a487005f609ee81996763cf0c952c7401a821"),
    ("nvpn-fips-tcp", "0.2.7", "653a04169fbdbe996d8a0980da0a2ea4ef7d0685f3b4a90569acf5efca41b2f6"),
    ("nvpn-fips-tcp-endpoint", "0.2.63", "cee278b927bf8e173fc45d4dca8722cbcb787322e6e101ba732b87b4ded9d13c"),
    ("git-remote-htree", "0.4.12", "2d5131f90450b33aba15593e758eb0c0d6abf2d558ed3fad1f8fd37679d863a3"),
    ("hashtree-blossom", "0.3.6", "d14f6ee52b0d82b6eda21d547a6b63f1cd7bb2e6cfcc9fd6690869e788109278"),
    ("hashtree-buckets", "0.1.3", "58e8963f7083a1783f6107c05787e654c1d6764c068eedbd676f8a4162f7904d"),
    ("hashtree-cli", "0.5.18", "8cf129b6cb87cbebd9c91b8987638887581b1dafdd851deda74081b4879e59c7"),
    ("hashtree-updater", "0.3.7", "260ba81d5ee7eb9f47881f7c4876c4b8452a227149d2ccc8ce124788b671248a"),
    ("hashtree-config", "0.2.86", "98823c171947f0729e54af2c08d7bdb39cf95e123186ba54e181aad5c59abdf2"),
    ("hashtree-core", "0.3.6", "dd6ef1d5475c7632b980da21377de466ec1ad9663b28685de4ed9120ee2f6730"),
    ("hashtree-embedded", "0.4.12", "d32b2a7b5e19ea7882df6d2dc8ebc1dee1281df7eebdcc8e45c1331972421620"),
    ("hashtree-fips-transport", "0.5.7", "15879bcda109145c3bbada95f91e72ea08c1a6458c8dc389de806b0b40738097"),
    ("hashtree-fs", "0.3.9", "5419318d2fb2d1ead68c4163186b6cd1b6e49caf17709929b2465499826be134"),
    ("hashtree-fuse", "0.3.4", "6c10296c8f5f8db54040da9c9b9484f3ad1c814aec3e6dda8f34f4fad175d6a5"),
    ("hashtree-lmdb", "0.3.9", "bfb39e775e51f028b79f537457518889459ef12dbeb5f681c7a244dfc8469f83"),
    ("hashtree-network", "0.4.4", "2b2a85bc70e061e2885b6e20ac5ba203de48b6d88a0567af1b22da14340a0ae6"),
    ("hashtree-nostr", "0.4.8", "f87b2c565ad422b4616d87d844eb17b6fd2f8a632e701ad9e9e3b7b90b1b040e"),
    ("hashtree-nostr-pubsub", "0.4.8", "99e020e575b0d5f75698011c466486ca74527554ff6cf84c9ebfa2c84a651745"),
    ("nostr-identity", "0.6.0", "c15c2feb8886d6fe7df33dbcf429f835c752cc139d30463741fa0fdd345add6f"),
    ("nostr-pubsub", "0.1.26", "2005c8d1bab241997d8638e21bfb3511e8e34640fd05d0766181d030b84f9a45"),
    ("nostr-pubsub-fips", "0.7.0", "3905e65017f38904f698f408a60d48678510aa16928901acb56e6ac385b8353a"),
    ("nostr-pubsub-reconcile", "0.1.5", "1d6192f6f32954400cdbb998907cbb651a0d81730cb1486ba396c6b5fe994c46"),
    ("nostr-pubsub-social-graph", "0.3.5", "b302e20cef0f603be60b0b45059882036c0dd50a26bfceae5697209f028af2b9"),
    ("hashtree-nostr-social-graph-heed", "0.2.1-hashtree.4", "f6d7425e5c9628df42438bf2b6ffa89088196154f0662afd95ac5c11b873b65a"),
    ("nostr-social-graph", "0.2.5", "ee3e7350ed6ccd5c0442cf1a8d97a5cbcbd659c1739cd1690473ae1bdaeddb1d"),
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
