import Darwin
import Foundation

private let privilegedAppleScript = #"""
on run argv
    set helperPath to item 1 of argv
    set currentApp to item 2 of argv
    set newApp to item 3 of argv
    set logPath to item 4 of argv
    do shell script quoted form of helperPath & " " & quoted form of currentApp & " " & quoted form of newApp & " " & quoted form of logPath with administrator privileges
end run
"""#

private let relaunchScript = #"""
#!/bin/sh
set -eu
current_app="$1"
old_pid="$2"
config_dir="${3:-}"
log_path="${4:-${TMPDIR:-/tmp}/iris-drive-install-update.log}"
previous_team="${5:-}"
skip_open="${6:-0}"

exec >>"$log_path" 2>&1
echo "iris-drive updater: waiting to relaunch after pid $old_pid"
max_ticks="${IRIS_DRIVE_UPDATE_CLOSE_WAIT_TICKS:-240}"
count=0
while kill -0 "$old_pid" 2>/dev/null && [ "$count" -lt "$max_ticks" ]; do
    sleep 0.25
    count=$((count + 1))
done
if kill -0 "$old_pid" 2>/dev/null; then
    echo "iris-drive updater: old app pid $old_pid did not exit"
    exit 1
fi

installed_team="$(/usr/bin/codesign -dv --verbose=4 "$current_app" 2>&1 | /usr/bin/sed -n 's/^TeamIdentifier=//p' | /usr/bin/head -n 1)"
if [ -n "$previous_team" ] && [ "$installed_team" != "$previous_team" ]; then
    echo "iris-drive updater: signing team changed; leaving the service to the updated app"
elif [ -n "$config_dir" ] && [ -x "$current_app/Contents/MacOS/idrive" ]; then
    "$current_app/Contents/MacOS/idrive" --config-dir "$config_dir" service start --json >/dev/null 2>&1 || true
fi

