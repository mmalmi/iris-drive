import AppKit
import Darwin
import FileProvider
import Security
import SwiftUI

let irisDriveFileProviderProfile = IrisDriveFileProviderProfile(
    appBaseDirectory: ProcessInfo.processInfo.environment["IRIS_DRIVE_APP_BASE_DIR"]
)
let irisDriveDomainIdentifier = NSFileProviderDomainIdentifier(
    irisDriveFileProviderProfile.domainIdentifier
)
let irisDriveDisplayName = "Iris Drive"
let irisDriveHiddenLaunchArgument = "--hidden"
let irisDriveFileProviderDomainDisplayName = irisDriveFileProviderProfile.domainDisplayName
private let irisDriveControlPanelWindowID = "control-panel"
private let irisDriveFileProviderRuntimeFileName = "fileprovider-runtime.json"
private let irisDriveFileProviderPathIdentifierPrefix = "path:"
let irisDriveFileProviderRegistrationIdentityKey = irisDriveFileProviderProfile.registrationIdentityKey
let irisDriveAppManagedDaemonStatusRefreshMinimumInterval: TimeInterval = 60
let irisDriveProviderSignalRepeatInterval: TimeInterval = 60
private let irisDriveShowControlPanelNotification =
    Notification.Name("to.iris.drive.showControlPanel")
private let irisDriveShowDriveFolderNotification =
    Notification.Name("to.iris.drive.showDriveFolder")
private let irisDriveE2ECreateProfileNotification =
    Notification.Name("to.iris.drive.e2eCreateProfile")
private let irisDriveAssociatedHosts: Set<String> = [
    "drive.iris.to",
]

