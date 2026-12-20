# Experiments

Performance and integration experiments log. Omit identifying information
(pubkeys, secrets, IPs, private hostnames, exact repo names, raw hashes)
unless the user explicitly asks otherwise.

## 2026-12-20 Live app update discovery

On macOS, load the debug app library in a fresh process for each trial, use
an empty profile and report 0.1.62 as installed. Time the first verified
0.1.63 app archive from the public network. Keep the process idle for another
30 seconds, sampling process CPU time, peak RSS and the change in received
plus sent bytes with nettop. Run the single check, two live watches and the
single check again. Repeat the watches after tuning. No trial installed files.

| Standalone client | First result (s) | Idle CPU | Peak RSS (MiB) | Idle traffic (KiB) |
| --- | --- | --- | --- | --- |
| Single check | 10.60, 10.63 | 0%, 0% | 64, 64 | Sockets closed |
| Live with full discovery | 2.31, 3.17 | 1.72%, 1.50% | 64, 65 | 367, 232 |
| Live with one active seed and no extra local discovery | 7.55, 3.39 | 0.26%, 0.38% | 60, 60 | 82, 132 |

Each profile saved one 541-byte announcement. No duplicate result reached
the callback. Keeping both default dialers with one active connection and
skipping duplicate local discovery reduced the standalone listener's idle
cost. The live listener still uses bandwidth after the first result.
The app reuses an existing in-process client when present. Explicit discovery
settings and custom networks retain their routes. Network load varied, so
these short runs measure the tradeoff and do not predict daily traffic.

## 2026-12-20 Idle CPU and cold launch on the 0.1.63 candidate

The Android release check kept the app running after device approval and file
sync. Two measurements of the same process, each with a 90-second warmup and
12 intervals over about 65 seconds, exceeded the 5% average CPU limit. The
first averaged 8.56% and peaked at 10.99%. The repeat averaged 8.17% and
peaked at 10.62%. Both used the same profile and network settings.

A separate 22-second user-mode sample attributed 145 of 154 samples to Tokio
workers. Peer counters showed traffic on two WebSocket connections and one
local UDP connection. The sample excludes kernel time and does not identify
which task or connection accounts for the excess. Keep normal peer discovery
and sync active when comparing a fix.

The Mac daemon averaged 11.44% in the full run and 7.50% when measured again
without the concurrent simulator tests. Its limit was 10%. Both runs used
the populated 48-file fixture and recorded zero configuration writes.

On a physical iPhone, two cold Iris Apps launches missed the 30-second test
deadline after navigation finished. With extra time for diagnosis, the page
rendered in 36.05 seconds including the test's 10-second settling period.
The cached lookup succeeded, but forced resolution exceeded its eight-second
timeout. The longer run does not qualify as a pass.

A same-device repeat before the mobile changes averaged 7.43% CPU and
peaked at 11.11%. In a separate user-mode profile, Tokio and FIPS accounted
for 18.6% and 16.8% of samples. The symbolized build had a byte-identical
text section. With both seed dialers retained and one active default mobile
WebSocket connection, the next gate averaged 6.79%. Keeping the sync queues
on a single runtime worker brought the following run to 5.16%. The network
and peer traffic varied between runs, so these differences are observations,
not isolated estimates of the effect of each change.

Compiling the FIPS packet path at optimization level 3 gave a 5.43% average
and increased the Android library to 47,950,160 bytes. We dropped that change.
With the original optimization profile and one default Tokio worker for the
Android embedded host, the average was still 5.16%. Running the exchange on
its existing dedicated thread brought the same approval and provider sync
flow to 4.57% average CPU with a 6.01% peak. The library used 45,937,720 bytes.
The local gateway and device sync were running.

The iPhone now links the optimized Rust library for Release checks. The
launcher also has a verified public read source on the default network.
Two sequential relay filters and the peer index lookup share the interactive
refresh budget. The physical phone rendered the launcher in 15.14 and 16.61
seconds including the original settling period. The first run logged a
worker panic despite successful page checks. After explicitly shutting down
the sync endpoint and making the probe reject worker panics, the device
passed in 18.77 seconds. The final dedicated-thread build passed in 18.73
seconds. All six HTTP checks returned 200, including both
forced and cached resolution. The overall 30-second limit was unchanged.

## 2026-12-09 All-platform idle resource optimization and populated-drive perf gates

Following the Windows Cloud Files fix, an all-platform idle audit found continuous background CPU, disk, and subprocess churn across the shared desktop daemon and every native desktop/mobile shell:

1. **Shared desktop daemon (`crates/iris-drive-cli`, `crates/iris-drive-app-core`)**: `idrive` rewrote `daemon-status.json` via atomic temp-file rename roughly once per second (2 s heartbeat + 2 s FIPS probe that also printed ~12 KiB JSON to stdout), re-read and hashed `config.toml` and `profile-roster-events.json` five times per second across `app_key_link_timer` and `spawn_app_key_link_roster_sender`, and rebuilt relay/share subscriptions every second even when unchanged. Raised the heartbeat interval from 2 s to 8 s with a 6 s freshness skip (`daemon_heartbeat_write_due`), added `DesktopFipsStatusWriteCache` (60 s stable write floor stripping volatile counters/timestamps), added a 2 s settled-mtime fast path in `config_file_fingerprint_with_cached` (CLI and `app-core`), deduplicated `spawn_pending_device_approval_ack_replay`, and gated subscription rebuilds on `AppKeyLinkSubscriptionStamp`.
2. **macOS shell (`macos/Sources/`)**: LaunchAgent / external-daemon mode spawned a full `idrive status` child process on every `daemon-status.json` write (~1/s) plus a 5 s timer, unconditionally re-ran `idrive provider list` + `NSFileProviderManager.signalEnumerator` every 60 s even when `changeKey` did not change, re-applied unchanged SwiftUI payloads, logged routine daemon JSON via `NSLog`, and polled `FolderMirrors` every 15 s when empty. Added an in-process `externalDaemonStatusDigest` + single-flight guard with a 60 s safety timer, deduplicated native/status payloads and `prepareFileProviderRuntime`, removed unconditional 60 s FileProvider re-signaling, stopped `FolderMirrors` timer when empty, and silenced routine JSON `NSLog` noise.
3. **Windows shell (`windows/`)**: Ignored heartbeat-only `daemon-status.json` writes on the watcher thread (`IsNoOpDaemonStatusWrite`), deferred WPF `ListBox` rebuilds while hidden in the system tray (`deferredRenderWhileHidden`), and skipped unchanged `RenderStatus` passes (`lastRenderedStatusKey`).
4. **Linux shell (`linux/src/`)**: Removed both permanent 150 ms GTK polling timers (`ui.rs` and `tray.rs`) in favor of event-driven `glib::MainContext::default().invoke(...)` plus an on-demand 250 ms timer only while an update is actively busy; replaced `/bin/kill -0` forks with `/proc/<pid>` stat checks; added periodic stamp + unchanged `NativeAppState` skipping and skipped UI refreshes while closed to tray.
5. **Android shell (`android/`)**: Switched `NativeSyncSession.runBackgroundSyncOnce()` precheck from full `refreshState()` (full provider walk) to lightweight `NativeActions.refreshProfile()` before `restartSync()`, eliminating a duplicate provider walk every 60 s.
6. **Populated-drive perf regression gates (`scripts/`)**: Added cumulative `KernelModeTime + UserModeTime` delta sampling and optional zero-write file-churn enforcement (`IRIS_DRIVE_IDLE_CPU_WATCH_FILES`) to `idle-cpu-gate-windows.ps1` and `idle-cpu-gate.sh`, switched `cross-vm-e2e.sh` Windows Cloud Files default from `off` to an isolated per-run `cloud-root` with `windows-cloud-local-state.json` write=0 enforcement, seeded 48 nested files in `macos-idle-cpu-smoke.sh`, `check-hosted-linux.mjs`, and new `windows-idle-cpu-smoke.ps1`, and added `scripts/check-idle-work-gates.sh` covering all five platforms.

### Measured results (populated 48-file Drive, 20 s warmup + 30 s idle sample)

| Platform & build | App avg CPU (peak) | Daemon avg CPU (peak) | Watched state-file writes | Notes |
| --- | ---: | ---: | ---: | --- |
| Windows 11 x86_64 Release (`windows-idle-cpu-smoke.ps1`) | — | **3.68%** (6.0% peak; 1.6% settled) | **0** (`windows-cloud-local-state.json`, `config.toml`) | Down from 32.7% daemon CPU & 10 writes / 20 s in `v0.1.61` |
| Linux x86_64 Release (`iris-drive` GTK + `idrive`) | **0.23%** (1.0%) | **0.53%** (0.8%) | **0** (`config.toml`) | Zero permanent 150 ms timers; `8/8` GTK/unit tests pass |
| macOS arm64 (`macos-idle-cpu-smoke.sh`, Debug bundle) | **0.03%** (0.2%) | 4.03% (6.54%, unoptimized Debug) | **0** (`config.toml`) | App down from ~3.1% continuous idle CPU in `0.1.58` (−99%) |
| Android unit gate (`IrisDriveBackgroundSyncPolicyTest`) | — | — | — | Verifies `refresh_profile` precheck before `restart_sync` |
| iOS (`scripts/check-ios-idle-work-gates.sh`) | — | — | — | Preserved (~0.35% Release idle CPU baseline) |

## 2026-12-09 Windows Cloud Files idle daemon CPU optimization

On a populated Windows 11 Drive (48 local files / 263 KB, ~608k local CAS block files, `0/2` peers online), Release `idrive.exe` (`v0.1.61`) burned **32.7% of a CPU core continuously** while completely idle (exceeding the 10% Windows idle daemon gate by 3.3×) and rewrote `windows-cloud-local-state.json` every 2 seconds.

### Root cause

`start_windows_cloud_root_watch` fires a periodic `WindowsCloudRootChange::Rescan` every 2 seconds (`WINDOWS_CLOUD_LOCAL_STATE_VALIDATE_INTERVAL_SECS = 2`). Each tick unconditionally acquired `ConfigMutationLock`, opened `Daemon`, rebuilt `primary_merged_root`, walked the provider hashtree three times (`prune_ignored_provider_paths` plus two `windows_cloud_provider_expected_entries` passes), read and SHA-256 hashed every local non-placeholder file in the sync root via `snapshot_windows_cloud_local_state`, and unconditionally overwrote `windows-cloud-local-state.json` on disk even when byte-identical (waking Windows Defender real-time scanning every 2 seconds).

### Changes applied

- Added `WindowsCloudIdleValidationCache` (`crates/iris-drive-cli/src/daemon/windows_cloud_watch.rs`) threaded through `runtime.rs` to short-circuit periodic idle validation ticks before `ConfigMutationLock`/`Daemon::open` whenever config/state file stamps (`config.toml`, `windows-cloud-local-state.json`, `windows-cloud-provider-paths.json`, `windows-cloud-cleanup-deletes.json`), top-level sync-root entries (with a 2 s settle window), and tracked local paths are unchanged and no stale cleanup retries are pending.
- Skipped redundant `prune_ignored_provider_paths` walks on unchanged already-pruned roots and reused `expected_entries` when the provider root did not change during a pass.
- Updated `write_windows_cloud_local_state` (`windows_cloud_state.rs`) to skip disk writes when serialized `windows-cloud-local-state.json` bytes are unchanged.
- Added unit and end-to-end regression tests in `crates/iris-drive-cli/src/daemon/tests_part2.rs`.

### Measured before/after (Windows 11 x86_64 Release `idrive.exe`, 10 s warmup + 20 s idle steady state)

| Metric | Before (`v0.1.61`) | After | Change |
| --- | ---: | ---: | ---: |
| Steady-state CPU (20 s window) | 6.55 s (**32.7%** of 1 core) | **0.31 s (1.6% of 1 core)** | **21.1× lower** (−95.3%) |
| Startup CPU (0–10 s) | 3.05 s | **2.19 s** | −28.2% |
| Hottest thread (20 s window) | 2.58 s (12.9%) + 3.55 s transient blocking threads | **0.08 s (0.4%)** | **32× lower** (−96.9%) |
| `windows-cloud-local-state.json` writes / 20 s | 10 | **0** | −100% |

## 2026-12-07 iOS foreground CPU and resource optimization

Keeping the iOS app open in the foreground against a multi-device roster heated devices and spun up to 3.7 cores on an Apple Silicon iOS Simulator. Profiling Release iOS Simulator builds with a repeatable 5-device foreground harness (two online `idrive` peer daemons, two offline approved devices, and the foreground Release iOS app sharing 197 files / 16.4 MB / ~269 CAS blocks and two shared folders; 20 s warmup followed by a 65 s sample window plus a 25 s symbolicated stack sample) exposed seven distinct root causes:

