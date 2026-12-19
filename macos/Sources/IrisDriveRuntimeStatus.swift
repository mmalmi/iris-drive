import Darwin
import Foundation

struct IrisDriveRuntimePaths {
    let configDirectory: URL
}

func irisDriveDebugLog(_ message: String) {
    NSLog("%@", message)
    if let data = (message + "\n").data(using: .utf8) {
        for directory in irisDriveDebugLogDirectories() {
            do {
                try FileManager.default.createDirectory(
                    at: directory,
                    withIntermediateDirectories: true
                )
                let url = directory.appendingPathComponent("macos-app-debug.log")
                if FileManager.default.fileExists(atPath: url.path),
                   let handle = try? FileHandle(forWritingTo: url) {
                    defer { try? handle.close() }
                    _ = try? handle.seekToEnd()
                    try? handle.write(contentsOf: data)
                } else {
                    try data.write(to: url)
                }
                break
            } catch {
                continue
            }
        }
    }
}

private func irisDriveDebugLogDirectories() -> [URL] {
    var directories = [URL]()
    if let override = ProcessInfo.processInfo.environment["IRIS_DRIVE_DEBUG_LOG_DIR"],
       !override.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
        directories.append(URL(fileURLWithPath: override, isDirectory: true))
    }
    if let shared = IrisDriveAppGroup.containerURL(
        teamIdentifier: currentProcessTeamIdentifier()
    ) {
        directories.append(
            shared
                .appendingPathComponent("Iris Drive", isDirectory: true)
                .appendingPathComponent("Logs", isDirectory: true)
        )
    }
    if let support = FileManager.default.urls(
        for: .applicationSupportDirectory,
        in: .userDomainMask
    ).first {
        directories.append(
            support
                .appendingPathComponent("Iris Drive", isDirectory: true)
                .appendingPathComponent("Logs", isDirectory: true)
        )
    }
    directories.append(
        FileManager.default.temporaryDirectory
            .appendingPathComponent("Iris Drive", isDirectory: true)
            .appendingPathComponent("Logs", isDirectory: true)
    )
    return directories
}

func currentProcessEntitlementValue(_ name: String) -> Any? {
    IrisDriveCodeSigning.currentEntitlementValue(name)
}

func currentProcessHasEntitlement(_ name: String) -> Bool {
    guard let value = currentProcessEntitlementValue(name) else {
        return false
    }
    return (value as? Bool) == true
}

func currentProcessHasEntitlementList(_ name: String) -> Bool {
    guard let value = currentProcessEntitlementValue(name) else {
        return false
    }
    if let values = value as? [Any] {
        return !values.isEmpty
    }
    if let value = value as? String {
        return !value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }
    return false
}

func currentProcessHasTeamIdentifier() -> Bool {
    currentProcessTeamIdentifier() != nil
}

func currentProcessTeamIdentifier() -> String? {
    IrisDriveCodeSigning.currentTeamIdentifier()
}

enum IrisDriveRuntimeStatus {
    private static let volatileStatusKeys: Set<String> = [
        "updated_at",
        "bytes_recv",
        "bytes_sent",
        "connection_label",
        "packets_recv",
        "packets_sent",
        "ping_ms",
        "srtt_ms",
    ]

    private static func stripVolatileStatusFields(_ value: Any) -> Any {
        if let dict = value as? [String: Any] {
            var cleaned = [String: Any]()
            cleaned.reserveCapacity(dict.count)
            for (key, entry) in dict where !volatileStatusKeys.contains(key) {
                if key == "event", let text = entry as? String, text == "heartbeat" {
                    continue
                }
                cleaned[key] = stripVolatileStatusFields(entry)
            }
            return cleaned
        }
        if let array = value as? [Any] {
            return array.map(stripVolatileStatusFields)
        }
        return value
    }

    static func canonicalStableStatusKey(_ payload: [String: Any]) -> String? {
        let stripped = stripVolatileStatusFields(payload)
        guard JSONSerialization.isValidJSONObject(stripped),
              let data = try? JSONSerialization.data(withJSONObject: stripped, options: [.sortedKeys])
        else {
            return nil
        }
        return String(data: data, encoding: .utf8)
    }

    private static func fileStampString(at url: URL) -> String {
        var info = stat()
        guard stat(url.path, &info) == 0 else { return "missing" }
        return "\(info.st_ino):\(info.st_size):\(info.st_mtimespec.tv_sec):\(info.st_mtimespec.tv_nsec)"
    }

    private static func daemonLockProcessAlive(at url: URL) -> Bool {
        guard let text = try? String(contentsOf: url, encoding: .utf8),
              let pid = pid_t(text.trimmingCharacters(in: .whitespacesAndNewlines)),
              pid > 0
        else {
            return false
        }
        return kill(pid, 0) == 0 || errno == EPERM
    }

    static func externalDaemonStatusDigest(paths: IrisDriveRuntimePaths) -> String {
        let dir = paths.configDirectory
        let watchedFiles = [
            "config.toml",
            "profile-roster-events.json",
            "share-joins.json",
            "share-index.json",
            "provider-root.changed",
            "daemon.lock",
        ]
        var parts = watchedFiles.map { name in
            "\(name)=\(fileStampString(at: dir.appendingPathComponent(name)))"
        }
        let lockAlive = daemonLockProcessAlive(at: dir.appendingPathComponent("daemon.lock"))
        parts.append("lock_alive=\(lockAlive)")
        let statusURL = dir.appendingPathComponent("daemon-status.json")
        if let data = try? Data(contentsOf: statusURL),
           let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
           let canonical = canonicalStableStatusKey(json) {
            parts.append("status=\(canonical)")
        } else {
            parts.append("status=\(fileStampString(at: statusURL))")
        }
        return parts.joined(separator: "|")
    }
}
