#!/usr/bin/env bash

set -Eeuo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
source "$ROOT/scripts/lib/parallel-gate.sh"

parallel_group_begin structure
parallel_group_start contracts python3 scripts/check-contracts.py
parallel_group_start source-size ./scripts/check-source-file-size.sh
parallel_group_start release-readiness ./scripts/check-release-readiness.sh
parallel_group_start admin-role ./scripts/check-admin-role-no-daemon-restart.sh
parallel_group_start ios-idle-gates ./scripts/check-ios-idle-work-gates.sh
parallel_group_start mobile-linking ./scripts/check-mobile-physical-linking-e2e.sh
parallel_group_start ios-kit ./scripts/check-ios-e2e-kit.sh
parallel_group_start desktop-kit ./scripts/check-desktop-gui-e2e-kit.sh
parallel_group_start blossom-fixture ./scripts/check-macos-smoke-blossom-fixture.sh
parallel_group_start nostr-fixture ./scripts/check-local-nostr-relay-fixture.sh
parallel_group_start dev-vm-update ./scripts/check-dev-vm-update-run.sh
if [[ "$(uname -s)" == "Darwin" ]]; then
  parallel_group_start macos-profile ./scripts/check-macos-profile-isolation.sh
  parallel_group_start apple-status ./scripts/check-apple-status.sh
  parallel_group_start macos-update-install ./scripts/test-macos-update-install.sh
fi
parallel_group_wait