echo "iris-drive updater: opening updated app"
[ "$skip_open" = "1" ] || /usr/bin/open "$current_app"
"""#

private struct ProcessResult {
    let status: Int32
    let stdout: String
    let stderr: String

    func message(default fallback: String) -> String {
        let err = stderr.trimmingCharacters(in: .whitespacesAndNewlines)
        if !err.isEmpty {
            return err
        }
        let out = stdout.trimmingCharacters(in: .whitespacesAndNewlines)
        return out.isEmpty ? fallback : out
    }
}

private final class IrisDriveUpdaterService: NSObject, IrisDriveUpdaterXPCProtocol {
    private let clientPid: pid_t

    init(clientPid: pid_t) {
        self.clientPid = clientPid
    }

    func installUpdate(
        archiveHandle: FileHandle,
        configDir: String,
        previousTeam: String,
        skipOpen: Bool,
        reply: @escaping (Int32, String) -> Void
    ) {
        guard let currentApp = owningAppBundleURL() else {
            reply(irisDriveUpdaterResultFailed, "This copy of Iris Drive is not inside an app bundle")
            return
        }
        let bundledHelper = currentApp
            .appendingPathComponent("Contents/Resources/iris-drive-install-update.sh")
        guard FileManager.default.isReadableFile(atPath: bundledHelper.path) else {
            reply(irisDriveUpdaterResultFailed, "Iris Drive update installer is missing")
            return
        }

        let workDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("iris-drive-updater-\(UUID().uuidString)", isDirectory: true)
        let unpackDir = workDir.appendingPathComponent("unpacked", isDirectory: true)
        let archiveURL = workDir.appendingPathComponent("update.app.tar.gz")
        let helperScript = workDir.appendingPathComponent("iris-drive-install-update.sh")
        let logURL = FileManager.default.temporaryDirectory
            .appendingPathComponent("iris-drive-install-update.log")

        defer {
            try? FileManager.default.removeItem(at: workDir)
        }

        do {
            try FileManager.default.createDirectory(at: unpackDir, withIntermediateDirectories: true)
            try streamArchive(from: archiveHandle, to: archiveURL)
            try copyExecutableScript(from: bundledHelper, to: helperScript)
        } catch {
            reply(irisDriveUpdaterResultFailed, "Could not prepare update installer: \(error.localizedDescription)")
            return
        }

        let tarResult = runProcess(
            "/usr/bin/tar",
            arguments: ["-xzf", archiveURL.path, "-C", unpackDir.path]
        )
        guard tarResult.status == 0 else {
            reply(irisDriveUpdaterResultDamaged, tarResult.message(default: "Could not unpack update archive"))
            return
        }

        guard let newApp = findAppBundle(in: unpackDir) else {
            reply(irisDriveUpdaterResultDamaged, "Downloaded update did not contain Iris Drive.app")
            return
        }

        let directLog = workDir.appendingPathComponent("direct.log")
        let directResult = runProcess(
            "/bin/sh",
            arguments: [helperScript.path, currentApp.path, newApp.path, directLog.path]
        )
        appendLog(from: directLog, to: logURL)

        if directResult.status != 0 {
            let directDetails = (try? String(contentsOf: directLog, encoding: .utf8)) ?? ""
            if let validationError = extractValidationError(from: directDetails) {
                reply(irisDriveUpdaterResultDamaged, validationError)
                return
            }

            let adminResult = runPrivilegedInstall(
                helperScript: helperScript,
                currentApp: currentApp,
                newApp: newApp,
                logURL: logURL,
                workDir: workDir
            )
            if adminResult.code != irisDriveUpdaterResultOK {
                reply(adminResult.code, adminResult.message)
                return
            }
        }

        let installedExecutable = currentApp.appendingPathComponent("Contents/MacOS/Iris Drive")
        guard FileManager.default.isExecutableFile(atPath: installedExecutable.path) else {
            reply(irisDriveUpdaterResultFailed, "Installed update is missing the Iris Drive executable")
            return
        }

        let relaunchResult = spawnRelauncher(
            currentApp: currentApp,
            oldPid: clientPid,
            configDir: configDir,
            logURL: logURL,
            previousTeam: previousTeam,
            skipOpen: skipOpen
        )
        if let error = relaunchResult {
            reply(irisDriveUpdaterResultFailed, error)
            return
        }

        reply(irisDriveUpdaterResultOK, "")
    }

    private func owningAppBundleURL() -> URL? {
        // <App>.app/Contents/XPCServices/to.iris.drive.macos.Updater.xpc
        let appURL = Bundle.main.bundleURL
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
        guard appURL.pathExtension == "app" else {
            return nil
        }
        return appURL
    }

    private func streamArchive(from handle: FileHandle, to destination: URL) throws {
        FileManager.default.createFile(
            atPath: destination.path,
            contents: nil,
            attributes: [.posixPermissions: 0o600]
        )
        let output = try FileHandle(forWritingTo: destination)
        defer { try? output.close() }
        while true {
            let chunk = try handle.read(upToCount: 256 * 1024) ?? Data()
            if chunk.isEmpty {
                break
            }
            try output.write(contentsOf: chunk)
        }
    }

    private func copyExecutableScript(from source: URL, to destination: URL) throws {
        let data = try Data(contentsOf: source)
        try data.write(to: destination, options: .atomic)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: destination.path)
    }

    private func findAppBundle(in directory: URL) -> URL? {
        guard let enumerator = FileManager.default.enumerator(
            at: directory,
            includingPropertiesForKeys: [.isDirectoryKey],
            options: [.skipsPackageDescendants]
        ) else {
            return nil
        }
        for case let candidate as URL in enumerator {
            let name = candidate.lastPathComponent
            if name == "Iris Drive.app" || name == "IrisDriveMac.app" {
                return candidate
            }
        }
        return nil
    }

    private func extractValidationError(from log: String) -> String? {
        let markers = [
            "downloaded app signature is invalid",
            "downloaded app has the wrong bundle identifier",
            "downloaded app is missing its File Provider extension",
            "downloaded File Provider has the wrong bundle identifier",
            "downloaded app is ad-hoc signed",
            "app and File Provider signing teams differ",
            "downloaded app is missing its sandbox entitlement",
            "downloaded File Provider is missing its sandbox entitlement",
            "downloaded app is missing its File Provider app group",
            "downloaded File Provider is missing its app group",
            "downloaded app signing team differs from the installed app",
            "downloaded app is incomplete",
        ]
        for line in log.split(separator: "\n").reversed() {
            let trimmed = line.trimmingCharacters(in: .whitespacesAndNewlines)
            if markers.contains(where: { trimmed.contains($0) }) {
                return trimmed.replacingOccurrences(of: "iris-drive updater: ", with: "")
            }
        }
        return nil
    }

    private func runPrivilegedInstall(
        helperScript: URL,
        currentApp: URL,
        newApp: URL,
        logURL: URL,
        workDir: URL
    ) -> (code: Int32, message: String) {
        let appleScriptURL = workDir.appendingPathComponent("authorize-update.applescript")
        do {
            try privilegedAppleScript.write(to: appleScriptURL, atomically: true, encoding: .utf8)
        } catch {
            return (irisDriveUpdaterResultFailed, error.localizedDescription)
        }

        let result = runProcess(
            "/usr/bin/osascript",
            arguments: [
                appleScriptURL.path,
                helperScript.path,
                currentApp.path,
                newApp.path,
                logURL.path,
            ]
        )
        if result.status == 0 {
            return (irisDriveUpdaterResultOK, "")
        }

        let details = result.stderr.trimmingCharacters(in: .whitespacesAndNewlines)
        if details.isEmpty || details.contains("User canceled") || details.contains("(-128)") {
            return (irisDriveUpdaterResultFailed, "Administrator install was cancelled")
        }
        if details.contains("(-60005)") || details.contains("Operation not permitted") {
            return (irisDriveUpdaterResultNoPermission, details)
        }
        return (irisDriveUpdaterResultFailed, "Administrator install failed: \(details)")
    }

    private func spawnRelauncher(
        currentApp: URL,
        oldPid: pid_t,
        configDir: String,
        logURL: URL,
        previousTeam: String,
        skipOpen: Bool
    ) -> String? {
        let argvStrings = [
            "/bin/sh",
            "-c",
            relaunchScript,
            "iris-drive-relaunch-update",
            currentApp.path,
            String(oldPid),
            configDir,
            logURL.path,
            previousTeam,
            skipOpen ? "1" : "0",
        ]
        let cArgs = argvStrings.map { strdup($0) }
        defer { cArgs.forEach { free($0) } }
        var argv = cArgs
        argv.append(nil)

        var fileActions: posix_spawn_file_actions_t?
        posix_spawn_file_actions_init(&fileActions)
        defer { posix_spawn_file_actions_destroy(&fileActions) }
        posix_spawn_file_actions_addopen(&fileActions, STDIN_FILENO, "/dev/null", O_RDONLY, 0)
        posix_spawn_file_actions_addopen(&fileActions, STDOUT_FILENO, "/dev/null", O_WRONLY, 0)
        posix_spawn_file_actions_addopen(&fileActions, STDERR_FILENO, "/dev/null", O_WRONLY, 0)

        var attrs: posix_spawnattr_t?
        posix_spawnattr_init(&attrs)
        defer { posix_spawnattr_destroy(&attrs) }
        posix_spawnattr_setflags(&attrs, Int16(POSIX_SPAWN_SETPGROUP))
        posix_spawnattr_setpgroup(&attrs, 0)

        var childPid: pid_t = 0
        let rc = posix_spawn(&childPid, "/bin/sh", &fileActions, &attrs, &argv, environ)
        if rc != 0 {
            return "Could not start the relauncher: \(String(cString: strerror(rc)))"
        }
        return nil
    }

    private func appendLog(from source: URL, to destination: URL) {
        guard let data = try? Data(contentsOf: source), !data.isEmpty else {
            return
        }
        if FileManager.default.fileExists(atPath: destination.path),
           let handle = FileHandle(forWritingAtPath: destination.path) {
            handle.seekToEndOfFile()
            handle.write(data)
            try? handle.close()
        } else {
            try? data.write(to: destination)
        }
    }

    private func runProcess(_ executable: String, arguments: [String]) -> ProcessResult {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: executable)
        process.arguments = arguments
        process.standardInput = FileHandle.nullDevice
        let stdoutPipe = Pipe()
        let stderrPipe = Pipe()
        process.standardOutput = stdoutPipe
        process.standardError = stderrPipe
        do {
            try process.run()
            process.waitUntilExit()
        } catch {
            return ProcessResult(status: -1, stdout: "", stderr: error.localizedDescription)
        }
        let stdout = String(data: stdoutPipe.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8) ?? ""
        let stderr = String(data: stderrPipe.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8) ?? ""
        return ProcessResult(status: process.terminationStatus, stdout: stdout, stderr: stderr)
    }
}

private final class ServiceDelegate: NSObject, NSXPCListenerDelegate {
    func listener(
        _ listener: NSXPCListener,
        shouldAcceptNewConnection newConnection: NSXPCConnection
    ) -> Bool {
        newConnection.exportedInterface = NSXPCInterface(with: IrisDriveUpdaterXPCProtocol.self)
        newConnection.exportedObject = IrisDriveUpdaterService(clientPid: newConnection.processIdentifier)
        newConnection.resume()
        return true
    }
}

private let serviceDelegate = ServiceDelegate()
private let serviceListener = NSXPCListener.service()
serviceListener.delegate = serviceDelegate
serviceListener.resume()