1. **Shared-folder non-convergence and empty-root churn (`shared_content.rs`, `daemon.rs`, `daemon/device_approval.rs`)**: Joining or syncing shared folders with no local files repeatedly materialized empty per-device roots and bumped shared roots across peers, causing continuous root re-publication, Blossom fetches, and FileProvider signaling. Empty local-only roots are no longer synthesized or re-published without real edits, and incoming shared-root convergence is verified in `daemon/tests/convergence.rs`.
2. **DirectRootExchange retry storm and `local_only` root leak (`direct_root_transport.rs`, `direct_root_transport/cache.rs`)**: `DirectRootExchange` re-read `config.toml` and re-advertised `local_only` projection roots and already-acknowledged roots every few seconds, spawning thousands of short-lived threads and triggering continuous peer exchanges. Added config/roster metadata caching, filtered out `local_only` primary roots in favor of their publishable parent, and suppressed redundant re-announcements to peers that already hold the current root set.
3. **Redundant CAS leaf reads on tree download (`fips_sync/download.rs`, `blossom_sync.rs`, `fips_sync.rs`, `fips_sync/nostr_runtime.rs`)**: Re-verifying an already-present root read and decrypted every file chunk instead of checking local block presence and caching verified-complete root CIDs (`HashTree::has` + bounded verified-complete cache).
4. **Repeated roster verification, ACK re-parsing, and UI/provider rebuilds (`profile/roster_cache.rs`, `profile.rs`, `app_key_link_transport.rs`, `ffi/app_config_cache.rs`, `ffi/device_approval_ack.rs`, `native_provider.rs`, `native_provider_list_cache.rs`, `ios/Sources/IrisDriveMobileModel.swift`)**: Idle status refreshes repeatedly re-verified Schnorr roster signatures, re-projected the roster, re-parsed approval ACKs, rebuilt merged FileProvider listings, and reassigned unchanged `@Published` SwiftUI properties. Added bounded signature/projection caches, profile load caching keyed on config/sidecar/key changes, merged provider-list caching, ACK deduplication, and `assignIfChanged` in `IrisDriveMobileModel`.
5. **Unconditional background polling (`device_storage/reporter.rs`, `friend_backup/runtime.rs`, `relay_sync/publish.rs`, `ffi/mobile_relay_interop.rs`, `ffi/concurrent_work.rs`)**: Storage reporting and friend-backup loops parsed config and checked state on short timers even when idle and unchanged; gated them on file metadata fingerprints with longer idle ticks while keeping live change wakeups intact.
6. **Stale FIPS control-stream restart livelock (`fips_sync/control_runtime.rs`, `fips_sync/control_runtime/selection.rs`)**: When a mobile peer restarted or exited without delivering TCP `RST`, a connected peer holding an idle `Established` control stream kept the stale zombie stream (due to symmetric tie-break or ascending `ConnectionId` order) and immediately `RST`-aborted every fresh stream from the restarting peer. On the restarting peer, `select_streams()` cleared exponential reconnect backoff as soon as `SYN-ACK` arrived — sub-millisecond before the `RST` — producing a 500–2,000 Hz connect/write/`RST`/presence-flap livelock (~45–68% sustained foreground CPU across three threads). Fixed by preferring fresh authenticated streams over stale zombies older than `SIMULTANEOUS_OPEN_WINDOW_MS` (2 s) while preserving symmetric simultaneous-open tie-breaking, preferring newer `ConnectionId` within a direction, only resetting reconnect backoff after `STABLE_CONNECTION_RESET_MS` (5 s) or real stream progress, and sleeping up to `IDLE_POLL_MAX_INTERVAL` (5 s) when TCP has no active timer.
7. **Presence-flap status writes and repeated peer-key decoding (`fips_sync/peer_config.rs`, `fips_sync/presence.rs`, `ffi/mobile_fips_status.rs`)**: Cached decoded `PeerIdentity` entries on `FipsPeerConfigSnapshot` and `PeerReconnectState` (removing repeated secp256k1 `fe_sqrt` calls) and coalesced `presence_changes` status-file rewrites over a 250 ms window.

### Measured before/after (Release iOS Simulator on Apple Silicon, 5-device / 197-file / 2-share roster)

| Scenario | Avg CPU | Peak CPU (5 s) | CPU time / window | FileProvider CPU | Sampled threads (25 s) | Blossom reqs | Physical footprint |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Baseline (local relay + Blossom, 2 online peers) | 224.19% | 375.21% | 147.54 s / 65.8 s | 0.53% | 4,006 | 25 | 46.8 MB |
| Intermediate (before stale-stream livelock fix, local) | 44.69% | 68.33% | 18.52 s / 41.4 s | 0.00% | 30 | 0 | 45.9 MB |
| After — local peers (3 runs + final build check) | 0.79–0.85% | 2.20–2.57% | 0.52–0.56 s / 65.7 s | 0.00% | 33 | 0 | 46.1–46.8 MB |
| After — default public FIPS WS seeds (2 runs, 4 peers) | 1.04–1.19% | 2.97–3.17% | 0.68–0.78 s / 65.7 s | 0.00% | 33 | 0 | 46.7–47.2 MB |
| After — unpatched baseline peer daemons (local) | 1.58% | 5.20% | 1.04 s / 65.7 s | 0.00% | 30 | 0 | 46.4 MB |
| Official `idle-cpu-gate.sh --platform ios` (60 s live) | 0.35% | 0.99% | — (5.0% limit) | — | — | — | — |

Steady-state 5 s intervals after warmup dropped to 0.20–0.40% CPU (284× lower average CPU than baseline on the final build), with 0 Blossom requests during idle, unchanged `drive-root-clock`, and 0 transient thread churn. Live foreground peer-to-iOS sync verification confirmed peer connect in 1.52 s and file create / edit / delete propagation in 1.37 s / 0.84 s / 0.81 s. Physical iPhone thermal/battery measurements were not taken in this run.

## 2026-12-03 Multi-platform release artifact size optimization

Release artifacts across all platforms were inflated by three shared causes: default unstripped `opt-level = 3` Rust builds without LTO, duplicated copies of the Rust runtime across co-packaged binaries (`idrive`, desktop shell / web server / FileProvider), and platform packaging defaults (disabled Android R8 shrinking, 70+ unused library locales, `UDZO` DMG compression, default LZMA2 dictionary on Windows).

### Changes

1. **Shared Rust release profile (`Cargo.toml`, `linux/Cargo.toml`)**: Enabled `opt-level = "s"`, `lto = "thin"`, `codegen-units = 1`, and `strip = "symbols"`, while keeping 18 leaf crypto crates (`aes`, `aes-gcm`, `aws-lc-sys`, `chacha20`, `chacha20poly1305`, `curve25519-dalek`, `ghash`, `hkdf`, `hmac`, `pbkdf2`, `poly1305`, `polyval`, `ring`, `scrypt`, `secp256k1`, `secp256k1-sys`, `sha2`, `x25519-dalek`) at `opt-level = 3`.
2. **macOS**: Consolidated `iris-drive-app-core`, FileProvider JSON commands, and `idrive` CLI into one `libiris_drive_macos_core.dylib` under `Contents/Frameworks/`, replaced the bundled `idrive` copy with a tiny C launcher (`33 KB`) and removed the duplicate `idrive` binary from `IrisDriveFileProvider.appex`, enabled `DEAD_CODE_STRIPPING = YES` and `SWIFT_OPTIMIZATION_LEVEL = -Osize`, stripped Mach-O symbols, and switched DMG compression from `UDZO` to `ULMO`.
3. **Android**: Enabled R8 minification (`isMinifyEnabled = true`), resource shrinking (`isShrinkResources = true`), `localeFilters += "en"`, excluded `DebugProbesKt.bin` and `kotlin-tooling-metadata.json`, added a `ViewModel` keep rule alongside `NativeCore`, and passed `-Wl,--pack-dyn-relocs=android` (API 23+ APS2 packed relocations; `minSdk = 26`) via `crates/iris-drive-app-core/build.rs`.
4. **Umbrel**: Added `argv[0]` basename dispatch for `idrive` inside `idrive-web` before starting Tokio, so `umbrel/Dockerfile` builds and ships one binary (`/usr/local/bin/idrive-web`) plus a symlink `/usr/local/bin/idrive -> /usr/local/bin/idrive-web` instead of two Rust binaries.
5. **Linux `.deb`**: Mirrored `[profile.release]` in `linux/Cargo.toml`, added `argv[0]` dispatch for `idrive` before GTK startup in `linux/src/main.rs`, and replaced the duplicate `/usr/bin/idrive` in the `.deb` with a small C launcher (`linux/launcher/idrive.c`) that execs sibling `iris-drive` while preserving `argv[0]` (standalone `idrive-*.tar.gz` remains GTK-free).
6. **Windows**: Added an optional `bundled-cli` feature to `iris-drive-app-core` exporting `iris_drive_cli_main_os`, compiled a small C launcher (`windows/Launcher/idrive_launcher.c`) for Release `$PublishDir\idrive.exe` loading sibling `iris_drive_app_core.dll` (and smoke-tested `--version` during publish), added `<SatelliteResourceLanguages>en</SatelliteResourceLanguages>` (dropping 221 unused locale DLLs), and raised Inno Setup compression from `lzma2` to `lzma2/ultra64`.
7. **iOS**: Added `DEAD_CODE_STRIPPING = YES` and `SWIFT_OPTIMIZATION_LEVEL = -Osize` in `ios/project.yml` Release configuration alongside the shared Rust release profile (retaining static linking so FileProvider and ShareExtension dead-strip unused Rust code and keep extension memory low).

### Measured before/after (locally built on Apple Silicon vs v0.1.54 release baselines)

| Artifact | Before (v0.1.54) | After | Reduction |
| --- | ---: | ---: | ---: |
| macOS `.dmg` | 138.0 MB (`UDZO`) | 14.8 MB (`ULMO`) | −89.3% (9.3×) |
| macOS `.app.tar.gz` | 124.7 MB | 18.0 MB | −85.6% (6.9×) |
| macOS `Iris Drive.app` on disk | 343 MiB | 41 MiB | −88.0% |
| macOS standalone `idrive` tarball (raw) | 38.3 MB (98.2 MiB) | 17.1 MB (40 MiB) | −55.4% |
| Android APK (`arm64-v8a`) | 137.47 MB | 43.32 MB | −68.5% (3.2×) |
| Android `libiris_drive_app_core.so` | 121.19 MB | 35.25 MB | −70.9% |
| Android DEX (compressed / raw) | 9.16 MB / 26.10 MB (3 files) | 1.76 MB / 3.73 MB (1 file) | −80.8% |
| Android `resources.arsc` | 810.6 KB | 90.2 KB | −88.9% |
| Android AAB (total / excl. `proguard.map`) | 53.21 MB / 53.21 MB | 23.44 MB / 20.15 MB | −56.0% / −62.1% |
| iOS IPA `Payload/` (compressed) | 47.53 MB (archive-stripped) | 33.09 MB (pre-archive build) | −30.4% (more after archive strip) |
| Umbrel Rust binaries (raw combined) | ~168 MB (2 binaries) | 45.13 MB (1 binary + symlink) | ~−73% |
| Linux `.deb` (`x86_64`, hosted CI) | 43.14 MB | 13.69 MB | −68.3% (3.2×) |
| Linux standalone `idrive` tarball (hosted CI) | 45.34 MB | 17.65 MB | −61.1% (2.6×) |
| Windows `-setup.exe` (hosted CI) | 86.0 MB | 61.07 MB | −29.0% |
| Windows `-windows-x64.zip` (hosted CI) | 135.3 MB | 83.80 MB | −38.1% |
| Windows standalone `idrive` zip (hosted CI) | 37.0 MB | 16.94 MB | −54.2% (2.2×) |
| Windows bundled `publish/idrive.exe` + `iris_drive_app_core.dll` | 175.7 MiB (105.1 + 70.6 MiB) | 52.88 MB (10.5 KB + 52.87 MB) | −71.3% |

## 2026-12-02 Mobile folder listing

The existing provider scaling probe compares listing the entire Drive with listing the browser’s root folder on the same local profile. The fixture has 1,100 files across 11 folders, including 1,000 photos. Across five warm reads in the host Rust test profile, the full provider response took a median of 144 ms. The browser returned the 11 root rows in a median of 97 ms. Both paths use the same merged Drive projection. These timings cover the provider call through JSON construction. Phone startup and screen rendering require a device measurement.

Repeat with `cargo test --locked -p iris-drive-app-core --lib native_provider_list_and_range_read_probe -- --ignored --nocapture`.

## 2026-12-01 Release gate and hosted release pipeline optimization

Profiling the local release gate and hosted release workflow exposed four remaining bottlenecks after the 2026-11-30 `verify-fast` work:

1. **Unified workspace compilation in `scripts/release-gate.sh`**: Running `cargo test --locked -p idrive --test cli_e2e --test daemon_sync_matrix --no-run` immediately after `just verify-fast` compiled under a narrower package feature graph than `--workspace`, recompiling the workspace and stomping `libiris_drive_app_core.a` (52.88 s, plus a 9.59 s penalty on the next `--workspace` compile). Sharing one helper (`scripts/lib/cargo-test-bins.py`) across `verify.sh` and `release-gate.sh` to reuse the single `cargo test --locked --workspace --no-run` build cut the prechecked `release-gate` compile step from 52.88 s to 0.24 s (220×) and removed Cargo target-lock contention in non-prechecked runs.
2. **Release-only hosted matrix and runner parallelism**: `.github/workflows/release-products.yml` `platform=all` scheduled three simulator/debug builds (`macos-debug`, `ios-sim-debug`, `ios-sim-release`) alongside `macos-release`, queuing `macos-release` behind them for ~5 minutes on hosted macOS runner capacity, while `CARGO_BUILD_JOBS=2` left half of 4-vCPU Linux/Windows runners idle. Added `platform=release` (the five shipping artifacts plus `linux-catalog-check`, keeping `platform=all` intact) and raised runner build concurrency (`CARGO_BUILD_JOBS`, Xcode `-jobs`, Gradle `--max-workers`) to 4 on Linux/Windows and 3 on macOS.
3. **Parallel batch hosted staging**: `scripts/release-hosted-stage.mjs` now accepts `--platform all` or a comma-separated platform list, validating the completed workflow run once and downloading, receipt-verifying, extracting, and signing all selected platforms concurrently.
4. **Zero-copy release staging**: `stageRelease` in `scripts/local-release.mjs` hardlinks verified `dist/` assets into the staging directory when on the same filesystem (falling back to copying on `EXDEV`), avoiding ~300 MB of redundant disk writes.

