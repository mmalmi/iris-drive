import AppKit
import Darwin
import Foundation

extension AppDelegate {
    func reportStartupPhase(_ phase: DriveStartupPhase) {
        DispatchQueue.main.async {
            IrisDriveStatus.shared.startupPhase = phase
        }
    }

    func retryStartup(selectedDirectory: URL? = nil) {
        let status = IrisDriveStatus.shared
        guard case .failed = status.startupPhase else { return }
        status.stateLoaded = false
        status.startupPhase = .loading
        let scoped = selectedDirectory?.startAccessingSecurityScopedResource() == true
        nativeCoreQueue.async {
            defer { if scoped { selectedDirectory?.stopAccessingSecurityScopedResource() } }
            self.bootstrapAndStartDaemon()
        }
    }

    func choosePreviousDriveFolder() {
        guard let previous = IrisDriveSigningTeamMove.previousApplicationSupportDirectory(
            currentTeam: IrisDriveCodeSigning.currentTeamIdentifier()
        ) else { return }
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.directoryURL = previous.deletingLastPathComponent()
        panel.message = "Choose the Iris Drive folder from the previous version to allow the move."
        panel.prompt = "Use This Folder"
        panel.begin { response in
            guard response == .OK, let url = panel.url else { return }
            guard url.standardizedFileURL.resolvingSymlinksInPath().path == previous.standardizedFileURL.resolvingSymlinksInPath().path else {
                IrisDriveStatus.shared.startupPhase = .failed(reason: "Choose the original Iris Drive folder shown in the folder picker.", migrating: true)
                return
            }
            self.retryStartup(selectedDirectory: url)
        }
    }

    var launchedHidden: Bool {
        CommandLine.arguments.contains(irisDriveHiddenLaunchArgument)
    }

    func setLaunchOnStartup(_ enabled: Bool) {
        guard !launchAgentSyncDisabled else {
            updateStatus("Launch on startup disabled for development run")
            refreshStatus()
            NSSound.beep()
            return
        }
        do {
            try configureLaunchAgent(enabled: enabled, loadCurrentSession: true)
            launchOnStartupSynced = enabled
            IrisDriveStatus.shared.launchOnStartup = enabled
            dispatchNativeAction(
                ["type": "set_launch_on_startup", "enabled": enabled],
                progress: "Saving startup option",
                success: enabled ? "Launch on startup enabled" : "Launch on startup disabled"
            )
        } catch {
            updateStatus(error.localizedDescription)
            refreshStatus()
            NSSound.beep()
        }
    }

    func syncLaunchAgentIfNeeded(enabled: Bool) {
        guard !launchAgentSyncDisabled else {
            if launchOnStartupSynced != enabled {
                NSLog("Iris Drive LaunchAgent sync skipped for development run")
                launchOnStartupSynced = enabled
            }
            return
        }
        guard launchOnStartupSynced != enabled else {
            return
        }
        do {
            try configureLaunchAgent(enabled: enabled, loadCurrentSession: false)
            launchOnStartupSynced = enabled
        } catch {
            updateStatus(error.localizedDescription)
        }
    }

    private func configureLaunchAgent(enabled: Bool, loadCurrentSession: Bool) throws {
        let manager = FileManager.default
        let agentsDir = manager.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/LaunchAgents", isDirectory: true)
        let plistURL = agentsDir.appendingPathComponent("to.iris.drive.macos.plist")
        if enabled {
            guard let executable = Bundle.main.executableURL?.path else {
                throw LaunchAgentError.missingExecutable
            }
            try manager.createDirectory(at: agentsDir, withIntermediateDirectories: true)
            try launchAgentPlist(executable: executable)
                .write(to: plistURL, atomically: true, encoding: .utf8)
            if loadCurrentSession {
                _ = runLaunchctl(["bootstrap", "gui/\(getuid())", plistURL.path])
            }
        } else {
            if loadCurrentSession {
                _ = runLaunchctl(["bootout", "gui/\(getuid())", plistURL.path])
            }
            if manager.fileExists(atPath: plistURL.path) {
                try manager.removeItem(at: plistURL)
            }
        }
    }

    private var launchAgentSyncDisabled: Bool {
        guard idriveExecutableURL() != nil else {
            return true
        }
        if IrisDriveEnvironment.flag("IRIS_DRIVE_DISABLE_LOGIN_AGENT_SYNC") {
            return true
        }
        let bundlePath = Bundle.main.bundleURL.standardizedFileURL.path
        return bundlePath.contains("/macos/.build/")
            || bundlePath.contains("/DerivedData/")
    }
}

private enum LaunchAgentError: LocalizedError {
    case missingExecutable

    var errorDescription: String? {
        switch self {
        case .missingExecutable:
            return "App executable was not found."
        }
    }
}

private func launchAgentPlist(executable: String) -> String {
    """
    <?xml version="1.0" encoding="UTF-8"?>
    <!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
    <plist version="1.0">
    <dict>
        <key>Label</key>
        <string>to.iris.drive.macos</string>
        <key>ProgramArguments</key>
        <array>
            <string>\(xmlEscaped(executable))</string>
            <string>\(irisDriveHiddenLaunchArgument)</string>
        </array>
        <key>RunAtLoad</key>
        <true/>
    </dict>
    </plist>
    """
}

private func xmlEscaped(_ value: String) -> String {
    value
        .replacingOccurrences(of: "&", with: "&amp;")
        .replacingOccurrences(of: "<", with: "&lt;")
        .replacingOccurrences(of: ">", with: "&gt;")
        .replacingOccurrences(of: "\"", with: "&quot;")
}

private func runLaunchctl(_ arguments: [String]) -> Bool {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: "/bin/launchctl")
    process.arguments = arguments
    do {
        try process.run()
        process.waitUntilExit()
        return process.terminationStatus == 0
    } catch {
        NSLog("Iris Drive launchctl failed: \(error)")
        return false
    }
}

extension AppDelegate {
    var appVersion: String {
        Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String
            ?? "0.1.0"
    }
}
