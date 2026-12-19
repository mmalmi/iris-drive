import AppKit
import Foundation

enum IrisDriveScreenshotFixtures {
    static var enabled: Bool {
        #if DEBUG
        let arguments = Set(CommandLine.arguments)
        if arguments.contains("--iris-drive-screenshot-fixture")
            || arguments.contains("--iris-drive-fixture-mode") {
            return true
        }
        return environmentFlag("IRIS_DRIVE_MACOS_SCREENSHOT_FIXTURE")
            || environmentFlag("IRIS_DRIVE_MACOS_FIXTURE_MODE")
        #else
        return false
        #endif
    }

    static var mirroredFolders: [MirroredFolder] {
        [MirroredFolder(id: "fixture", source: "iCloud Drive/Documents", destination: "iCloud/Documents",
                        bookmark: nil, due: false, running: false,
                        last_run: .init(finished_at: Date().addingTimeInterval(-60).timeIntervalSince1970,
                                        copied: 3, unchanged: 18, pending: 1,
                                        issues: ["Trip notes.pages: Waiting for download. Choose Keep Downloaded in Finder"]))]
    }

    static var tabArgument: String {
        argumentValue(after: "--iris-drive-screenshot-tab")
            ?? ProcessInfo.processInfo.environment["IRIS_DRIVE_MACOS_SCREENSHOT_TAB"]
            ?? "drive"
    }