## 2026-11-30 Testing and release flow optimization

Warm local verification (`just verify-fast`) took 246.7 s on an Apple Silicon Mac despite unchanged dependencies. Profiling exposed six independent bottlenecks across structure checks, release script tests, Rust unit tests, and Cargo orchestration:

1. **Serial grep-heavy structure checks and uncached Swift compiles**: `just structure` ran 36 scripts sequentially, forking `wc -l`, `grep`, `awk`, and `python3` hundreds of times and recompiling two Swift test binaries on every run. Consolidating 28 redundant/grep-only scripts into one single-pass contract checker (`scripts/check-contracts.py`), rewriting `check-source-file-size.sh`, `check-release-readiness.sh`, `check-desktop-gui-e2e-kit.sh`, and `check-ios-e2e-kit.sh` to avoid per-case subprocess forks, caching the two Swift test binaries under `target/swift-check-cache`, caching `security find-identity` / single-pass signing in `test-macos-update-install.sh`, and running the remaining 14 structure checks in parallel (`scripts/structure.sh`) cut warm `just structure` from 92.12 s to 2.50 s (36.8×).
2. **Repeated `plutil` forks in macOS release smoke host detection**: `runningAppsWithBundleId` in `scripts/macos-release-smoke-host.mjs` spawned `plutil` once per running process matching `.../Contents/MacOS/...` (~250 forks per invocation, including duplicate helper apps), adding ~10–15 s per dry-run macOS release test and local macOS release build. Deduplicating per `.app` path and reading XML `Info.plist` directly in Node (falling back to `plutil` for binary plists) cut the 180-test Node release suite from 53.39 s standalone (43.32 s in `verify-fast`) to 3.33 s standalone (7.81 s in `verify-fast`, 16.0× standalone).
3. **Serial Python workflow tests**: `scripts/test_release_workflows.py` executed 79 isolated subprocess-heavy tests serially, and `scripts/test_idle_cpu_gate.py` ran 31 multi-scenario sampler cases serially. Parallelizing both with bounded `ThreadPoolExecutor` pools (preserving `unittest.main()` verbatim when CLI test filters are passed) cut the 79-test suite from 82.32 s standalone (55.04 s in `verify-fast`) to 4.45 s standalone (5.67 s in `verify-fast`, 18.5× standalone).
4. **Rust test long poles and latent test-fixture bugs**:
   - `LocalBlossomServer::blossom_upload` returned HTTP 503 when `uploads_offline` was enabled, causing `BlossomClient` to sleep 47 s through 8 exponential-backoff retries in `share_sheet_upload_survives_offline_extension_exit_then_opens_on_a_fresh_receiver` (50.12 s). Returning non-retryable HTTP 403 for offline rejection and sizing the multi-chunk test fixture to `DEFAULT_CHUNK_SIZE + 7` with a 250 ms delay cut `iris-drive-app-core --lib` (135 tests) from 54.32–63.13 s to 6.67 s standalone.
   - `updater::tests::blocking_updates_fit_native_dispatch_stack` ran `check` and `download` serially against a 15 s mesh-join timeout (31.19 s), and `direct_root_transport::download_tests::a_direct_root_is_recorded_once_its_blocks_are_here` waited two 8 s offline download timeouts (17.26 s). Adding `#[cfg(test)]`-only timeout env overrides and running the two small-stack child processes concurrently cut `iris-drive-core --lib` (776 tests) from 40.22–44.77 s to 17.65 s standalone.
   - Fixed three latent test/fixture reliability defects uncovered under higher concurrency: raised `root_publish_tests::spawn_rejecting_blossom_server` accept/read timeouts from 2 s to 15 s and `concurrency_tests` deadlock-detection timeout from 1 s to 5 s (zero extra latency on success), and set `block_on_close = False` + early signal registration in `scripts/local-blossom-server.py` to prevent `SIGTERM` shutdown deadlocks with HTTP/1.1 keep-alive threads.
5. **Cargo lock contention and cdylib/staticlib fingerprint thrash**: `scripts/verify.sh` previously launched `clippy`, `cargo test --workspace --exclude idrive`, and `cargo test -p idrive` concurrently on one `target/` lock. Worse, the two feature graphs stomped the same unhashed `libiris_drive_app_core.a` (1.5 GiB) and `.dylib`, forcing ~55.6 s of warm recompilation on every run even with zero edits. Compiling once under a single unified `cargo test --locked --workspace --no-run --message-format=json-render-diagnostics` pass and running `clippy` plus all 15 fast-tier compiled test binaries in parallel (with bounded default `RUST_TEST_THREADS`) eliminated warm recompiles (2.21 s warm build check) and lock contention.
6. **Release gate and CI**: Removed `--test-threads=1` from `cli_e2e` in `scripts/release-gate.sh` and `.github/workflows/native-ci.yml` (keeping `--test-threads=1` only on `daemon_sync_matrix`), cutting warm `cli_e2e` (72 tests) from 20.26 s to 9.72 s (2.1×), and combined the two back-to-back `iris-drive-core` test steps in `.github/workflows/release-native-check.yml`.

Warm wall-clock comparisons on the same Apple Silicon Mac (single runs each; `fmt` exited 1 in both runs solely on unrelated pre-existing working-tree edits, while all test and contract lanes passed):

| Check | Before (warm) | After (warm) | Speedup |
| --- | ---: | ---: | ---: |
| `just verify-fast` (full gate) | 246.69 s | 42.64 s | 5.8× |
| `just structure` | 92.12 s | 2.50 s | 36.8× |
| `python3 scripts/test_release_workflows.py` (79 tests, standalone) | 82.32 s | 4.45 s | 18.5× |
| `node --test scripts/local-release*.test.mjs scripts/release-build-hygiene.test.mjs` (180 tests, standalone) | 53.39 s | 3.33 s | 16.0× |
| `iris-drive-app-core --lib` (135 tests, standalone) | 54.32–63.13 s | 6.67 s | 8.1× |
| `iris-drive-core --lib` (776 tests, standalone) | 40.22–44.77 s | 17.65 s | 2.3× |
| `idrive --test cli_e2e` (72 tests, serial vs parallel) | 20.26 s | 9.72 s | 2.1× |

## 2026-11-16 iOS launcher idle CPU

Opening Iris Apps left WebKit busy after the launcher finished rendering. We compared the original and updated signed launcher on the same iOS 26.5 simulator, using an Iris Drive 0.1.45 debug build and a disposable profile. A loopback forwarding service selected each pinned site from Drive’s native gateway and kept the page in launcher mode. The live test opened the published launcher through the app’s normal gateway and checked that one WebView remained visible after the launch probe finished. Standalone Safari opened the same two signed sites, the live launcher, the Drive web client and a blank page.

Each figure is the CPU time a process accumulated over 75 seconds of idle foreground time, expressed as a percentage of one core. The embedded test checked the visible page before the timed interval and verified its entry script against the signed site afterwards.

| Page | Drive app | Embedded WebContent | Embedded networking | Safari WebContent | Safari networking |
| --- | ---: | ---: | ---: | ---: | ---: |
| Blank | 3.25% | 0.00% | 0.00% | 0.01% | 0.00% |
| Original signed launcher | 1.91% | 51.59% | 39.96% | 68.70% | 51.53% |
| Updated signed launcher | 3.07% | 0.01% | 0.01% | 0.01% | 0.09% |
| Live updated launcher | 3.08% | 0.00% | 0.00% | 0.01% | 0.00% |
| Drive web client | — | — | — | 4.53% | 1.29% |

The original launcher loaded the peer worker client and relay worker while the app directory sat idle. The update defers peer connections until opening a hosted site or starting an upload. Both browsers loaded the updated directory without either worker. Phone temperature and battery consumption were unmeasured.

## 2026-11-10 Merged projection and mount-import scaling

Building the merged provider root and the local delta for a mount import both
edited a stored hashtree one path at a time. Every edit re-resolved the path
from the root, re-listed the parent and rewrote each ancestor directory, so the
work grew with files times directory size and every intermediate directory
node stayed in the block store. The path-kind pass also compared every file
with every tombstone and, for role-aware roots, rescanned all tombstones inside
that comparison before the cheap ancestor check.

Both builders now assemble the result in memory and store each directory once.
Source entries are looked up through one listing per source directory.
Tombstones are indexed by path, so a file only meets the barriers on its own
ancestors. The merge keeps borrowed candidates and allocates owned entries for
winners only. The history layer walks each root once for files and
directories, and skips the separate deletion-base walk when that base is the
previous root.

An ignored in-process probe (`projection_and_mount_import_scaling_probe`)
projects one device with 2,000 live files in 20 directories and 301
tombstones, then imports one file added through the mounted view. It uses an
in-memory encrypted store and the unoptimized test profile. One run each,
before and after:

| Step | Before | After |
| --- | --- | --- |
| Materialize merged root | 39,851 ms, 3,999 new blocks, 22.9 MB | 415 ms, no new blocks |
| Mount-import local delta | 19,363 ms | 910 ms |
| Index with history | 1,578 ms | 1,007 ms |
| Merged view | 181 ms | 166 ms |

The block counts are deterministic; the times are single unoptimized runs on a
shared two-core machine and only indicate scale. The merged-root figure is for
the combined change: no separate saving is attributed to the tombstone index.
The mount-import step stored no new blocks in either run only because the
preceding projection had already written the same intermediate nodes.

The results must stay byte-identical because the daemon compares projected and
published root identifiers. During development the previous entry-at-a-time
implementations ran beside the new ones in every debug-build call and asserted
equal root identifiers, tombstone paths and replacement paths. That covered 187
projections and 49 mount imports across the core library tests and the CLI
unit tests without a mismatch; the comparison code was then removed. Two
committed tests bound the blocks stored for a 300-file directory, where the
previous projection stored more than 700.

This does not measure LMDB, a release build, device CPU, battery or bandwidth,
and no native provider, FileProvider or Cloud Files surface was exercised.

### Release-build follow-up

The same probe with `--release` on a 14-core Apple Silicon Mac, three runs,
still on the in-memory store and with the new code only:

| Step | Time |
| --- | --- |
| Index with history | 74-80 ms |
| Merged view | 3-4 ms |
| Materialize merged root | 6-7 ms, no new blocks |
| Mount-import local delta | 16-17 ms |

`idrive provider list` was then timed on a throwaway on-disk (LMDB) config
directory, not on the installed app's provider surface: the app's group
container was not readable from the measuring shell. The drive was built with
`idrive init`, an import of 2,300 twelve-byte files in 20 directories, and a
second import after removing 300 of them, which leaves 2,000 visible files and
300 tombstones on one device. No daemon was running and nothing was published.

| Binary | Runs | Real | User CPU |
| --- | --- | --- | --- |
| Installed 0.1.37 release helper | 2 | 30.6 s, 37.7 s | 28.5 s, 30.6 s |
| This change, release build | 5 | 0.03-0.04 s | 0.01-0.02 s |

Each binary created and listed its own config directory from the same source
files, so the identities and root identifiers differ. The installed helper is
three releases older than the parent of this change, so the gap is not
attributable to this change alone. Debug logging on the new build put the
merged view at 39 ms and the root materialization and entry listing under
10 ms together, in a separate run. A drive whose tombstones come from provider
deletes, several devices, large files and the FileProvider extension itself
remain unmeasured.

### One walk per source root

Each projection listed every source root three times: once for files and
tombstones, once for user directories, and once more per directory to find the
stored entry behind each visible file. The device root was also resolved twice
per app key. The file walk now records directories and listings as it goes,
and the merged view carries that result to the root materialization. The view
is reused only when the drive still records the same root for the same app
keys; otherwise, and for a view assembled by hand, the roots are walked again.

Same release probe, three runs: materializing the merged root went from
6-7 ms to 2-3 ms; the other steps did not move (merged view 4-6 ms, index
with history 70-76 ms, mount import 15-16 ms). The absolute saving is small on
one device with an in-memory store; it is two fewer listings of every source
directory per projection and was not measured on disk or with several devices.

The previous three-walk root builder ran beside the new one in every
debug-build call and asserted equal root identifiers: 128 materializations in
the core library tests, 57 in the CLI unit tests and 310 in the app-core
tests, without a mismatch, before it was removed. One behaviour differs by
design: when the view is reused, a source block that disappears from the store
between building the view and materializing the root no longer matters.

### One walk of the base root in the history layer

When the caller does not supply tombstone or kind-replacement paths, the
history layer derived them by listing the tombstone base (or previous) root,
then walked that same root again for its files and tombstones. It now walks it
once and uses the result for both. A committed test counts store reads of a
previous-root directory: two before, one after.

The release probe showed no measurable change: index with history took 72,
91 and 109 ms across three runs against 70-76 ms before, on a machine that was
not idle, so the spread is noise rather than a regression signal. The saving
is one listing of every directory of one root per import and was not isolated.
The previous implementation ran beside the new one on every debug-build call
and asserted equal roots across 223 calls in the core, CLI and app-core tests,
at least 42 of which took the shared-walk path, before it was removed.

### Path-kind collision loop (measured, not changed)

