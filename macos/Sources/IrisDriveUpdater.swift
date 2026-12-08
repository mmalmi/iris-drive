import AppKit
import Foundation

private let irisDriveDefaultUpdatePollInterval: TimeInterval = 6 * 60 * 60

enum IrisDriveUpdaterXPCClient {
    static func register() {
        IrisDriveDesktopCore.registerMacosUpdateInstaller { archivePtr, configPtr, teamPtr, skipOpen, errorBuf, errorBufLen in
            guard let archivePtr else {
                IrisDriveUpdaterXPCClient.writeCString(
                    "Missing update archive path",
                    to: errorBuf,
                    capacity: errorBufLen
                )
                return irisDriveUpdaterResultFailed
            }
            let archivePath = String(cString: archivePtr)
            let configDir = configPtr.map { String(cString: $0) } ?? ""
            let previousTeam = teamPtr.map { String(cString: $0) } ?? ""
            let (code, message) = IrisDriveUpdaterXPCClient.installViaXPC(
                archivePath: archivePath,
                configDir: configDir,
                previousTeam: previousTeam,
                skipOpen: skipOpen
            )
            if code != irisDriveUpdaterResultOK {
                IrisDriveUpdaterXPCClient.writeCString(message, to: errorBuf, capacity: errorBufLen)
            }
            return code
        }
    }

    private static func installViaXPC(
        archivePath: String,
        configDir: String,
        previousTeam: String,
        skipOpen: Bool
    ) -> (Int32, String) {
        let handle: FileHandle
        do {
            handle = try FileHandle(forReadingFrom: URL(fileURLWithPath: archivePath))
        } catch {
            return (irisDriveUpdaterResultFailed, "Could not open downloaded update: \(error.localizedDescription)")
        }
        defer { try? handle.close() }

        let connection = NSXPCConnection(serviceName: irisDriveUpdaterXPCServiceName)
        connection.remoteObjectInterface = NSXPCInterface(with: IrisDriveUpdaterXPCProtocol.self)
        connection.resume()
        defer { connection.invalidate() }

        let lock = NSLock()
        var completed = false
        var resultCode = irisDriveUpdaterResultFailed
        var resultMessage = "Update installer did not respond"
        let semaphore = DispatchSemaphore(value: 0)

        let finish: (Int32, String) -> Void = { code, message in
            lock.lock()
            defer { lock.unlock() }
            guard !completed else { return }
            completed = true
            resultCode = code
            resultMessage = message
            semaphore.signal()
        }

        guard let proxy = connection.remoteObjectProxyWithErrorHandler({ error in
            finish(irisDriveUpdaterResultFailed, "Update installer connection failed: \(error.localizedDescription)")
        }) as? IrisDriveUpdaterXPCProtocol else {
            return (irisDriveUpdaterResultFailed, "Could not connect to update installer service")
        }

        proxy.installUpdate(
            archiveHandle: handle,
            configDir: configDir,
            previousTeam: previousTeam,
            skipOpen: skipOpen
        ) { code, message in
            finish(code, message)
        }

        // Allow time for staging, validation, and an interactive administrator prompt if needed.
        if semaphore.wait(timeout: .now() + 115) == .timedOut {
            finish(irisDriveUpdaterResultFailed, "Update installer timed out")
        }
        return (resultCode, resultMessage)
    }

    private static func writeCString(
        _ text: String,
        to buffer: UnsafeMutablePointer<CChar>?,
        capacity: Int
    ) {
        guard let buffer, capacity > 0 else { return }
        let utf8 = Array(text.utf8.prefix(capacity - 1))
        for (index, byte) in utf8.enumerated() {
            buffer[index] = CChar(bitPattern: byte)
        }
        buffer[utf8.count] = 0
    }
}

extension AppDelegate {
    func setAutoInstallUpdates(_ enabled: Bool) {
        let status = IrisDriveStatus.shared
        status.autoInstallUpdates = enabled
        UserDefaults.standard.set(enabled, forKey: IrisDriveStatus.autoInstallUpdatesKey)
        if enabled, status.updateInstallEnabled, status.updateCanInstall {
            installUpdate()
        }
    }

    func checkForUpdates(manual: Bool = true) {
        if screenshotFixtureMode {
            if manual {
                IrisDriveStatus.shared.updateStatus = "Fixture mode"
            }
            return
        }
        let status = IrisDriveStatus.shared
        guard !status.updateChecking, !status.updateInstalling else {
            return
        }
        status.updateChecking = true
        if manual {
            status.updateStatus = "Checking for updates"
        }
        let dataDir = updateDataDir
        let version = appVersion
        DispatchQueue.global(qos: .utility).async {
            let result = IrisDriveDesktopCore.updateCheck(
                dataDir: dataDir,
                currentVersion: version,
                mode: "app"
            )
            DispatchQueue.main.async {
                self.applyUpdateCheck(result)
            }
        }
    }