    static func apply(to status: IrisDriveStatus = .shared) {
        status.message = "Sync on"
        status.syncStatus = "up to date"
        status.syncStatusLabel = "Up to date"
        status.daemonRunning = true
        status.stateLoaded = true
        status.initialized = true
        status.driveName = "My Drive"
        status.currentAppKeyNpub = fakeNpub("appkey")
        status.deviceNpub = fakeNpub("mac")
        status.appKeyLinkInviteURL = "https://drive.iris.to/invite/demo-app-key-link"
        status.inboundAppKeyLinkRequests = [
            IrisDriveAppKeyLinkRequestStatus(json: [
                "app_key_npub": fakeNpub("ipad"),
                "label": "iPad Pro",
                "requested_at": 1_779_900_000,
                "url": "https://drive.iris.to/approve-device/demo-request",
            ])
        ]
        status.canAdminProfile = true
        status.setupState = "authorized"
        status.setupComplete = true
        status.setupLabel = "Linked"
        status.primaryStatus = "ready"
        status.primaryStatusLabel = "Ready"
        status.authorizedDeviceCount = 4
        status.onlineDeviceCount = 3
        status.workingDirectory = "/Users/demo/Iris Drive"
        status.configDirectory = "/Users/demo/Library/Application Support/Iris Drive"
        status.blocksDirectory = "/Users/demo/Library/Application Support/Iris Drive/Hashtree"
        status.rootCID = "nhash1demoirisdrivefiles"
        status.rootIsPrivate = true
        status.filesIrisURL = "https://drive.iris.to/#/demo/main"
        status.snapshotURL = "https://drive.iris.to/#/demo/snapshot"
        status.fileCount = 1284
        status.visibleFileBytes = Int64(41_600_000_000)
        status.relays = [
            "wss://relay.damus.io",
            "wss://relay.nostr.band",
            "wss://nos.lol",
        ]
        status.relayStatuses = status.relays.map {
            let status = $0.contains("nostr.band") ? "connecting" : "connected"
            return IrisDriveRelayStatus(
                url: $0,
                status: status,
                statusLabel: status,
                health: status == "connected" ? "online" : "connecting"
            )
        }
        status.blossomServers = [
            "https://blossom.primal.net",
            "https://cdn.satellite.earth",
        ]
        #if DEBUG
        status.navigation = DriveDestination.preview(
            drive: "1284 files · 38.7 GB used · 3 of 4 online", online: "3 of 4 online",
            approvals: 1, shares: "3 shared folders · 1 waiting for access"
        )
        #endif
        status.shares = [
            IrisDriveShareStatus(json: [
                "share_id": "11111111-1111-4111-8111-111111111111", "display_name": "Trip photos",
                "source_path": "Photos/Trip", "role": "admin", "role_label": "Admin", "can_admin": true,
                "can_write": true, "participant_count": 3, "owned": true, "location": "Photos/Trip",
                "row": ["summary": "Admin · 3 people · My Drive/Photos/Trip", "notice": "", "open": "Open", "exit": "Stop sharing"],
                "members": [
                    ["profile_id": "a", "name": "You", "detail": "Admin", "status": "active",
                     "person": ["badge": "You", "indirect": false]],
                    ["profile_id": "b", "can_revoke": true, "name": "Alice", "detail": "Editor", "status": "active",
                     "person": ["badge": "Following", "indirect": false]],
                    ["profile_id": "c", "can_revoke": true, "name": "Sam", "detail": "Reader", "status": "active",
                     "person": ["badge": "Followed by your network", "indirect": true]],
                ],
            ]),
            IrisDriveShareStatus(json: [
                "share_id": "33333333-3333-4333-8333-333333333333", "display_name": "Recipes",
                "role": "editor", "role_label": "Editor", "can_write": true, "participant_count": 4,
                "row": ["summary": "Editor · 4 people · My Drive/Recipes", "notice": "", "open": "Open", "remove": "Remove from My Drive", "exit": "Leave"],
                "owned": false, "location": "Recipes", "shortcut_paths": ["Recipes"],
            ]),
            IrisDriveShareStatus(json: [
                "share_id": "44444444-4444-4444-8444-444444444444", "display_name": "Old projects",
                "role": "reader", "role_label": "Reader", "participant_count": 2,
                "row": ["summary": "Reader · 2 people · Not in My Drive", "notice": "", "add": "Add to My Drive", "exit": "Leave"],
                "owned": false, "location": "",
            ]),
        ]
        status.shareableFolders = ["Documents", "Documents/Taxes", "Photos/2026", "Projects"]
        status.profileId = "a"
        status.pendingShareJoins = [
            IrisDrivePendingShareJoin(json: ["share_id": "2", "display_name": "Book club", "role_label": "Reader"])
        ]
        status.backupTargets = [
            IrisDriveBackupTarget(json: [
                "id": "home-server",
                "kind": "fips",
                "target": fakeNpub("server"),
                "label": "Home server",
                "title": "Home server",
                "state": "synced",
                "detail": "Spiral Rain | 0/0 | check ok | 24 ms | 13.5 MB/s",
                "last_sync": [
                    "state": "synced",
                    "uploaded": 0,
                    "total_hashes": 0,
                ],
                "last_check": [
                    "state": "ok",
                    "latency_ms": 24,
                    "download_bytes_per_second": 14_200_000,
                ],
            ]),
            IrisDriveBackupTarget(json: [
                "id": "archive",
                "kind": "filesystem",
                "target": "/Volumes/Archive/Iris Drive",
                "label": "Archive disk",
                "title": "Archive disk",
                "state": "synced",
                "detail": "/Volumes/Archive/Iris Drive | 0/0",
                "last_sync": [
                    "state": "synced",
                    "uploaded": 0,
                    "total_hashes": 0,
                ],
            ]),
        ]
        status.friendBackups = IrisDriveFriendBackups(json: [
            "backup_npub": fakeNpub("backup"),
            "invite": "iris-drive://backup?npub=\(fakeNpub("backup"))",
            "capacity_bytes": 100_000_000_000,
            "used_bytes": 18_200_000_000,
            "friends": [
                [
                    "npub": fakeNpub("backup-anna"), "label": "Anna",
                    "quota_bytes": 50_000_000_000, "used_bytes": 18_200_000_000,
                    "state": "verified", "state_label": "Verified",
                    "detail": "Your encrypted backup was checked recently.",
                ],
                [
                    "npub": fakeNpub("backup-sam"), "label": "Sam",
                    "quota_bytes": 25_000_000_000, "used_bytes": 0,
                    "state": "waiting", "state_label": "Waiting for friend",
                    "detail": "Share your invite so you can add each other.",
                ],
            ],
        ])
        status.fips = IrisDriveFipsStatus(
            enabled: true,
            running: true,
            fresh: true,
            state: "running",
            stateLabel: "Running",
            endpointNpub: fakeNpub("endpoint"),
            discoveryScope: "owner",
            rosterLabel: "3/4 online",
            rosterPeerCount: 4,
            rosterOnlineDeviceCount: 3,
            rosterDirectDeviceCount: 3,
            onlineDeviceCount: 3,
            directDeviceCount: 2,
            meshDeviceCount: 1,
            otherPeerCount: 0,
            error: nil
        )
        status.peers = [
            peer(
                id: "mac",
                label: "This Mac",
                role: "admin",
                current: true,
                online: true,
                hasRoot: true
            ),
            peer(
                id: "iphone",
                label: "iPhone",
                role: "admin",
                current: false,
                online: true,
                hasRoot: true
            ),
            peer(
                id: "windows",
                label: "Windows desktop",
                role: "member",
                current: false,
                online: true,
                hasRoot: true
            ),
            peer(
                id: "linux",
                label: "Linux server",
                role: "member",
                current: false,
                online: false,
                hasRoot: true
            ),
        ]
        status.deviceStorage = IrisDriveDeviceStorage(json: [
            "summary": "Your Drive is 12.4 GB in 3,210 files. Every Drive file is available offline on this device.",
            "devices": [
                [
                    "pubkey": "fixture-mac", "npub": fakeNpub("mac"), "name": "This Mac", "is_current": true, "icon": "computer",
                    "has_report": true, "held_label": "All Drive files available offline", "holds_all": true,
                    "held_permille": 1000, "space_label": "Uses 12.9 GB of 210.4 GB allowed",
                    "age_label": "Updated just now",
                    "folders": [
                        ["label": "Photos", "depth": 0, "detail": "All 9.1 GB", "held_permille": 1000],
                        ["label": "2026", "depth": 1, "detail": "All 4.2 GB", "held_permille": 1000],
                        ["label": "Documents", "depth": 0, "detail": "All 3.0 GB", "held_permille": 1000],
                    ],
                ],
                [
                    "pubkey": "fixture-iphone", "npub": fakeNpub("iphone"), "name": "iPhone", "icon": "phone", "has_report": true,
                    "held_label": "1.1 GB stored · 8% of Drive", "held_permille": 88, "connected": true,
                    "connection_label": "Connected", "sync_state": "in-sync", "sync_label": "In sync",
                    "space_label": "Uses 1.4 GB of 64.0 GB allowed", "age_label": "Updated 3 min ago",
                ],
                [
                    "pubkey": "fixture-linux", "npub": fakeNpub("linux"), "name": "Linux server", "icon": "computer", "has_report": true,
                    "held_label": "All Drive files available offline", "holds_all": true, "held_permille": 1000,
                    "connection_label": "Not connected", "sync_state": "behind",
                    "sync_label": "Missing recent changes", "space_label": "Uses 12.6 GB",
                    "age_label": "Updated 2 h ago",
                ],
                [
                    "pubkey": "fixture-windows", "npub": fakeNpub("windows"), "name": "Windows desktop", "has_report": false,
                    "held_label": "No report yet", "connected": true, "connection_label": "Connected",
                ],
            ],
        ])
        status.lastUpload = IrisDriveUploadStatus(json: [
            "total_hashes": 0,
            "uploaded": 0,
            "already_present": 0,
        ])
        status.lastEvent = "Fixture state"
        status.copyStatus = nil
        if tabArgument == "awaiting-approval" {
            status.setupComplete = false
            status.awaitingApproval = true
            status.revoked = false
            status.setupState = "awaiting_approval"
            status.setupLabel = "Waiting for approval"
            status.appKeyLinkRequestURL =
                "https://drive.iris.to/approve-device/"
                + Data("{\"deviceAppKeyNpub\":\"\(fakeNpub("mac"))\",\"label\":\"MacBook Pro\",\"requestNpub\":\"\(fakeNpub("req"))\",\"requestSecret\":\"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\"}".utf8)
                .base64EncodedString()
                .replacingOccurrences(of: "+", with: "-")
                .replacingOccurrences(of: "/", with: "_")
                .replacingOccurrences(of: "=", with: "")
        }
        applyUpdateStep(to: status)
    }