`resolve_path_kind_conflicts` rescans every file and rebuilds the occupied
path set once per file/directory collision. A release probe over 20,000 files
in 2,000 directories, with concurrent roots so each colliding file is renamed,
took 3-8 ms with no collision and then about 12 ms per collision: 13 ms for
one, 119 ms for ten, 252 ms for twenty. The machine was heavily loaded, so the
absolute numbers are high; the shape is linear in collisions times entries.
A drive without kind collisions pays nothing, and the suppressed-entry scan
only runs for entries under a collision, so the loop was left as it is.

## 2026-11-11 App-core unit tests and public relays

`cargo test -p iris-drive-app-core --lib` took 74 s inside `verify-fast`, the
longest step of its workspace-test lane. Per-test timing showed about twenty
tests at almost exactly 10, 20, 30 or 60 s. They create throwaway profiles with
the production default relays; every provider write then tried to publish its
root to those relays and gave up after the 10 s publish timeout, and three
tests ran a real sync whose relay fetches each waited out the same timeout.

Unit-test publishes now go only to loopback relays, as Blossom uploads already
did, and the three sync tests use an in-process loopback relay. The same 124
tests pass in 6.5-6.8 s, and unit tests no longer open connections to public
relays. Wall time of the whole gate was not compared because the machine was
shared with other builds during both runs.

## 2026-11-11 Release-gate daemon matrix split (rejected)

Per-test timing of the release gate's Rust lane, one test at a time: the 66
`cli_e2e` tests took about 20 s together and the 31 `daemon_sync_matrix` tests
about 415 s, the longest being live multi-daemon scenarios of 25-43 s. None
showed a fixed wait of the kind found in the app-core tests.

Running the matrix as two concurrent halves (`scenario_tests::` and the rest,
each still serial) beside `cli_e2e` took 310 s and 337 s of wall time, so the
halves slowed each other and the saving was about a fifth rather than a half.
In the second run one scenario failed when an `idrive provider list` did not
return within the harness's 60 s limit; the cause was not investigated. The
host carried other builds (load average 11-14). The gate keeps the matrix as
one serial lane.

## 2026-09-11 Slow approval relays and daemon responsiveness

A native linking run established its authenticated direct FIPS connection while
the daemon continued reporting an older peer snapshot. Roster publication awaited
FIPS delivery and then relay publication inside the main event loop, with existing
timeouts of two and five seconds. Repeated relay timeouts delayed status updates
and incoming direct-message handling despite working peer connectivity.

A regression uses two real daemons and a local relay that remains connected but
withholds acknowledgements for roster publications. The unchanged daemon failed
to process a direct approval acknowledgement and emit a fresh FIPS status within
three seconds of the stalled publication. One owned background sender passes the
same responsiveness check in 2.351 seconds. After the relay resumes, pending relay
publication succeeds without a redundant direct resend after the peer's ACK.

The sender retains its cache, retry schedule and transport timeouts, permits only
one in-flight publication, and uses the existing daemon task cleanup. Shared
immutable ACK snapshots avoid copying the whole set on each idle tick. Fifteen
focused roster unit tests, the real daemon regression and strict lint pass. Final
desktop packages and release mesh/resource checks still need verification; this
experiment does not establish a CPU or bandwidth improvement.

## 2026-09-11 Android embedded gateway startup

An authorized Android profile had connected FIPS peers while its embedded
gateway failed to start. The social-graph transaction lock returned
`try_lock() not supported` with the pinned Rust toolchain. Healthy mesh status
alone therefore did not establish that the configured app services worked.

The existing Android native-state smoke class now creates a real authorized
profile with its resolver enabled, requires an error-free running embedded
gateway, and makes an actual loopback HTTP request. It checks the exact 307
redirect and portal location. The unchanged test APK failed against the old
native library in 1.217 seconds and passed against the Hashtree Android lock
correction in 1.607 seconds. Both runs stopped the app and removed only the
owned test package; the retained main profile's regular file contents matched
before and after. The native library packaged in the candidate APK matched the
compiled output exactly. This verifies startup and local HTTP, not WebView
content loading or final release acceptance.

The network policy also now permits the exact loopback address used by the
gateway readiness request. The existing hostname exceptions do not cover that
numeric address on older Android versions. The smoke test checks the effective
policy, but the device run does not establish coverage of every Android API.

The first candidate build exceeded its 512 MiB temporary-storage allowance and
was stopped with source and lockfile restored. A warm continuation passed with
a separately admitted 1 GiB allowance and the same free-space reserve. These
are build-resource results, not app CPU or bandwidth improvements. Idle app
acceptance must require the configured gateway to be healthy.

An early idle check of the corrected native candidate required that configured
gateway and at least one connected mesh peer throughout. After 90 seconds of
warmup, two 60-second windows averaged 3.77% and 3.92% CPU, below the unchanged
5% limit; their peaks were 6.93% and 5.97%. The app was stopped afterwards.
These unprofiled windows establish acceptable idle behavior for this working
candidate, not a causal CPU reduction or final shipping-artifact acceptance.

## 2026-09-11 Windows renderer compatibility

A self-contained Windows release app in a VM responded to its native GUI
assertions but displayed a blank white window. Captures verified the exact
launched process and window, foreground ownership, visible controls and their
accessibility bounds. Both screen-region and window captures were blank.

A process-only WPF software-rendering intervention made the unchanged app's
controls and layout visible. A matched startup-hook control performed the same
early loading and readback while keeping the default renderer; it remained
blank. The older running app and the release app used identical .NET 8.0.26
rendering binaries, and the UI markup was unchanged. This supports a rendering
path compatibility issue in this environment, without identifying a particular
driver or establishing a source regression. No render tier or graphics-device
error was recorded.

`IRIS_DRIVE_WINDOWS_SOFTWARE_RENDERING` provides an explicit process-only
compatibility option. It does not automatically change the renderer or global
graphics settings. The default graphics path still failed in this VM; software
rendering is a separate configuration, not a default-path pass. These short
functional captures do not establish CPU, bandwidth, or battery performance.

Validation built the WPF shell in Release mode and ran the existing Windows
profile tests against the real WPF process API. Enabled and disabled flags,
unchanged existing preferences, and profile pipe isolation passed. A fresh
owned GUI profile then passed the production UI assertions and rendered with
the product flag, with no startup hook. Its captured process matched the
software-rendering startup trace. This used a verification-only shell assembly
with the retained native core and runtime; it was not a packaged release test.
The fixture disabled peer discovery and configured no relay or blob servers;
the native provider was disabled. It does not establish mesh, provider, or
resource acceptance.

## 2026-09-10 unavailable service retry cost

The Android idle gate found excessive CPU with an authorized retained profile,
two connected WebSocket mesh peers, and unavailable test-service settings. The
Kotlin test shell used optimized Rust. Its original long-running process averaged
15.19% CPU. Restarting the identical APK with the same configuration and identity
still averaged 14.51%, above the unchanged 5% limit. Both measurements used the
normal 90-second warmup and 60-second window. Stored settings alone were not used
as proof of live connectivity: the control retained the same FIPS endpoint and
connected peer set.

A full-client transport fixture reproduced repeated connection attempts to a
service that rejected or immediately closed connections while its authenticated
FIPS link stayed stable. The original periodic path attempted seven connections
in 1.3 seconds; publication activity produced 27 accepted-and-closed streams in
the same interval. Healthy simultaneous connections remained stable, and retained
subscriptions recovered after the service became available. This was a service
retry defect; it did not establish that the peer was unsuitable for mesh transit.

A first correction spaced service attempts by at least one second through both
paths. It reduced each fixture to two attempts in 1.3 seconds. An in-place Android
update preserved the identity, configuration, endpoint and connected peers, and
reduced average CPU from the restarted control's 14.51% to 5.95%. That was a 58.99%
reduction, but the ordinary gate still failed. The original APK, both controls and
the failed candidate remained retained, and release stayed held.

Short native profiles used user-CPU sampling only; their symbol shares do not
account for kernel time in the total CPU gate. They identified connection work,
peer selection, identity conversion and some repeated authorization projection,
but did not establish that any one remaining helper alone explained the excess.
A second combined candidate deferred identity validation until a service attempt
was admitted, spaced repeated failed attempts by three seconds, and skipped
pending-receipt verification when the current roster already supplied usable
authorization. Tests kept first connections and established sends immediate,
retained the existing five-second late-service recovery deadline, and verified
that a retained approval receipt could not override a later signed revocation.

The same in-place update and unchanged 90-second warmup / 60-second Android gate
averaged 5.44% CPU, with the same stored identity/configuration and live endpoint
and connected peers. This was a 62.51% reduction from the matched restarted
control, but still exceeded 5%. The measurement supports only the combined
change; no separate saving is attributed to either small simplification. Release
remained held, and the prior artifacts and failed results were preserved.

A later 30-second diagnostic requested total task-clock sampling without changing
device permissions. Although its event attributes admitted kernel samples, all
773 retained samples were marked user mode and kernel symbols were unavailable.
It did not resolve kernel attribution. The separately reported
device run was conservatively proven reaped more than 36 seconds before the
profile began. The profile still is not an unprofiled CPU gate or evidence that
the fixed budget has been met.



A third combined candidate kept the prior changes, borrowed peer-selection
lookup keys, and sized initial cryptographic-run allocations from the admitted
batch. Production dispatch tests measured singleton reserved item storage falling
from 101,376 to 792 bytes on the test host. Full 128-packet runs kept the same
capacity, and a nine-packet fairness continuation grew safely while completing
cryptography and retiring plaintext in order.

The source-bound Android UiTest candidate passed the unchanged gate at 4.94%
average CPU (unrounded 4.9444%), with a 9.98% peak across 11 intervals. The prior
candidate's exact endpoint and peers matched before the update and after the
sample; stored configuration and identity remained unchanged. The helper retained
raw process ticks, clock frequency and device uptime, allowing the unchanged
unweighted interval mean to be independently recomputed. Connectivity was checked
before and after, rather than continuously traced.

The pass has only about 0.056 CPU percentage points of headroom. It supports the
combined candidate under this measured configuration, without attributing an
individual CPU saving to either allocation change or guaranteeing wider
headroom. All earlier failures remain retained. The candidate uses private
normalized patches and is not a shipping release; final published dependency
adoption and required product gates remain before distribution.

## 2026-09-09 desktop idle measurement continuity

Desktop idle samplers could accept a required process disappearing or restarting
after an early observation. POSIX also clamped a decreasing CPU counter to zero,
while Windows could treat absent or null counter data as zero. Controlled inputs
against the actual script entry points reproduced six POSIX false passes (three
cases on Linux and macOS) and four Windows false passes. The fixed samplers require
the original required process set throughout the window and reject missing or
reset readings. Stable idle still passes and excessive CPU still fails. Existing
thresholds, sampling durations and optional-role semantics are unchanged.

## 2026-09-09 routed native mesh

- Drive's existing authorized peer roster now supplies bounded identity hints
  to the shared Nostr pubsub client. A transport-only intermediary remains
  outside the application roster. The fixture calls the production event and
  immutable blob APIs; it adds no alternate protocol or authorization path.
- A three-process candidate experiment connected Chat and Drive only through
  a Hashtree intermediary with Nostr disabled. Public relays and LAN discovery
  were disabled. Four signed events and two 192 KiB blobs arrived with exact
  content hashes, including events queued while the intermediary was stopped.
  Three repeated runs passed; median recovery of the original queued event
  IDs was 12.943 seconds after restart. This measures known peers with an
  explicit private bootstrap address, not unknown-peer discovery.
- A controlled comparison used the same fixture binaries and changed only the
  shared pubsub peer budget. A budget of one used 2,627/2,788 bytes per second
  before/after the partition; the ordinary budget of 64 used 2,628/2,833.
  CPU stayed between 0.47% and 1.13% per process. Both passed the experiment's
  5% CPU and 4 KiB/s idle guards. There was no meaningful bandwidth benefit
  from excluding the intermediary from pubsub connection attempts, so the
  production peer budget remains unchanged. These are local debug-process
  observations, not mobile battery measurements or production percentiles.

## 2026-09-08 published mesh dependency integration

- Drive now consumes the published transport retry-fairness correction and
  embedded CLI security fixes. Required companion dependency floors were
  aligned together, preserving the existing transport and storage features.
  Linux's direct FUSE dependency selects the published compatibility carrier,
  which retains checked Finder timestamps and backports initialized libfuse3
  session callbacks. The old FUSE package is absent from the resolved graph.
- On that exact graph, the real Drive hop-limit, provider-failure fallback and
  inbound authorization tests passed in 0.41, 0.46 and 0.09 seconds. All 213 CLI
  binary unit tests passed in 4.44 seconds, including missed-root recovery.
  Strict Clippy checks passed for the shared core, app core and CLI.
- An initial command sequence passed the three integrations, then stopped
  because its CLI command selected a nonexistent library target. That failed
  invocation is retained as harness evidence. The corrected command selected
  the actual binary target and ran only the remaining unit and lint checks;
  this continuation took 85.207 seconds including compilation. Source and lock
  bytes were unchanged across both runs.
- These checks validate the combined published dependency graph and existing
  security boundaries. They do not identify the original cause of the earlier
  multi-peer missing-child timeout or establish a CPU or throughput improvement.

## 2026-09-08 blob forwarding hop limits

- A bounded source review found that Drive's inbound blob service used its
  full read router, including a peer route that preserved the received hop
  budget. A local miss could therefore circulate between peers without
  consuming a hop. The existing mesh-forwarding adapter now wraps only that
  peer route; local and shared-store routes remain terminal, and authorization,
  provider limits and download deadlines remain unchanged.