    func startAutomaticUpdateChecks() {
        let status = IrisDriveStatus.shared
        guard !screenshotFixtureMode, status.autoCheckUpdates else {
            stopAutomaticUpdateChecks()
            return
        }
        if !startupUpdateCheckDone {
            startupUpdateCheckDone = true
            checkForUpdates(manual: false)
        }
        guard updatePollTimer == nil else {
            return
        }
        updatePollTimer = Timer.scheduledTimer(
            withTimeInterval: updatePollInterval,
            repeats: true
        ) { [weak self] _ in
            guard let self else { return }
            guard IrisDriveStatus.shared.autoCheckUpdates else {
                self.stopAutomaticUpdateChecks()
                return
            }
            self.checkForUpdates(manual: false)
        }
    }

    func stopAutomaticUpdateChecks() {
        updatePollTimer?.invalidate()
        updatePollTimer = nil
    }

    func installUpdate() {
        guard IrisDriveStatus.shared.updateInstallEnabled else {
            return
        }
        performUpdateAction("install")
    }

    /// Run an install step or fallback in the core, then follow its progress.
    func performUpdateAction(_ action: String) {
        guard !screenshotFixtureMode, !action.isEmpty else {
            return
        }
        let dataDir = updateDataDir
        let version = appVersion
        DispatchQueue.global(qos: .utility).async {
            let view = IrisDriveDesktopCore.desktopUpdate(
                action,
                dataDir: dataDir,
                currentVersion: version
            )
            DispatchQueue.main.async {
                self.applyUpdateView(view)
            }
        }
    }

    func applyUpdateView(_ view: DesktopUpdateView) {
        let status = IrisDriveStatus.shared
        status.updateView = view
        if view.quit {
            guard !updateQuitRequested, !skipUpdateOpen else {
                return
            }
            updateQuitRequested = true
            installingAppUpdate = true
            stopUpdateProgressPolling()
            NSApp.terminate(nil)
            return
        }
        if view.busy {
            startUpdateProgressPolling()
        } else {
            stopUpdateProgressPolling()
        }
    }

    private var updateDataDir: String {
        (runtimePathsForMenu ?? runtimePaths()).configDirectory.path
    }

    private var skipUpdateOpen: Bool {
        let raw = ProcessInfo.processInfo.environment["IRIS_DRIVE_UPDATE_SKIP_OPEN"] ?? ""
        return ["1", "true", "yes", "on"].contains(
            raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        )
    }

    private func startUpdateProgressPolling() {
        guard updateProgressTimer == nil else {
            return
        }
        updateProgressTimer = Timer.scheduledTimer(withTimeInterval: 0.25, repeats: true) { [weak self] _ in
            guard let self else { return }
            guard IrisDriveStatus.shared.updateView.busy else {
                self.stopUpdateProgressPolling()
                return
            }
            let dataDir = self.updateDataDir
            let version = self.appVersion
            DispatchQueue.global(qos: .utility).async {
                let view = IrisDriveDesktopCore.desktopUpdate(
                    "view",
                    dataDir: dataDir,
                    currentVersion: version
                )
                DispatchQueue.main.async {
                    self.applyUpdateView(view)
                }
            }
        }
    }

    func stopUpdateProgressPolling() {
        updateProgressTimer?.invalidate()
        updateProgressTimer = nil
    }

    private var updatePollInterval: TimeInterval {
        let raw = ProcessInfo.processInfo.environment["IRIS_DRIVE_UPDATE_POLL_SECONDS"] ?? ""
        if let seconds = TimeInterval(raw), seconds > 0 {
            return seconds
        }
        return irisDriveDefaultUpdatePollInterval
    }

    private func applyUpdateCheck(_ result: [String: Any]) {
        let status = IrisDriveStatus.shared
        status.updateChecking = false
        do {
            let check = try IrisDriveUpdateCheck(result)
            status.updateAvailable = check.available
            status.updateVersion = check.tag
            status.updateAsset = check.asset
            status.updateCanInstall = check.available && !check.asset.isEmpty
            status.updateStatus = check.statusText
            status.lastSuccessfulUpdateCheck = Date()
            if status.updateCanInstall && status.autoInstallUpdates && check.asset.lowercased().hasSuffix(".app.tar.gz") {
                installUpdate()
            }
        } catch {
            status.updateAvailable = false
            status.updateCanInstall = false
            status.updateVersion = ""
            status.updateAsset = ""
            status.updateStatus = error.localizedDescription
        }
    }
}