private func irisDriveUserFacingDriveName(_ value: Any?) -> String {
    let name = (value as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
    if name.isEmpty || name == "My Drive" {
        return irisDriveDisplayName
    }
    return name
}

@main
struct IrisDriveMacApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate

    var body: some Scene {
        Settings {
            EmptyView()
        }
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate {
    let screenshotFixtureMode = IrisDriveScreenshotFixtures.enabled
    var daemon: Process?
    var daemonServiceActive = false
    private var userRequestedSyncStop = false
    var daemonRestartWorkItem: DispatchWorkItem?
    private var statusItem: NSStatusItem?
    private var statusMenuItem: NSMenuItem?
    private var syncMenuItem: NSMenuItem?
    private(set) var runtimePathsForMenu: IrisDriveRuntimePaths?
    private var fileProviderRegistrationInFlight = false
    private var fileProviderDomainState = FileProviderDomainState.unknown
    private var windowObserver: NSObjectProtocol?
    private var controlPanelWindow: NSWindow?
    var launchOnStartupSynced: Bool?
    private var peerStatusRefreshWorkItem: DispatchWorkItem?
    private var lastPeerStatusRefreshAt = Date.distantPast
    private var lastExternalFileProviderSignalKey: String?
    private var lastExternalFileProviderSignalAt = Date.distantPast
    private var lastProviderSignalProbeKey: String?
    private var lastProviderSignalProbeAt = Date.distantPast
    private var providerSignalSummaryInFlight = false
    private var fileProviderSignalWorkItem: DispatchWorkItem?
    private var pendingFileProviderDirectoryPaths: [String]?
    private var fileProviderRepairInFlight = false
    private var fileProviderReimportInFlight = false
    private var lastFileProviderRepairAt = Date.distantPast
    private var lastFileProviderReimportAt = Date.distantPast
    private var lastFileProviderReimportKey: String?
    private var startupFileProviderDomainResetDone = false
    private var statusRefreshTimer: Timer?
    private var externalStatusFileSource: DispatchSourceFileSystemObject?
    private var externalStatusDirectorySource: DispatchSourceFileSystemObject?
    private var externalStatusFileDescriptor: CInt = -1
    private var externalStatusDirectoryDescriptor: CInt = -1
    private var externalStatusFileInode: UInt64?
    private var externalStatusRefreshWorkItem: DispatchWorkItem?
    private var externalStatusRefreshInFlight = false
    private var externalStatusRefreshPending = false
    private var lastExternalDaemonRefreshDigest: String?
    private var lastAppliedNativeStateJson: String?
    private var lastAppliedStatusPayloadKey: String?
    private var lastPreparedFileProviderRuntimeKey: String?
    private var lastAppManagedDaemonStatusRefreshAt = Date.distantPast
    var updatePollTimer: Timer?
    var updateProgressTimer: Timer?
    var startupUpdateCheckDone = false
    var installingAppUpdate = false
    var updateQuitRequested = false
    let nativeCoreQueue = DispatchQueue(label: "to.iris.drive.macos.native-core", qos: .utility)
    var nativeStatusRefreshInFlight = false
    var nativeStatusRefreshPending = false
    lazy var desktopCore = IrisDriveDesktopCore(
        dataDir: runtimePaths().configDirectory.path,
        appVersion: appVersion
    )

    lazy var folderMirrors = FolderMirrors(directory: runtimePaths().configDirectory.path)

    func applicationDidFinishLaunching(_ notification: Notification) {
        IrisDriveDesktopCore.installRustlsCryptoProvider()
        IrisDriveUpdaterXPCClient.register()
        if screenshotFixtureMode {
            IrisDriveScreenshotFixtures.apply()
            installWindowObserver()
            showControlPanel()
            IrisDriveScreenshotFixtures.renderWindowIfRequested(mainWindow() ?? fallbackControlPanelWindow())
            return
        }
        if !singleInstanceHandoffDisabled, handOffToExistingInstanceIfNeeded() {
            return
        }
        installSingleInstanceNotificationObserver()
        installE2ENotificationObserverIfEnabled()
        installStatusItem()
        installWindowObserver()
        if !launchedHidden {
            showControlPanel()
        }
        nativeCoreQueue.async { [weak self] in
            NSLog("Iris Drive launching daemon bootstrap")
            self?.bootstrapAndStartDaemon()
        }
        irisDriveDebugLog(
            "Iris Drive FileProvider integration enabled=\(fileProviderIntegrationEnabled) " +
            "testing=\(currentProcessHasEntitlement("com.apple.developer.fileprovider.testing-mode")) " +
            "team=\(currentProcessTeamIdentifier() ?? "nil")"
        )
        ensureFileProviderDomainIfProfileExists()
        startAutomaticUpdateChecks()
        folderMirrors.start()
    }

    func ensureFileProviderDomain() {
        if screenshotFixtureMode {
            fileProviderDomainState = .unavailable
            return
        }
        if fileProviderIntegrationEnabled {
            guard !fileProviderRegistrationInFlight else {
                return
            }
            fileProviderRegistrationInFlight = true
            DispatchQueue.main.asyncAfter(deadline: .now() + 1) { [weak self] in
                guard let self else { return }
                let runtime = self.currentFileProviderRuntimeConfig()
                let resetDomain =
                    self.resetFileProviderDomainOnStart && !self.startupFileProviderDomainResetDone
                self.startupFileProviderDomainResetDone = true
                let finish: (FileProviderDomainState) -> Void = { state in
                    DispatchQueue.main.async {
                        self.fileProviderRegistrationInFlight = false
                        self.fileProviderDomainState = state
                        if state == .registered {
                            self.signalFileProviderDomain()
                            self.scheduleFileProviderReimport(
                                reason: "domain registered",
                                key: "domain-registered"
                            )
                        } else if state == .disabled {
                            self.updateStatus("FileProvider unavailable")
                        }
                    }
                }
                let completion: (FileProviderDomainState) -> Void = { state in
                    if state == .disabled {
                        irisDriveDebugLog("Iris Drive FileProvider domain disabled; resetting")
                        resetFileProviderDomain(
                            reason: "domain disabled",
                            runtime: runtime,
                            finish
                        )
                        return
                    }
                    finish(state)
                }
                if resetDomain {
                    resetFileProviderDomain(
                        reason: "startup reset requested",
                        runtime: runtime,
                        completion
                    )
                } else {
                    ensureFileProviderDomainRegistered(runtime: runtime, completion)
                }
            }
        } else {
            irisDriveDebugLog("Iris Drive FileProvider disabled for this signing mode")
            fileProviderDomainState = .unavailable
        }
    }

    func ensureFileProviderDomainIfProfileExists() {
        if screenshotFixtureMode {
            fileProviderDomainState = .unavailable
            return
        }
        guard IrisDriveStatus.shared.stateLoaded else {
            fileProviderDomainState = .unavailable
            return
        }
        let paths = runtimePathsForMenu ?? runtimePaths()
        guard localProfileExists(paths: paths) else {
            fileProviderDomainState = .unavailable
            removeFileProviderDomainRegistration(
                reason: "local profile missing",
                runtime: currentFileProviderRuntimeConfig()
            )
            return
        }
        guard IrisDriveStatus.shared.setupComplete else {
            fileProviderDomainState = .unavailable
            return
        }
        ensureFileProviderDomain()
    }

    func setAutoCheckUpdates(_ enabled: Bool) {
        let status = IrisDriveStatus.shared
        status.autoCheckUpdates = enabled
        UserDefaults.standard.set(enabled, forKey: IrisDriveStatus.autoCheckUpdatesKey)
        if enabled {
            startAutomaticUpdateChecks()
        } else {
            stopAutomaticUpdateChecks()
        }
    }

    private func ensureFileProviderDomainAfterStatusIfNeeded() {
        guard fileProviderIntegrationEnabled else { return }
        guard IrisDriveStatus.shared.stateLoaded else { return }
        guard IrisDriveStatus.shared.setupComplete else { return }
        guard fileProviderDomainState != .registered
            || !fileProviderRegistrationIdentityIsCurrent()
        else {
            return
        }
        ensureFileProviderDomain()
    }

    func applicationWillTerminate(_ notification: Notification) {
        if installingAppUpdate {
            updateStatus("Installing update")
        } else {
            updateStatus("Pausing sync")
            stopSync()
        }
        statusRefreshTimer?.invalidate()
        statusRefreshTimer = nil
        updatePollTimer?.invalidate()
        updatePollTimer = nil
        stopUpdateProgressPolling()
        stopExternalDaemonStatusWatcher()
        if let windowObserver {
            NotificationCenter.default.removeObserver(windowObserver)
        }
        DistributedNotificationCenter.default().removeObserver(
            self,
            name: irisDriveShowControlPanelNotification,
            object: nil
        )
        DistributedNotificationCenter.default().removeObserver(
            self,
            name: irisDriveShowDriveFolderNotification,
            object: nil
        )
        DistributedNotificationCenter.default().removeObserver(
            self,
            name: irisDriveE2ECreateProfileNotification,
            object: nil
        )
    }

    func applicationShouldHandleReopen(
        _ sender: NSApplication,
        hasVisibleWindows flag: Bool
    ) -> Bool {
        showControlPanel()
        return false
    }

    func application(
        _ application: NSApplication,
        continue userActivity: NSUserActivity,
        restorationHandler: @escaping ([NSUserActivityRestoring]) -> Void
    ) -> Bool {
        guard userActivity.activityType == NSUserActivityTypeBrowsingWeb,
              let url = userActivity.webpageURL
        else {
            return false
        }
        return handleLaunchURL(url)
    }

    func application(_ application: NSApplication, open urls: [URL]) {
        for url in urls {
            _ = handleLaunchURL(url)
        }
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        guard sender.title == irisDriveDisplayName,
              IrisDriveStatus.shared.closeToMenuBarOnClose
        else {
            return true
        }
        sender.orderOut(nil)
        NSLog("Iris Drive control panel hidden to menu bar")
        return false
    }

    @objc func showControlPanel() {
        NSApp.unhide(nil)
        NSApp.activate(ignoringOtherApps: true)
        observeWindows()
        (mainWindow() ?? fallbackControlPanelWindow()).makeKeyAndOrderFront(nil)
    }

    @objc private func handleShowControlPanelNotification(_ notification: Notification) {
        DispatchQueue.main.async { [weak self] in
            self?.showControlPanel()
        }
    }

    @objc private func handleShowDriveFolderNotification(_ notification: Notification) {
        showDriveFolder()
    }

    @objc private func handleE2ECreateProfileNotification(_ notification: Notification) {
        guard e2eNotificationsEnabled else {
            return
        }
        let username = notification.userInfo?["username"] as? String ?? ""
        let profilePhotoPath = notification.userInfo?["profilePhotoPath"] as? String ?? ""
        NSLog("Iris Drive e2e create profile requested")
        createProfile(username: username, profilePhotoPath: profilePhotoPath)
    }

    private func isIrisWebURL(_ url: URL) -> Bool {
        guard url.scheme == "https",
              let host = url.host?.lowercased()
        else {
            return false
        }
        return irisDriveAssociatedHosts.contains(host)
    }

    /// drive.iris.to pages the app has no native view for open in the browser.
    private func handleIrisWebURL(_ url: URL) {
        openInWebBrowser(url)
    }

    private func handleLaunchURL(_ url: URL) -> Bool {
        let classification = IrisDriveDesktopCore.classifyLinkInput(url.absoluteString)
        if handleShareLinkURL(url, classification: classification) { return true }
        if classification["kind"] as? String == "backup_invite" {
            showControlPanel()
            guard classification["is_valid"] as? Bool == true else {
                updateStatus(classification["error"] as? String ?? "Invalid backup invite")
                return true
            }
            IrisDriveStatus.shared.pendingBackupInvite = classification["normalized_input"] as? String
            return true
        }
        if classification["kind"] as? String == "share_dialog" {
            openShareDialog(url, classification: classification)
            return true
        }
        if classification["kind"] as? String == "nhash_file" || classification["kind"] as? String == "mutable_file" {
            openContentLink(classification)
            return true
        }
        if classification["kind"] as? String == "invite" {
            showControlPanel()
            linkDevice(target: url.absoluteString)
            return true
        }
        if classification["kind"] as? String == "app_key_approval" {
            showControlPanel()
            guard classification["is_valid"] as? Bool ?? false else {
                let error = (classification["error"] as? String ?? "")
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                updateStatus(error.isEmpty ? "Invalid device request" : error)
                return true
            }
            IrisDriveStatus.shared.pendingDeviceApproval = IrisDriveDeviceApprovalRequest(
                requestURL: url.absoluteString
            )
            return true
        }
        guard isIrisWebURL(url) else {
            return false
        }
        handleIrisWebURL(url)
        return true
    }

    private func installSingleInstanceNotificationObserver() {
        DistributedNotificationCenter.default().addObserver(
            self,
            selector: #selector(handleShowControlPanelNotification),
            name: irisDriveShowControlPanelNotification,
            object: nil
        )
        DistributedNotificationCenter.default().addObserver(
            self,
            selector: #selector(handleShowDriveFolderNotification),
            name: irisDriveShowDriveFolderNotification,
            object: nil
        )
    }

    private func installE2ENotificationObserverIfEnabled() {
        guard e2eNotificationsEnabled else {
            return
        }
        DistributedNotificationCenter.default().addObserver(
            self,
            selector: #selector(handleE2ECreateProfileNotification),
            name: irisDriveE2ECreateProfileNotification,
            object: nil
        )
        NSLog("Iris Drive e2e notifications enabled")
    }

    private func handOffToExistingInstanceIfNeeded() -> Bool {
        guard let bundleIdentifier = Bundle.main.bundleIdentifier else {
            return false
        }
        let currentPID = ProcessInfo.processInfo.processIdentifier
        guard let existing = NSRunningApplication
            .runningApplications(withBundleIdentifier: bundleIdentifier)
            .first(where: { !$0.isTerminated && $0.processIdentifier != currentPID })
        else {
            return false
        }

        if !launchedHidden {
            DistributedNotificationCenter.default().postNotificationName(
                irisDriveShowControlPanelNotification,
                object: nil,
                userInfo: nil,
                deliverImmediately: true
            )
            existing.activate(options: [.activateAllWindows])
        }
        NSLog(
            "Iris Drive instance already running at pid \(existing.processIdentifier); exiting duplicate pid \(currentPID)"
        )
        NSApp.terminate(nil)
        return true
    }

    @objc func setCloseToMenuBarOnClose(_ enabled: Bool) {
        UserDefaults.standard.set(enabled, forKey: IrisDriveStatus.closeToMenuBarOnCloseKey)
        IrisDriveStatus.shared.closeToMenuBarOnClose = enabled
        NSLog("Iris Drive menu bar on close set to \(enabled)")
    }

    @objc func showDriveFolder() {
        showMountedDriveFolder()
    }

    func openShareFolder(path: String) {
        let path = path.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !path.isEmpty else {
            updateStatus("Share folder path missing")
            return
        }
        guard fileProviderIntegrationEnabled else {
            handleFileProviderOpenFailure("FileProvider disabled")
            return
        }
        showFileProviderItem(path: path)
    }

    @objc func copyDriveLink() {
        guard let link = currentSnapshotLink(), !link.isEmpty else {
            NSSound.beep()
            return
        }
        copyText(link, statusMessage: "drive.iris.to link copied")
        NSLog("Iris Drive drive.iris.to link copied")
    }

    @objc func copyAppKey() {
        copyText(IrisDriveStatus.shared.currentAppKeyNpub, statusMessage: "Device ID copied")
    }

    @objc func copyDeviceKey() {
        copyText(IrisDriveStatus.shared.deviceNpub, statusMessage: "Device ID copied")
    }

    @objc func copyAppKeyLinkRequest() {
        copyText(IrisDriveStatus.shared.appKeyLinkRequestURL, statusMessage: "Request link copied")
    }

    private func copyText(_ value: String?, statusMessage: String) {
        guard let value = value?.trimmingCharacters(in: .whitespacesAndNewlines),
              !value.isEmpty
        else {
            NSSound.beep()
            return
        }
        irisDriveCopyToPasteboard(value, feedback: statusMessage)
        updateStatus(statusMessage)
    }

    @objc func openDriveLink() {
        openInWebBrowser(IrisDriveStatus.shared.driveHomeURL)
    }

    @objc func openSitesPortal() {
        guard IrisDriveStatus.shared.localNhashResolverEnabled,
              let link = IrisDriveStatus.shared.sitesPortalURL,
              let url = URL(string: link)
        else {
            NSSound.beep()
            return
        }
        NSWorkspace.shared.open(url)
    }

    @objc func openConfigFolder() {
        let paths = runtimePathsForMenu ?? runtimePaths()
        NSWorkspace.shared.open(paths.configDirectory)
    }

    @objc func startSync() {
        guard !IrisDriveStatus.shared.revoked else {
            updateStatus("Device removed")
            setDaemonRunning(false)
            return
        }
        let paths = runtimePathsForMenu ?? runtimePaths()
        runtimePathsForMenu = paths
        userRequestedSyncStop = false
        startDaemon(idriveExecutableURL(), paths: paths)
    }

    @objc func stopSync() {
        userRequestedSyncStop = true
        daemonRestartWorkItem?.cancel()
        daemonRestartWorkItem = nil
        statusRefreshTimer?.invalidate()
        statusRefreshTimer = nil
        stopExternalDaemonStatusWatcher()
        let paths = runtimePathsForMenu ?? runtimePaths()
        if externalDaemonMode {
            setDaemonRunning(true)
            updateStatus("Sync managed externally")
            return
        }
        if daemonServiceActive {
            stopDaemonService(paths: paths)
            return
        }
        guard let daemon else {
            setDaemonRunning(false)
            return
        }
        terminateDaemonProcess(daemon)
        self.daemon = nil
        setDaemonRunning(false)
        updateStatus("Sync paused")
    }

    private func terminateDaemonProcess(_ process: Process) {
        guard process.isRunning else { return }
        let pid = process.processIdentifier
        process.terminate()
        let deadline = Date().addingTimeInterval(2)
        while process.isRunning && Date() < deadline {
            RunLoop.current.run(mode: .default, before: Date().addingTimeInterval(0.05))
        }
        if process.isRunning {
            let kill = Process()
            kill.executableURL = URL(fileURLWithPath: "/bin/kill")
            kill.arguments = ["-KILL", "\(pid)"]
            try? kill.run()
            kill.waitUntilExit()
        }
    }

    @objc func restartSync() {
        if daemonServiceActive {
            userRequestedSyncStop = false
            let paths = runtimePathsForMenu ?? runtimePaths()
            restartDaemonService(
                idriveExecutableURL(),
                paths: paths,
                refreshDefinition: !currentProcessHasEntitlement("com.apple.security.app-sandbox")
            )
            return
        }
        stopSync()
        startSync()
    }

    @objc func updateDaemonService() {
        userRequestedSyncStop = false
        daemonRestartWorkItem?.cancel()
        daemonRestartWorkItem = nil
        let paths = runtimePathsForMenu ?? runtimePaths()
        if daemonServiceActive {
            restartDaemonService(
                idriveExecutableURL(),
                paths: paths,
                refreshDefinition: !currentProcessHasEntitlement("com.apple.security.app-sandbox")
            )
            return
        }
        restartSync()
    }

    @objc func toggleSync() {
        if IrisDriveStatus.shared.daemonRunning {
            stopSync()
        } else {
            startSync()
        }
    }

    func addRelay(_ value: String) {
        mutateRelayConfig(arguments: ["relays", "add", value])
    }

    func updateRelay(_ oldValue: String, newValue: String) {
        mutateRelayConfig(arguments: ["relays", "update", oldValue, newValue])
    }

    func removeRelay(_ value: String) {
        mutateRelayConfig(arguments: ["relays", "remove", value])
    }

    func resetRelays() {
        mutateRelayConfig(arguments: ["relays", "reset"])
    }

    func resetInvite() {
        dispatchNativeAction(
            ["type": "reset_invite"],
            progress: "Resetting invite",
            success: "Invite reset"
        )
    }

    func setLocalNhashResolver(_ enabled: Bool) {
        guard let paths = runtimePathsForMenu else {
            NSSound.beep()
            return
        }
        let idrive = idriveExecutableURL()
        let shouldRestart = IrisDriveStatus.shared.daemonRunning && !externalDaemonMode
        IrisDriveStatus.shared.localNhashResolverEnabled = enabled
        updateStatus(enabled ? "Local resolver enabled" : "Local resolver disabled")
        DispatchQueue.global(qos: .utility).async {
            do {
                _ = try self.runIDrive(
                    idrive,
                    arguments: ["nhash-resolver", enabled ? "enable" : "disable"],
                    paths: paths
                )
                DispatchQueue.main.async {
                    if shouldRestart {
                        self.restartSync()
                    } else {
                        self.refreshStatus()
                    }
                }
            } catch {
                NSLog("Iris Drive local resolver update failed: \(error)")
                DispatchQueue.main.async {
                    self.refreshStatus()
                    NSSound.beep()
                }
            }
        }
    }

    func createProfile(username: String, profilePhotoPath: String) {
        var extra = ["--force"]
        let username = username.trimmingCharacters(in: .whitespacesAndNewlines)
        if !username.isEmpty {
            extra += ["--username", username]
            let profilePhotoPath = profilePhotoPath.trimmingCharacters(in: .whitespacesAndNewlines)
            if !profilePhotoPath.isEmpty {
                extra += ["--profile-photo", profilePhotoPath]
            }
        }
        let args = setupArguments(command: "init", label: defaultDeviceLabel(), extra: extra)
        finishSetup(arguments: args)
    }

    func restoreProfile(recoverySecret: String) {
        let recoverySecret = recoverySecret.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !recoverySecret.isEmpty else {
            updateStatus("Recovery phrase or secret key required")
            return
        }
        if recoverySecret.hasPrefix("bunker://") {
            dispatchNativeAction(
                ["type": "restore_profile", "recovery_secret": recoverySecret, "app_key_label": defaultDeviceLabel()],
                progress: "Waiting for your signer", success: "Signed in", restartSyncAfterSuccess: true
            )
            return
        }
        let args = setupArguments(
            command: "restore",
            label: defaultDeviceLabel(),
            extra: [recoverySecret, "--force"]
        )
        finishSetup(arguments: args)
    }

    func exportRecoverySecret() -> [String: Any] {
        guard let paths = runtimePathsForMenu else {
            return ["error": "runtime paths are not ready"]
        }
        return IrisDriveDesktopCore.exportRecoverySecret(
            dataDir: paths.configDirectory.path
        )
    }

    func linkDevice(target: String) {
        let target = target.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !target.isEmpty else {
            updateStatus("Device link target required")
            return
        }
        let args = setupArguments(command: "link", label: defaultDeviceLabel(), extra: [target, "--force"])
        finishSetup(arguments: args)
    }

    func startJoinRequest() {
        dispatchNativeAction(
            ["type": "start_join_request", "app_key_label": defaultDeviceLabel()],
            progress: "Preparing join request",
            success: "Join request ready",
            restartSyncAfterSuccess: true
        )
    }

    func classifyDeviceInviteInput(_ input: String, completion: @escaping (String, Bool) -> Void) {
        validateInput(input, completion: completion) { text in
            IrisDriveDesktopCore.validateDeviceInviteInput(text)
        }
    }

    func classifyDeviceApprovalInput(_ input: String, completion: @escaping (String, Bool) -> Void) {
        validateInput(input, completion: completion) { text in
            IrisDriveDesktopCore.validateDeviceApprovalInput(text)
        }
    }

    private func validateInput(
        _ input: String,
        completion: @escaping (String, Bool) -> Void,
        validator: @escaping (String) -> Bool
    ) {
        let trimmed = input.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            DispatchQueue.main.async {
                completion(trimmed, false)
            }
            return
        }

        DispatchQueue.global(qos: .utility).async {
            let isComplete = validator(trimmed)
            DispatchQueue.main.async {
                completion(trimmed, isComplete)
            }
        }
    }

    private func unmountFileProviderDomain(reason: String) {
        fileProviderDomainState = .unavailable
        lastExternalFileProviderSignalKey = nil
        lastProviderSignalProbeKey = nil
        lastFileProviderReimportKey = nil
        fileProviderSignalWorkItem?.cancel()
        fileProviderSignalWorkItem = nil
        pendingFileProviderDirectoryPaths = nil
        guard fileProviderIntegrationEnabled else {
            return
        }
        removeFileProviderDomainRegistration(
            reason: reason,
            runtime: currentFileProviderRuntimeConfig()
        )
    }

    @objc func logout() {
        let paths = runtimePathsForMenu ?? runtimePaths()
        runtimePathsForMenu = paths
        stopSync()
        unmountFileProviderDomain(reason: "logout")
        dispatchNativeAction(
            ["type": "logout"],
            progress: "Logging out",
            success: "Logged out"
        )
    }

    func approveDevice(
        _ device: String,
        label: String,
        completion: ((Result<Void, Error>) -> Void)? = nil
    ) {
        let device = device.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !device.isEmpty else {
            updateStatus("Device request required")
            completion?(.failure(NSError(
                domain: "IrisDriveMac",
                code: 40,
                userInfo: [NSLocalizedDescriptionKey: "Device request required"]
            )))
            return
        }
        let label = label.trimmingCharacters(in: .whitespacesAndNewlines)
        dispatchNativeAction(
            ["type": "approve_device", "request": device, "label": label],
            progress: "Approving device",
            success: "Device approved",
            restartSyncAfterSuccess: true,
            completion: {
                completion?(.success(()))
            },
            failure: { error in
                completion?(.failure(error))
            }
        )
    }

    func addRecoveryDevice(_ recoveryPubkey: String) {
        let recoveryPubkey = recoveryPubkey.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !recoveryPubkey.isEmpty else {
            updateStatus("Recovery key required")
            return
        }
        dispatchNativeAction(
            ["type": "add_recovery_device", "recovery_pubkey": recoveryPubkey],
            progress: "Adding recovery key",
            success: "Recovery key added",
            restartSyncAfterSuccess: true
        )
    }

    func rejectDevice(_ request: String) {
        let request = request.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !request.isEmpty else {
            updateStatus("Device request required")
            return
        }
        dispatchNativeAction(
            ["type": "reject_device", "request": request],
            progress: "Rejecting device",
            success: "Device request rejected"
        )
    }

    func appointAdmin(_ device: String) {
        setDeviceAdminRole(device, makeAdmin: true)
    }

    func demoteAdmin(_ device: String) {
        setDeviceAdminRole(device, makeAdmin: false)
    }

    func renameDevice(_ device: String, label: String) {
        let device = device.trimmingCharacters(in: .whitespacesAndNewlines)
        let label = label.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !device.isEmpty else {
            updateStatus("Device ID required")
            return
        }
        guard !label.isEmpty else {
            updateStatus("Device name required")
            return
        }

        dispatchNativeAction(
            ["type": "rename_device", "app_key_pubkey": device, "label": label],
            progress: "Renaming device",
            success: "Device renamed"
        )
    }

    func deleteDevice(_ device: String) {
        let device = device.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !device.isEmpty else {
            updateStatus("Device ID required")
            return
        }

        dispatchNativeAction(
            ["type": "revoke_device", "app_key_pubkey": device],
            progress: "Removing device",
            success: "Device removed",
            restartSyncAfterSuccess: true
        )
    }

    private func setDeviceAdminRole(_ device: String, makeAdmin: Bool) {
        let device = device.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !device.isEmpty else {
            updateStatus("Device ID required")
            return
        }

        dispatchNativeAction(
            [
                "type": makeAdmin ? "appoint_admin" : "demote_admin",
                "app_key_pubkey": device,
            ],
            progress: makeAdmin ? "Making admin" : "Removing admin",
            success: makeAdmin ? "Device made admin" : "Admin removed"
        )
    }

    func createShare(sourcePath: String, completion: (() -> Void)? = nil) {
        let sourcePath = normalizedShareSourceInput(sourcePath)
        guard !sourcePath.isEmpty else {
            updateStatus("Folder path required")
            return
        }
        let paths = runtimePathsForMenu ?? runtimePaths()
        runtimePathsForMenu = paths
        guard let resolvedSourcePath = shareSourcePathForCreate(sourcePath, paths: paths) else {
            return
        }
        dispatchNativeAction(
            [
                "type": "create_share",
                "source_path": resolvedSourcePath,
                "display_name": "",
            ],
            progress: "Creating share",
            success: "Share created",
            completion: { [weak self] in
                self?.signalFileProviderDomain(directoryPaths: [resolvedSourcePath])
                completion?()
            }
        )
    }

    private func shareSourcePathForCreate(_ sourcePath: String, paths: IrisDriveRuntimePaths) -> String? {
        let payload = IrisDriveDesktopCore.providerList(dataDir: paths.configDirectory.path)
        if let error = payload["error"] as? String, !error.isEmpty {
            updateStatus("Drive unavailable")
            NSLog("Iris Drive share source validation failed: \(error)")
            return nil
        }
        let entries = payload["entries"] as? [[String: Any]] ?? []
        if let entry = providerEntry(sourcePath, entries: entries) {
            guard entry["kind"] as? String == "directory" else {
                updateStatus("Share source must be a folder")
                return nil
            }
            return sourcePath
        }

        let createdPath = defaultCreatedShareSourcePath(sourcePath)
        if let entry = providerEntry(createdPath, entries: entries) {
            guard entry["kind"] as? String == "directory" else {
                updateStatus("\(createdPath) is not a folder")
                return nil
            }
            return createdPath
        }

        let mkdir = IrisDriveDesktopCore.providerMkdir(
            dataDir: paths.configDirectory.path,
            path: createdPath
        )
        if let error = mkdir["error"] as? String, !error.isEmpty {
            updateStatus("Could not create share folder")
            NSLog("Iris Drive share source folder creation failed for \(createdPath): \(error)")
            return nil
        }
        return mkdir["path"] as? String ?? createdPath
    }

    private func providerEntry(_ path: String, entries: [[String: Any]]) -> [String: Any]? {
        entries.first { $0["path"] as? String == path }
    }

    private func defaultCreatedShareSourcePath(_ sourcePath: String) -> String {
        if sourcePath == "Shared" || sourcePath.hasPrefix("Shared/") {
            return sourcePath
        }
        return "Shared/\(sourcePath)"
    }

    private func normalizedShareSourceInput(_ sourcePath: String) -> String {
        sourcePath
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .trimmingCharacters(in: CharacterSet(charactersIn: "/"))
    }

    func acceptShareInvite(_ invite: String) {
        let invite = invite.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !invite.isEmpty else {
            updateStatus("Invite link required")
            return
        }
        dispatchNativeAction(
            ["type": "accept_share_invite", "invite": invite],
            progress: "Accepting share",
            success: "Share accepted"
        )
    }

    func inviteShareMember(
        shareId: String,
        profileId: String,
        appKey: String,
        role: String,
        representativeNpubHint: String,
        displayName: String,
        label: String
    ) {
        let profileId = profileId.trimmingCharacters(in: .whitespacesAndNewlines)
        let appKey = appKey.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !profileId.isEmpty, !appKey.isEmpty else {
            updateStatus("Recipient details required")
            return
        }
        dispatchNativeAction(
            [
                "type": "invite_share_member",
                "share_id": shareId,
                "profile_id": profileId,
                "app_key": appKey,
                "role": role,
                "representative_npub_hint": representativeNpubHint,
                "display_name": displayName,
                "label": label,
            ],
            progress: "Creating invite link",
            success: "Invite link created"
        ) {
            if let invite = IrisDriveStatus.shared.lastShareInviteURL {
                irisDriveCopyToPasteboard(invite, feedback: "Invite link copied")
            }
        }
    }

    func inviteShareMemberFromEvidence(
        shareId: String,
        evidenceJson: String,
        role: String,
        displayName: String
    ) {
        let evidenceJson = evidenceJson.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !evidenceJson.isEmpty else {
            updateStatus("Recipient evidence required")
            return
        }
        dispatchNativeAction(
            [
                "type": "invite_share_member_from_evidence",
                "share_id": shareId,
                "evidence_json": evidenceJson,
                "role": role,
                "display_name": displayName,
            ],
            progress: "Creating invite link",
            success: "Invite link created"
        ) {
            if let invite = IrisDriveStatus.shared.lastShareInviteURL {
                irisDriveCopyToPasteboard(invite, feedback: "Invite link copied")
            }
        }
    }

    func exportShareRecipientEvidence(displayName: String) {
        dispatchNativeAction(
            [
                "type": "export_share_recipient_evidence",
                "display_name": displayName,
            ],
            progress: "Exporting share identity",
            success: "Share identity exported"
        ) {
            if let evidence = IrisDriveStatus.shared.lastShareRecipientEvidence,
               !evidence.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                irisDriveCopyToPasteboard(evidence, feedback: "Share identity copied")
            }
        }
    }

    func revokeShareMember(shareId: String, profileId: String) {
        dispatchNativeAction(
            [
                "type": "revoke_share_member",
                "share_id": shareId,
                "profile_id": profileId,
                "reason": "",
            ],
            progress: "Revoking share member",
            success: "Share member revoked"
        )
    }

    func deleteShare(shareId: String, providerPaths: [String] = []) {
        dispatchNativeAction(
            [
                "type": "delete_share",
                "share_id": shareId,
            ],
            progress: "Deleting share",
            success: "Share deleted",
            completion: { [weak self] in
                self?.signalFileProviderDomain(directoryPaths: providerPaths)
            }
        )
    }

    func addShareShortcut(shareId: String) {
        dispatchNativeAction(
            [
                "type": "add_share_shortcut",
                "share_id": shareId,
                "path": "",
                "parent": "",
                "target_path": "",
            ],
            progress: "Adding to My Drive",
            success: "Added to My Drive",
            completion: { [weak self] in
                self?.signalFileProviderDomain()
            }
        )
    }

    func repairShareWraps(shareId: String) {
        dispatchNativeAction(
            ["type": "repair_share_wraps", "share_id": shareId],
            progress: "Repairing share keys",
            success: "Share keys repaired"
        )
    }

    @objc func quitApp() {
        NSApp.terminate(nil)
    }

    private func installStatusItem() {
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        item.button?.image = statusIcon()
        item.button?.toolTip = irisDriveDisplayName

        let menu = NSMenu()
        let status = NSMenuItem(title: IrisDriveStatus.shared.message, action: nil, keyEquivalent: "")
        status.isEnabled = false
        menu.addItem(status)
        menu.addItem(.separator())
        let controlPanelItem = NSMenuItem(
            title: "Open Control Panel",
            action: #selector(showControlPanel),
            keyEquivalent: ""
        )
        controlPanelItem.target = self
        menu.addItem(controlPanelItem)

        let showDriveItem = NSMenuItem(
            title: "Open Drive Folder",
            action: #selector(showDriveFolder),
            keyEquivalent: ""
        )
        showDriveItem.target = self
        menu.addItem(showDriveItem)

        menu.addItem(.separator())
        let syncItem = NSMenuItem(
            title: "Resume Sync",
            action: #selector(toggleSync),
            keyEquivalent: ""
        )
        syncItem.target = self
        menu.addItem(syncItem)

        menu.addItem(.separator())
        let quitItem = NSMenuItem(
            title: "Quit",
            action: #selector(quitApp),
            keyEquivalent: "q"
        )
        quitItem.target = self
        menu.addItem(quitItem)

        item.menu = menu
        statusItem = item
        statusMenuItem = status
        syncMenuItem = syncItem
        updateSyncMenuItem(running: IrisDriveStatus.shared.daemonRunning)
        irisDriveDebugLog("Iris Drive menu bar item installed")
    }

    private func mutateRelayConfig(arguments: [String]) {
        guard let paths = runtimePathsForMenu else {
            NSSound.beep()
            return
        }
        let idrive = idriveExecutableURL()
        let shouldRestart = IrisDriveStatus.shared.daemonRunning
        DispatchQueue.global(qos: .utility).async {
            do {
                _ = try self.runIDrive(idrive, arguments: arguments, paths: paths)
                self.refreshStatus()
                if shouldRestart {
                    DispatchQueue.main.async {
                        self.restartSync()
                    }
                }
            } catch {
                NSLog("Iris Drive relay update failed: \(error)")
                DispatchQueue.main.async {
                    NSSound.beep()
                }
            }
        }
    }

    private func installWindowObserver() {
        guard windowObserver == nil else { return }
        windowObserver = NotificationCenter.default.addObserver(
            forName: NSWindow.didBecomeMainNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            self?.observeWindows()
        }
    }

    private func observeWindows() {
        for window in NSApp.windows where window.title == irisDriveDisplayName {
            window.delegate = self
            if window.isVisible && controlPanelWindow == nil {
                controlPanelWindow = window
            }
        }
    }

    private func mainWindow() -> NSWindow? {
        if let controlPanelWindow {
            return controlPanelWindow
        }
        let window = NSApp.windows.first(where: {
            $0.isVisible && (
            $0.title == irisDriveDisplayName
                || $0.identifier?.rawValue == irisDriveControlPanelWindowID
            )
        })
        controlPanelWindow = window
        return window
    }

    private func fallbackControlPanelWindow() -> NSWindow {
        if let controlPanelWindow {
            return controlPanelWindow
        }
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 900, height: 640),
            styleMask: [.titled, .closable, .miniaturizable, .resizable],
            backing: .buffered,
            defer: false
        )
        window.title = irisDriveDisplayName
        window.identifier = NSUserInterfaceItemIdentifier(irisDriveControlPanelWindowID)
        window.delegate = self
        window.contentView = NSHostingView(
            rootView: IrisDriveControlPanel(status: IrisDriveStatus.shared, controller: self)
                .frame(minWidth: 780, minHeight: 520)
        )
        window.center()
        controlPanelWindow = window
        return window
    }

    private func statusIcon() -> NSImage {
        let image = NSImage(size: NSSize(width: 18, height: 18), flipped: false) { rect in
            NSColor.black.set()

            let ring = NSBezierPath(ovalIn: NSRect(x: 3.2, y: 3.2, width: 11.6, height: 11.6))
            ring.lineWidth = 2.4
            ring.stroke()

            NSBezierPath(ovalIn: NSRect(x: 8.0, y: 8.0, width: 2.0, height: 2.0)).fill()

            let reader = NSBezierPath()
            reader.move(to: NSPoint(x: 4.0, y: 4.0))
            reader.line(to: NSPoint(x: 7.9, y: 7.9))
            reader.lineWidth = 2.4
            reader.lineCapStyle = .round
            reader.stroke()

            return rect.width > 0
        }
        image.accessibilityDescription = irisDriveDisplayName
        image.isTemplate = true
        return image
    }

    func bootstrapAndStartDaemon() {
        let idrive = idriveExecutableURL()
        if idrive == nil {
            NSLog("Iris Drive bundled idrive helper not found; using PATH lookup")
        }

        let paths = runtimePaths()
        NSLog("Iris Drive runtime paths config=\(paths.configDirectory.path)")
        runtimePathsForMenu = paths
        guard localProfileExists(paths: paths) || adoptPreviousTeamDrive(paths: paths) else {
            return
        }
        DispatchQueue.main.async { [weak self] in
            self?.performUpdateAction("resume")
        }
        do {
            try ensureDirectory(paths.configDirectory)
            if !localProfileExists(paths: paths) {
                irisDriveDebugLog("Iris Drive local profile not found at \(paths.configDirectory.path)")
                markStartupStateLoaded()
                updateStatus("Setup needed")
                return
            }

            try applyNativeStateJson(desktopCore.stateJson())
            DispatchQueue.main.async { [weak self] in
                guard let self else { return }
                self.updateStatus("Turning sync on")
                self.startDaemon(idrive, paths: paths)
            }
        } catch {
            NSLog("Iris Drive daemon bootstrap failed: \(error)")
            reportStartupPhase(.failed(reason: error.localizedDescription, migrating: false))
        }
    }

    /// Copies the Drive of the previous signing team's app once. Reading it makes
    /// macOS ask whether Iris Drive may access data from other apps, so the copy
    /// waits for that answer. Without the copy this install would start empty.
    private func adoptPreviousTeamDrive(paths: IrisDriveRuntimePaths) -> Bool {
        let customBase = ProcessInfo.processInfo.environment["IRIS_DRIVE_APP_BASE_DIR"] ?? ""
        guard customBase.isEmpty,
              let previous = IrisDriveSigningTeamMove.previousApplicationSupportDirectory(
                  currentTeam: currentProcessTeamIdentifier()
              )
        else {
            return true
        }
        return DriveStartupPhase.attemptMigration(report: reportStartupPhase) {
            // The folder picker's read grant belongs to this process.
            try IrisDriveDesktopCore.adoptPreviousAppData(from: previous, to: paths.configDirectory.deletingLastPathComponent())
        }
    }

    private func markStartupStateLoaded() { DispatchQueue.main.async { IrisDriveStatus.shared.stateLoaded = true } }

    func localProfileExists(paths: IrisDriveRuntimePaths) -> Bool {
        FileManager.default.fileExists(
            atPath: paths.configDirectory.appendingPathComponent("key").path
        )
    }

    private func ensureDirectory(_ url: URL) throws {
        var isDirectory: ObjCBool = false
        if FileManager.default.fileExists(atPath: url.path, isDirectory: &isDirectory) {
            if isDirectory.boolValue {
                return
            }
            throw NSError(
                domain: "IrisDriveMac",
                code: 20,
                userInfo: [NSLocalizedDescriptionKey: "\(url.path) is not a directory"]
            )
        }
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
    }

    private func setupArguments(command: String, label: String, extra: [String]) -> [String] {
        var arguments = [command] + extra
        let label = label.trimmingCharacters(in: .whitespacesAndNewlines)
        if !label.isEmpty {
            arguments += ["--label", label]
        }
        return arguments
    }

    private func defaultDeviceLabel() -> String {
        let candidates = [
            Host.current().localizedName,
            ProcessInfo.processInfo.hostName,
        ]
        for candidate in candidates {
            let label = candidate?
                .trimmingCharacters(in: .whitespacesAndNewlines)
                .split(separator: ".")
                .first
                .map(String.init) ?? ""
            if !label.isEmpty && label.lowercased() != "localhost" {
                return label
            }
        }
        return "Mac"
    }

    private func finishSetup(arguments: [String]) {
        let idrive = idriveExecutableURL()
        let paths = runtimePaths()
        runtimePathsForMenu = paths
        updateStatus("Setting up")
        nativeCoreQueue.async { [weak self] in
            guard let self else { return }
            do {
                try FileManager.default.createDirectory(
                    at: paths.configDirectory,
                    withIntermediateDirectories: true
                )
                _ = try self.runIDrive(idrive, arguments: arguments, paths: paths)
                let nativeState = try self.nativeStatePayload(from: self.desktopCore.refreshJson())
                self.applyNativeStatePayload(nativeState)
                let setupComplete = Self.nativeStateSetupComplete(nativeState)
                NSLog(setupComplete ? "Iris Drive setup succeeded" : "Iris Drive setup awaiting approval")
                if setupComplete {
                    self.prepareFileProviderRuntime(paths: paths, idrive: idrive)
                }
                DispatchQueue.main.async {
                    self.userRequestedSyncStop = false
                    self.startDaemon(idrive, paths: paths)
                }
            } catch {
                NSLog("Iris Drive setup failed: \(error)")
                self.updateStatus("Setup failed")
            }
        }
    }

    private func showMountedDriveFolder() {
        guard fileProviderIntegrationEnabled else {
            handleFileProviderOpenFailure("FileProvider disabled")
            return
        }
        showFileProviderItem(path: nil)
    }

    private func showFileProviderItem(path targetPath: String?) {
        let paths = runtimePathsForMenu ?? runtimePaths()
        let status = IrisDriveStatus.shared
        guard !status.openingFinder else { return }
        status.finderOpenError = nil
        guard status.stateLoaded else {
            handleFileProviderOpenFailure("Drive is still loading")
            return
        }
        guard localProfileExists(paths: paths), status.setupComplete else {
            handleFileProviderOpenFailure(status.revoked ? "Device removed" : (status.awaitingApproval ? "Waiting for approval" : "Setup needed"))
            return
        }
        guard fileProviderIntegrationEnabled else {
            handleFileProviderOpenFailure("disabled for this signing mode")
            return
        }
        status.openingFinder = true
        if !status.daemonRunning {
            startSync()
        }
        if fileProviderDomainState == .registered && fileProviderRegistrationIdentityIsCurrent() {
            openFileProviderItem(path: targetPath)
            return
        }
        prepareFileProviderRuntime(paths: paths, idrive: idriveExecutableURL())
        let runtime = FileProviderRuntimeConfig(
            configDirectory: paths.configDirectory.path,
            idriveExecutable: idriveExecutableURL()?.path
        )
        ensureFileProviderDomainRegistered(runtime: runtime) { [weak self] state in
            DispatchQueue.main.async {
                guard let self else { return }
                self.fileProviderDomainState = state
                if state == .disabled {
                    self.resetDisabledFileProviderDomainForOpen(runtime: runtime, targetPath: targetPath)
                    return
                }
                guard state == .registered else {
                    self.handleFileProviderOpenFailure("domain unavailable")
                    return
                }
                self.openFileProviderItem(path: targetPath)
            }
        }
    }

    private func openFileProviderItem(path targetPath: String?, repairedAfterFailure: Bool = false) {
        let domain = irisDriveFileProviderDomain(runtime: currentFileProviderRuntimeConfig())
        guard let manager = NSFileProviderManager(for: domain) else {
            NSLog("Iris Drive FileProvider manager unavailable")
            if repairFileProviderDomainForOpenIfNeeded(
                reason: "manager unavailable",
                targetPath: targetPath,
                alreadyRepaired: repairedAfterFailure
            ) {
                return
            }
            handleFileProviderOpenFailure("manager unavailable")
            return
        }

        let identifier = targetPath.map { Self.fileProviderIdentifier(for: $0) } ?? .rootContainer
        manager.getUserVisibleURL(for: identifier) { [weak self] url, error in
            DispatchQueue.main.async {
                guard let self else { return }
                if let url {
                    self.openFileProviderURL(url, selectingItem: targetPath != nil)
                    return
                }

                if let error {
                    NSLog("Iris Drive mounted folder unavailable for \(targetPath ?? "root"): \(error)")
                    if self.repairFileProviderDomainForOpenIfNeeded(
                        error: error,
                        reason: "user-visible URL unavailable",
                        targetPath: targetPath,
                        alreadyRepaired: repairedAfterFailure
                    ) {
                        return
                    }
                } else {
                    NSLog("Iris Drive mounted folder unavailable for \(targetPath ?? "root")")
                }
                self.handleFileProviderOpenFailure(error?.localizedDescription ?? "The drive folder is unavailable")
            }
        }
    }

    private func repairFileProviderDomainForOpenIfNeeded(
        error: Error,
        reason: String,
        targetPath: String?,
        alreadyRepaired: Bool
    ) -> Bool {
        guard shouldRepairFileProviderDomain(after: error) else {
            return false
        }
        return repairFileProviderDomainForOpenIfNeeded(
            reason: "\(reason): \((error as NSError).domain) \((error as NSError).code)",
            targetPath: targetPath,
            alreadyRepaired: alreadyRepaired
        )
    }

    private func repairFileProviderDomainForOpenIfNeeded(
        reason: String,
        targetPath: String?,
        alreadyRepaired: Bool
    ) -> Bool {
        guard !alreadyRepaired else {
            return false
        }
        updateStatus("Repairing FileProvider")
        let runtime = currentFileProviderRuntimeConfig()
        NSLog("Iris Drive FileProvider open repair requested: \(reason)")
        resetFileProviderDomain(reason: "open failed: \(reason)", runtime: runtime) { [weak self] state in
            DispatchQueue.main.async {
                guard let self else { return }
                self.fileProviderDomainState = state
                guard state == .registered else {
                    self.handleFileProviderOpenFailure("repair failed: \(reason)")
                    return
                }
                self.openFileProviderItem(path: targetPath, repairedAfterFailure: true)
            }
        }
        return true
    }

    private func openFileProviderURL(_ url: URL, selectingItem: Bool) {
        if selectingItem {
            guard url.startAccessingSecurityScopedResource() else {
                handleFileProviderOpenFailure(CocoaError(.fileReadNoPermission).localizedDescription)
                return
            }
            defer { url.stopAccessingSecurityScopedResource() }
            IrisDriveStatus.shared.openingFinder = false
            NSWorkspace.shared.activateFileViewerSelecting([url])
            return
        }
        guard let finder = NSWorkspace.shared.urlForApplication(withBundleIdentifier: "com.apple.finder") else {
            handleFileProviderOpenFailure("Finder is unavailable")
            return
        }
        guard url.startAccessingSecurityScopedResource() else {
            handleFileProviderOpenFailure(CocoaError(.fileReadNoPermission).localizedDescription)
            return
        }
        NSWorkspace.shared.open([url], withApplicationAt: finder, configuration: NSWorkspace.OpenConfiguration()) { _, error in
            url.stopAccessingSecurityScopedResource()
            DispatchQueue.main.async {
                if let error { self.handleFileProviderOpenFailure(error.localizedDescription) }
                else {
                    IrisDriveStatus.shared.openingFinder = false
                    irisDriveDebugLog("Iris Drive mounted drive folder opened: \(url.path)")
                }
            }
        }
    }

    private func handleFileProviderOpenFailure(_ reason: String) {
        IrisDriveStatus.shared.openingFinder = false
        IrisDriveStatus.shared.finderOpenError = reason
        updateStatus("FileProvider unavailable")
        irisDriveDebugLog("Iris Drive FileProvider open failed: \(reason)")
    }

    private func resetDisabledFileProviderDomainForOpen(
        runtime: FileProviderRuntimeConfig,
        targetPath: String?
    ) {
        updateStatus("Repairing FileProvider")
        NSLog("Iris Drive FileProvider domain disabled; resetting before open")
        resetFileProviderDomain(reason: "open requested while disabled", runtime: runtime) { [weak self] state in
            DispatchQueue.main.async {
                guard let self else { return }
                self.fileProviderDomainState = state
                guard state == .registered else {
                    self.handleFileProviderOpenFailure("domain disabled")
                    return
                }
                self.openFileProviderItem(path: targetPath)
            }
        }
    }

    private func startDaemon(_ idrive: URL?, paths: IrisDriveRuntimePaths) {
        guard daemon == nil else { return }
        guard !IrisDriveStatus.shared.revoked else {
            updateStatus("Device removed")
            setDaemonRunning(false)
            return
        }
        guard localProfileExists(paths: paths) else {
            updateStatus("Setup needed")
            setDaemonRunning(false)
            return
        }
        daemonRestartWorkItem?.cancel()
        daemonRestartWorkItem = nil

        if externalDaemonMode {
            NSLog("Iris Drive external daemon mode enabled; app will not spawn bundled idrive")
            setDaemonRunning(true)
            updateStatus("Sync on")
            startStatusRefreshTimer(interval: irisDriveAppManagedDaemonStatusRefreshMinimumInterval)
            startExternalDaemonStatusWatcher(paths: paths)
            refreshStatus()
            return
        }

        if daemonServiceSupervisionEnabled {
            startDaemonService(idrive, paths: paths)
            return
        }

        startAppManagedDaemon(idrive, paths: paths)
    }

    func startStatusRefreshTimer(interval: TimeInterval) {
        DispatchQueue.main.async {
            self.statusRefreshTimer?.invalidate()
            let timer = Timer(timeInterval: interval, repeats: true) { [weak self] _ in
                self?.refreshStatus()
            }
            timer.tolerance = min(interval / 2, 1.0)
            self.statusRefreshTimer = timer
            RunLoop.main.add(timer, forMode: .common)
        }
    }

    func startExternalDaemonStatusWatcher(paths: IrisDriveRuntimePaths) {
        DispatchQueue.main.async {
            self.stopExternalDaemonStatusWatcher()
            self.startExternalDaemonStatusDirectoryWatcher(paths: paths)
            self.startExternalDaemonStatusFileWatcher(paths: paths)
        }
    }

    private func stopExternalDaemonStatusWatcher() {
        externalStatusRefreshWorkItem?.cancel()
        externalStatusRefreshWorkItem = nil
        externalStatusFileSource?.cancel()
        externalStatusFileSource = nil
        externalStatusDirectorySource?.cancel()
        externalStatusDirectorySource = nil
    }

    private func startExternalDaemonStatusDirectoryWatcher(paths: IrisDriveRuntimePaths) {
        let directory = paths.configDirectory
        let descriptor = open(directory.path, O_EVTONLY)
        guard descriptor >= 0 else {
            NSLog("Iris Drive daemon status directory watch unavailable: \(directory.path)")
            return
        }
        externalStatusDirectoryDescriptor = descriptor
        let source = DispatchSource.makeFileSystemObjectSource(
            fileDescriptor: descriptor,
            eventMask: [.write, .rename, .delete],
            queue: .main
        )
        source.setEventHandler { [weak self] in
            guard let self else { return }
            let statusURL = paths.configDirectory.appendingPathComponent("daemon-status.json")
            let currentInode = Self.fileInode(at: statusURL)
            if self.externalStatusFileSource == nil || currentInode != self.externalStatusFileInode {
                self.startExternalDaemonStatusFileWatcher(paths: paths)
            }
            self.scheduleExternalDaemonStatusRefresh(paths: paths)
        }
        source.setCancelHandler { [weak self, descriptor] in
            close(descriptor)
            guard let self else { return }
            if self.externalStatusDirectoryDescriptor == descriptor {
                self.externalStatusDirectoryDescriptor = -1
            }
        }
        externalStatusDirectorySource = source
        source.resume()
    }

    private static func fileInode(at url: URL) -> UInt64? {
        var info = stat()
        guard stat(url.path, &info) == 0 else { return nil }
        return info.st_ino
    }

    private func startExternalDaemonStatusFileWatcher(paths: IrisDriveRuntimePaths) {
        let wasWatching = externalStatusFileSource != nil
        externalStatusFileSource?.cancel()
        externalStatusFileSource = nil
        externalStatusFileInode = nil
        let statusURL = paths.configDirectory.appendingPathComponent("daemon-status.json")
        let descriptor = open(statusURL.path, O_EVTONLY)
        guard descriptor >= 0 else { return }
        externalStatusFileDescriptor = descriptor
        externalStatusFileInode = Self.fileInode(at: statusURL)
        let source = DispatchSource.makeFileSystemObjectSource(
            fileDescriptor: descriptor,
            eventMask: [.write, .extend, .attrib, .rename, .delete],
            queue: .main
        )
        source.setEventHandler { [weak self] in
            guard let self else { return }
            let data = source.data
            if data.contains(.delete) || data.contains(.rename) {
                self.startExternalDaemonStatusFileWatcher(paths: paths)
            }
            self.scheduleExternalDaemonStatusRefresh(paths: paths)
        }
        source.setCancelHandler { [weak self, descriptor] in
            close(descriptor)
            guard let self else { return }
            if self.externalStatusFileDescriptor == descriptor {
                self.externalStatusFileDescriptor = -1
            }
        }
        externalStatusFileSource = source
        source.resume()
        if !wasWatching {
            NSLog("Iris Drive watching daemon status file: \(statusURL.path)")
        }
    }

    private func scheduleExternalDaemonStatusRefresh(paths: IrisDriveRuntimePaths) {
        externalStatusRefreshWorkItem?.cancel()
        let workItem = DispatchWorkItem { [weak self] in
            guard let self else { return }
            if self.externalDaemonMode || self.daemonServiceActive {
                // A config mutation can change authorization/profile state
                // without changing every field in daemon-status.json. Always
                // reload the authoritative CLI projection for filesystem
                // events so an external approval cannot leave the UI stale.
                self.refreshExternalDaemonStatus(paths: paths)
            } else {
                let now = Date()
                guard now.timeIntervalSince(self.lastAppManagedDaemonStatusRefreshAt)
                    >= irisDriveAppManagedDaemonStatusRefreshMinimumInterval
                else {
                    return
                }
                self.lastAppManagedDaemonStatusRefreshAt = now
                irisDriveDebugLog("Iris Drive app-managed daemon status file refresh")
                self.scheduleNativeStatusRefresh()
            }
        }
        externalStatusRefreshWorkItem = workItem
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.05, execute: workItem)
    }

    func scheduleDaemonRestart(paths: IrisDriveRuntimePaths) {
        guard !userRequestedSyncStop, !externalDaemonMode, !daemonServiceActive else { return }
        guard !IrisDriveStatus.shared.revoked else {
            updateStatus("Device removed")
            setDaemonRunning(false)
            return
        }
        guard localProfileExists(paths: paths) else {
            updateStatus("Setup needed")
            setDaemonRunning(false)
            return
        }
        daemonRestartWorkItem?.cancel()
        let item = DispatchWorkItem { [weak self] in
            guard let self,
                  self.daemon == nil,
                  !self.userRequestedSyncStop,
                  !self.externalDaemonMode
            else { return }
            self.updateStatus("Sync starting")
            self.startDaemon(self.idriveExecutableURL(), paths: paths)
        }
        daemonRestartWorkItem = item
        DispatchQueue.main.asyncAfter(deadline: .now() + 2, execute: item)
    }

    func runIDrive(
        _ idrive: URL?,
        arguments: [String],
        paths: IrisDriveRuntimePaths,
        timeout: TimeInterval = 15
    ) throws -> Data {
        let process = Process()
        configure(process, executable: idrive, arguments: arguments, paths: paths)

        let stdout = Pipe()
        let stderr = Pipe()
        process.standardOutput = stdout
        process.standardError = stderr

        var output = Data()
        var errorOutput = Data()
        let outputGroup = DispatchGroup()
        outputGroup.enter()
        DispatchQueue.global(qos: .utility).async {
            output = stdout.fileHandleForReading.readDataToEndOfFile()
            outputGroup.leave()
        }
        outputGroup.enter()
        DispatchQueue.global(qos: .utility).async {
            errorOutput = stderr.fileHandleForReading.readDataToEndOfFile()
            outputGroup.leave()
        }

        try process.run()
        let deadline = Date().addingTimeInterval(timeout)
        while process.isRunning && Date() < deadline {
            Thread.sleep(forTimeInterval: 0.05)
        }
        if process.isRunning {
            terminateDaemonProcess(process)
            outputGroup.wait()
            throw NSError(
                domain: "IrisDriveMac",
                code: 124,
                userInfo: [NSLocalizedDescriptionKey: "idrive command timed out"]
            )
        }
        process.waitUntilExit()
        outputGroup.wait()

        if process.terminationStatus != 0 {
            let errorText = String(
                data: errorOutput,
                encoding: .utf8
            ) ?? ""
            throw NSError(
                domain: "IrisDriveMac",
                code: Int(process.terminationStatus),
                userInfo: [NSLocalizedDescriptionKey: errorText]
            )
        }

        return output
    }

    func configure(
        _ process: Process,
        executable: URL?,
        arguments: [String],
        paths: IrisDriveRuntimePaths
    ) {
        var environment = ProcessInfo.processInfo.environment
        environment["IRIS_DRIVE_CONFIG_DIR"] = paths.configDirectory.path
        if arguments.first == "daemon" {
            environment["IRIS_DRIVE_PARENT_PID"] =
                "\(ProcessInfo.processInfo.processIdentifier)"
        }
        process.environment = environment

        if let executable {
            process.executableURL = executable
            process.arguments = ["--config-dir", paths.configDirectory.path] + arguments
        } else {
            process.executableURL = URL(fileURLWithPath: "/usr/bin/env")
            process.arguments = ["idrive", "--config-dir", paths.configDirectory.path] + arguments
        }
    }

    func pipeLogs(from process: Process, label: String) {
        let stdout = Pipe()
        let stderr = Pipe()
        process.standardOutput = stdout
        process.standardError = stderr

        for pipe in [stdout, stderr] {
            pipe.fileHandleForReading.readabilityHandler = { handle in
                let data = handle.availableData
                guard !data.isEmpty, let text = String(data: data, encoding: .utf8) else {
                    return
                }
                for line in text.split(whereSeparator: \.isNewline) {
                    let lineText = String(line)
                    let trimmed = lineText.trimmingCharacters(in: .whitespacesAndNewlines)
                    if trimmed.first == "{" {
                        self.handleDaemonLogLine(trimmed)
                    } else if !trimmed.isEmpty {
                        NSLog("\(label): \(trimmed)")
                    }
                }
            }
        }

        process.terminationHandler = { [weak self, weak process] _ in
            DispatchQueue.main.async {
                guard let self, self.daemon === process else { return }
                self.daemon = nil
                self.setDaemonRunning(false)
                if self.userRequestedSyncStop {
                    self.updateStatus("Sync paused")
                } else {
                    self.updateStatus("Sync starting")
                    self.scheduleDaemonRestart(paths: self.runtimePathsForMenu ?? self.runtimePaths())
                }
            }
        }
    }

    func idriveExecutableURL() -> URL? {
        let bundled = Bundle.main.executableURL?
            .deletingLastPathComponent()
            .appendingPathComponent("idrive")
        if let bundled, FileManager.default.isExecutableFile(atPath: bundled.path) {
            return bundled
        }
        return nil
    }

    func runtimePaths() -> IrisDriveRuntimePaths {
        if let override = ProcessInfo.processInfo.environment["IRIS_DRIVE_APP_BASE_DIR"],
           !override.isEmpty {
            return IrisDriveRuntimePaths(
                configDirectory: URL(fileURLWithPath: override, isDirectory: true)
                    .appendingPathComponent("Config", isDirectory: true)
            )
        }

        if let runtime = persistedFileProviderRuntime(),
           !runtime.configDirectory.isEmpty,
           !IrisDriveSigningTeamMove.isPreviousConfig(runtime.configDirectory, currentSupport: fileProviderApplicationSupportDirectory()) {
            return IrisDriveRuntimePaths(
                configDirectory: URL(fileURLWithPath: runtime.configDirectory, isDirectory: true)
            )
        }

        return IrisDriveRuntimePaths(
            configDirectory: fileProviderApplicationSupportDirectory()
                .appendingPathComponent("Config", isDirectory: true)
        )
    }

    private func currentFileProviderRuntimeConfig() -> FileProviderRuntimeConfig {
        let paths = runtimePathsForMenu ?? runtimePaths()
        return FileProviderRuntimeConfig(
            configDirectory: paths.configDirectory.path,
            idriveExecutable: idriveExecutableURL()?.path
        )
    }

    private var externalDaemonMode: Bool {
        environmentFlag("IRIS_DRIVE_EXTERNAL_DAEMON")
    }

    private var externalFileProviderRuntimeMode: Bool {
        environmentFlag("IRIS_DRIVE_FILEPROVIDER_RUNTIME_EXTERNAL")
    }

    private var resetFileProviderDomainOnStart: Bool {
        environmentFlag("IRIS_DRIVE_FILEPROVIDER_RESET_ON_START")
    }

    private var fileProviderReimportEnabled: Bool {
        environmentFlag("IRIS_DRIVE_ENABLE_FILEPROVIDER_REIMPORT")
    }

    private var e2eNotificationsEnabled: Bool {
        environmentFlag("IRIS_DRIVE_ENABLE_E2E_NOTIFICATIONS")
    }

    private var fileProviderIntegrationEnabled: Bool {
        guard !environmentFlag("IRIS_DRIVE_DISABLE_FILEPROVIDER") else {
            return false
        }
        return currentProcessHasEntitlement("com.apple.developer.fileprovider.testing-mode")
            || currentProcessHasEntitlementList("com.apple.security.application-groups")
    }

    private var singleInstanceHandoffDisabled: Bool {
        environmentFlag("IRIS_DRIVE_DISABLE_SINGLE_INSTANCE")
    }

    private func environmentFlag(_ name: String) -> Bool {
        IrisDriveEnvironment.flag(name)
    }

    private func fileProviderApplicationSupportDirectory() -> URL {
        IrisDriveAppGroup.applicationSupportDirectory(
            teamIdentifier: currentProcessTeamIdentifier()
        )
    }

    private func persistedFileProviderRuntime() -> FileProviderRuntimeConfig? {
        let url = irisDriveFileProviderProfile.storageDirectory(
            in: fileProviderApplicationSupportDirectory()
        ).appendingPathComponent(irisDriveFileProviderRuntimeFileName)
        guard let data = try? Data(contentsOf: url) else {
            return nil
        }
        do {
            return try JSONDecoder().decode(FileProviderRuntimeConfig.self, from: data)
        } catch {
            NSLog("Iris Drive runtime config decode failed at \(url.path): \(error)")
            return nil
        }
    }

    private func statusJSON(from data: Data) -> [String: Any] {
        (try? JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:]
    }

    private func nativeStatePayload(from json: String) throws -> [String: Any] {
        guard let data = json.data(using: .utf8),
              let state = try JSONSerialization.jsonObject(with: data) as? [String: Any]
        else {
            throw NSError(
                domain: "IrisDriveMac",
                code: 30,
                userInfo: [NSLocalizedDescriptionKey: "native app-core returned invalid JSON"]
            )
        }
        if let error = state["error"] as? String, !error.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            throw NSError(
                domain: "IrisDriveMac",
                code: 31,
                userInfo: [NSLocalizedDescriptionKey: error]
            )
        }
        return state
    }

    private static func nativeStateSetupComplete(_ state: [String: Any]) -> Bool {
        guard let ui = state["ui"] as? [String: Any] else {
            return false
        }
        return ui["setup_complete"] as? Bool ?? false
    }

    func applyNativeStateJson(_ json: String) throws {
        let state = try nativeStatePayload(from: json)
        DispatchQueue.main.async {
            if self.lastAppliedNativeStateJson == json && IrisDriveStatus.shared.stateLoaded {
                return
            }
            self.lastAppliedNativeStateJson = json
            self.applyNativeStatePayload(state)
        }
    }

    private func applyNativeStatePayload(_ state: [String: Any]) {
        let ui = state["ui"] as? [String: Any] ?? [:]
        DispatchQueue.main.async {
            let status = IrisDriveStatus.shared
            status.stateLoaded = true
            status.expectedDaemonBinaryVersion = self.appVersion
            status.expectedServiceBinaryVersion = self.appVersion
            let account = ui["profile"] as? [String: Any]
            let paths = ui["paths"] as? [String: Any] ?? [:]
            status.initialized = account != nil
            status.configDirectory =
                paths["data_dir"] as? String
                ?? self.runtimePathsForMenu?.configDirectory.path
            status.blocksDirectory = paths["blocks_dir"] as? String

            if let account {
                status.profileId = account["profile_id"] as? String
                status.currentAppKeyNpub = account["current_app_key_npub"] as? String
                status.deviceNpub = account["current_app_key_npub"] as? String
                status.linkedSocialNpubs = account["linked_social_npubs"] as? [String] ?? []
                status.canAdminProfile =
                    account["can_admin_profile"] as? Bool ?? false
                status.canExportRecoveryPhrase =
                    account["can_export_recovery_phrase"] as? Bool ?? false
                let request = account["app_key_link_request"] as? String ?? ""
                status.appKeyLinkRequestURL = request.isEmpty ? nil : request
                let invite = account["app_key_link_invite"] as? String ?? ""
                status.appKeyLinkInviteURL = invite.isEmpty ? nil : invite
                status.inboundAppKeyLinkRequests =
                    (account["inbound_app_key_link_requests"] as? [[String: Any]] ?? [])
                    .map(IrisDriveAppKeyLinkRequestStatus.init(json:))
            } else {
                status.profileId = nil
                status.currentAppKeyNpub = nil
                status.deviceNpub = nil
                status.linkedSocialNpubs = []
                status.appKeyLinkRequestURL = nil
                status.appKeyLinkInviteURL = nil
                status.inboundAppKeyLinkRequests = []
                status.canAdminProfile = false
                status.canExportRecoveryPhrase = false
            }

            let roots = ui["roots"] as? [[String: Any]] ?? []
            if let primary = roots.first {
                status.driveName = irisDriveUserFacingDriveName(primary["name"])
                status.workingDirectory = primary["local_path"] as? String
            } else {
                status.driveName = irisDriveDisplayName
                status.workingDirectory = nil
            }

            status.snapshotURL = ui["snapshot_link"] as? String
            status.filesIrisURL = ui["snapshot_link"] as? String
            status.setupState = ui["setup_state"] as? String ?? "not_configured"
            status.setupComplete = ui["setup_complete"] as? Bool ?? false
            status.awaitingApproval = ui["awaiting_approval"] as? Bool ?? false
            status.revoked = ui["revoked"] as? Bool ?? false
            status.setupLabel = ui["setup_label"] as? String ?? "Not linked"
            status.primaryStatus = ui["primary_status"] as? String ?? "not_setup"
            status.primaryStatusLabel = ui["primary_status_label"] as? String ?? "Ready"
            status.launchOnStartup = ui["launch_on_startup"] as? Bool ?? true
            self.syncLaunchAgentIfNeeded(enabled: status.launchOnStartup)
            if let sync = ui["sync"] as? [String: Any] {
                status.syncStatus = sync["status"] as? String ?? status.syncStatus
                status.syncStatusLabel = sync["status_label"] as? String ?? status.syncStatusLabel
            }
            status.authorizedDeviceCount = Self.intValue(ui["authorized_app_key_count"]) ?? 0
            status.onlineDeviceCount = Self.intValue(ui["online_app_key_count"]) ?? 0
            status.fileCount = Self.intValue(ui["file_count"]) ?? 0
            status.visibleFileBytes = Self.int64Value(ui["visible_file_bytes"]) ?? 0
            if let providerRefreshKey = ui["provider_change_key"] as? String {
                status.providerRefreshKey = providerRefreshKey
            }
            status.localNhashResolverEnabled =
                ui["local_nhash_resolver_enabled"] as? Bool ?? status.localNhashResolverEnabled
            let portalURL = ui["sites_portal_url"] as? String ?? ""
            status.sitesPortalURL = portalURL.isEmpty ? nil : portalURL
            let caldavURL = ui["caldav_url"] as? String ?? ""
            status.caldavURL = caldavURL.isEmpty ? nil : caldavURL
            status.relays = ui["relays"] as? [String] ?? []
            status.relayStatuses =
                (ui["relay_statuses"] as? [[String: Any]] ?? []).map(IrisDriveRelayStatus.init)
            status.backupTargets =
                (ui["backups"] as? [[String: Any]] ?? []).map(IrisDriveBackupTarget.init)
            status.friendBackups = IrisDriveFriendBackups(json: ui["friend_backups"] as? [String: Any] ?? [:])
            status.shares =
                (ui["shares"] as? [[String: Any]] ?? []).map(IrisDriveShareStatus.init)
            status.pendingShareJoins = (ui["pending_share_joins"] as? [[String: Any]] ?? []).map(IrisDrivePendingShareJoin.init)
            status.shareableFolders = ui["shareable_folders"] as? [String] ?? []
            let lastShareInvite = ui["last_share_invite"] as? String ?? ""
            status.lastShareInviteURL = lastShareInvite.isEmpty ? nil : lastShareInvite
            let lastShareRecipientEvidence = ui["last_share_recipient_evidence"] as? String ?? ""
            status.lastShareRecipientEvidence =
                lastShareRecipientEvidence.isEmpty ? nil : lastShareRecipientEvidence
            status.fips = IrisDriveFipsStatus(json: ui["fips"] as? [String: Any] ?? [:])
            status.peers =
                (ui["app_actors"] as? [[String: Any]] ?? []).map(IrisDrivePeerStatus.init)
            status.deviceStorage = IrisDriveDeviceStorage(json: ui["device_storage"] as? [String: Any] ?? [:])
            status.lastUpload = nil

            if status.setupComplete, let paths = self.runtimePathsForMenu {
                self.prepareFileProviderRuntime(paths: paths, idrive: self.idriveExecutableURL())
                self.ensureFileProviderDomainAfterStatusIfNeeded()
            } else if !status.setupComplete,
                      !status.awaitingApproval,
                      let paths = self.runtimePathsForMenu,
                      !self.localProfileExists(paths: paths),
                      self.fileProviderDomainState != .unavailable
                          || storedFileProviderRegistrationIdentity() != nil {
                self.unmountFileProviderDomain(reason: "profile cleared")
            }
            if status.revoked {
                self.userRequestedSyncStop = true
                self.daemonRestartWorkItem?.cancel()
                self.daemonRestartWorkItem = nil
                if self.daemon != nil {
                    self.stopSync()
                } else {
                    self.setDaemonRunning(false)
                }
                if self.fileProviderDomainState != .unavailable
                    || storedFileProviderRegistrationIdentity() != nil {
                    self.unmountFileProviderDomain(reason: "device revoked")
                }
                self.updateStatus("Device removed")
            }
            self.signalFileProviderDomainForProviderChangeIfNeeded(reason: "native state changed")
            irisDriveDebugLog("Iris Drive control panel updated from app-core")
        }
    }

    func dispatchNativeAction(
        _ action: [String: Any],
        progress: String,
        success: String,
        restartSyncAfterSuccess: Bool = false,
        completion: (() -> Void)? = nil,
        failure: ((Error) -> Void)? = nil
    ) {
        let paths = runtimePathsForMenu ?? runtimePaths()
        runtimePathsForMenu = paths
        updateStatus(progress)
        nativeCoreQueue.async { [weak self] in
            guard let self else { return }
            do {
                let data = try JSONSerialization.data(withJSONObject: action)
                guard let actionJson = String(data: data, encoding: .utf8) else {
                    throw NSError(
                        domain: "IrisDriveMac",
                        code: 32,
                        userInfo: [NSLocalizedDescriptionKey: "native action JSON encoding failed"]
                    )
                }
                try self.applyNativeStateJson(self.desktopCore.dispatchJson(actionJson))
                DispatchQueue.main.async {
                    self.updateStatus(success)
                    if restartSyncAfterSuccess {
                        if self.externalDaemonMode {
                            // The app can enter external-daemon mode before a
                            // profile exists. Start supervision now that setup
                            // created one so later daemon/config mutations are
                            // observed and projected into the window.
                            self.userRequestedSyncStop = false
                            self.startDaemon(self.idriveExecutableURL(), paths: paths)
                        } else if self.daemonServiceSupervisionEnabled && self.daemon == nil {
                            self.userRequestedSyncStop = false
                            self.startDaemonService(
                                self.idriveExecutableURL(),
                                paths: paths,
                                forceRestart: true
                            )
                        } else {
                            self.restartSync()
                        }
                    }
                    completion?()
                }
            } catch {
                NSLog("Iris Drive native action failed: \(error)")
                DispatchQueue.main.async {
                    self.updateStatus(error.localizedDescription)
                    NSSound.beep()
                    failure?(error)
                }
            }
        }
    }

    private func applyStatusData(_ data: Data) {
        let payload = statusJSON(from: data)
        let key = Self.canonicalStableStatusKey(payload)
        DispatchQueue.main.async {
            if let key, self.lastAppliedStatusPayloadKey == key && IrisDriveStatus.shared.stateLoaded {
                return
            }
            self.lastAppliedStatusPayloadKey = key
            self.applyStatusPayload(payload)
        }
    }

    private func applyStatusPayload(_ json: [String: Any]) {
        DispatchQueue.main.async {
            let status = IrisDriveStatus.shared
            status.stateLoaded = true
            status.expectedDaemonBinaryVersion = self.appVersion
            status.expectedServiceBinaryVersion = self.appVersion
            status.initialized = json["initialized"] as? Bool ?? false
            status.configDirectory = json["config_dir"] as? String

            if let account = json["profile"] as? [String: Any] {
                status.profileId = account["profile_id"] as? String
                status.currentAppKeyNpub = account["current_app_key_npub"] as? String
                status.deviceNpub = account["current_app_key_npub"] as? String
                status.linkedSocialNpubs = account["linked_social_npubs"] as? [String] ?? []
                status.canAdminProfile =
                    account["can_admin_profile"] as? Bool ?? false
                status.canExportRecoveryPhrase =
                    account["can_export_recovery_phrase"] as? Bool
                    ?? (status.currentAppKeyNpub == status.deviceNpub && status.currentAppKeyNpub != nil)
                status.appKeyLinkRequestURL =
                    account["app_key_link_request"] as? String
                    ?? (account["app_key_link_request"] as? [String: Any])?["url"] as? String
                status.appKeyLinkInviteURL =
                    account["app_key_link_invite"] as? String
                    ?? (account["app_key_link_invite"] as? [String: Any])?["url"] as? String
                status.inboundAppKeyLinkRequests =
                    (account["inbound_app_key_link_requests"] as? [[String: Any]] ?? [])
                    .map(IrisDriveAppKeyLinkRequestStatus.init(json:))
            } else {
                status.profileId = nil
                status.currentAppKeyNpub = nil
                status.deviceNpub = nil
                status.linkedSocialNpubs = []
                status.appKeyLinkRequestURL = nil
                status.appKeyLinkInviteURL = nil
                status.inboundAppKeyLinkRequests = []
                status.canAdminProfile = false
                status.canExportRecoveryPhrase = false
            }

            if let drives = json["drives"] as? [[String: Any]],
               let primary = drives.first(where: { $0["drive_id"] as? String == "main" }) {
                status.driveName = irisDriveUserFacingDriveName(primary["display_name"])
                status.rootCID = primary["last_root_cid"] as? String
            }

            if let hashtree = json["hashtree"] as? [String: Any] {
                status.blocksDirectory = hashtree["blocks_dir"] as? String
                status.rootCID = hashtree["current_root_cid"] as? String ?? status.rootCID
                status.rootIsPrivate = hashtree["current_root_private"] as? Bool
                status.filesIrisURL =
                    (hashtree["drive_iris_to_url"] as? String)
                    ?? (hashtree["files_iris_to_url"] as? String)
                status.snapshotURL =
                    hashtree["snapshot_url"] as? String
                    ?? hashtree["permalink_url"] as? String
                    ?? status.snapshotURL
                if let gateway = hashtree["local_gateway"] as? [String: Any] {
                    Self.applyGatewayStatus(gateway, to: status)
                }
            }

            var daemonStatusRunning: Bool?
            if let daemon = json["daemon"] as? [String: Any] {
                daemonStatusRunning = daemon["running"] as? Bool
                status.daemonBinaryVersion =
                    daemonStatusRunning == true ? (daemon["binary_version"] as? String ?? "") : ""
                if let gateway = daemon["browser_gateway"] as? [String: Any] {
                    Self.applyGatewayStatus(gateway, to: status)
                }
            }

            if let service = json["service"] as? [String: Any] {
                let serviceRunning = service["running"] as? Bool ?? false
                status.serviceBinaryVersion = service["binary_version"] as? String ?? ""
                self.daemonServiceActive = serviceRunning
                self.setDaemonRunning(serviceRunning || (daemonStatusRunning ?? false))
            } else if let daemonStatusRunning {
                status.serviceBinaryVersion = ""
                self.setDaemonRunning(daemonStatusRunning)
            }

            if let network = json["network"] as? [String: Any] {
                status.relays = network["relays"] as? [String] ?? []
                if let relayStatuses = network["relay_statuses"] as? [[String: Any]] {
                    status.relayStatuses = relayStatuses.map(IrisDriveRelayStatus.init)
                }
                status.blossomServers = network["blossom_servers"] as? [String] ?? []
                status.backupTargets =
                    (network["backup_targets"] as? [[String: Any]])?.map(IrisDriveBackupTarget.init)
                    ?? []
                status.friendBackups = IrisDriveFriendBackups(json: network["friend_backups"] as? [String: Any] ?? [:])
                status.fips = IrisDriveFipsStatus(
                    json: network["fips"] as? [String: Any] ?? [:]
                )
            }

            if let summary = json["summary"] as? [String: Any] {
                Self.applyStatusSummary(summary, to: status)
            }

            if let settings = json["settings"] as? [String: Any] {
                status.localNhashResolverEnabled =
                    settings["local_nhash_resolver_enabled"] as? Bool ?? status.localNhashResolverEnabled
                status.launchOnStartup = settings["launch_on_startup"] as? Bool ?? true
                self.syncLaunchAgentIfNeeded(enabled: status.launchOnStartup)
            }

            if let peers = json["peers"] as? [[String: Any]] {
                status.peers = peers.map(IrisDrivePeerStatus.init)
            }
            status.lastUpload = nil

            if status.setupComplete, let paths = self.runtimePathsForMenu {
                self.prepareFileProviderRuntime(paths: paths, idrive: self.idriveExecutableURL())
                self.ensureFileProviderDomainAfterStatusIfNeeded()
            } else if !status.setupComplete,
                      !status.awaitingApproval,
                      let paths = self.runtimePathsForMenu,
                      !self.localProfileExists(paths: paths),
                      self.fileProviderDomainState != .unavailable
                          || storedFileProviderRegistrationIdentity() != nil {
                self.unmountFileProviderDomain(reason: "profile cleared")
            }
            if status.revoked {
                self.userRequestedSyncStop = true
                self.daemonRestartWorkItem?.cancel()
                self.daemonRestartWorkItem = nil
                if self.daemon != nil {
                    self.stopSync()
                } else {
                    self.setDaemonRunning(false)
                }
                if self.fileProviderDomainState != .unavailable
                    || storedFileProviderRegistrationIdentity() != nil {
                    self.unmountFileProviderDomain(reason: "device revoked")
                }
                self.updateStatus("Device removed")
            }
            self.signalFileProviderDomainForProviderChangeIfNeeded(reason: "status changed")
            irisDriveDebugLog("Iris Drive control panel updated")
        }
    }

    private func handleDaemonLogLine(_ line: String) {
        let trimmed = line.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.first == "{",
              let data = trimmed.data(using: .utf8),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else {
            return
        }
        handleDaemonPayload(json)
    }

    private func handleDaemonPayload(_ json: [String: Any]) {
        DispatchQueue.main.async {
            let status = IrisDriveStatus.shared
            status.expectedDaemonBinaryVersion = self.appVersion
            status.expectedServiceBinaryVersion = self.appVersion
            if let event = json["event"] as? String {
                status.lastEvent = event
                switch event {
                case "subscribed":
                    self.updateStatus("Sync on")
                    status.relays = json["relays"] as? [String] ?? status.relays
                    if let relayStatuses = json["relay_statuses"] as? [[String: Any]] {
                        status.relayStatuses = relayStatuses.map(IrisDriveRelayStatus.init)
                    }
                case "relay_statuses":
                    if let relayStatuses = json["relay_statuses"] as? [[String: Any]] {
                        status.relayStatuses = relayStatuses.map(IrisDriveRelayStatus.init)
                    }
                case "initial_import":
                    self.updateStatus("Imported drive")
                case "initial_publish":
                    self.updateStatus("Sync on")
                case "auto_published":
                    self.updateStatus("Published")
                case "app_keys":
                    self.updateStatus("Device roster updated")
                case "drive_root":
                    self.updateStatus("Peer root updated")
                    self.signalFileProviderDomain()
                case "blossom_downloaded":
                    self.updateStatus("Fetched blocks")
                    self.signalFileProviderDomain()
                case "fips_downloaded",
                     "mounted_root",
                     "mount_refreshed",
                     "mount_refresh_skipped":
                    self.signalFileProviderDomain()
                case "shutdown":
                    self.updateStatus("Sync paused")
                case "initial_publish_error", "auto_publish_error", "apply_error":
                    self.updateStatus("Sync failed")
                default:
                    break
                }
            }
            if let version = json["binary_version"] as? String {
                status.daemonBinaryVersion = version
            }

            if json["fips_block_sync"] != nil {
                self.schedulePeerStatusRefresh()
            }

            if let rootCID = json["root_cid"] as? String {
                status.rootCID = rootCID
            }
            if let link =
                (json["drive_iris_to_url"] as? String)
                ?? (json["files_iris_to_url"] as? String) {
                status.filesIrisURL = link
            }
            if let link = json["snapshot_url"] as? String ?? json["permalink_url"] as? String {
                status.snapshotURL = link
            }
            if let upload = json["blossom_upload"] as? [String: Any] {
                let uploadStatus = IrisDriveUploadStatus(json: upload)
                status.lastUpload = uploadStatus.isInProgress ? uploadStatus : nil
            }
            if let gateway = json["browser_gateway"] as? [String: Any] {
                Self.applyGatewayStatus(gateway, to: status)
            }
            if let sync = json["sync"] as? [String: Any] {
                Self.applyDaemonSyncStatus(sync, to: status)
            }
        }
        let eventName = json["event"] as? String
        if let eventName,
           eventName.hasSuffix("_error") || eventName == "shutdown" {
            NSLog("idrive: \(eventName)")
        }
        if eventName != "heartbeat" && eventName != "fips_status" {
            scheduleAppManagedDaemonStatusRefresh()
        }
    }

    func updateStatus(_ message: String) {
        DispatchQueue.main.async {
            IrisDriveStatus.shared.message = message
            self.statusMenuItem?.title = message
        }
    }

    private static func applyStatusSummary(_ summary: [String: Any], to status: IrisDriveStatus) {
        if let setupState = summary["setup_state"] as? String {
            status.setupState = setupState
        }
        status.setupComplete = summary["setup_complete"] as? Bool ?? false
        status.awaitingApproval = summary["awaiting_approval"] as? Bool ?? false
        status.revoked = summary["revoked"] as? Bool ?? false
        if let setupLabel = summary["setup_label"] as? String {
            status.setupLabel = setupLabel
        }
        if let primaryStatus = summary["primary_status"] as? String {
            status.primaryStatus = primaryStatus
        }
        if let primaryStatusLabel = summary["primary_status_label"] as? String {
            status.primaryStatusLabel = primaryStatusLabel
        }
        if let syncStatus = summary["sync_status"] as? String {
            status.syncStatus = syncStatus
        }
        if let syncStatusLabel = summary["sync_status_label"] as? String {
            status.syncStatusLabel = syncStatusLabel
        }
        status.authorizedDeviceCount =
            Self.intValue(summary["authorized_app_key_count"]) ?? 0
        status.onlineDeviceCount =
            Self.intValue(summary["online_app_key_count"]) ?? 0
        status.fileCount = Self.intValue(summary["file_count"]) ?? 0
        status.visibleFileBytes =
            Self.int64Value(summary["visible_file_bytes"]) ?? 0
        if let providerRefreshKey = summary["provider_refresh_key"] as? String {
            status.providerRefreshKey = providerRefreshKey
        }
    }

    private static func applyGatewayStatus(_ gateway: [String: Any], to status: IrisDriveStatus) {
        if gateway["enabled"] as? Bool == false {
            status.primaryDriveGatewayURL = nil
            status.sitesPortalURL = nil
            status.caldavURL = nil
            return
        }
        if let portalURL = gateway["portal_url"] as? String,
           !portalURL.isEmpty {
            status.sitesPortalURL = portalURL
        }
        if let caldavURL = gateway["caldav_url"] as? String,
           !caldavURL.isEmpty {
            status.caldavURL = caldavURL
        }
        if let primaryDriveURL = gateway["primary_drive_url"] as? String,
           !primaryDriveURL.isEmpty {
            status.primaryDriveGatewayURL = primaryDriveURL
        }
    }

    private static func applyDaemonSyncStatus(_ sync: [String: Any], to status: IrisDriveStatus) {
        if let syncStatus = sync["status"] as? String {
            status.syncStatus = syncStatus
        }
        if let syncStatusLabel = sync["status_label"] as? String {
            status.syncStatusLabel = syncStatusLabel
        }
    }

    func refreshStatus() {
        guard let paths = runtimePathsForMenu else { return }
        if externalDaemonMode || daemonServiceActive {
            refreshExternalDaemonStatus(paths: paths)
            return
        }
        self.scheduleNativeStatusRefresh()
    }

    private func refreshExternalDaemonStatus(paths: IrisDriveRuntimePaths) {
        guard Thread.isMainThread else {
            DispatchQueue.main.async { [weak self] in
                self?.refreshExternalDaemonStatus(paths: paths)
            }
            return
        }
        if externalStatusRefreshInFlight {
            externalStatusRefreshPending = true
            return
        }
        externalStatusRefreshInFlight = true
        let previousDigest = lastExternalDaemonRefreshDigest
        let alreadyLoaded = IrisDriveStatus.shared.stateLoaded
        DispatchQueue.global(qos: .utility).async { [weak self] in
            guard let self else { return }
            let digest = Self.externalDaemonStatusDigest(paths: paths)
            if alreadyLoaded, let previousDigest, previousDigest == digest {
                DispatchQueue.main.async {
                    self.finishExternalDaemonStatusRefresh(paths: paths)
                }
                return
            }
            let statusURL = paths.configDirectory.appendingPathComponent("daemon-status.json")
            do {
                let data = try self.runIDrive(
                    self.idriveExecutableURL(),
                    arguments: ["status"],
                    paths: paths
                )
                DispatchQueue.main.async {
                    self.lastExternalDaemonRefreshDigest = digest
                }
                self.applyStatusData(data)
            } catch {
                do {
                    let data = try Data(contentsOf: statusURL)
                    guard let json = try JSONSerialization.jsonObject(with: data) as? [String: Any]
                    else {
                        DispatchQueue.main.async {
                            self.finishExternalDaemonStatusRefresh(paths: paths)
                        }
                        return
                    }
                    DispatchQueue.main.async {
                        self.lastExternalDaemonRefreshDigest = digest
                    }
                    self.applyExternalDaemonStatusPayload(json)
                } catch {
                    NSLog("Iris Drive external daemon status refresh failed: \(error)")
                }
            }
            DispatchQueue.main.async {
                self.finishExternalDaemonStatusRefresh(paths: paths)
            }
        }
    }

    private func finishExternalDaemonStatusRefresh(paths: IrisDriveRuntimePaths) {
        externalStatusRefreshInFlight = false
        if externalStatusRefreshPending {
            externalStatusRefreshPending = false
            refreshExternalDaemonStatus(paths: paths)
        }
    }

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

    private static func canonicalStableStatusKey(_ payload: [String: Any]) -> String? {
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

    private static func externalDaemonStatusDigest(paths: IrisDriveRuntimePaths) -> String {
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

    private func applyExternalDaemonStatusPayload(_ json: [String: Any]) {
        DispatchQueue.main.async {
            let status = IrisDriveStatus.shared
            status.stateLoaded = true
            status.expectedDaemonBinaryVersion = self.appVersion
            status.expectedServiceBinaryVersion = self.appVersion
            status.initialized = true
            status.configDirectory = self.runtimePathsForMenu?.configDirectory.path
            if let event = json["event"] as? String {
                status.lastEvent = event
            }
            if let relays = json["relays"] as? [String] {
                status.relays = relays
            }
            if let relayStatuses = json["relay_statuses"] as? [[String: Any]] {
                status.relayStatuses = relayStatuses.map(IrisDriveRelayStatus.init)
            }
            if let gateway = json["browser_gateway"] as? [String: Any] {
                Self.applyGatewayStatus(gateway, to: status)
            }
            if let running = json["running"] as? Bool {
                self.setDaemonRunning(running)
                status.daemonBinaryVersion = running ? (json["binary_version"] as? String ?? "") : ""
            }
            if let sync = json["sync"] as? [String: Any] {
                Self.applyDaemonSyncStatus(sync, to: status)
            }
            if let summary = json["summary"] as? [String: Any] {
                Self.applyStatusSummary(summary, to: status)
            }

            if status.setupComplete, let paths = self.runtimePathsForMenu {
                self.prepareFileProviderRuntime(paths: paths, idrive: self.idriveExecutableURL())
                self.ensureFileProviderDomainAfterStatusIfNeeded()
            }
            status.fips = IrisDriveFipsStatus(json: json["fips"] as? [String: Any] ?? [:])
            self.signalFileProviderDomainForProviderChangeIfNeeded(reason: "external status changed")
            irisDriveDebugLog("Iris Drive control panel updated from external daemon status")
        }
    }

    func prepareFileProviderRuntime(paths: IrisDriveRuntimePaths, idrive: URL?) {
        let runtimeKey = "\(paths.configDirectory.path)|\(idrive?.path ?? "")|\(externalFileProviderRuntimeMode)"
        if lastPreparedFileProviderRuntimeKey == runtimeKey {
            return
        }
        do {
            try ensureDirectory(paths.configDirectory)
            if externalFileProviderRuntimeMode {
                lastPreparedFileProviderRuntimeKey = runtimeKey
                NSLog("Iris Drive FileProvider runtime managed externally")
                return
            }
            try writeFileProviderRuntime(paths: paths, idrive: idrive)
            lastPreparedFileProviderRuntimeKey = runtimeKey
            NSLog("Iris Drive FileProvider runtime prepared")
        } catch {
            NSLog("Iris Drive FileProvider runtime preparation failed: \(error)")
        }
    }

    private func writeFileProviderRuntime(paths: IrisDriveRuntimePaths, idrive: URL?) throws {
        let runtime = FileProviderRuntimeConfig(
            configDirectory: paths.configDirectory.path,
            idriveExecutable: idrive?.path
        )
        let data = try JSONEncoder().encode(runtime)

        for directory in fileProviderRuntimeDirectories(paths: paths) {
            try ensureDirectory(directory)
            let url = directory.appendingPathComponent(irisDriveFileProviderRuntimeFileName)
            if let existing = try? Data(contentsOf: url), existing == data {
                continue
            }
            try data.write(to: url, options: .atomic)
        }
    }

    private func fileProviderRuntimeDirectories(paths: IrisDriveRuntimePaths) -> [URL] {
        var directories = [URL]()
        directories.append(paths.configDirectory.deletingLastPathComponent())
        directories.append(irisDriveFileProviderProfile.storageDirectory(
            in: fileProviderApplicationSupportDirectory()
        ))

        var seen = Set<String>()
        return directories.filter { directory in
            seen.insert(directory.standardizedFileURL.path).inserted
        }
    }

    func signalFileProviderDomain(directoryPaths: [String]? = nil) {
        guard fileProviderIntegrationEnabled else { return }
        if !Thread.isMainThread {
            DispatchQueue.main.async { [weak self] in
                self?.signalFileProviderDomain(directoryPaths: directoryPaths)
            }
            return
        }
        if let directoryPaths {
            pendingFileProviderDirectoryPaths = directoryPaths
        }
        guard fileProviderSignalWorkItem == nil else { return }
        let workItem = DispatchWorkItem { [weak self] in
            guard let self else { return }
            let directoryPaths = self.pendingFileProviderDirectoryPaths
            self.pendingFileProviderDirectoryPaths = nil
            self.fileProviderSignalWorkItem = nil
            self.performFileProviderDomainSignal(directoryPaths: directoryPaths)
        }
        fileProviderSignalWorkItem = workItem
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.35, execute: workItem)
    }

    private func performFileProviderDomainSignal(directoryPaths: [String]?) {
        guard fileProviderIntegrationEnabled else { return }
        let domain = irisDriveFileProviderDomain()
        guard let manager = NSFileProviderManager(for: domain) else { return }
        signalFileProviderEnumerators(
            [
                (.workingSet, "working set"),
                (.rootContainer, "root"),
            ],
            manager: manager
        )
        if let directoryPaths {
            signalFileProviderEnumerators(
                Self.fileProviderDirectorySignalIdentifiers(for: directoryPaths),
                manager: manager
            )
        } else {
            signalFileProviderDirectoryEnumerators(manager: manager)
        }
    }

    private func signalFileProviderEnumerators(
        _ identifiers: [(NSFileProviderItemIdentifier, String)],
        manager: NSFileProviderManager
    ) {
        for (identifier, label) in identifiers {
            manager.signalEnumerator(for: identifier) { error in
                if let error {
                    NSLog("Iris Drive FileProvider signal \(label) failed: \(error)")
                    DispatchQueue.main.async {
                        self.repairFileProviderDomainAfterSignalFailure(error)
                    }
                } else {
                    NSLog("Iris Drive FileProvider signal \(label) ok")
                }
            }
        }
    }

    private func signalFileProviderDirectoryEnumerators(manager: NSFileProviderManager) {
        guard let paths = runtimePathsForMenu else { return }
        let idrive = idriveExecutableURL()
        DispatchQueue.global(qos: .utility).async { [weak self] in
            guard let self else { return }
            do {
                let summary = try self.providerSignalSummary(idrive: idrive, paths: paths)
                let identifiers = Self.fileProviderDirectorySignalIdentifiers(
                    for: summary.directoryPaths
                )
                self.signalFileProviderEnumerators(identifiers, manager: manager)
            } catch {
                NSLog("Iris Drive FileProvider directory signal skipped: \(error)")
            }
        }
    }

    private func providerSignalSummary(
        idrive: URL?,
        paths: IrisDriveRuntimePaths
    ) throws -> ProviderSignalSummary {
        let data = try runIDrive(
            idrive,
            arguments: ["provider", "list"],
            paths: paths
        )
        return try JSONDecoder().decode(ProviderSignalSummary.self, from: data)
    }

    private static func fileProviderDirectorySignalIdentifiers(
        for directoryPaths: [String]
    ) -> [(NSFileProviderItemIdentifier, String)] {
        directoryPaths
            .sorted()
            .map { (fileProviderIdentifier(for: $0), "directory \($0)") }
    }

    private static func fileProviderIdentifier(for path: String) -> NSFileProviderItemIdentifier {
        if path.isEmpty {
            return .rootContainer
        }
        let encoded = Data(path.utf8).base64EncodedString()
        return NSFileProviderItemIdentifier(
            "\(irisDriveFileProviderPathIdentifierPrefix)\(encoded)"
        )
    }

    private struct ProviderSignalSummary: Decodable {
        let directoryPaths: [String]
        let changeKey: String

        enum CodingKeys: String, CodingKey {
            case directoryPaths = "directory_paths"
            case changeKey = "change_key"
        }
    }

    private func repairFileProviderDomainAfterSignalFailure(_ error: Error) {
        guard shouldRepairFileProviderDomain(after: error) else { return }
        guard !fileProviderRepairInFlight else { return }

        let now = Date()
        guard now.timeIntervalSince(lastFileProviderRepairAt) >= 30 else {
            return
        }

        fileProviderRepairInFlight = true
        lastFileProviderRepairAt = now
        let runtime = currentFileProviderRuntimeConfig()
        resetFileProviderDomain(
            reason: "signal failure: \((error as NSError).domain) \((error as NSError).code)",
            runtime: runtime
        ) { [weak self] state in
            DispatchQueue.main.async {
                guard let self else { return }
                self.fileProviderRepairInFlight = false
                self.fileProviderDomainState = state
                if state == .registered {
                    self.signalFileProviderDomain()
                }
            }
        }
    }

    private func scheduleFileProviderReimport(reason: String, key: String) {
        guard fileProviderIntegrationEnabled && fileProviderReimportEnabled else { return }
        guard !fileProviderReimportInFlight else { return }
        let now = Date()
        guard key != lastFileProviderReimportKey
            || now.timeIntervalSince(lastFileProviderReimportAt) >= 10
        else {
            return
        }

        fileProviderReimportInFlight = true
        lastFileProviderReimportAt = now
        lastFileProviderReimportKey = key
        DispatchQueue.main.asyncAfter(deadline: .now() + 1) { [weak self] in
            guard let self else { return }
            let domain = irisDriveFileProviderDomain(runtime: self.currentFileProviderRuntimeConfig())
            guard let manager = NSFileProviderManager(for: domain) else {
                self.fileProviderReimportInFlight = false
                NSLog("Iris Drive FileProvider reimport skipped; manager unavailable")
                return
            }
            manager.reimportItems(below: .rootContainer) { error in
                DispatchQueue.main.async {
                    self.fileProviderReimportInFlight = false
                    if let error {
                        NSLog("Iris Drive FileProvider reimport failed (\(reason)): \(error)")
                    } else {
                        NSLog("Iris Drive FileProvider reimport requested (\(reason))")
                    }
                }
            }
        }
    }

    private func signalFileProviderDomainForProviderChangeIfNeeded(reason: String) {
        guard fileProviderIntegrationEnabled else { return }
        guard let paths = runtimePathsForMenu else { return }
        if !Thread.isMainThread {
            DispatchQueue.main.async { [weak self] in
                self?.signalFileProviderDomainForProviderChangeIfNeeded(reason: reason)
            }
            return
        }
        let providerRefreshKey = IrisDriveStatus.shared.providerRefreshKey
        guard !providerRefreshKey.isEmpty else { return }
        if providerRefreshKey == lastProviderSignalProbeKey {
            return
        }
        guard !providerSignalSummaryInFlight else { return }
        lastProviderSignalProbeKey = providerRefreshKey
        lastProviderSignalProbeAt = Date()
        providerSignalSummaryInFlight = true
        let idrive = idriveExecutableURL()
        DispatchQueue.global(qos: .utility).async { [weak self] in
            guard let self else { return }
            do {
                let summary = try self.providerSignalSummary(idrive: idrive, paths: paths)
                DispatchQueue.main.async {
                    self.providerSignalSummaryInFlight = false
                    self.signalFileProviderDomainIfNeeded(summary: summary, reason: reason)
                    let currentProviderRefreshKey = IrisDriveStatus.shared.providerRefreshKey
                    if !currentProviderRefreshKey.isEmpty
                        && currentProviderRefreshKey != providerRefreshKey {
                        self.lastProviderSignalProbeKey = nil
                        self.signalFileProviderDomainForProviderChangeIfNeeded(
                            reason: "provider key changed while probing"
                        )
                    }
                }
            } catch {
                DispatchQueue.main.async {
                    self.providerSignalSummaryInFlight = false
                    self.lastProviderSignalProbeKey = nil
                    NSLog("Iris Drive FileProvider provider summary skipped: \(error)")
                }
            }
        }
    }

    private func signalFileProviderDomainIfNeeded(
        summary: ProviderSignalSummary,
        reason: String
    ) {
        let key = summary.changeKey
        guard !key.isEmpty else { return }
        guard key != lastExternalFileProviderSignalKey else {
            return
        }
        lastExternalFileProviderSignalKey = key
        lastExternalFileProviderSignalAt = Date()
        signalFileProviderDomain(directoryPaths: summary.directoryPaths)
        scheduleFileProviderReimport(reason: reason, key: key)
    }

    private func schedulePeerStatusRefresh() {
        guard peerStatusRefreshWorkItem == nil else { return }
        let elapsed = Date().timeIntervalSince(lastPeerStatusRefreshAt)
        let delay = max(0, irisDriveAppManagedDaemonStatusRefreshMinimumInterval - elapsed)
        let workItem = DispatchWorkItem { [weak self] in
            guard let self else { return }
            self.peerStatusRefreshWorkItem = nil
            self.lastPeerStatusRefreshAt = Date()
            self.scheduleAppManagedDaemonStatusRefresh()
        }
        peerStatusRefreshWorkItem = workItem
        DispatchQueue.main.asyncAfter(deadline: .now() + delay, execute: workItem)
    }

    private func scheduleAppManagedDaemonStatusRefresh() {
        guard Thread.isMainThread else {
            DispatchQueue.main.async { [weak self] in
                self?.scheduleAppManagedDaemonStatusRefresh()
            }
            return
        }
        if externalDaemonMode || daemonServiceActive {
            refreshStatus()
            return
        }
        let now = Date()
        guard now.timeIntervalSince(lastAppManagedDaemonStatusRefreshAt)
            >= irisDriveAppManagedDaemonStatusRefreshMinimumInterval
        else {
            return
        }
        lastAppManagedDaemonStatusRefreshAt = now
        scheduleNativeStatusRefresh()
    }

    func setDaemonRunning(_ running: Bool) {
        guard Thread.isMainThread else {
            DispatchQueue.main.async { [weak self] in
                self?.setDaemonRunning(running)
            }
            return
        }
        IrisDriveStatus.shared.daemonRunning = running
        updateSyncMenuItem(running: running)
    }

    private func updateSyncMenuItem(running: Bool) {
        syncMenuItem?.title = running ? "Pause Sync" : "Resume Sync"
        syncMenuItem?.isEnabled = true
    }

    private func currentSnapshotLink() -> String? {
        if let link = IrisDriveStatus.shared.snapshotLinkURL, !link.isEmpty {
            return link
        }
        guard runtimePathsForMenu != nil else {
            return nil
        }
        refreshStatus()
        return nil
    }

    private static func intValue(_ value: Any?) -> Int? {
        if let value = value as? Int {
            return value
        }
        return (value as? NSNumber)?.intValue
    }

    private static func int64Value(_ value: Any?) -> Int64? {
        if let value = value as? Int64 {
            return value
        }
        return (value as? NSNumber)?.int64Value
    }
}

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

private func currentProcessHasEntitlementList(_ name: String) -> Bool {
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

private func currentProcessHasTeamIdentifier() -> Bool {
    currentProcessTeamIdentifier() != nil
}

private func currentProcessTeamIdentifier() -> String? {
    IrisDriveCodeSigning.currentTeamIdentifier()
}