- A regression uses two real Drive blob services and a real TCP/FIPS reader
  over isolated local endpoints. Before the fix, a zero-hop request returned
  remote data instead of a miss; this valid failing run took 5.92 seconds.
  An earlier invocation failed the peer-connection setup before reaching the
  assertions and is not evidence of the security defect.
- The corrected regression passed in 0.41 seconds: zero-hop local reads work,
  zero-hop misses do not query another peer, one-hop reads return and cache
  valid remote bytes, and a missing child takes a finite two-hop path without
  repeated fan-out. A subsequent valid read still succeeds. Existing real
  provider-failure fallback and inbound authorization tests also passed in
  0.50 and 0.09 seconds. Each run cleaned up its owned transports and endpoints.
- This establishes the forwarding boundary, not a CPU or saturation result.
  It does not establish that forwarding loops caused the separately observed
  multi-peer download timeout for a common missing child.

## 2026-09-08 missed desktop root update recovery

- A five-peer run passed both desktop approval directions and the earlier
  file and restart checks, then failed its unchanged 300-second baseline
  convergence limit. Three peers had the new file; two retained the previous
  source root. The actual concurrent writes had not started. Retained logs
  showed the newer signed announcement on a healthy peer and no corresponding
  received frame on a stale peer. The initial delivery loss was not isolated.
- An incidental announcement could consume the reconnect signal before the
  peer-refresh task requested current state. Also, the existing five-minute
  repair task skipped peers whose older known roots were already complete.
  Recovery now stays pending until a successful request send, and the same
  five-minute task reconciles complete known roots too. The 30-second peer
  refresh, 10-second request throttle and valid older data remain unchanged.
- Three focused regressions failed before the correction and passed afterward.
  The data-path fixture retains a hash-verified old tree, deliberately withholds
  the next announcement, then exercises the production request codec, fresh
  signed reply, recipient-key unwrap and newer-sequence selection. It reads the
  new bytes, retains the old bytes and rejects replay of the older root.
  Transport delivery and the approved roster are supplied by the fixture.
- All 213 CLI unit tests and strict CLI Clippy checks passed. A separate real
  daemon reconnect test executed both sender and receiver restarts with its
  default 4/8/8 file counts and passed in 41.27 seconds. This complements the
  deterministic recovery regression; it does not inject packet loss or measure
  a CPU or throughput improvement. A prior invocation selected zero tests and
  was rejected as validation evidence.

## 2026-09-08 desktop approval daemon handoff

- A five-daemon run reached GTK approval submission, then failed the existing
  15-second authorization/ACK barrier. The owner daemon was stopped and the
  Windows joiner had no roster. The smoke exited after observing a queued
  receipt and killed the process named by the config lock.
- Cleanup now stops the GUI and its children without treating a config lock
  as process ownership. The primary approval flow restores its configured
  harness daemon after the shipped GTK action restarts its own daemon. This
  handoff counts against the same 15-second limit. The timer marker is now
  flushed immediately before accessibility activation, with successful action
  acknowledgment still separate, so synchronous approval work is included.
- Focused process regressions reproduced termination of unrelated lock holders
  and the missing daemon handoff, then passed for existing/replacement lock
  holders, GUI children, action/start failures, missing successful submission, marker ordering, and unchanged
  deadline binding.
  The three focused workflow tests, including explicit remote Cargo settings,
  passed in 0.876 seconds. This does not measure a full native gate speedup.
- A later synchronized run kept all five daemons alive but still missed the
  same authorization deadline. The GTK smoke accepted a receipt queued for an
  earlier device before its selected approval callback had completed. The
  check now requires the selected AppKey and key wrap in the durable roster,
  plus the completion notice from its newly launched GUI process, before
  cleanup. Acknowledgment may already have drained the selected receipt.
  Three focused tests passed in 0.740 seconds, including stale receipts,
  missing or wrong targets, incomplete actions and another GUI's notice.
  The native authorization/ACK and direct-mesh gates remain unchanged.
- The corrected primary approval passed in 6.497 seconds. Reverse approval
  satisfied its checks at 16.132 seconds and correctly failed the unchanged
  15-second deadline. The approval-only Windows check now omits the full
  navigation journey already covered by the general GUI smoke, removing its
  three fixed 500 ms waits. Reverse readiness reuses the successful Windows
  status from the same poll for its direct-peer assertion. Fifteen focused
  status cases passed; these changes do not yet establish a native gate pass.

## 2026-09-08: Deterministic iOS approval release check

The iOS release check retains a 15-second budget from starting the owner approval command through receiver authorization and the owner consuming its acknowledgement. Its receiver was already running before approval; restarting it inside that budget interrupted the exchange and could prevent timely observation. The harness now observes the running receiver.

A subsequent native run failed because the approval command took 33.14 seconds. The receiver had persisted its approval within one second, but command completion still violated the gate. That long command was not reproduced in the controlled follow-up. With the existing application binary, isolated real owner/receiver daemons, and public Blossom storage, approval took 6.574 seconds with default plus local relays and 6.172 seconds with only the local relay. Three sequential public-storage uploads dominated both runs; after the final upload, publication and shutdown together took approximately 0.706 seconds with default plus local relays and 0.013 seconds with only the local relay. The owner persisted acknowledgement at 1.809 and 1.112 seconds, with no measured configuration-lock wait.

The Files-app scenario also resets native state, restoring public network defaults. The harness reapplies its local fixture settings at the subsequent stopped-app boundary, preserving the owner profile and roster, before testing reverse approval.

The iOS integration harness now uses the existing real local Blossom protocol fixture and local relay for fresh test-owned profiles, configured before their app or daemon starts. An actual CLI approval through these fixtures completed in 0.1611 seconds, publishing all six approval events and the root, and uploading all three reported blocks. HTTP reads verified the exact announced root ciphertext and fixture block bytes against their SHA-256 hashes. The corrected CLI-owner-to-iOS GUI flow completed the command, observed authorization, and observed the owner's persisted acknowledgement in less than one second under the unchanged 15-second budget. The reverse universal-link and manual approval flows also satisfied that budget; manual receiver authorization was observed in approximately 4.82 seconds, with acknowledgement verified by the owner's durable audit. These directions were measured separately.

These measurements establish a deterministic local integration check; they do not establish a production latency percentile or a production upload speedup. The normal upload-before-publication barrier, event/root/upload-report checks, real native UI, and acknowledgement requirement remain. The fixture tests HTTP storage behavior and bytes, not TLS or upload-auth signature validation; public release checks remain separate. Root completeness is reported by the production upload traversal, while the fixture checks bind the announced root to actual readable storage; aggregate blob counts are not an independent closure proof.

### Native idle CPU investigation (release candidate 0.1.35)

The iOS simulator's ordinary idle gate failed at 6.53% average CPU, then failed at 6.33% after a controlled fresh-process launch with the same retained profile. Both used the original 30-second warmup, 60-second measurement, twelve samples and 5% limit. A separate short profiling observation of 3.69% was diagnostic only and did not authorize release.

The retained authorized owner had no pending approval receipts or outbound approval acknowledgment work. Its stopped test relay and storage fixtures caused a background roster-publication failure about once per second. A complete-window profile captured 80 such failures over 79.104 seconds. The profiled CPU result was 5.29%; it is attribution evidence rather than a release gate.

Restoring the same real local services at their original addresses, without changing the profile or network settings, allowed all six original roster events to publish and eliminated failed ticks throughout warmup and measurement. The unprofiled normal gate nevertheless failed at 5.84% average CPU (10.86% peak). This establishes the fixture lifetime issue but does not establish it as the cause of the CPU threshold failure. The profiled and unprofiled trials do not quantify CPU savings from removing retries.

The complete trace showed distributed mesh session, dataplane, discovery and scheduler work. No UDP hard-error busy loop was established. Status snapshots were not time aligned with the measurement windows; the offline snapshot predates its measurement. They cannot establish measured traffic rates or a traffic difference between trials. Unchanged settings alone do not prove identical live network activity. The one-second retry of unchanged offline background work is independently inconsistent with the existing fifteen-second idle schedule, but any correction must preserve fast pending approval/ACK work and immediate user-action wakeups.

The background error schedule was corrected to preserve the existing pending-work classification: an idle authorized owner retries after fifteen seconds, while awaiting approval, pending receipts, an undelivered acknowledgment or unknown state keeps the fast one-second cadence. User actions still wake the exchange immediately, and publication barriers and durable tracking are unchanged. A production-outcome regression failed at 1,000 ms versus the expected 15,000 ms before the fix; all eight focused idle scheduling tests passed afterward.

The gate also exposed a build mismatch: the functional simulator app used Swift Debug and Rust Debug. The release gate now builds and installs matching optimized Swift and Rust profiles, with the simulator architecture aligned, before any CPU sampler starts. Debug functional tests retain their required hooks. With the unchanged retained profile and network settings, the optimized simulator app passed at 1.17% average CPU and 1.78% peak over twelve samples. The 30-second warmup, 60-second window and 5% limit are unchanged. The installed binary matches the build; production audit writes bind the run to the retained shared profile and show the corrected fifteen-second error cadence. The optimized build and retry fix were both present, so this experiment does not isolate their individual CPU effects. The simulator build is distinct from the signed device IPA.

Local fixtures exercise real relay/storage protocol and content hashes; they do not validate public TLS or upload-auth signatures.

### Android approval during native startup (release candidate 0.1.35)

The existing test for a device-approval link arriving during native startup exposed a path that queued the request until native initialization completed. The ordinary cold-start link path already displayed its confirmation before native initialization. The same early-prompt helper now handles a new link while startup is pending, preserving validation, explicit approval, cancellation, deduplication and deferred native dispatch.

The existing test was strengthened rather than duplicated: with a three-second injected native-start delay, it requires the prompt within one second of the actual new-intent callback, then verifies explicit approval and the resulting device roster. The old path failed the immediate-prompt assertion; the corrected path passed. Restoring the original ActivityScenario intent in a finally block also removed an unrelated forty-five-second failure-time teardown caused by the injected intent.

The final Android link and provider-sync check passed its unchanged fifteen-second authorization budget. The normal Android idle gate then passed at 2.94% average CPU with the original ninety-second warmup, sixty-second measurement, five-second interval and 5% limit. It collected eleven samples because polling takes time. The unsupported exact-count assertion was rejected; the successful production measurement and original failed private-wrapper evidence were retained without a repeat. This checks the instrumented Kotlin test shell with optimized Rust. The native library bytes matched the signed APK and app bundle, but this does not make the test shell identical to the signed production application.

## 2026-09-05 deterministic fixture waits

- Replaced fixed sleeps in the config-lock, keyed-task completion, and
  recursive file-rescan tests with explicit pending/completion checks and
  controlled filesystem modification times. No tests were removed.
- Five interleaved runs of the old and new CLI test binaries, running those
  three tests serially, reduced median wall time from 0.1212s to 0.0394s
  (67.5%). Median test-body time fell from 0.11s to 0.03s; these figures do not
  include compilation or claim a whole-suite speedup.
- Consolidated the release-workflow barrier fixture and replaced repeated
  `find`/`wc`/`tr`/`seq` processes with shell builtins. All 12 workflow tests
  pass; interleaved measurements did not establish a wall-time improvement.

## 2026-08-06 device-link and release-gate latency

- A real two-daemon approval completed in about 0.64s; the complete
  approval-plus-bidirectional-file scenario passed in 8.63s. The shared live
  matrix now applies an eight-second approval ceiling to every newly linked
  daemon instead of maintaining a second timing-only setup.
- The one-shot CLI/relay regression completed receipt application, durable ACK
  publication, owner restart, exact ACK consumption, and pending-receipt
  cleanup in 3.07s.
- A relay-and-Blossom-only regression linked an already-running unbound daemon,
  rebound its drive-root subscription, and exposed a file created before
  approval in 7.24s with zero direct FIPS connections.
- The provider stale-root retry regression passed five consecutive contention
  runs plus a clean follow-up. Approval in those runs completed in about
  0.23-0.52s while concurrent local and incoming roots both remained visible.
- The four-lane browser link matrix passed in about 1.4 minutes. Its two
  browser/browser flows took 22.8s and 22.4s end to end; a restarted browser
  joined a native owner with 24 prior key rotations in 36.5s, and the reverse
  native-joiner flow took 1.3s. Both measured approval phases stayed below
  ten seconds.
- Stubbing the workflow-contract lane inside the release-gate scheduler test,
  rather than recursively running that suite for each scheduler case, reduced
  the harness from about 11.25s to 2.38s. Removing two redundant live-daemon
  setups also shortens the real release gate while retaining the stronger
  combined timing and post-link assertions.
- The physical iOS/Android camera suite was structurally and build verified,
  but its runtime correctly skipped because no paired iOS device was online;
  no physical delivery timing is claimed.
- The shipped macOS UI journey passed on a remote macOS runner. Its two direct
  route preconditions took 2.74s and 2.20s; approval through authorization,
  direct FIPS, and durable ACK drain took 2.22s and 2.81s. The post-link
  provider write became visible in 4.00s.
- A short remote idle sample passed: the macOS app averaged 0.38% CPU and
  peaked at 0.97%; its daemon averaged 4.23% and peaked at 8.61%.
- The physical macOS/Android manual-entry matrix is not release-green. The
  earlier shipped confirmation submitted successfully, but a macOS-owner to
  Android-joiner run exceeded the strict 15s ceiling. After the delivery fixes,
  final reruns stopped before approval submission: first because the isolated
  macOS runner exhausted its build volume, then because Accessibility trust
  failed at harness preflight. Cleanup restored the Android device to direct
  connectivity and removed both test packages and all ADB mappings. No
  post-fix physical delivery timing is claimed.