    private static func peer(
        id: String,
        label: String,
        role: String,
        current: Bool,
        online: Bool,
        hasRoot: Bool
    ) -> IrisDrivePeerStatus {
        let connectionState = current ? "local" : (online ? "direct" : "offline")
        let connectionLabel = current ? "This Device" : (online ? "Online" : "Offline")
        return IrisDrivePeerStatus(json: [
            "app_key_pubkey": "fixture-\(id)",
            "app_key_npub": fakeNpub(id),
            "label": label,
            "display_label": label,
            "role": role,
            "role_label": role == "admin" ? "Admin" : "Member",
            "is_current_app_key": current,
            "authorized": true,
            "fips_online": online,
            "connection_state": connectionState,
            "connection_label": connectionLabel,
            "has_root": hasRoot,
            "root_cid": hasRoot ? "nhash1\(id)rootdemo" : "",
            "root_private": true,
            "published_at": 1_779_900_000,
            "dck_generation": 2,
        ])
    }

    private static func fakeNpub(_ seed: String) -> String {
        let alphabet = Array("023456789acdefghjklmnpqrstuvwxyz")
        var output = "npub1"
        let scalars = Array(seed.unicodeScalars.map { Int($0.value) })
        for index in 0..<58 {
            let value = scalars[index % max(scalars.count, 1)] + index * 7
            output.append(alphabet[value % alphabet.count])
        }
        return output
    }

