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
    ("justfile", "release-gate *args:"),
    ("justfile", "verify-fast:"),
    ("justfile", "verify-full:"),
    ("justfile", "verify-health:"),
    ("justfile", "node scripts/local-release.mjs --build"),
    ("justfile", "release-publish:"),
    ("justfile", "release-final:"),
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
    ("Cargo.toml", 'nvpn-fips-core = { version = "=0.4.125" }'),
    ("Cargo.toml", 'nvpn-fips-endpoint = { version = "=0.4.125" }'),
    ("Cargo.toml", 'nvpn-fips-tcp = { version = "=0.2.6" }'),
    ("Cargo.toml", 'nvpn-fips-tcp-endpoint = { version = "=0.2.59" }'),
    ("Cargo.toml", 'hashtree-core = "=0.3.3"'),
    ("Cargo.toml", 'hashtree-config = "=0.2.84"'),
    ("Cargo.toml", 'hashtree-embedded = "=0.4.3"'),
    ("Cargo.toml", 'hashtree-fips-transport = { version = "=0.5.0", features = ["webrtc-endpoint"] }'),
    ("Cargo.toml", 'hashtree-lmdb = "=0.3.0"'),
    ("Cargo.toml", 'hashtree-network = "=0.3.0"'),
    ("Cargo.toml", 'hashtree-nostr = "=0.4.0"'),
    ("Cargo.toml", 'nostr-identity = "=0.3.1"'),
    ("Cargo.toml", 'nostr-pubsub-fips = "=0.6.8"'),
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
    ("hashtree-resolver", "0.3.2", "7ef2b8710663b66e00b7bf01b516ede42ae831e71880fb7b792139c62d2e1c09"),
    ("nvpn-fips-core", "0.4.125", "4139abf9f2073f0370b28119586ea937f633b2967ff1ef35581f0d1fe40f60df"),
    ("nvpn-fips-endpoint", "0.4.125", "ee70b8ec52cd910cee8ec3e84889fe53e24a107c4d34e09c534bc9c266f36fa5"),
    ("nvpn-fips-tcp", "0.2.6", "299df22559c4af63e7d276fcb90cf000f2f1cd5546c213f17d8860154c1383d7"),
    ("nvpn-fips-tcp-endpoint", "0.2.59", "422c57265927c070395277defd4b791d7091efd55de725b88856a94f5369d07d"),
    ("git-remote-htree", "0.4.2", "fee9332a3366c8a61709d12973c79451721d0372706abf8e37b2a6da39808f7e"),
    ("hashtree-blossom", "0.3.1", "6dbe2b28cc92de35a774ebefada96fa89a78af1b3be014e96437bfa7731ada41"),
    ("hashtree-cli", "0.4.10", "0ba81b1574a958d32313ddeaa48203b1eabb3ac50b6edac85441158d295ceaa0"),
    ("hashtree-updater", "0.3.0", "d74b436997bd5c98adeeef4d03177a9403f24eeb55c76ea0f3cb42a3a7c62e52"),
    ("hashtree-config", "0.2.84", "a7301300fbdc75ad3ae87a48a0bfbbea0cdf8e7304cc7b8ad2fb2883e40dd43c"),
    ("hashtree-core", "0.3.3", "d3abbd14874d7c585969112f7c9ca838e0a56e6c79dab7ba659fce64fbf1a74f"),
    ("hashtree-embedded", "0.4.3", "04a90527837fff2b010c3800a8429c348cd435b829598f46799ec49193f4481a"),
    ("hashtree-fips-transport", "0.5.0", "fe8ec8fd82d673c7f0e6c692cabdbf89839cdcba9c5600ec9077e8f1e799d824"),
    ("hashtree-lmdb", "0.3.0", "e175d64320b99ec4df162d2db593d18b25528a5362456dee0aac0e704c49c5e5"),
    ("hashtree-network", "0.3.0", "e5e282964a08e2ee6851006a91823740672fa5f103d5de652532ee03186381c5"),
    ("hashtree-nostr", "0.4.0", "381059616e65a3154eeac615a811ef18d854400958f78dfb8e11024f65800501"),
    ("hashtree-nostr-pubsub", "0.4.0", "114ab31557c3e5466969fcfa9d7f0a294fbd7069bc501274f47860ff763b6b5b"),
    ("nostr-pubsub", "0.1.24", "aaf0527b041e92a7c1c5a404e07457cd917e85644dae2f1ca43b9f5c2ea498f5"),
    ("nostr-pubsub-fips", "0.6.8", "b18f9e50b9fd71fd6a05f19f47cc5d17d93856432e5d2fe1e7876dea5cc40e7d"),
    ("nostr-pubsub-reconcile", "0.1.4", "63865303e25e95741c1ccaf51873124bfb2ebe74660a8d4c9c7df15b02d2f18a"),
    ("nostr-pubsub-social-graph", "0.3.2", "d5f30fb3320c0c24c66763a2aafa06b79f300611003e733f5268fbe5c5c00539"),
    ("hashtree-nostr-social-graph-heed", "0.2.1-hashtree.1", "f48e56163b5a87fadafb206194e37edd5c75c1a66f138225c9a36e6a6b2780e0"),
    ("nostr-social-graph", "0.2.5", "ee3e7350ed6ccd5c0442cf1a8d97a5cbcbd659c1739cd1690473ae1bdaeddb1d"),
    ("nostr-social-memory", "0.2.1", "4b28fbf489df058c877fba6d660d041883683d40272b5dbb8cf56679f1c105a1"),
    ("nostr-pubsub-relay", "0.1.15", "fe53648d219d8fc5e3f8c2606d3dced398c383521127aeeaa9f3b345d2d3a9a9"),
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