## 2026-07-22 release-gate critical path

- A warm serial `verify-fast` profile took about 142s. Rust tests accounted
  for about 123s: workspace tests took 79s and the focused idrive command took
  44s. Running those independent Cargo lanes together passed in 27s warm wall
  time, versus about 46s warm serial time. The run shared Cargo artifacts and
  reported brief artifact/package-cache lock waits.
- The measurements were intentionally treated as directional: background VM,
  backup, and Rust activity made the host noisy. The release workflow now
  records grouped lane output so failures remain attributable even when work
  overlaps. After the scheduling change, the same fast tier passed in 31.3s
  wall time on the noisy host, about 78% below the measured serial baseline;
  a later fully warm validation passed in 23.8s, about 83% below the baseline.
- The full-gate topology also repeated native work: three macOS app builds,
  two iOS builds, three Android instrumentation launches plus a separate
  assemble, serial platform preflights, and serial five-host setup. The gate
  now builds each local native app once, overlaps independent device/host
  lanes, and reuses same-invocation local iOS/Android functional checks while
  retaining physical-iOS, Android-provider, idle-CPU, and cross-device sync
  coverage.

## 2026-06-23 macOS FileProvider provider-list CPU

- Reproduced the Finder CPU spike as FileProvider-triggered
  `idrive provider list` helper processes. The installed helper repeatedly
  measured about 1.54-1.55s real time and 1.40-1.42s user CPU for a read-only
  list of the live provider surface.
- The hot path built the merged provider view twice: once while materializing
  the visible root and again while building the timestamp index for list
  entries. Added a core helper that materializes the provider root from an
  already-computed merged view, then switched CLI and native provider list
  callers to reuse that view.
- Added macOS FileProvider cache invalidation keyed by the daemon
  `summary.provider_refresh_key`, with a local `updated_at` freshness check, so
  unchanged Finder enumerations do not spawn another helper after the old 1s
  TTL.
- Patched optimized helper timing on the same provider surface: three runs at
  about 0.08-0.10s real time and 0.03-0.04s user CPU. One debug-logging run
  retired about 0.87B instructions versus about 12.1B for the installed helper.

## 2026-06-23 provider write viewer-to-viewer latency

- Added an e2e latency probe that measures from a completed provider/viewer
  write on device A to the file becoming visible through device B's provider
  viewer. The first run showed the source daemon waiting for the old
  provider-root safety cadence: roughly 50-60 seconds across the matrix.
- Tightened provider-root notice handling so provider mutations ping a daemon
  loopback wake endpoint, with the config/provider filesystem watcher still
  active as an event source. The old 30s+ sweep remains only for the degraded
  case where the watcher cannot start.
- Verification command:
  `cargo test -p idrive --test daemon_sync_matrix live_daemons_provider_write_viewer_to_viewer_latency_probe -- --exact --nocapture`.
  Passing run measured about 0.13s, 0.14s, and 0.14s from source viewer completion
  to target viewer visibility across the three client hops.
- Isolated count-reaction probe used a throwaway `/tmp/iris-drive-latency.*`
  config/data dir, not the user's FileProvider/CloudStorage directory. After
  skipping the full provider-tree placeholder preflight for normal non-empty
  writes, one provider write completed in 58 ms and the temp daemon status
  file count changed in 69 ms.

## 2026-06-22 macOS roster/FIPS status CPU check

- Reproduced high CPU in the macOS app/daemon after app-key approval and
  remote device offline states. Samples showed repeated profile roster
  projection/signature verification from UI refresh, direct-root subscription,
  provider-root polling, and app-key roster resend paths.
- Added config/projection caches, bounded app-key roster retries, and live
  transport filtering for FIPS online status. Rebuilt and relaunched the macOS
  app locally.
- Final live check after warmup: app mostly idle with short refresh work,
  daemon around single-digit CPU, user-facing roster showed only the local app
  online and remote devices offline. Focused core/app-core/idrive tests passed.

## Physical iOS debug probe completion deadline

The instrumented physical iOS probe installed and launched, but no fresh result file appeared within its existing host polling window. A later bounded read confirmed that the debug action had created its isolated profile and the app was still running. The initial cleanup assertion incorrectly matched an undecoded device executable URL; the raw receipt was preserved, rejected, and superseded by an exact decoded-path/PID cleanup check. These observations do not identify the WebKit or gateway operation that stalled.

Source review found that the debug WebView timeout itself awaited JavaScript and screenshot callbacks, so it could not guarantee completion when a callback remained pending. The debug probe now uses its configured 30-second application budget once for the complete result, retaining the host's existing 10-second copy grace. Expiry synchronously publishes one failed result, cancels the work, and closes the WebView. Late callbacks cannot publish a second result, reload the page, or save a screenshot. Fully completed results before the deadline retain the existing content checks. A page that becomes inspectable only at the former later WebView timeout is now a timeout failure; the deadline is not extended to salvage that partial result.

The existing gateway XCTest class gained four focused cases covering a withheld capture callback, repeated expiry and late completion, a valid completion before expiry, and the configured timer. Against the extracted no-overall-deadline behavior, eight tests ran and three new cases failed (six assertions); the guarded run took 39.085 seconds. The initial implementation passed all eight cases in a 10.329-second guarded run. After adding the late-callback side-effect guards, all eight cases passed again in 22.311 seconds; the test assertions themselves took 0.034 seconds. Both successful guards verified process cleanup. This verifies the completion mechanism used by the debug probe, not reproduction of the physical device's original stall. All runtime edits are within existing DEBUG sections; shipping source outside those sections, Rust dependencies, versions, and the signed release artifacts are unchanged.

## Five-daemon fixture storage and watchdog cleanup

The release workload used five daemon roles: Linux, Windows and macOS guests plus two local macOS CLI fixtures. An initial run completed manual approval but failed reverse-link readiness. The two local CLI fixtures reported a generic direct-FIPS startup error; their inner error chains were not retained. A separate read-only investigation found an invalid semaphore reference in the existing shared local storage environment. Using the supported data-directory selector, both local fixtures were moved to one fresh shared pool inside the last local role's owned temporary base. Normal configuration and identity selection stayed unchanged; the existing storage and its holder were preserved. This establishes a test setup correction, not the discarded error's exact cause.

With the isolated pool, both desktop approval directions, direct FIPS and durable acknowledgements passed. The reverse approval completed in 13.587 seconds within the existing 15-second bound. Merge, create/edit/rename/delete, nested changes, file-type replacement, restart recovery, concurrent edits, many small files, the large-file transfer and the final online roster all passed. Delete propagation took 23.081 seconds under the unchanged convergence budget. After the original 180-second settling period, each daemon provided twelve samples over 60 seconds. Average CPU values were 3.33%, 7.02%, 5.01%, 4.81% and 3.33%, below the existing 10% average limit. The two local roles are desktop CLI fixtures; these measurements do not substitute for physical mobile evidence.

The workload child exited successfully, but its outer guard returned 125 after 818.766 seconds because a process group remained. That raw result is retained. The guard reaped the group without escalation, and a separate 1.506-second scoped audit confirmed that all owned workload processes, directories and mounts were absent. The fresh shared pool's own absence receipt also passed.

A focused check of the actual timeout helper reproduced an orphaned watchdog sleep after a successful command, a command exiting with status 23, and a timeout. The failing guard took 2.038 seconds. The watchdog now terminates and reaps its own timer jobs while preserving command status, timeout escalation and prompt completion. The same three cases then passed in a 1.844-second guarded run with no survivors, and an unrelated sibling remained alive. The original full-run guard did not retain the leftover member's identity, so this is a proven cleanup defect and correction rather than retrospective proof of that exact member. The passed workload and idle measurements were not repeated for teardown.

The portable harness selects the last owned POSIX local role for its shared pool, applies the selector only to local child commands, and leaves host layouts without local roles unchanged. Four focused helper cases, shell syntax and diff checks passed in a separate 0.179-second guard. Only test scripts and this experiment record changed; the frozen shipping runtime and package provenance remain unchanged.

## 2026-10-19 Android candidate idle attribution

An earlier 0.1.38 candidate passed the physical Android idle gate at 4.03% average and 7.16% peak CPU, after the original 90-second warmup and 65-second sample, against the unchanged 5% average ceiling. All twelve intervals retained the same PID, bound before measurement to the exact installed APK hash. Approval completed in 5,330 ms against the existing 15,000 ms limit and provider sync passed. This measured the instrumented Kotlin shell with optimized Rust; it is not a measurement of the signed production application. The prior APK, profile and running state were restored and byte-verified.

An earlier canonical run failed at 6.58% average and 8.62% peak CPU. The provider smoke reinstalls and relaunches the APK, removing process-only linking-fixture overrides, so the following idle run uses ordinary network settings after the local fixture services stop. External service maintenance also overlapped that earlier window. The failed measurement remains valid evidence; these differences and the later passing stable-network window do not identify its cause.

A same-process diagnostic compared two roughly 20.4-second windows, measuring 5.88% total surviving-thread CPU with the owner and local services alive and 8.61% after they stopped. Two Tokio workers accounted for 4.16% and 5.77%, respectively. Thread snapshots took 0.38–0.45 seconds and used host monotonic midpoints. A separate 19.93-second stack sample recorded 118 samples without loss at 99 Hz, including FIPS receive, dataplane, allocation, scheduling and a WebSocket seed dialer. The stack percentages overlap and cannot be added. These short, ordered diagnostics do not establish causality or replace the canonical gate.

Inspection established that disabling UDP bootstrap hints leaves independent default WebSocket seeds enabled. The Android debug intent accepts only `IRIS_DRIVE_*` keys, so it cannot set the existing `IRIS_FIPS_WEBSOCKET_SEED_URLS` override. The diagnostics therefore were not wholly private-network observations, despite their local owner and relay fixtures. Embedded hashtree FIPS was correctly disabled. The final canonical measurement also used default public WebSocket seeds; no production code or network configuration was changed to achieve its passing result.

Two initial diagnostics stopped before measurement because of shell quoting and a shell-input timeout. A read-only probe established the working argument format and that the app UID cannot read `/proc/uptime`; the corrected collector retains raw thread counters and collection durations. A later acceptance attempt stopped before sampling because evidence code shadowed a receipt variable; its binding expression was checked before the successful retry. Every attempt restored and verified the previous installation, data and running state. Raw failed and passing evidence remains in the task's private working directory.


The later storage/relay candidate used LMDB 0.2.91 and relay 0.1.15, with the same FIPS 0.4.95 and Tokio dependency checksums. All ten interface tests and ten fixture uploads passed. A private owner fixture still included default public relays; using the previously qualified local-only owner fixture restored the complete four-block/six-event handoff and 5,332 ms approval. Provider access and the original screenshot passed. The original 90-second warmup and 65-second normal-public-network idle sample then failed at 6.68% average and 9.64% peak CPU against the 5% average limit, with the same installed APK and PID. The prior APK, data and running state were restored and verified after both attempts. The passing interface tests are bound to the exact application and instrumentation hashes and were not repeated for the fixture correction.

Published source inspection confirms that FIPS 0.4.95 still performs a zero-duration discovery sleep, while FIPS 0.4.106 contains the later fix that waits directly for work and includes its deterministic idle-wakeup regressions. No dependency tests were executed by this source inspection, and the known defect does not establish the cause of the measured CPU difference. The proposed coherent dependency update keeps the verified storage and relay fixes and moves to the published modern FIPS cohort. It requires fresh runtime products and the unchanged physical idle gate; no threshold or network override is relaxed.

## 2026-10-19 Mac candidate acceptance

The exact 0.1.38 candidate passed the existing macOS device-link journey with the new state-lock and approval-durability fixes. Cancel and reopen, explicit approval, authenticated transport, durable acknowledgements and post-link provider exchange passed. The external joiner drained its acknowledgement in 842 ms, GUI approval reached the external joiner in 2,131 ms, and the subsequent provider write became visible in 2,530 ms. The approval limit remained 15 seconds. The guarded run completed in 60.273 seconds and all owned processes were reaped.

The optimized Release build passed the canonical idle check after its original 60-second warmup: thirteen samples over 65 seconds measured 0.27% average app CPU (0.59% peak) and 1.14% average daemon CPU (1.58% peak), below the existing 5% and 10% average ceilings. The guarded run completed in 135.291 seconds. Both test bundles came from the same clean source and verified hosted archives; identical bundled CLI copies were signed once and relinked, then their shared inode, bytes and enclosing bundle signatures were verified. These ad-hoc test checks do not replace final signed-package validation. Separate visible-interface capture remained incomplete: the VM displayed pending Local Network prompts, and capture over SSH returned no display image. Both capture attempts stopped their isolated app and daemon successfully; neither is counted as visual acceptance.

## 2026-11-18 Native bridge reads under cache pressure

Two Linux test builds used the same Drive source, Rust toolchain and unoptimized
Cargo profile. The patched build overlaid the reviewed Hashtree 0.4.6 cache fix.
Each cold run used a fresh native profile in the same two-CPU Linux guest. A
loopback supplier served 32 deterministic 512 KiB blobs. The test fetched and
verified a 16-byte range from each through the native bridge, measured latency
and daemon CPU, and counted full upstream bodies. The warm run repeated the
ordinary four-request batches in the same profile. The cold pressure run used
32 requests with one write permit and a 1 ms write admission deadline.