    /// `IRIS_DRIVE_MACOS_SCREENSHOT_UPDATE=<step>[:detail]` shows an install
    /// step, worded by the core, in the update banner and Settings.
    static func applyUpdateStep(to status: IrisDriveStatus) {
        let value = ProcessInfo.processInfo.environment["IRIS_DRIVE_MACOS_SCREENSHOT_UPDATE"] ?? ""
        guard !value.isEmpty else { return }
        let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
        status.updateAvailable = trimmed != "updated" && trimmed != "up_to_date"
        status.updateCanInstall = status.updateAvailable
        status.updateVersion = "v0.1.55"
        status.updateAsset = "iris-drive-v0.1.55-macos-arm64.app.tar.gz"
        status.updateView = IrisDriveDesktopCore.desktopUpdate(
            "preview:\(trimmed)",
            dataDir: "",
            currentVersion: "0.1.54"
        )
    }

    /// `IRIS_DRIVE_MACOS_SCREENSHOT_RENDER=1` draws the window, prints it as a
    /// base64 PNG and quits, for hosts where screen capture is not allowed
    /// (the sandboxed app cannot write outside its container).
    static func renderWindowIfRequested(_ window: NSWindow) {
        guard environmentFlag("IRIS_DRIVE_MACOS_SCREENSHOT_RENDER") else { return }
        DispatchQueue.main.asyncAfter(deadline: .now() + 2) {
            guard let view = window.contentView?.superview ?? window.contentView,
                  let bitmap = view.bitmapImageRepForCachingDisplay(in: view.bounds)
            else {
                exit(1)
            }
            view.cacheDisplay(in: view.bounds, to: bitmap)
            guard let png = bitmap.representation(using: .png, properties: [:]) else {
                exit(1)
            }
            print(png.base64EncodedString())
            exit(0)
        }
    }

    private static func argumentValue(after flag: String) -> String? {
        let arguments = ProcessInfo.processInfo.arguments
        guard let index = arguments.firstIndex(of: flag),
              arguments.indices.contains(index + 1)
        else {
            return nil
        }
        return arguments[index + 1]
    }

    private static func environmentFlag(_ name: String) -> Bool {
        let value = ProcessInfo.processInfo.environment[name] ?? ""
        return ["1", "true", "yes", "on"].contains(
            value.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        )
    }
}