| Run | Exact ranges | Batch | Daemon CPU | Peak RSS | Upstream |
| --- | ---: | ---: | ---: | ---: | ---: |
| Baseline, ordinary cold | 32/32 | 1482 ms | 2160 ms | 191 MiB | 16 MiB |
| Patched, ordinary cold | 32/32 | 1875 ms | 2920 ms | 184 MiB | 16 MiB |
| Baseline, ordinary warm | 32/32 | 49 ms | 80 ms | 191 MiB | 0 |
| Patched, ordinary warm | 32/32 | 114 ms | 160 ms | 187 MiB | 0 |
| Baseline, pressure cold | 13/32 | 1243 ms | 1660 ms | 203 MiB | 16 MiB |
| Patched, pressure cold | 32/32 | 2216 ms | 3130 ms | 198 MiB | 16 MiB |

The baseline returned 19 HTTP 503 responses under pressure. The revised bridge
returned every correct range while skipping 14 cache writes. An earlier draft
skipped writes immediately when busy and re-fetched 15 blobs during its ordinary
warm run. The configured admission deadline now allows ordinary reads to warm
the disk cache. The revised pressure run used more CPU and completed 19 more
reads. Two further ordinary comparisons alternated order and returned every
range with zero warm transfers in all four runs. Across the three matched
pairs, median cold batch time was 1721 ms before and 1875 ms after. Median warm
batch time was 69 ms before and 86 ms after. Median cold daemon CPU was 2390 ms
before and 2730 ms after. Median warm daemon CPU was 110 ms before and 130 ms
after. These measurements establish fixture behavior on unoptimized builds
under Linux emulation. Optimized package measurements use a separate set of
receipts.

The equivalent optimized 0.1.47 package runs used the same guest and workload.
The retained package had an older transport dependency. Both packages returned
all 32 ranges in ordinary cold and warm workloads, fetched 16 MiB when cold and
made no upstream requests when warm. With the 0.4.7 crate, cold batch time was
367 ms versus 326 ms, p95 was 136 ms versus 135 ms and daemon CPU was 290 ms
versus 260 ms. Warm batch time was 29 ms versus 32 ms, p95 was 4 ms versus 6 ms
and daemon CPU was 20 ms for both. During forced pressure, the retained
package returned 13 exact ranges and the 0.4.7 package returned 32. These
optimized measurements are one comparison pair per workload.

The optimized 0.4.7 and 0.4.8 candidates changed just the Hashtree CLI pin.
Both returned all 32 ranges in each workload. Both fetched 16 MiB cold and
zero bytes warm. Ordinary cold batch time was 309 ms before and 329 ms after,
with p95 latency of 120 ms and 129 ms and daemon CPU time of 260 ms and 290 ms.
Warm batch time was 28 ms before and 25 ms after, with p95 latency of 7 ms and
5 ms and daemon CPU time of 30 ms and 20 ms. Under pressure, batch time was
357 ms before and 363 ms after. Daemon CPU time was 250 ms and 240 ms, and peak
RSS was 128 MiB and 124 MiB. These are single serialized workload pairs.

## 2026-11-24 Hosted iOS approval observer and physical provider readback

Two 0.1.50 release-gate failures were harness races, not product latency.

Hosted `ios-check` failed "linked CLI device did not apply the iOS approval
within 15 seconds" in four of eight reverse approval phases across four runs
and two commits. In every failing phase the iOS owner published its roster
ops and approval receipt to the local relay within 0.1 s of the persisted
approval. The native audit's late `approval_receipt_received` entries were the
app reading its own receipt back after a relaunch. The host observer ran the
linked CLI's one-shot `sync --timeout 2`, the owner relaunch (`xcrun simctl
launch`) and the authorization check in one loop. When the approval landed
after a sync's fetch, the next sync waited behind `simctl launch`, which held
through XCTest teardown. The app came back 7.5 to 8.2 s after xcodebuild
exited, 12 to 13 s after approval. In one phase the linked CLI applied the
approval 0.3 s after that relaunch, past the deadline. Passing phases were
the ones where an in-flight sync fetched the approval before the loop
reached `simctl launch`.

The linked CLI now runs as a daemon with open relay subscriptions, the
product behaviour while awaiting approval. The observation loop reads only
local status and the relaunch runs in its own loop. On this Mac with the
0.1.50 CLI and the local relay, the linked daemon was authorized 0.81 s
after the approve command started while a stub relaunch stayed blocked. A
one-shot sync after approval took 4.1 s under load average 80, and a daemon
applied the approval 0.115 s after the approve command returned.

The physical gate read an iPhone file through the Android DocumentsProvider
once the provider listed it. Listing proves metadata, not bytes. `am
instrument` force-stopped the syncing Drive app 4 s after the iPhone save, and
the native provider read only uses local storage, so the 45 s read never got
bytes. The test reported that as `actual.length=0`. The gate now waits until
the running app reads the expected SHA-256 through the native provider (debug
action `dump-provider-read`) before instrumenting, and the test reports a
never-read file with its last failure, apart from wrong or empty bytes.

Results. Two consecutive hosted `ios-check` runs with the new observer passed
against the same 0.1.50 build that had failed. The linked device applied the
approval 4.7 and 2.6 s after it in the first run, and 3.8 and 1.8 s after it
in the second; the host saw the receipt consumed within 5.1 s. Simulator boot
took 115 and 102 s and the GUI linking phase 28 and 27 min, inside the 40-min
budget. One earlier run failed before the observer, with XCTest "Timed out
while acquiring background assertion" on a slow runner. The physical USB suite
(iPhone and Pixel, four directions) passed with approvals in 4.7 to 8.4 s.
Android stored each peer file locally 0.16 to 0.26 s after the readback started.

## 2026-11-25 Share sheet and Files listing while a linked device's root is in flight

Five earlier physical gate runs failed at "iOS did not open the share
extension and verify its destination file" (three in the first iOS-owner
direction, one in the manual iOS-owner one, one Android-owner): the sheet stayed
on "Drive folders haven't finished syncing", which it shows only for a
`Missing chunk` error from the provider listing. Sync records a linked
device's new root before its blocks arrive, and on iPhone only the app
downloads them; it is suspended while the share sheet or Files is in front.
The extensions logged nothing, and `devicectl` may not read the app group, so
a scratch-only hosted test copied the extensions' log and Drive config into
the app's Documents after each run. On a build with the new logging, the Files
extension failed twice in one direction: once on an Android root about 2 s
after the relay announced it (the app fetched it 5.8 s after the announcement,
after its 3 s direct attempt), and once on a block of an Android root received over the
direct FIPS transport. That block never reached the file service; Android's
merged roots travel only that way, and in every observed run Android
published no relay root before the iPhone's share.

Two changes in the shared core. A provider listing that hits a missing chunk
now builds the merged view through a store that fetches the blocks it reads
from the file service and keeps them (folders and metadata, not file bytes),
then lists again; a failed download keeps the `Missing chunk` message so the
share sheet keeps waiting, and says why (a 404 reads differently from an
unreachable server). A root received directly from a device is recorded only
once its blocks are here, since that device is their only source.

Device runs also showed three harness effects. A physical-test app built
from the release sources must keep the test File Provider domain and display
name ("Iris Drive Test"); otherwise Files browses a stale domain. Streaming
the device syslog during a run slowed app launches from 4.4 to 8-20 s, which
pushed the manual direction past its 30 s marker budget. In the manual
direction, typing the first character inserted the "not a complete request"
row below the field, and XCUITest keystrokes sent while it animated in were
lost (the recording showed `htt//drive.iris...`), in three of five runs. The
iPhone now shows that hint once typing stops, as Android checks on submit,
and the test retypes a field that still lost input.

Once listing fetches only folders, the app can show a peer's new file before
it has downloaded the bytes, and the test backgrounds it for Files. The
host's final byte check ran after the linking test, whose USB listener is the
iPhone's only route to the file service, so opening the file could not
download it (one run, Android's manual file). The byte check now starts the
same listener, so it exercises the download on open that a person gets.

Results. With both changes, the two QR directions passed in all nine device
runs on the earlier Android build, including every share sheet and Files
check. The manual direction failed twice on the syslog slowdown and three
times on lost keystrokes. With the Android app rebuilt with both changes, the
hint shown after typing and the byte check's USB route, the last two runs
passed all four directions; one run before them stopped at the start when the
runner's USB listener could not bind its ports.

## 2026-11-26 Native listing scaling, streaming large-file I/O, and Blossom/FIPS block sync

Three user-visible bottlenecks and one latent sync bug were measured and fixed
on `--release` builds (Apple Silicon macOS, on-disk `FsBlobStore`, isolated
temp dirs):

1. **Native/mobile folder listing and Share Sheet path resolution (`iris-drive-core`, `iris-drive-app-core`, `idrive`)**
   - *Root cause*: `native_provider.rs` called `provider.item(&child.id)` for every
     child returned by `list()`, re-reading, decrypting, and decoding the parent
     directory tree node $N+1$ times ($O(N^2)$ in folder size). Share Sheet
     destination resolution (`native_provider_resolve_path`) also walked the
     entire Drive instead of only the target folder. Listing and timestamp
     projection were duplicated between `iris-drive-app-core` and `idrive`.
   - *Fix*: Unified into single-pass `list_provider_entries` and
     single-directory `list_provider_dir_entries` in `iris-drive-core::provider::list`,
     reading each directory block once and removing the duplicated copies.

2. **Large-file provider read/write/import memory and encrypted range reads (`hashtree-provider`, `iris-drive-core`, `iris-drive-app-core`, `idrive`)**
   - *Root cause*: Opening a file through the native/CLI provider read the whole
     plaintext into a `Vec<u8>` (~2.1× file size peak RSS, risking OOM kills in
     iOS File Provider / Share extensions). `idrive provider write` and
     `idrive import` buffered files >2 MiB whole in RAM. `HashTreeProviderFs::read`
     decrypted the entire file on encrypted range reads instead of reading only
     overlapping chunks. Aligning workspace `sha2` to the already-locked `0.11.1`
     also enabled hardware SHA-256 on streaming file writes/imports.
   - *Fix*: Added atomic streaming `HashTreeProviderFs::read_file_to_path` and
     `read_provider_file_to_path`; switched encrypted `HashTreeProviderFs::read`
     to `read_file_range_cid` + `get_size_cid`; switched `idrive provider write`
     and `index_dir_inner` (>2 MiB files) to streaming `put_stream` with
     on-the-fly SHA-256.

3. **Blossom/FIPS live-sync tree traversal, batch checks, and fanout-folder sync bug (`iris-drive-core`, `idrive`)**
   - *Root cause*: `collect_live_sync_hashes` traversed directories and file
     entries serially (defeating concurrency for multi-file downloads), read and
     AES-GCM decrypted every 2 MiB leaf blob even for local-only uploads/checks,
     and flattened `tree.list_directory` without recording internal
     `LinkType::Fanout` / legacy `_chunk_<N>` directory pages (causing folders
     with >174 entries to omit internal fanout blocks during Blossom upload).
     `blossom_sync::upload_tree` uploaded blocks one by one without batching
     `POST /upload/check`.
   - *Fix*: Replaced recursive sequential traversal with a bounded concurrent
     `FuturesUnordered` frontier walker (`LIVE_SYNC_BLOCK_CONCURRENCY = 8`) that
     includes internal fanout pages and offers
     `collect_live_sync_hashes_without_leaf_reads` for local upload/check/verify
     paths. `upload_tree` now issues one batch `POST /upload/check` (when
     blocks exceed one concurrent wave, >8 blocks) to skip unchanged blocks
     without reading their bytes from disk, verifies `store.has()` locally, and
     uploads missing blocks concurrently.

### Results (`--release`, comparable before/after)

| Flow & workload | Before | After | Change |
|---|---:|---:|---:|
| `native_provider_list` (1,100 files, 1,000 in `Photos/`, median of 5) | 4,365 ms | 6 ms | **727× faster** (−99.9%) |
| `native_provider_resolve_path` (`Photos`, median of 5) | 1,915 ms | 5 ms | **383× faster** (−99.7%) |
| `idrive provider list` (1,100 files, full CLI process, median of 5) | 32.8 ms | 17.8 ms | **1.8× faster** (−45.7%) |
| `HashTreeProviderFs::read` (4 KiB range in 64 MiB encrypted video, median of 5) | 93 ms | 1 ms | **93× faster** (−98.9%) |
| `idrive provider read` (128 MiB video, wall / peak RSS) | 317.9 ms / 273.9 MiB | 136.9 ms / 17.9 MiB | **2.3× faster, 15.3× less RAM** (−93.5% RSS) |
| `idrive provider write` (128 MiB video, wall / peak RSS, default 64 MiB batch) | 739.4 ms / 278.3 MiB | 318.3 ms / 91.5 MiB | **2.3× faster, 3.0× less RAM** (34.7 MiB with 8 MiB mobile batch) |
| `idrive import` (128 MiB video, wall / peak RSS, default 64 MiB batch) | 472.0 ms / 146.3 MiB | 301.1 ms / 89.5 MiB | **1.6× faster, 1.6× less RAM** (34.7 MiB with 8 MiB mobile batch) |
| Blossom `initial_upload` (100×4 KiB + 32 MiB video, 128 blocks, 20 ms RTT, standard) | 8,346 ms | 550 ms | **15.2× faster** |
| Blossom `incremental_edit` (1 file edited, 130 blocks, 20 ms RTT, standard) | 9,064 ms | 476 ms | **19.0× faster** |
| Blossom `download_tree` (130 blocks, 20 ms RTT) | 7,749 ms | 596 ms | **13.0× faster** |
| Blossom `initial_upload` (128 blocks, 20 ms RTT, `/upload/check` server) | 7,083 ms | 545 ms | **13.0× faster** |
| Blossom `incremental_edit` (1 file edited, 130 blocks, 20 ms RTT, `/upload/check` server) | 5,980 ms (114 PUTs, 430 KB) | 48 ms (5 PUTs, 3.5 KB) | **125× faster, 124× less upload traffic** |

Reproducible probes:
- `cargo test --locked --release -p iris-drive-app-core --lib native_provider_list_and_range_read_probe -- --ignored --nocapture`
- `cargo test --locked --release -p iris-drive-core --lib blossom_tree_sync_scaling_probe -- --ignored --nocapture`
- Note: initial Blossom numbers are measured against a real loopback HTTP server
  with fixed 20 ms per-request RTT; real WAN latency and bandwidth variance will
  scale proportionally with RTT and concurrency (8).

The November 26 measurements above used the workloads and builds listed in the
table. The later compatibility review found that a directory can name a chunked
file as a Blob even when its encoded manifest and file content have the same
length. Local sync now inspects those ambiguous named blocks. File chunks with
matching sizes still use the metadata-only check. The client used in the experiment already split HTTP presence checks at
10,000 hashes. Those checks can see disposable cached content. Drive now
submits signed uploads for every backup block so an authorized account can
establish ownership. This also removes the older large-block HEAD shortcut
from this path. The table records the earlier implementation; its incremental
upload traffic and timing figures do not apply to signed uploads of all blocks.
Platform performance qualification for the revised paths is open.

## 2026-12-02 — Validation, test-suite, and release build speedups

### Scope & bottlenecks found

1. **Unoptimized leaf crypto in dev/test builds & redundant config sidecar I/O (`Cargo.toml`, `iris-drive-core`)**
   - *Root cause*: `Cargo.toml` had no `[profile.dev.package.*]` overrides, so every debug/test Schnorr sign/verify (`secp256k1-sys` / `secp256k1`), NIP-44 cipher, FIPS Noise handshake, and CHK block encrypt/hash ran at `-O0` (~80% of CPU in `shares::devices_tests`). In addition, `save_profile_roster_events` unconditionally ran `atomic_write` (two `F_FULLFSYNC` flushes on macOS APFS) on every `AppConfig::save()` even when `profile-roster-events.json` was byte-identical, and `load_profile_roster_events` re-parsed and Schnorr-verified sidecar events already present in `account.profile_roster_ops`.
   - *Fix*: Added `opt-level = 3` for 18 leaf crypto crates under `[profile.dev.package.*]` (no effect on `--release` builds), skipped rewriting `profile-roster-events.json` when unchanged, and skipped re-verifying already-loaded sidecar event JSONs while preserving full verification in `sync_app_keys_from_profile` and repair of corrupted sidecars.

2. **Temporary FIPS endpoint leaks & needless waits in unit/CLI tests (`iris-drive-core`, `idrive`)**
   - *Root cause*: `network_sync::download_roots`'s `StartTemporary` branch started a temporary FIPS endpoint without calling `shutdown()` after downloading, leaking worker threads and sockets. Relay+Blossom share tests (`shares::devices_tests`, `shares::link_tests`) used `sync_once` (which started temporary FIPS endpoints and waited 3 s per root for nonexistent FIPS peers before falling back to local Blossom), and `cli_e2e` did not isolate FIPS discovery env vars. Several core/CLI tests also waited on full production timers (8 s / 3 s `PubsubRootResolver` windows, 5 s `BOOTSTRAP_STREAM_LIFETIME_MS`, 4 s `DelayedStore` sleep, 2 s negative `query_timeout`).
   - *Fix*: Added `fips.shutdown().await` after temporary FIPS downloads in `network_sync.rs`; switched `shares::devices_tests` and `shares::link_tests` to `NetworkSyncOptions::without_direct_fips_download()`; isolated FIPS env vars in `cli_e2e`; replaced fixed sleeps with deterministic coordination (`watch` release channel in `delayed_blob`, `DriveControlRuntime::bind_with_lifetime` in `fips_sync::tests::control`, readiness waits + short retryable resolve windows in `updater::pubsub::tests` and `release_head_replay`, 500 ms negative `query_timeout` in `peer_announcements`).

3. **Redundant `daemon_sync_matrix` tests & serial execution (`idrive`, `scripts/verify.sh`, `scripts/lib/cargo-test-bins.py`)**
   - *Root cause*: `daemon_sync_matrix` ran 31 tests serially (`--test-threads=1`, 402.7 s total) because `SyncCluster` shared the default loopback rendezvous port. It also included strict-subset duplicate tests (`provider_visibility_tests::live_daemons_provider_add_appears_on_all_connected_devices`, `live_daemons_initial_merge_existing_trees_from_both_peers`, `live_daemons_link_in_eight_seconds_and_exchange_post_approval_edits`), five separate 3-VM Seafile cluster boots (including a duplicate `single_operation_chain`), serial 2×17 s idle-CPU samplers in `relayless_tests`, a 250 ms poll interval, and an extra `idrive status` + full worktree refresh on every provider mutation. `verify.sh` also spawned all 15 Rust fast test binaries simultaneously, amplifying APFS `F_FULLFSYNC` contention.
   - *Fix*: Deleted the three strict-subset tests and consolidated the five Seafile 3-VM tests into two balanced 3-VM tests without losing unique file/directory/case/empty-dir/alternate-origin coverage (31 → 25 tests); gave each `SyncCluster` its own ephemeral `IRIS_DRIVE_FIPS_LOCAL_RENDEZVOUS_ADDR` with LAN multicast disabled; switched `LIVE_DAEMON_TEST_LOCK` to a `RwLock` (shared reads for isolated clusters, exclusive write for idle-CPU/latency/bench tests) and bounded `daemon_sync_matrix` to `--test-threads=5`; parallelized both `idle-cpu-gate.sh` samplers in `relayless_tests`; reduced `POLL_INTERVAL` to 50 ms; read `status_current_root` in-process and deferred `refresh_view_until_available` to convergence checkpoints; trimmed default `reconnect` file counts (`4/8/8` → `2/3/3`, env overrides preserved); grouped `verify-fast` Rust binaries into 3 balanced lanes (`iris_drive_core-lib`, `idrive-bin`, and remaining binaries).

4. **Hosted & local release build deduplication (`scripts/local-release.mjs`, `.github/workflows/release-products.yml`, `linux/Cargo.lock`)**
   - *Root cause*: `buildLinuxArtifacts` compiled the shared ~550-crate Rust dependency graph twice (`target/x86_64-unknown-linux-gnu/release` for `idrive`, then an unshared `linux/target/release` for `linux/Cargo.toml`), and `release-products.yml` cached both `source/target` and `source/linux/target`. Android hosted builds installed unused `libdbus-1-dev` and `protobuf-compiler` apt packages and did not cache `~/.gradle/caches`. Local Zapstore publish copied the APK instead of hardlinking when on the same filesystem.
   - *Fix*: Aligned `rustls-webpki` (`0.103.16`) and `webpki-roots` (`1.0.10`) in `linux/Cargo.lock` with root `Cargo.lock`; updated `buildLinuxArtifacts` to share `CARGO_TARGET_DIR` and `--target x86_64-unknown-linux-gnu` across `idrive` and `linux/Cargo.toml` and stage both binaries into `linux/target/release/` for `cargo deb --no-build`; removed duplicate `source/linux/target` cache entries, trimmed `libdbus-1-dev` and `protobuf-compiler` from Android's apt package list, and added `~/.gradle/caches` caching for Android in `release-products.yml`; reused hardlink-with-copy-fallback (`linkOrCopyFile`) for Zapstore APK staging.

### Measured results (warm shared `CARGO_TARGET_DIR`, Apple Silicon macOS)

| Validation suite / test | Before | After | Change |
|---|---:|---:|---:|
| `just verify-fast` (warm wall time) | 39.62 s | 24.19 s | **1.64× faster** (−38.9%) |
| `idrive-bin` standalone (233 unit tests) | 20.92 s | 6.09 s | **3.44× faster** (−70.9%) |
| `iris_drive_core-lib` standalone (774 → 775 unit tests) | 17.34 s | 9.23 s | **1.88× faster** (−46.8%) |
| `iris_drive_app_core-cdylib` standalone (135 unit tests) | 5.34 s | 4.31 s | **1.24× faster** (−19.3%) |
| `shares::devices_tests::a_folder_joined_...` standalone | 13.09 s | 1.90 s | **6.89× faster** (−85.5%) |
| `cli_e2e` (72 tests) | — | 8.41 s | Verified clean & FIPS-isolated |
| `daemon_sync_matrix` (31 → 25 tests) | 402.68 s (`-j 1`) | 116.23 s (`--test-threads=5`) | **3.46× faster** (−71.1%, −4m 46s) |

Hosted Linux/Android CI timing improvements (`buildLinuxArtifacts` shared `CARGO_TARGET_DIR` eliminating duplicate ~550-crate compilation, `~/.gradle/caches` caching, and trimmed Android apt deps) will be observed on the next `release-products.yml` workflow run.

## 2026-12-03 — macOS installer & bundle size reduction

### Root causes measured on v0.1.54 macOS arm64 artifacts

1. **Three copies of the full Rust stack inside `Iris Drive.app`** (343 MiB uncompressed → 138.0 MB `UDZO` DMG, 124.7 MB `.app.tar.gz`):
   - `Contents/MacOS/Iris Drive` statically linked `libiris_drive_app_core.a` (146.0 MiB raw, 50.9 MiB `__LINKEDIT`).
   - `Contents/MacOS/idrive` (98.2 MiB raw, 22.5 MiB `__LINKEDIT`).
   - `Contents/PlugIns/IrisDriveFileProvider.appex/Contents/MacOS/idrive` (98.2 MiB raw duplicate of `idrive` for sandboxed FileProvider subprocesses).
2. **Missing `[profile.release]` in `Cargo.toml`**: Cargo defaulted to `lto = false`, `codegen-units = 16`, `opt-level = 3`, `strip = "none"`, producing ~16 MiB of `core::ptr::drop_glue` per binary and 95.9 MiB of unstripped `__LINKEDIT` symbol tables across the bundle.
3. **Missing macOS linker dead-code stripping & incomplete symbol stripping**: `macos/project.yml` left `DEAD_CODE_STRIPPING = NO` on macOS Release targets, and `scripts/macos-release-binaries.mjs` only ran `strip -S` on `Iris Drive` / `IrisDriveFileProvider` and did not strip `idrive`.
4. **Legacy `UDZO` (zlib) DMG format**: `scripts/macos-release-dmg.mjs` used `-format UDZO` despite a macOS 14.0 deployment target (`ULMO`/LZMA is supported natively since macOS 10.15).

### Changes applied

- Added `[profile.release]` (`opt-level = "s"`, `lto = "thin"`, `codegen-units = 1`, `strip = "symbols"`) to `Cargo.toml` while preserving `opt-level = 3` for the 18 leaf crypto crates.
- Enabled `DEAD_CODE_STRIPPING = YES` in `macos/project.yml` Release configs, switched `scripts/macos-release-binaries.mjs` to `strip -x` (and `strip` on the CLI launcher), and switched `scripts/macos-release-dmg.mjs` from `UDZO` to `ULMO`.
- Exposed `idrive` CLI + in-process `provider` runner as a library crate (`crates/iris-drive-cli/src/lib.rs`, removing unused `iris-drive-app-core` dep) and combined them with `iris-drive-app-core`'s C ABI in a single shared `crates/iris-drive-macos-core` cdylib (`Contents/Frameworks/libiris_drive_macos_core.dylib`, `@rpath` install name).
- Switched `Iris Drive`, `IrisDriveFileProvider.appex` (calling `iris_drive_macos_provider_run_json` in-process instead of spawning a duplicate `idrive`), and a tiny 33 KiB `Contents/MacOS/idrive` C launcher (`macos/Launcher/idrive_launcher.c`) to share that single framework dylib (`@loader_path/../Frameworks` and `@loader_path/../../../../Frameworks`), while keeping standalone `idrive-*.tar.gz` self-contained.

### Measured results (macOS arm64 Release)

| Artifact / component | Before (v0.1.54) | After | Change |
|---|---:|---:|---:|
| macOS installer (`.dmg`) | 138.0 MB (131.6 MiB, `UDZO`) | **14.8 MB** (14.1 MiB, `ULMO`) | **9.3× smaller** (−89.3%) |
| macOS auto-updater (`.app.tar.gz`) | 124.7 MB (118.9 MiB) | **18.0 MB** (17.2 MiB) | **6.9× smaller** (−85.6%) |
| Installed `Iris Drive.app` on disk | 343 MiB | **41 MiB** | **8.4× smaller** (−88.0%) |
| `Contents/MacOS/Iris Drive` | 146.0 MiB | **1.5 MiB** | −99.0% |
| `Contents/MacOS/idrive` | 98.2 MiB | **33 KiB** | −99.97% |
| `appex/Contents/MacOS/idrive` | 98.2 MiB | **removed (0 B)** | −100% |
| `Contents/Frameworks/libiris_drive_macos_core.dylib` | — | **39 MiB** | 1 shared runtime |
| Standalone CLI (`idrive-aarch64-apple-darwin.tar.gz`) | 38.3 MB (98.2 MiB raw) | **17.1 MB** (40 MiB raw) | **2.2× smaller** (−55.4%) |
