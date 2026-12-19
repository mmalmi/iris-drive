import AppKit
import CoreImage.CIFilterBuiltins
import SwiftUI
import UniformTypeIdentifiers
import Vision

private enum IrisDriveSetupMode {
    case welcome
    case create
    case createPhoto
    case restoreOptions
    case restorePhrase
    case restoreSecretKey
    case remoteSigner
}

private enum RecoveryKeyFlowMode {
    case choose
    case generateNew
    case importExisting
}

private enum IrisDriveSyncState {
    case upToDate
    case syncing(Int, Int)
    case paused
    case attention
}

private struct ShareMemberRevokeTarget: Identifiable {
    let id = UUID()
    let share: IrisDriveShareStatus
    let member: IrisDriveShareMemberStatus
}

private let setupControlWidth: CGFloat = 340
private let recoveryPhraseWordCount = 12
let setupButtonMinHeight: CGFloat = 44

struct IrisDriveControlPanel: View {
    @ObservedObject var status: IrisDriveStatus
    let controller: AppDelegate
    @State private var selectedTab = DrivePage.initialScreenshotSelection
    @State private var showMirrors = IrisDriveScreenshotFixtures.enabled && IrisDriveScreenshotFixtures.tabArgument == "mirrors"
    @State private var relayInput = ""
    @State private var backupURLInput = ""
    private enum SharePage: Equatable { case list, create, join, people(String) }
    @State private var sharePage = SharePage.list
    @State private var shareSourceInput = ""
    @State private var shareInviteInput = ""
    @State private var editingRelayURL: String?
    @State private var editingRelayDraft = ""
    @State private var setupMode = IrisDriveSetupMode.welcome
    @State private var setupUsername = ""
    @State private var setupPhotoPath = ""
    @State private var setupRecoveryWords = Array(repeating: "", count: recoveryPhraseWordCount)
    @State private var setupRecoveryWordIndex = 0
    @State private var approveDeviceKey = ""
    @State private var approveDeviceKeyIsComplete = false
    @State private var approveDeviceError = ""
    @State private var approveDevicePending = false
    @State private var approveDeviceConfirmationPresented = false
    @State private var pendingApprovalRequest = ""
    @State private var lastPromptedApprovalRequest = ""
    @State private var generatedRecoveryWords: [String] = []
    @State private var generatedRecoveryPubkey = ""
    @State private var generatedRecoveryWordIndex = 0
    @State private var generatedRecoveryWrittenDown = false
    @State private var generatedRecoveryError = ""
    @State private var recoveryKeyFlowMode = RecoveryKeyFlowMode.choose
    @State private var importedRecoveryWords = Array(repeating: "", count: recoveryPhraseWordCount)
    @State private var importedRecoveryWordIndex = 0
    @State private var showAddDevice = false
    @State private var showAddRecoveryKey = false
    @State private var inviteShare: IrisDriveShareStatus?
    @State private var deleteShare: IrisDriveShareStatus?
    @State private var revokeShareMember: ShareMemberRevokeTarget?
    @State private var checkingAllBackups = false
    @State private var checkedBackupCount = 0
    @State private var backupCheckTotal = 0
    @State private var recoveryExport: [String: Any]?
    @State private var recoveryExportWordIndex = 0
    @State private var showSocialProfileSheet = false
    @State private var showStartupLoading = false

    var body: some View {
        Group {
            if status.startupPhase.showsStartup(stateLoaded: status.stateLoaded) {
                startupLoading
            } else if !status.setupComplete {
                setup
            } else {
                controlPanel
            }
        }
        .alert("Couldn’t open the drive in Finder", isPresented: Binding(
            get: { status.finderOpenError != nil },
            set: { if !$0 { status.finderOpenError = nil } }
        )) {
            Button("OK", role: .cancel) {}
        } message: {
            Text(status.finderOpenError ?? "")
        }
        .onAppear {
            if status.stateLoaded {
                controller.ensureFileProviderDomainIfProfileExists()
            }
            applyPendingShareDialog()
            if IrisDriveScreenshotFixtures.enabled {
                switch IrisDriveScreenshotFixtures.tabArgument {
                case "share-link": inviteShare = status.shares.first
                case "share-people":
                    if let share = status.shares.first { sharePage = .people(share.shareId) }
                case "share-new": sharePage = .create
                case "share-join": sharePage = .join
                default: break
                }
            }
        }
        .onChange(of: status.stateLoaded) { _, loaded in
            if loaded {
                controller.ensureFileProviderDomainIfProfileExists()
            }
            applyPendingShareDialog()
        }
        .onChange(of: status.initialized) { _, initialized in
            if !initialized {
                setupMode = .welcome
            }
        }
        .onChange(of: status.setupComplete) { _, _ in applyPendingShareDialog() }
        .onChange(of: status.pendingShareDialog?.id) { _, _ in
            applyPendingShareDialog()
        }
        .alert(
            "Join “\(status.pendingJoinLink?.displayName ?? "")”?",
            isPresented: Binding(
                get: { status.pendingJoinLink != nil },
                set: { if !$0 { status.pendingJoinLink = nil } }
            ),
            presenting: status.pendingJoinLink
        ) { request in
            Button(request.guest && !status.initialized ? "Open as guest" : "Join") {
                controller.joinSharedFolder(request.link)
                status.pendingJoinLink = nil
            }
            if let url = request.browserURL {
                Button("Open in Browser") {
                    controller.openInWebBrowser(url)
                    status.pendingJoinLink = nil
                }
            }
            Button("Cancel", role: .cancel) { status.pendingJoinLink = nil }
        } message: { _ in
            Text("Open this shared item in Drive or your browser.")
        }
        .onChange(of: status.pendingJoinLink?.id, initial: true) { _, id in
            if id != nil { selectedTab = .shares }
        }
        .onChange(of: status.pendingDeviceApproval?.id, initial: true) { _, _ in applyPendingDeviceApproval() }
        .onChange(of: status.pendingBackupInvite, initial: true) { _, invite in
            if invite != nil { selectedTab = .backups }
        }
        .task(id: status.stateLoaded) {
            await revealStartupLoadingIfNeeded()
        }
        .overlay(alignment: .bottom) {
            if let copyStatus = status.copyStatus, !copyStatus.isEmpty {
                IrisDriveCopyToast(message: copyStatus)
                    .padding(.bottom, 18)
                    .transition(.opacity.combined(with: .move(edge: .bottom)))
            }
        }
        .animation(.easeInOut(duration: 0.18), value: status.copyStatus)
        .animation(.easeInOut(duration: 0.18), value: status.stateLoaded)
        .animation(.easeInOut(duration: 0.18), value: showStartupLoading)
    }

    private var startupLoading: some View {
        StartupLoadingPanelView(showLabel: showStartupLoading, phase: status.startupPhase,
                                retry: { controller.retryStartup() }, chooseFolder: controller.choosePreviousDriveFolder)
    }

    @MainActor
    private func revealStartupLoadingIfNeeded() async {
        showStartupLoading = false
        guard !status.stateLoaded else { return }
        do {
            try await Task.sleep(nanoseconds: 2_000_000_000)
        } catch {
            return
        }
        guard !Task.isCancelled, !status.stateLoaded else { return }
        showStartupLoading = true
    }

    private var controlPanel: some View {
        HStack(spacing: 0) {
            sidebar
            Divider()
            VStack(spacing: 0) {
                runtimeVersionStripe
                updateStripe
                content
            }
        }
    }

    @ViewBuilder
    private var runtimeVersionStripe: some View {
        if status.runtimeVersionMismatch {
            HStack(spacing: 12) {
                Label(status.runtimeVersionStripeText, systemImage: "exclamationmark.triangle")
                    .font(.callout.weight(.medium))
                    .lineLimit(1)
                    .truncationMode(.middle)
                Spacer()
                Button(status.serviceVersionMismatch ? "Update Service" : "Restart Sync") {
                    controller.updateDaemonService()
                }
                .disabled(status.updateInstalling)
            }
            .padding(.horizontal, 24)
            .padding(.vertical, 8)
            .background(Color(nsColor: .controlBackgroundColor))
            Divider()
        }
    }

    @ViewBuilder
    private var updateStripe: some View {
        if status.updateBannerVisible {
            let update = status.updateView
            let iconName = update.isFailed
                ? "exclamationmark.triangle.fill"
                : (update.isDone ? "checkmark.circle.fill" : "arrow.down.circle.fill")
            let iconColor: Color = update.isFailed
                ? .orange
                : (update.isDone ? .green : .secondary)
            HStack(spacing: 10) {
                Image(systemName: iconName)
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(iconColor)
                Text(status.updateStripeText)
                    .font(.callout.weight(.medium))
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .help(update.detail.isEmpty ? status.updateStatus : update.detail)
                if update.busy {
                    if let progress = update.progress {
                        ProgressView(value: progress)
                            .progressViewStyle(.linear)
                            .frame(width: 140)
                    } else {
                        ProgressView()
                            .controlSize(.small)
                    }
                }
                Spacer(minLength: 12)
                if !update.active {
                    Toggle(
                        "Install automatically",
                        isOn: Binding(
                            get: { status.autoInstallUpdates },
                            set: { controller.setAutoInstallUpdates($0) }
                        )
                    )
                    .toggleStyle(.checkbox)
                    .font(.caption)
                }
                if !update.secondaryAction.isEmpty {
                    Button(update.secondaryLabel) {
                        controller.performUpdateAction(update.secondaryAction)
                    }
                    .controlSize(.small)
                }
                if !update.busy && !update.primaryAction.isEmpty {
                    Button(update.primaryLabel) {
                        if update.active {
                            controller.performUpdateAction(update.primaryAction)
                        } else {
                            controller.installUpdate()
                        }
                    }
                    .controlSize(.small)
                    .disabled(update.active ? status.updateChecking : !status.updateInstallEnabled)
                }
            }
            .padding(.horizontal, 24)
            .padding(.vertical, 8)
            .background(Color(nsColor: .controlBackgroundColor))
            Divider()
        }
    }

    @ViewBuilder
    private var content: some View {
        switch selectedTab {
        case .drive where showMirrors, .settings where showMirrors:
            page {
                backButton(selectedTab == .drive ? "My Drive" : "Settings") { showMirrors = false }
                Text("Mirrored folders").font(.title2.weight(.semibold))
                MirrorFoldersView(model: controller.folderMirrors)
            }
        case .drive:
            page { driveHome }
        case .devices:
            page { peers }
        case .shares:
            page { shares }
        case .backups:
            page { backup }
        case .settings:
            settingsForm
        }
    }

    private func page<Content: View>(@ViewBuilder _ content: () -> Content) -> some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                content()
            }
            .padding(24)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func refreshApproveAppKeyLinkInput(_ value: String) {
        let query = value.trimmingCharacters(in: .whitespacesAndNewlines)
        approveDeviceKeyIsComplete = false
        guard !query.isEmpty else { return }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.15) {
            guard approveDeviceKey.trimmingCharacters(in: .whitespacesAndNewlines) == query else {
                return
            }
            controller.classifyDeviceApprovalInput(query) { input, isComplete in
                guard approveDeviceKey.trimmingCharacters(in: .whitespacesAndNewlines) == input else {
                    return
                }
                approveDeviceKeyIsComplete = isComplete
                if isComplete {
                    confirmApproveDevice(input)
                }
            }
        }
    }

    private func confirmApproveDevice(_ value: String, force: Bool = false) {
        let request = value.trimmingCharacters(in: .whitespacesAndNewlines)
        guard IrisDriveDesktopCore.validateDeviceApprovalInput(request) else { return }
        guard force || lastPromptedApprovalRequest != request else { return }
        pendingApprovalRequest = request
        lastPromptedApprovalRequest = request
        approveDeviceConfirmationPresented = true
    }

    private func applyPendingDeviceApproval() {
        guard let request = status.pendingDeviceApproval else { return }
        status.pendingDeviceApproval = nil
        (selectedTab, showAddDevice, approveDeviceKey) = (.devices, true, request.requestURL)
        confirmApproveDevice(request.requestURL, force: true)
    }

    private func approvePendingDevice() {
        let request = pendingApprovalRequest
        guard IrisDriveDesktopCore.validateDeviceApprovalInput(request) else { return }
        approveDevicePending = true
        approveDeviceError = ""
        controller.approveDevice(request, label: "") { result in
            approveDevicePending = false
            switch result {
            case .success:
                approveDeviceKey = ""
                approveDeviceKeyIsComplete = false
                pendingApprovalRequest = ""
                lastPromptedApprovalRequest = ""
            case let .failure(error):
                approveDeviceError = error.localizedDescription
            }
        }
    }

    private var showingAwaitingApprovalOverview: Bool {
        guard !status.revoked, status.awaitingApproval else { return false }
        switch setupMode {
        case .restorePhrase, .restoreSecretKey, .remoteSigner:
            return false
        default:
            return true
        }
    }

    @ViewBuilder
    private var setup: some View {
        GeometryReader { proxy in
            ScrollView {
                VStack(spacing: showingAwaitingApprovalOverview ? 12 : 18) {
                    Spacer(minLength: 0)
                    if showingAwaitingApprovalOverview {
                        HStack(spacing: 10) {
                            Image("BrandIcon")
                                .resizable()
                                .interpolation(.high)
                                .frame(width: 40, height: 40)
                            Text("Iris Drive")
                                .font(.title2.weight(.semibold))
                        }
                    } else {
                        Image("BrandIcon")
                            .resizable()
                            .interpolation(.high)
                            .frame(width: 96, height: 96)
                        Text("Iris Drive")
                            .font(.title.weight(.semibold))
                    }
                    setupContent
                        .frame(maxWidth: showingAwaitingApprovalOverview ? 512 : setupControlWidth)
                        .controlSize(.large)
                        .buttonBorderShape(.roundedRectangle(radius: 5))
                    if let setupStatusMessage {
                        Text(setupStatusMessage)
                            .font(.callout)
                            .foregroundStyle(setupStatusColor)
                            .frame(maxWidth: showingAwaitingApprovalOverview ? 512 : setupControlWidth)
                            .multilineTextAlignment(.center)
                    }
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 28)
                .padding(.vertical, showingAwaitingApprovalOverview ? 18 : 28)
                .frame(maxWidth: .infinity, minHeight: proxy.size.height)
            }
        }
        .frame(minWidth: 520, minHeight: 420)
    }

    @ViewBuilder
    private var setupContent: some View {
        if status.revoked {
            RevokedDeviceSetupView(status: status, controller: controller)
        } else if status.awaitingApproval {
            switch setupMode {
            case .restorePhrase, .restoreSecretKey, .remoteSigner:
                setupModeContent
            default:
                AwaitingApprovalSetupView(
                    status: status,
                    controller: controller,
                    openRecoveryPhrase: { setupMode = .restorePhrase },
                    openSecretKey: { setupMode = .restoreSecretKey },
                    openSigner: { setupMode = .remoteSigner }
                )
            }
        } else {
            setupModeContent
        }
    }

    @ViewBuilder
    private var setupModeContent: some View {
        switch setupMode {
        case .welcome:
            VStack(spacing: 12) {
                Button {
                    setupMode = .create
                } label: {
                    setupButtonLabel("Create profile", systemImage: "plus")
                }
                .accessibilityLabel("Create profile")
                .buttonStyle(.borderedProminent)
                Button {
                    setupMode = .restoreOptions
                    controller.startJoinRequest()
                } label: {
                    setupButtonLabel("Sign in", systemImage: "rectangle.portrait.and.arrow.right")
                }
                .accessibilityIdentifier("welcomeSignIn").accessibilityLabel("Sign in")
                .buttonStyle(.bordered)
            }
        case .create:
            setupForm(title: "Create profile") {
                TextField("Username (optional)", text: $setupUsername)
                    .accessibilityLabel("Username")
                    .onSubmit {
                        let username = setupUsername.trimmingCharacters(in: .whitespacesAndNewlines)
                        if username.isEmpty {
                            controller.createProfile(username: "", profilePhotoPath: "")
                        } else {
                            setupMode = .createPhoto
                        }
                    }
                setupSubmit("Create profile") {
                    let username = setupUsername.trimmingCharacters(in: .whitespacesAndNewlines)
                    if username.isEmpty {
                        controller.createProfile(username: "", profilePhotoPath: "")
                    } else {
                        setupMode = .createPhoto
                    }
                }
            }
        case .createPhoto:
            setupForm(title: "Profile photo", backTarget: .create) {
                Button {
                    chooseProfilePhoto()
                } label: {
                    setupButtonLabel(
                        setupPhotoPath.isEmpty ? "Choose photo" : profilePhotoName,
                        systemImage: "photo"
                    )
                }
                .accessibilityLabel(setupPhotoPath.isEmpty ? "Choose photo" : profilePhotoName)
                .buttonStyle(.bordered)
                if !setupPhotoPath.isEmpty {
                    Button {
                        setupPhotoPath = ""
                    } label: {
                        setupButtonLabel("Remove photo", systemImage: "xmark")
                    }
                    .accessibilityLabel("Remove photo")
                    .buttonStyle(.bordered)
                }
                setupSubmit(setupPhotoPath.isEmpty ? "Later" : "Create profile") {
                    controller.createProfile(
                        username: setupUsername,
                        profilePhotoPath: setupPhotoPath
                    )
                }
            }
        case .restoreOptions:
            setupForm(title: nil) {
                Button {
                    setupMode = .restorePhrase
                } label: {
                    setupButtonLabel("Restore from recovery phrase", systemImage: "text.badge.checkmark")
                }
                .accessibilityLabel("Restore from recovery phrase")
                .buttonStyle(.bordered)
                Button(action: { setupMode = .remoteSigner }) {
                    setupButtonLabel("Sign in with remote signer", systemImage: "signature")
                }
                .accessibilityIdentifier("openRemoteSigner")
                .buttonStyle(.bordered)
                Button {
                    setupMode = .restoreSecretKey
                } label: {
                    setupButtonLabel("Restore from secret key", systemImage: "key")
                }
                .accessibilityLabel("Restore from secret key")
                .buttonStyle(.bordered)
            }
        case .restorePhrase:
            setupForm(title: "Recovery phrase", backTarget: .restoreOptions) {
                TextField("Word \(setupRecoveryWordIndex + 1)", text: recoveryWordBinding)
                    .onSubmit {
                        advanceOrRestoreRecoveryPhrase()
                    }
                Button {
                    applyRecoveryWordInput(NSPasteboard.general.string(forType: .string) ?? "")
                } label: {
                    setupButtonLabel("Paste from Clipboard", systemImage: "doc.on.clipboard")
                }
                .buttonStyle(.bordered)
                HStack(spacing: 8) {
                    Button {
                        setupRecoveryWordIndex = max(0, setupRecoveryWordIndex - 1)
                    } label: {
                        setupButtonLabel("Back", systemImage: "chevron.left")
                    }
                    .disabled(setupRecoveryWordIndex == 0)
                    .buttonStyle(.bordered)
                    setupSubmit(setupRecoveryWordIndex == recoveryPhraseWordCount - 1 ? "Restore" : "Next") {
                        advanceOrRestoreRecoveryPhrase()
                    }
                    .disabled(setupRecoveryWordIndex == recoveryPhraseWordCount - 1 ? !allRecoveryWordsFilled : currentRecoveryWord.isEmpty)
                }
            }
        case .restoreSecretKey, .remoteSigner:
            setupForm(title: setupMode == .remoteSigner ? "Remote signer" : "Secret key", backTarget: .restoreOptions) {
                DriveCredentialSetupFields(signer: setupMode == .remoteSigner, controller: controller)
            }
        }
    }

    private func setupForm<Content: View>(
        title: String?,
        backTarget: IrisDriveSetupMode = .welcome,
        @ViewBuilder content: () -> Content
    ) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Button {
                setupMode = backTarget
            } label: {
                Label("Back", systemImage: "chevron.left")
            }
            .buttonStyle(.borderless)
            if let title {
                Text(title)
                    .font(.title2.weight(.semibold))
            }
            content()
        }
        .textFieldStyle(.roundedBorder)
    }

    private var profilePhotoName: String {
        URL(fileURLWithPath: setupPhotoPath).lastPathComponent
    }

    private var recoveryWordBinding: Binding<String> {
        Binding(
            get: { setupRecoveryWords[setupRecoveryWordIndex] },
            set: { applyRecoveryWordInput($0) }
        )
    }

    private var currentRecoveryWord: String {
        setupRecoveryWords[setupRecoveryWordIndex]
            .trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var allRecoveryWordsFilled: Bool {
        setupRecoveryWords.allSatisfy {
            !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        }
    }

    private var setupRecoveryPhrase: String {
        setupRecoveryWords
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }
            .joined(separator: " ")
    }

    private func advanceOrRestoreRecoveryPhrase() {
        if setupRecoveryWordIndex == recoveryPhraseWordCount - 1 {
            guard allRecoveryWordsFilled else { return }
            controller.restoreProfile(recoverySecret: setupRecoveryPhrase)
        } else if !currentRecoveryWord.isEmpty {
            setupRecoveryWordIndex = min(recoveryPhraseWordCount - 1, setupRecoveryWordIndex + 1)
        }
    }

    private func applyRecoveryWordInput(_ value: String) {
        let words = value
            .split(whereSeparator: { $0.isWhitespace })
            .map { String($0).lowercased() }
        if words.count <= 1 {
            setupRecoveryWords[setupRecoveryWordIndex] =
                value.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            return
        }
        for (offset, word) in words.enumerated() where setupRecoveryWordIndex + offset < setupRecoveryWords.count {
            setupRecoveryWords[setupRecoveryWordIndex + offset] = word
        }
        setupRecoveryWordIndex = min(recoveryPhraseWordCount - 1, setupRecoveryWordIndex + words.count - 1)
    }

    private var setupStatusMessage: String? {
        let message = status.message.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !message.isEmpty else { return nil }
        let lowercased = message.lowercased()
        if lowercased == "setting up"
            || lowercased.contains("failed")
            || lowercased.hasSuffix("required") {
            return message
        }
        return nil
    }

    private var setupStatusColor: Color {
        (setupStatusMessage ?? "").localizedCaseInsensitiveContains("failed") ? .red : .secondary
    }

    private func chooseProfilePhoto() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.image]
        panel.allowsMultipleSelection = false
        panel.canChooseDirectories = false
        panel.begin { response in
            guard response == .OK, let url = panel.url else { return }
            setupPhotoPath = url.path
        }
    }

    private func setupSubmit(_ title: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            setupButtonLabel(title)
        }
        .accessibilityLabel(title)
        .buttonStyle(.borderedProminent)
    }

    private func setupButtonLabel(_ title: String, systemImage: String? = nil) -> some View {
        HStack(spacing: 8) {
            if let systemImage {
                Image(systemName: systemImage)
                    .frame(width: 18)
            }
            Text(title)
        }
        .frame(maxWidth: .infinity, minHeight: setupButtonMinHeight)
        .contentShape(Rectangle())
    }

    private var sidebar: some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(status.navigation) { item in
                SidebarRow(
                    symbol: item.id.symbol,
                    title: item.title,
                    badge: item.badge,
                    selected: selectedTab == item.id
                ) {
                    showMirrors = false
                    sharePage = .list
                    selectedTab = item.id
                }
                .accessibilityIdentifier(item.id == .devices ? "sidebarDevices" : "sidebar\(item.id.rawValue)")
            }
            Spacer()
        }
        .padding(.vertical, 18)
        .padding(.horizontal, 12)
        .frame(width: 160)
        .background(Color(nsColor: .windowBackgroundColor))
    }

    // MARK: My Drive

    private func backButton(_ label: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Label(label, systemImage: "chevron.left").font(.headline)
        }.buttonStyle(.link)
    }

    private var driveHome: some View {
        VStack(spacing: 12) {
            heroStatusIcon
            Text(status.driveName)
                .font(.title.weight(.semibold)).accessibilityIdentifier("driveTitle")
            Text(heroText)
                .font(.headline)
                .foregroundStyle(heroColor)
            Text(status.navigation.first(where: { $0.id == .drive })?.summary ?? "")
                .foregroundStyle(.secondary)
            HStack(spacing: 10) {
                DriveHomeActions(openingFinder: status.openingFinder,
                                 appsAvailable: status.localNhashResolverEnabled && status.sitesPortalURL != nil,
                                 openFinder: controller.showDriveFolder, openApps: controller.openSitesPortal,
                                 openWeb: controller.openDriveLink, openMirrors: { showMirrors = true })
            }
            .padding(.top, 12)
        }
        .padding(.top, 78)
        .frame(maxWidth: .infinity)
    }

    @ViewBuilder
    private var heroStatusIcon: some View {
        switch syncState {
        case .paused:
            Button(action: controller.startSync) {
                heroIconImage
            }
            .buttonStyle(.plain)
            .help("Resume sync")
            .accessibilityLabel("Resume sync")
        case .upToDate, .syncing, .attention:
            heroIconImage
                .accessibilityHidden(true)
        }
    }

    private var heroIconImage: some View {
        Image(systemName: heroIcon)
            .font(.system(size: 40, weight: .semibold))
            .foregroundStyle(heroColor)
            .frame(width: 48, height: 48)
    }

    private var syncState: IrisDriveSyncState {
        if status.syncStatus == "paused" {
            return .paused
        }
        if status.syncStatus == "sync error" {
            return .attention
        }
        if !status.daemonRunning {
            return .attention
        }
        if let upload = status.lastUpload,
           upload.isInProgress {
            return .syncing(upload.completedHashes, upload.totalHashes)
        }
        return .upToDate
    }

    private var heroIcon: String {
        switch syncState {
        case .upToDate:
            return "checkmark.circle.fill"
        case .syncing:
            return "arrow.triangle.2.circlepath"
        case .paused:
            return "pause.circle.fill"
        case .attention:
            return "exclamationmark.triangle.fill"
        }
    }

    private var heroColor: Color {
        switch syncState {
        case .upToDate:
            return .green
        case .syncing:
            return .accentColor
        case .paused:
            return .secondary
        case .attention:
            return .orange
        }
    }

    private var heroText: String {
        if !status.daemonRunning {
            return "Daemon offline"
        }
        switch syncState {
        case let .syncing(done, total):
            return "Syncing \(done) of \(total)…"
        case .upToDate, .paused, .attention:
            return status.syncStatusLabel
        }
    }

    @ViewBuilder
    private func pageHeading(_ id: DrivePage) -> some View {
        if let page = status.navigation.first(where: { $0.id == id }) {
            VStack(alignment: .leading, spacing: 3) {
                SectionTitle(page.title)
                Text(page.summary).font(.callout).foregroundStyle(.secondary)
            }
        }
    }

    // MARK: Devices

    private var devicePeers: [IrisDrivePeerStatus] {
        status.peers.filter(\.isDeviceActor)
    }

    private var recoveryKeyPeers: [IrisDrivePeerStatus] {
        status.peers.filter { !$0.isDeviceActor }
    }

    private var peers: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                pageHeading(.devices)
                Spacer()
                if status.canAdminProfile {
                    Button {
                        openRecoveryKeyFlow()
                    } label: {
                        Label("Add Recovery Key", systemImage: "key.fill")
                    }
                }
            }
            if status.canAdminProfile {
                addDeviceSection
            }
            if devicePeers.isEmpty {
                emptyState("No devices yet")
            } else {
                let adminCount = devicePeers.filter { $0.role == "admin" }.count
                ForEach(devicePeers) { peer in
                    PeerRow(
                        peer: peer,
                        storage: status.deviceStorage.devices.first { $0.npub == peer.npub && $0.hasReport },
                        canManageDevices: status.canAdminProfile,
                        adminCount: adminCount,
                        controller: controller
                    )
                }
            }
            if !recoveryKeyPeers.isEmpty {
                VStack(alignment: .leading, spacing: 8) {
                    Text("Recovery Keys")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(.secondary)
                    ForEach(recoveryKeyPeers) { peer in
                        PeerRow(
                            peer: peer,
                            canManageDevices: status.canAdminProfile,
                            adminCount: 0,
                            controller: controller
                        )
                    }
                }
            }
            if !showAddDevice, !status.inboundAppKeyLinkRequests.isEmpty {
                VStack(alignment: .leading, spacing: 8) {
                    Text("Requests")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(.secondary)
                    ForEach(status.inboundAppKeyLinkRequests) { request in
                        AppKeyLinkRequestRow(request: request, controller: controller) { requestURL in
                            confirmApproveDevice(requestURL, force: true)
                        }
                    }
                }
            }
        }
        .sheet(isPresented: $showAddRecoveryKey, onDismiss: resetRecoveryKeyFlow) {
            addRecoveryKeySheet
        }
    }

    private var addDeviceSection: some View {
        VStack(alignment: .leading, spacing: 0) {
            Button {
                withAnimation(.easeInOut(duration: 0.15)) {
                    showAddDevice.toggle()
                }
            } label: {
                HStack(spacing: 10) {
                    Label("Add Device", systemImage: "plus")
                    Spacer()
                    if !status.inboundAppKeyLinkRequests.isEmpty {
                        Text("\(status.inboundAppKeyLinkRequests.count) request\(status.inboundAppKeyLinkRequests.count == 1 ? "" : "s")")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    Image(systemName: "chevron.right")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.secondary)
                        .rotationEffect(.degrees(showAddDevice ? 90 : 0))
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("addDeviceToggle")
            .accessibilityLabel("Add Device")
            .accessibilityValue(showAddDevice ? "expanded" : "collapsed")

            if showAddDevice {
                addDevicePanel
                    .padding(.top, 12)
            }
        }
        .padding(12)
        .background(Color(nsColor: .textBackgroundColor))
        .clipShape(RoundedRectangle(cornerRadius: 10))
        .alert("Approve this device?", isPresented: $approveDeviceConfirmationPresented) {
            Button("Cancel", role: .cancel) { pendingApprovalRequest = "" }
                .accessibilityIdentifier("deviceApprovalCancel")
            Button("Approve") { approvePendingDevice() }
                .accessibilityIdentifier("deviceApprovalApprove")
        } message: {
            Text("This will add the joining device to Iris Drive.")
        }
    }

    private var addDevicePanel: some View {
        VStack(alignment: .leading, spacing: 14) {
            if !status.inboundAppKeyLinkRequests.isEmpty {
                Text("Device requests")
                    .font(.headline)
                ForEach(status.inboundAppKeyLinkRequests) { request in
                    AppKeyLinkRequestRow(request: request, controller: controller) { requestURL in
                        confirmApproveDevice(requestURL, force: true)
                    }
                }
            }
            TextField("Request link or device ID", text: $approveDeviceKey).textFieldStyle(.roundedBorder)
                .accessibilityIdentifier("manualDeviceApprovalInput").accessibilityLabel("Request link or device ID")
                .disableAutocorrection(true)
                .onChange(of: approveDeviceKey) { _, newValue in
                    approveDeviceError = ""
                    refreshApproveAppKeyLinkInput(newValue)
                }
                .onAppear {
                    refreshApproveAppKeyLinkInput(approveDeviceKey)
                }
            if !approveDeviceKey.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
               !approveDeviceKeyIsComplete {
                Text("That is not a complete request link or device ID.")
                    .font(.caption)
                    .foregroundStyle(.red)
            }
            if !approveDeviceError.isEmpty {
                Text(approveDeviceError)
                    .font(.caption)
                    .foregroundStyle(.red)
            }
            HStack {
                Button {
                    scanQRCodeFromImage { code in
                        approveDeviceKey = code
                        approveDeviceError = ""
                        refreshApproveAppKeyLinkInput(code)
                        confirmApproveDevice(code, force: true)
                    }
                } label: {
                    Label("Scan QR", systemImage: "qrcode.viewfinder")
                }
                .accessibilityIdentifier("scanApprovalRequestQr")
                Spacer()
            }
        }
        .frame(maxWidth: 520, alignment: .leading)
    }

    private var addRecoveryKeySheet: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack {
                Text("Add Recovery Key")
                    .font(.title3.weight(.semibold))
                Spacer()
                Button {
                    showAddRecoveryKey = false
                } label: {
                    Image(systemName: "xmark")
                }
                .buttonStyle(.borderless)
                .accessibilityLabel("Close")
            }
            recoveryKeySheetContent
        }
        .padding(20)
        .frame(width: 420)
    }

    @ViewBuilder
    private var recoveryKeySheetContent: some View {
        switch recoveryKeyFlowMode {
        case .choose:
            Button {
                startRecoveryKeyFlow()
            } label: {
                Label("Generate New", systemImage: "sparkles")
                    .frame(maxWidth: .infinity, minHeight: setupButtonMinHeight)
            }
            .buttonStyle(.borderedProminent)
            Button {
                startRecoveryImportFlow()
            } label: {
                Label("Import Existing", systemImage: "square.and.arrow.down")
                    .frame(maxWidth: .infinity, minHeight: setupButtonMinHeight)
            }
            .buttonStyle(.bordered)
            HStack {
                Spacer()
                Button("Cancel") {
                    showAddRecoveryKey = false
                }
            }
        case .generateNew:
            generatedRecoveryKeySheetContent
        case .importExisting:
            importRecoveryKeySheetContent
        }
    }

    @ViewBuilder
    private var generatedRecoveryKeySheetContent: some View {
        if !generatedRecoveryError.isEmpty {
            Text(generatedRecoveryError)
                .foregroundStyle(.red)
            HStack {
                Button {
                    recoveryKeyFlowMode = .choose
                } label: {
                    Label("Back", systemImage: "chevron.left")
                }
                Spacer()
                Button("Generate Again") {
                    startRecoveryKeyFlow()
                }
                .buttonStyle(.borderedProminent)
            }
        } else if generatedRecoveryWords.indices.contains(generatedRecoveryWordIndex) {
            Text("Word \(generatedRecoveryWordIndex + 1) of \(generatedRecoveryWords.count)")
                .font(.headline)
                .foregroundStyle(.secondary)
            Text(generatedRecoveryWords[generatedRecoveryWordIndex])
                .font(.system(size: 34, weight: .semibold, design: .serif))
                .frame(maxWidth: .infinity, minHeight: 84)
                .background(Color(nsColor: .textBackgroundColor))
                .clipShape(RoundedRectangle(cornerRadius: 8))
                .textSelection(.enabled)
            HStack {
                Button {
                    generatedRecoveryWordIndex = max(0, generatedRecoveryWordIndex - 1)
                } label: {
                    Label("Back", systemImage: "chevron.left")
                }
                .disabled(generatedRecoveryWordIndex == 0)
                Spacer()
                if generatedRecoveryWordIndex + 1 < generatedRecoveryWords.count {
                    Button {
                        generatedRecoveryWordIndex += 1
                    } label: {
                        Label("Next", systemImage: "chevron.right")
                    }
                    .buttonStyle(.borderedProminent)
                }
            }
            if generatedRecoveryWordIndex + 1 == generatedRecoveryWords.count {
                Toggle("I wrote down all 12 words", isOn: $generatedRecoveryWrittenDown)
                HStack {
                    Spacer()
                    Button("Cancel") {
                        showAddRecoveryKey = false
                    }
                    Button("Add Recovery Key") {
                        controller.addRecoveryDevice(generatedRecoveryPubkey)
                        resetRecoveryKeyFlow()
                        showAddRecoveryKey = false
                    }
                    .buttonStyle(.borderedProminent)
                    .disabled(!generatedRecoveryWrittenDown || generatedRecoveryPubkey.isEmpty)
                }
            }
        }
    }

    @ViewBuilder
    private var importRecoveryKeySheetContent: some View {
        if !generatedRecoveryError.isEmpty {
            Text(generatedRecoveryError)
                .foregroundStyle(.red)
        }
        Text("Word \(importedRecoveryWordIndex + 1) of \(recoveryPhraseWordCount)")
            .font(.headline)
            .foregroundStyle(.secondary)
        SecureField(
            "Word \(importedRecoveryWordIndex + 1)",
            text: importedRecoveryWordBinding
        )
        .textFieldStyle(.roundedBorder)
        .disableAutocorrection(true)
        .onSubmit {
            advanceRecoveryImportWord()
        }
        HStack {
            Button {
                if importedRecoveryWordIndex == 0 {
                    recoveryKeyFlowMode = .choose
                    generatedRecoveryError = ""
                } else {
                    importedRecoveryWordIndex -= 1
                    generatedRecoveryError = ""
                }
            } label: {
                Label("Back", systemImage: "chevron.left")
            }
            Spacer()
            if importedRecoveryWordIndex + 1 < recoveryPhraseWordCount {
                Button {
                    advanceRecoveryImportWord()
                } label: {
                    Label("Next", systemImage: "chevron.right")
                }
                .buttonStyle(.borderedProminent)
                .disabled(currentImportedRecoveryWord.isEmpty)
            } else {
                Button("Add Recovery Key") {
                    saveImportedRecoveryKey()
                }
                .buttonStyle(.borderedProminent)
                .disabled(!allImportedRecoveryWordsFilled)
            }
        }
    }

    private var importedRecoveryWordBinding: Binding<String> {
        Binding(
            get: {
                guard importedRecoveryWords.indices.contains(importedRecoveryWordIndex) else {
                    return ""
                }
                return importedRecoveryWords[importedRecoveryWordIndex]
            },
            set: { value in
                guard importedRecoveryWords.indices.contains(importedRecoveryWordIndex) else {
                    return
                }
                importedRecoveryWords[importedRecoveryWordIndex] = value
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                    .lowercased()
            }
        )
    }

    private var currentImportedRecoveryWord: String {
        guard importedRecoveryWords.indices.contains(importedRecoveryWordIndex) else {
            return ""
        }
        return importedRecoveryWords[importedRecoveryWordIndex]
            .trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var allImportedRecoveryWordsFilled: Bool {
        importedRecoveryWords.allSatisfy {
            !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        }
    }

    private func advanceRecoveryImportWord() {
        guard !currentImportedRecoveryWord.isEmpty else { return }
        generatedRecoveryError = ""
        importedRecoveryWordIndex = min(recoveryPhraseWordCount - 1, importedRecoveryWordIndex + 1)
    }

    private func saveImportedRecoveryKey() {
        let phrase = importedRecoveryWords
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }
            .joined(separator: " ")
        let payload = IrisDriveDesktopCore.recoveryPubkeyForPhrase(phrase)
        let error = payload["error"] as? String ?? ""
        guard error.isEmpty else {
            generatedRecoveryError = error
            return
        }
        let recoveryPubkey = payload["recovery_pubkey"] as? String ?? ""
        guard !recoveryPubkey.isEmpty else {
            generatedRecoveryError = "Recovery key import failed"
            return
        }
        controller.addRecoveryDevice(recoveryPubkey)
        resetRecoveryKeyFlow()
        showAddRecoveryKey = false
    }

    private func openRecoveryKeyFlow() {
        resetRecoveryKeyFlow()
        showAddRecoveryKey = true
    }

    private func startRecoveryKeyFlow() {
        generatedRecoveryWords = []
        generatedRecoveryPubkey = ""
        generatedRecoveryWordIndex = 0
        generatedRecoveryWrittenDown = false
        generatedRecoveryError = ""
        importedRecoveryWords = Array(repeating: "", count: recoveryPhraseWordCount)
        importedRecoveryWordIndex = 0
        recoveryKeyFlowMode = .generateNew
        let payload = IrisDriveDesktopCore.generateRecoveryKey()
        generatedRecoveryError = payload["error"] as? String ?? ""
        generatedRecoveryWords = payload["words"] as? [String] ?? []
        generatedRecoveryPubkey = payload["recovery_pubkey"] as? String ?? ""
        if generatedRecoveryError.isEmpty,
           (generatedRecoveryWords.count != recoveryPhraseWordCount || generatedRecoveryPubkey.isEmpty)
        {
            generatedRecoveryError = "Recovery key generation failed"
        }
    }

    private func startRecoveryImportFlow() {
        generatedRecoveryWords = []
        generatedRecoveryPubkey = ""
        generatedRecoveryWordIndex = 0
        generatedRecoveryWrittenDown = false
        generatedRecoveryError = ""
        importedRecoveryWords = Array(repeating: "", count: recoveryPhraseWordCount)
        importedRecoveryWordIndex = 0
        recoveryKeyFlowMode = .importExisting
    }

    private func resetRecoveryKeyFlow() {
        recoveryKeyFlowMode = .choose
        generatedRecoveryWords = []
        generatedRecoveryPubkey = ""
        generatedRecoveryWordIndex = 0
        generatedRecoveryWrittenDown = false
        generatedRecoveryError = ""
        importedRecoveryWords = Array(repeating: "", count: recoveryPhraseWordCount)
        importedRecoveryWordIndex = 0
    }

    // MARK: Shares

    private func applyPendingShareDialog() {
        guard let request = status.pendingShareDialog else { return }
        selectedTab = .shares
        guard request.fromFinder else {
            shareSourceInput = request.sourcePath
            sharePage = .create
            status.pendingShareDialog = nil
            return
        }
        // From Finder there is no form: share the folder if it isn't yet, then show its link.
        guard status.stateLoaded, status.setupComplete else { return }
        status.pendingShareDialog = nil
        let path = request.sourcePath
        let shared = { status.shares.first { $0.owned && $0.location == path } }
        if let share = shared() {
            inviteShare = share
        } else {
            controller.createShare(sourcePath: path) { inviteShare = shared() }
        }
    }

    private func shareRow(_ share: IrisDriveShareStatus, details: Bool) -> some View {
        ShareStatusRow(
            share: share,
            details: details,
            showPeople: { sharePage = .people(share.shareId) },
            driveLink: shareDriveLink(share, status: status),
            onOpen: {
                controller.openShareFolder(path: share.location)
            },
            onAddToMyDrive: { controller.addShareShortcut(shareId: share.shareId) },
            onRemoveFromMyDrive: {
                controller.removeShareFromMyDrive(
                    shareId: share.shareId,
                    providerPaths: shareProviderSignalPaths(share)
                )
            },
            onOpenDriveLink: { link in
                openDriveIrisLink(link)
            },
            onInvite: { inviteShare = share },
            onDelete: { deleteShare = share },
            onRepair: { controller.repairShareWraps(shareId: share.shareId) },
            onRevoke: { member in
                revokeShareMember = ShareMemberRevokeTarget(
                    share: share,
                    member: member
                )
            }
        )
    }

    private var shares: some View {
        VStack(alignment: .leading, spacing: 14) {
            switch sharePage {
            case .create:
                backButton("Shares") { sharePage = .list }
                Text("New share").font(.title2.weight(.semibold))
                HStack(spacing: 8) {
                    TextField("Folder in My Drive", text: $shareSourceInput)
                        .textFieldStyle(.roundedBorder)
                        .disableAutocorrection(true)
                    Menu {
                        if status.shareableFolders.isEmpty {
                            Text("No folders in My Drive yet")
                        }
                        ForEach(status.shareableFolders.prefix(300), id: \.self) { folder in
                            Button(folder) { shareSourceInput = folder }
                        }
                    } label: {
                        Label("Choose", systemImage: "folder.fill")
                    }
                    .fixedSize()
                }
                Button {
                    let source = shareSourceInput.trimmingCharacters(in: .whitespacesAndNewlines)
                    controller.createShare(sourcePath: source) {
                        shareSourceInput = ""
                        sharePage = .list
                        inviteShare = status.shares.first { $0.sourcePath == source && $0.canAdmin }
                    }
                } label: {
                    Label("Create Shared Folder", systemImage: "plus")
                }
                .buttonStyle(.borderedProminent)
                .disabled(shareSourceInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            case .join:
                backButton("Shares") { sharePage = .list }
                Text("Join a shared folder").font(.title2.weight(.semibold))
                TextField("Paste a share link", text: $shareInviteInput)
                    .textFieldStyle(.roundedBorder)
                    .disableAutocorrection(true)
                HStack(spacing: 8) {
                    Button {
                        shareInviteInput = NSPasteboard.general
                            .string(forType: .string)?
                            .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                    } label: {
                        Label("Paste", systemImage: "doc.on.clipboard")
                    }
                    Button {
                        scanQRCodeFromImage { code in
                            shareInviteInput = code
                        }
                    } label: {
                        Label("Scan QR", systemImage: "qrcode.viewfinder")
                    }
                    Spacer()
                    Button {
                        controller.joinSharedFolder(shareInviteInput)
                        shareInviteInput = ""
                        sharePage = .list
                    } label: {
                        Label("Join", systemImage: "tray.and.arrow.down.fill")
                    }
                    .buttonStyle(.borderedProminent)
                    .disabled(shareInviteInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            case let .people(id):
                backButton("Shares") { sharePage = .list }
                if let share = status.shares.first(where: { $0.shareId == id }) {
                    shareRow(share, details: true)
                } else {
                    Text("This folder is no longer shared.").foregroundStyle(.secondary)
                }
            case .list:
                HStack {
                    pageHeading(.shares)
                    Spacer()
                    Button { sharePage = .join } label: { Label("Join", systemImage: "link") }
                    Button { sharePage = .create } label: { Label("New share", systemImage: "plus") }
                        .buttonStyle(.borderedProminent)
                }
                PendingShareJoinRows(joins: status.pendingShareJoins) { join in
                    controller.cancelShareJoin(shareId: join.id)
                }
                if status.shares.isEmpty {
                    if status.pendingShareJoins.isEmpty {
                        emptyState("No shared folders")
                    }
                } else {
                    ForEach(status.shares) { share in
                        shareRow(share, details: false)
                    }
                }
            }
        }
        .sheet(item: $inviteShare) { share in
            InviteShareMemberSheet(controller: controller, status: status, share: share)
        }
        .alert(
            deleteShare?.owned == true ? "Stop sharing?" : "Leave shared folder?",
            isPresented: Binding(
                get: { deleteShare != nil },
                set: { presented in
                    if !presented {
                        deleteShare = nil
                    }
                }
            ),
            presenting: deleteShare
        ) { share in
            Button(share.owned ? "Stop Sharing" : "Leave", role: .destructive) {
                controller.deleteShare(
                    shareId: share.shareId,
                    providerPaths: shareProviderSignalPaths(share)
                )
                deleteShare = nil
            }
            Button("Cancel", role: .cancel) {
                deleteShare = nil
            }
        } message: { share in
            Text(share.owned
                ? "“\(shareDisplayName(share))” stays in your My Drive. People you shared it with keep what they have and get no further changes."
                : "“\(shareDisplayName(share))” is removed from this Mac. You can join again with a link.")
        }
        .alert(
            "Remove access?",
            isPresented: Binding(
                get: { revokeShareMember != nil },
                set: { presented in
                    if !presented {
                        revokeShareMember = nil
                    }
                }
            ),
            presenting: revokeShareMember
        ) { target in
            Button("Remove", role: .destructive) {
                controller.revokeShareMember(
                    shareId: target.share.shareId,
                    profileId: target.member.profileId
                )
                revokeShareMember = nil
            }
            Button("Cancel", role: .cancel) {
                revokeShareMember = nil
            }
        } message: { target in
            Text("\(target.member.name) will no longer get changes to “\(shareDisplayName(target.share))”.")
        }
    }

    private var checkingAllBackupsLabel: String {
        backupCheckTotal > 0
            ? "Checking \(checkedBackupCount) of \(backupCheckTotal)" : "Checked \(checkedBackupCount)"
    }

    // MARK: Backup
    private var backup: some View {
        VStack(alignment: .leading, spacing: 14) {
            pageHeading(.backups)
            FriendBackupsSection(status: status, controller: controller)
            Divider().padding(.vertical, 6)
            HStack {
                Text("Other backups").font(.title3.weight(.semibold))
                Spacer()
                Button {
                    guard !checkingAllBackups else { return }
                    let targets = status.backupTargets
                    checkedBackupCount = 0
                    backupCheckTotal = targets.count
                    checkingAllBackups = true
                    controller.checkBackups(targets, progress: { checked, total in
                        checkedBackupCount = checked
                        backupCheckTotal = total
                    }) {
                        checkingAllBackups = false
                        checkedBackupCount = 0
                        backupCheckTotal = 0
                    }
                } label: {
                    if checkingAllBackups {
                        Text(checkingAllBackupsLabel)
                    } else {
                        Label("Check All", systemImage: "checkmark.shield")
                    }
                }
                .disabled(status.backupTargets.isEmpty || checkingAllBackups)
                Button {
                    controller.syncBackups(status.backupTargets)
                } label: {
                    Label("Sync Now", systemImage: "arrow.up.circle")
                }
                .disabled(status.backupTargets.isEmpty)
            }
            if checkingAllBackups {
                VStack(alignment: .leading, spacing: 4) {
                    ProgressView(
                        value: Double(checkedBackupCount),
                        total: Double(max(backupCheckTotal, 1))
                    )
                    Text(checkingAllBackupsLabel)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
            HStack(spacing: 8) {
                Button {
                    chooseBackupFolder()
                } label: {
                    Label("Choose Folder", systemImage: "folder.badge.plus")
                }
                TextField("https://backup.example", text: $backupURLInput)
                    .textFieldStyle(.roundedBorder)
                    .disableAutocorrection(true)
                    .onSubmit { addBackupURLFromInput() }
                Button {
                    addBackupURLFromInput()
                } label: {
                    Label("Add Backup", systemImage: "plus")
                }
                .disabled(backupURLInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
            if status.backupTargets.isEmpty {
                emptyState("No backups configured")
            } else {
                ForEach(status.backupTargets) { target in
                    BackupTargetRow(
                        target: target,
                        onCheck: { completion in
                            controller.checkBackups([target], completion: completion)
                        },
                        onRemove: {
                            controller.removeBackupTarget(target.target)
                        }
                    )
                }
            }
        }
    }

    // MARK: Settings

    private var settingsForm: some View {
        Form {
            Section("General") {
                Button { showMirrors = true } label: {
                    Label("Mirrored folders", systemImage: "folder.fill.badge.plus")
                }
                .accessibilityIdentifier("sidebarmirrors")
                Toggle(
                    "Keep in menu bar when closed",
                    isOn: Binding(
                        get: { status.closeToMenuBarOnClose },
                        set: { controller.setCloseToMenuBarOnClose($0) }
                    )
                )
                Toggle(
                    "Launch on startup",
                    isOn: Binding(
                        get: { status.launchOnStartup },
                        set: { controller.setLaunchOnStartup($0) }
                    )
                )
                Toggle(
                    "*.iris.localhost resolver",
                    isOn: Binding(
                        get: { status.localNhashResolverEnabled },
                        set: { controller.setLocalNhashResolver($0) }
                    )
                )
            }

            Section("Calendar") {
                let caldavURL = status.caldavURL?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                if caldavURL.isEmpty {
                    LabeledContent("CalDAV URL", value: "Unavailable")
                }
                LabeledContent("User Name", value: "iris")
                LabeledContent("Password", value: "iris")
                LabeledContent("Server Address", value: "localhost")
                LabeledContent("Port", value: irisDriveCalDAVPort(caldavURL))
                LabeledContent("Use SSL", value: "Off")
                LabeledContent("Use Kerberos", value: "Off")
                if !caldavURL.isEmpty {
                    IrisDriveCopyButton(title: "Copy Server Path", systemImage: "doc.on.doc") {
                        irisDriveCopyToPasteboard(irisDriveCalDAVServerPath(caldavURL), feedback: "Server path copied")
                    }
                    IrisDriveCopyButton(title: "Copy CalDAV URL", systemImage: "calendar.badge.plus") {
                        irisDriveCopyToPasteboard(caldavURL, feedback: "CalDAV URL copied")
                    }
                }
            }

            Section("Updates") {
                LabeledContent("Version", value: appVersion)
                if !status.daemonBinaryVersion.isEmpty {
                    LabeledContent("Daemon", value: status.daemonBinaryVersion)
                }
                if !status.serviceBinaryVersion.isEmpty {
                    LabeledContent("Daemon service", value: status.serviceBinaryVersion)
                }
                Toggle(
                    "Check automatically",
                    isOn: Binding(
                        get: { status.autoCheckUpdates },
                        set: { controller.setAutoCheckUpdates($0) }
                    )
                )
                Toggle(
                    "Install automatically",
                    isOn: Binding(
                        get: { status.autoInstallUpdates },
                        set: { controller.setAutoInstallUpdates($0) }
                    )
                )
                HStack {
                    Button {
                        controller.checkForUpdates()
                    } label: {
                        Label(
                            status.updateChecking ? "Checking for Updates" : "Check for Updates",
                            systemImage: "arrow.clockwise"
                        )
                    }
                    .disabled(status.updateChecking || status.updateInstalling)
                    if !status.updateView.active {
                        Button {
                            controller.installUpdate()
                        } label: {
                            Label("Install Update", systemImage: "arrow.down.circle.fill")
                        }
                        .disabled(!status.updateInstallEnabled)
                    }
                }
                if status.updateView.active {
                    DesktopUpdateProgressRow(
                        view: status.updateView,
                        checking: status.updateChecking
                    ) { action in
                        controller.performUpdateAction(action)
                    }
                } else if !status.updateStatus.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    LabeledContent("Status", value: status.updateStatus)
                }
                if let checked = status.lastSuccessfulUpdateCheck {
                    LabeledContent("Last successful check", value: checked.formatted(date: .abbreviated, time: .shortened))
                }
            }

            Section("Account") {
                IrisDriveCopyButton(title: "Copy Device ID", systemImage: "doc.on.doc") {
                    controller.copyDeviceKey()
                }
                .disabled(status.deviceNpub?.isEmpty != false)
                ForEach(status.linkedSocialNames.keys.sorted(), id: \.self) { npub in
                    HStack(spacing: 8) {
                        Label(status.linkedSocialNames[npub] ?? "Linked profile", systemImage: "person.fill")
                        Spacer()
                        IrisDriveCopyButton(title: "Copy profile ID", systemImage: "doc.on.doc") {
                            irisDriveCopyToPasteboard(npub, feedback: "Profile ID copied")
                        }
                        if status.canAdminProfile {
                            Button("Unlink", role: .destructive) {
                                controller.unlinkSocialProfile(pubkey: npub)
                            }
                            .buttonStyle(.borderless)
                        }
                    }
                }
                if status.canAdminProfile {
                    Button {
                        showSocialProfileSheet = true
                    } label: {
                        Label(
                            status.linkedSocialNames.isEmpty ? "Link Nostr Identity…" : "Manage Nostr Identity…",
                            systemImage: "person.badge.key.fill"
                        )
                    }
                }
                if status.canExportRecoveryPhrase {
                    Button {
                        recoveryExport = controller.exportRecoverySecret()
                        recoveryExportWordIndex = 0
                    } label: {
                        Label("Recovery Phrase", systemImage: "text.badge.checkmark")
                    }
                }
                MacLogoutButton(onConfirm: controller.logout) {
                    Label("Log Out", systemImage: "rectangle.portrait.and.arrow.right")
                }
            }

            Section("Network") {
                relayEditor
                EndpointGroup(title: "File Servers", values: status.blossomServers)
                FipsDiagnostics(status: status.fips)
            }

            Section("Sync & advanced") {
                if status.daemonRunning {
                    Button("Pause sync") { controller.stopSync() }
                } else {
                    Button("Resume sync") { controller.startSync() }
                }
                IrisDriveCopyButton(title: "Copy drive.iris.to link", systemImage: "link") {
                    controller.copyDriveLink()
                }
                    .disabled(status.snapshotLinkURL == nil)
                Button("View on drive.iris.to") { controller.openDriveLink() }
                LabeledContent(
                    "Storage",
                    value: byteString(status.visibleFileBytes ?? 0)
                )
            }

            Section("About") {
                LabeledContent("Drive", value: status.driveName)
            }
        }
        .formStyle(.grouped)
        .sheet(
            isPresented: Binding(
                get: { recoveryExport != nil },
                set: { presented in
                    if !presented { recoveryExport = nil }
                }
            )
        ) {
            MacRecoveryPhraseView(
                payload: recoveryExport ?? [:],
                wordIndex: $recoveryExportWordIndex
            )
        }
        .sheet(isPresented: $showSocialProfileSheet) {
            MacSocialProfileSheet(controller: controller)
        }
    }

    private var relayEditor: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Relays")
                .font(.caption)
                .foregroundStyle(.secondary)
            VStack(alignment: .leading, spacing: 6) {
                ForEach(relayRows) { relay in
                    relayRow(relay)
                }
            }
            HStack(spacing: 8) {
                TextField("wss://relay.example", text: $relayInput)
                    .textFieldStyle(.roundedBorder)
                    .disableAutocorrection(true)
                    .onSubmit { addRelayFromInput() }
                Button {
                    addRelayFromInput()
                } label: {
                    Image(systemName: "plus")
                }
                .disabled(relayInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
            Button {
                controller.resetRelays()
            } label: {
                Label("Reset", systemImage: "arrow.counterclockwise")
            }
            .buttonStyle(.borderless)
        }
    }

    private var relayRows: [IrisDriveRelayStatus] {
        status.relayStatuses
    }

    @ViewBuilder
    private func relayRow(_ relay: IrisDriveRelayStatus) -> some View {
        if editingRelayURL == relay.url {
            HStack(spacing: 8) {
                TextField("Relay URL", text: $editingRelayDraft)
                    .textFieldStyle(.roundedBorder)
                    .disableAutocorrection(true)
                    .onSubmit { saveRelayEdit(relay.url) }
                Button {
                    saveRelayEdit(relay.url)
                } label: {
                    Image(systemName: "checkmark")
                }
                .buttonStyle(.borderless)
                Button {
                    editingRelayURL = nil
                    editingRelayDraft = ""
                } label: {
                    Image(systemName: "xmark")
                }
                .buttonStyle(.borderless)
            }
        } else {
            HStack(spacing: 8) {
                Circle()
                    .fill(relayHealthColor(relay.health))
                    .frame(width: 8, height: 8)
                Text(relay.url)
                    .font(.system(.body, design: .monospaced))
                    .lineLimit(1)
                    .truncationMode(.middle)
                Spacer(minLength: 8)
                Text(relay.statusLabel)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                Button {
                    editingRelayURL = relay.url
                    editingRelayDraft = relay.url
                } label: {
                    Image(systemName: "pencil")
                }
                .buttonStyle(.borderless)
                Button(role: .destructive) {
                    controller.removeRelay(relay.url)
                } label: {
                    Image(systemName: "trash")
                }
                .buttonStyle(.borderless)
            }
            .padding(.vertical, 2)
        }
    }

    // MARK: Helpers

    private func emptyState(_ text: String) -> some View {
        Text(text)
            .foregroundStyle(.secondary)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.vertical, 8)
    }

    private var appVersion: String {
        Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "—"
    }

    private func byteString(_ bytes: Int64) -> String {
        ByteCountFormatter.string(fromByteCount: bytes, countStyle: .file)
    }

    private func addRelayFromInput() {
        let value = relayInput.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !value.isEmpty else { return }
        controller.addRelay(value)
        relayInput = ""
    }

    private func addBackupURLFromInput() {
        let value = backupURLInput.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !value.isEmpty else { return }
        guard value.hasPrefix("https://") || value.hasPrefix("http://") else {
            NSSound.beep()
            controller.updateStatus("Use http(s) URL or choose a folder")
            return
        }
        controller.addBackupTarget(value, label: "")
        backupURLInput = ""
    }

    private func chooseBackupFolder() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = false
        panel.canCreateDirectories = true
        panel.prompt = "Choose"
        panel.begin { response in
            guard response == .OK, let url = panel.url else { return }
            controller.addBackupTarget(url.path, label: "")
        }
    }

    private func saveRelayEdit(_ oldURL: String) {
        let value = editingRelayDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !value.isEmpty else { return }
        controller.updateRelay(oldURL, newValue: value)
        editingRelayURL = nil
        editingRelayDraft = ""
    }

    private func relayHealthColor(_ health: String) -> Color {
        switch health {
        case "online":
            return .green
        case "connecting":
            return .yellow
        case "error":
            return .red.opacity(0.85)
        default:
            return .secondary.opacity(0.65)
        }
    }
}

func irisDriveCopyToPasteboard(_ value: String) {
    irisDriveCopyToPasteboard(value, feedback: "Copied")
}

func irisDriveCopyToPasteboard(_ value: String, feedback: String) {
    NSPasteboard.general.clearContents()
    NSPasteboard.general.setString(value, forType: .string)
    irisDriveShowCopyFeedback(feedback)
}

private var irisDriveCopyFeedbackGeneration = 0

private func irisDriveShowCopyFeedback(_ message: String) {
    DispatchQueue.main.async {
        irisDriveCopyFeedbackGeneration += 1
        let generation = irisDriveCopyFeedbackGeneration
        IrisDriveStatus.shared.copyStatus = message
        DispatchQueue.main.asyncAfter(deadline: .now() + 2) {
            guard generation == irisDriveCopyFeedbackGeneration else { return }
            IrisDriveStatus.shared.copyStatus = nil
        }
    }
}

private struct IrisDriveCopyToast: View {
    let message: String

    var body: some View {
        Text(message)
            .font(.callout.weight(.medium))
            .lineLimit(1)
            .padding(.horizontal, 14)
            .padding(.vertical, 9)
            .background(.regularMaterial, in: Capsule())
            .shadow(radius: 10, y: 4)
    }
}

private func irisDriveCalDAVPort(_ url: String) -> String {
    URL(string: url)?.port.map(String.init) ?? "17321"
}

private func irisDriveCalDAVServerPath(_ url: String) -> String {
    guard let path = URL(string: url)?.path, !path.isEmpty else {
        return "/caldav/"
    }
    return path
}

struct IrisDriveCopyButton: View {
    let title: String
    var copiedTitle = "Copied"
    var systemImage: String?
    var fillsWidth = false
    let action: () -> Void

    @State private var copied = false
    @State private var copyGeneration = 0

    var body: some View {
        Button {
            action()
            showCopied()
        } label: {
            ZStack {
                copyLabel(title, systemImage: systemImage)
                    .opacity(copied ? 0 : 1)
                copyLabel(copiedTitle, systemImage: "checkmark")
                    .opacity(copied ? 1 : 0)
            }
            .frame(
                maxWidth: fillsWidth ? .infinity : nil,
                minHeight: fillsWidth ? setupButtonMinHeight : nil
            )
            .contentShape(Rectangle())
        }
        .animation(.easeInOut(duration: 0.18), value: copied)
    }

    @ViewBuilder
    private func copyLabel(_ text: String, systemImage: String?) -> some View {
        if let systemImage {
            Label(text, systemImage: systemImage)
        } else {
            Text(text)
        }
    }

    private func showCopied() {
        copyGeneration += 1
        let generation = copyGeneration
        copied = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 2) {
            guard generation == copyGeneration else { return }
            copied = false
        }
    }
}

func scanQRCodeFromImage(_ completion: @escaping (String) -> Void) {
    let panel = NSOpenPanel()
    panel.allowedContentTypes = [.image]
    panel.allowsMultipleSelection = false
    panel.canChooseDirectories = false
    panel.begin { response in
        guard response == .OK,
              let url = panel.url,
              let code = irisDriveQRCodePayload(from: url)
        else {
            return
        }
        completion(code)
    }
}

private func irisDriveQRCodePayload(from url: URL) -> String? {
    guard let image = CIImage(contentsOf: url) else {
        return nil
    }
    let request = VNDetectBarcodesRequest()
    request.symbologies = [.qr]
    let handler = VNImageRequestHandler(ciImage: image)
    do {
        try handler.perform([request])
    } catch {
        return nil
    }
    return request.results?
        .compactMap { $0.payloadStringValue?.trimmingCharacters(in: .whitespacesAndNewlines) }
        .first { !$0.isEmpty }
}

struct IrisDriveQRCodeView: View {
    let value: String

    var body: some View {
        if let image = Self.makeImage(value) {
            Image(nsImage: image)
                .interpolation(.none)
                .resizable()
                .scaledToFit()
                .padding(10)
                .background(Color.white)
                .clipShape(RoundedRectangle(cornerRadius: 8))
        } else {
            RoundedRectangle(cornerRadius: 8)
                .fill(Color.secondary.opacity(0.15))
        }
    }

    private static func makeImage(_ value: String) -> NSImage? {
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(value.utf8)
        filter.correctionLevel = "M"
        guard let output = filter.outputImage else {
            return nil
        }
        let scaled = output.transformed(by: CGAffineTransform(scaleX: 12, y: 12))
        let representation = NSCIImageRep(ciImage: scaled)
        let image = NSImage(size: representation.size)
        image.addRepresentation(representation)
        return image
    }
}

private let irisDriveTimestampFormatter: DateFormatter = {
    let formatter = DateFormatter()
    formatter.dateStyle = .medium
    formatter.timeStyle = .short
    return formatter
}()

private func irisDriveDateString(_ epoch: Int) -> String {
    irisDriveTimestampFormatter.string(from: Date(timeIntervalSince1970: TimeInterval(epoch)))
}

private struct MacRecoveryPhraseView: View {
    let payload: [String: Any]
    @Binding var wordIndex: Int
    @Environment(\.dismiss) private var dismiss

    private var error: String {
        payload["error"] as? String ?? ""
    }

    private var words: [String] {
        payload["words"] as? [String] ?? []
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack {
                Text("Recovery phrase")
                    .font(.title2.weight(.semibold))
                Spacer()
                Button {
                    dismiss()
                } label: {
                    Image(systemName: "xmark")
                }
                .buttonStyle(.borderless)
                .accessibilityLabel("Close")
            }

            if !error.isEmpty {
                Text(error)
                    .foregroundStyle(.secondary)
            } else if words.count == recoveryPhraseWordCount {
                Text("Word \(wordIndex + 1) of \(recoveryPhraseWordCount)")
                    .foregroundStyle(.secondary)
                Text(words[wordIndex])
                    .font(.largeTitle.monospaced().weight(.bold))
                    .frame(maxWidth: .infinity, alignment: .center)
                    .padding(.vertical, 12)
                HStack {
                    Button {
                        wordIndex = max(0, wordIndex - 1)
                    } label: {
                        Label("Back", systemImage: "chevron.left")
                    }
                    .disabled(wordIndex == 0)
                    Spacer()
                    Button {
                        wordIndex = min(recoveryPhraseWordCount - 1, wordIndex + 1)
                    } label: {
                        Label("Next", systemImage: "chevron.right")
                    }
                    .disabled(wordIndex == recoveryPhraseWordCount - 1)
                }
            }
        }
        .padding(24)
        .frame(width: 420)
    }
}

private struct ShareStatusRow: View {
    let share: IrisDriveShareStatus
    let details: Bool
    let showPeople: () -> Void
    let driveLink: String?
    let onOpen: () -> Void
    let onAddToMyDrive: () -> Void
    let onRemoveFromMyDrive: () -> Void
    let onOpenDriveLink: (String) -> Void
    let onInvite: () -> Void
    let onDelete: () -> Void
    let onRepair: () -> Void
    let onRevoke: (IrisDriveShareMemberStatus) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .firstTextBaseline) {
                if details {
                    Text(shareDisplayName(share)).font(.title2.weight(.semibold))
                } else {
                    Button(action: showPeople) {
                        HStack(spacing: 10) {
                            Image(systemName: "folder.fill").font(.title2).foregroundStyle(.tint)
                            VStack(alignment: .leading, spacing: 3) {
                                Text(shareDisplayName(share)).font(.headline)
                                Text(share.row?.summary ?? "")
                                    .font(.caption).foregroundStyle(.secondary)
                                    .lineLimit(1).truncationMode(.middle)
                            }
                            Image(systemName: "chevron.right").font(.caption).foregroundStyle(.secondary)
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .help("View people and access")
                }
                Spacer()
                if let title = share.row?.add {
                    Button {
                        onAddToMyDrive()
                    } label: {
                        Label(title, systemImage: "plus.rectangle.on.folder")
                    }
                } else if let title = share.row?.open {
                    Button {
                        onOpen()
                    } label: {
                        Label(title, systemImage: "folder.fill")
                    }
                }
                if share.canAdmin {
                    Button {
                        onInvite()
                    } label: {
                        Label("Share", systemImage: "link")
                    }
                }
                Menu {
                    if !details {
                        Button("People and access", action: showPeople)
                    }
                    if let driveLink = driveLink?.trimmingCharacters(in: .whitespacesAndNewlines),
                       !driveLink.isEmpty {
                        Button("Open on drive.iris.to") { onOpenDriveLink(driveLink) }
                    }
                    if let title = share.row?.remove {
                        Button(title) { onRemoveFromMyDrive() }
                    }
                    if let title = share.row?.repair {
                        Button(title) { onRepair() }
                    }
                    if let title = share.row?.exit {
                        Divider()
                        Button(title + "…", role: .destructive) { onDelete() }
                    }
                } label: {
                    Image(systemName: "ellipsis.circle.fill")
                }
                .menuStyle(.borderlessButton)
                .fixedSize()
                .accessibilityLabel("More")
            }
            if let notice = share.row?.notice, !notice.isEmpty {
                Label(notice, systemImage: "exclamationmark.triangle.fill")
                    .font(.callout).foregroundStyle(.orange)
            }
            if details {
                Text(share.row?.summary ?? "").foregroundStyle(.secondary)
                Divider()
                Text("People and access").font(.headline)
                ForEach(share.members) { member in
                    HStack {
                        DrivePersonLabel(person: member.person, name: member.name, detail: member.detail)
                        Spacer()
                        if member.canRevoke {
                            Button(role: .destructive) {
                                onRevoke(member)
                            } label: {
                                Label("Remove", systemImage: "person.fill.xmark")
                            }
                        }
                    }
                }
                ForEach(share.pendingInvites) { invite in
                    DrivePersonLabel(person: invite.person, name: pendingShareInviteDisplayName(invite),
                                     detail: pendingShareInviteSummary(invite))
                }
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color(nsColor: .textBackgroundColor))
        .clipShape(RoundedRectangle(cornerRadius: 8))
    }
}

private func shareDisplayName(_ share: IrisDriveShareStatus) -> String {
    share.displayName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        ? "Shared folder"
        : share.displayName
}

private func shareProviderSignalPaths(_ share: IrisDriveShareStatus) -> [String] {
    ([share.location] + share.shortcutPaths)
        .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
        .filter { !$0.isEmpty }
}

private func shareDriveLink(_ share: IrisDriveShareStatus, status: IrisDriveStatus) -> String? {
    guard let configDirectory = status.configDirectory?.trimmingCharacters(in: .whitespacesAndNewlines),
          !configDirectory.isEmpty
    else {
        return nil
    }
    let provider = IrisDriveDesktopCore.providerList(dataDir: configDirectory)
    let entries = provider["entries"] as? [[String: Any]] ?? []
    let paths = shareLinkCandidatePaths(share)
    for path in paths {
        guard let entry = entries.first(where: { $0["path"] as? String == path }),
              let version = entry["version"] as? String,
              !version.isEmpty
        else {
            continue
        }
        let payload = IrisDriveDesktopCore.driveLinkForCid(version)
        let url = payload["url"] as? String ?? ""
        if !url.isEmpty {
            return url
        }
    }
    return nil
}

private func shareLinkCandidatePaths(_ share: IrisDriveShareStatus) -> [String] {
    ([share.location, share.sourcePath] + share.shortcutPaths)
        .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
        .filter { !$0.isEmpty }
}

private func openDriveIrisLink(_ link: String) {
    guard let url = URL(string: link.trimmingCharacters(in: .whitespacesAndNewlines)) else {
        NSSound.beep()
        return
    }
    NSWorkspace.shared.open(url)
}

private func pendingShareInviteDisplayName(_ invite: IrisDrivePendingShareInviteStatus) -> String {
    invite.displayName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        ? "Pending contact"
        : invite.displayName
}

private func pendingShareInviteSummary(_ invite: IrisDrivePendingShareInviteStatus) -> String {
    [
        invite.roleLabel.isEmpty ? invite.role : invite.roleLabel,
        invite.statusLabel.isEmpty ? invite.status : invite.statusLabel,
    ].joined(separator: " | ")
}

private struct AccountInfoRow: View {
    let title: String
    let value: String

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Text(title)
                .foregroundStyle(.secondary)
                .frame(width: 82, alignment: .leading)
            Text(value)
                .font(.system(.callout, design: .monospaced))
                .lineLimit(1)
                .truncationMode(.middle)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

private struct SidebarRow: View {
    let symbol: String
    let title: String
    let badge: Int
    var selected = false
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 7) {
                Image(systemName: symbol)
                    .frame(width: 16)
                Text(title)
                Spacer(minLength: 0)
                if badge > 0 {
                    Text(String(badge))
                        .font(.caption.bold()).monospacedDigit()
                        .padding(.horizontal, 5).frame(minHeight: 16)
                        .background(Color.accentColor, in: Capsule())
                        .foregroundStyle(.white)
                }
            }
            .font(.callout.weight(selected ? .semibold : .regular))
            .padding(.vertical, 6)
            .padding(.horizontal, 8)
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            selected
                ? Color(nsColor: .selectedContentBackgroundColor).opacity(0.18)
                : .clear
        )
        .clipShape(RoundedRectangle(cornerRadius: 6))
        .contentShape(RoundedRectangle(cornerRadius: 6))
    }
}

private struct SectionTitle: View {
    let title: String

    init(_ title: String) {
        self.title = title
    }

    var body: some View {
        Text(title)
            .font(.headline)
    }
}

struct DetailRow: View {
    let label: String
    let value: String
    var copyable = false

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Text(label)
                .font(.caption)
                .foregroundStyle(.secondary)
                .frame(width: 110, alignment: .leading)
            Text(value)
                .font(.system(.caption, design: .monospaced))
                .textSelection(.enabled)
                .lineLimit(1)
                .truncationMode(.middle)
                .frame(maxWidth: .infinity, alignment: .leading)
            if copyable {
                IrisDriveCopyButton(title: "Copy", systemImage: "doc.on.doc") {
                    irisDriveCopyToPasteboard(value)
                }
                .buttonStyle(.borderless)
                .font(.caption)
            }
        }
    }
}

private struct PeerRow: View {
    let peer: IrisDrivePeerStatus
    var storage: IrisDriveDeviceStorageRow? = nil
    let canManageDevices: Bool
    let adminCount: Int
    let controller: AppDelegate
    @State private var expanded = false
    @State private var showDeleteConfirmation = false
    @State private var showRenameDialog = false
    @State private var renameLabel = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Button {
                withAnimation(.easeInOut(duration: 0.15)) {
                    expanded.toggle()
                }
            } label: {
                HStack(spacing: 12) {
                    if peer.isDeviceActor {
                        Circle()
                            .fill(
                                peerOnlineForDisplay ? Color.green : Color.secondary.opacity(0.5)
                            )
                            .frame(width: 8, height: 8)
                    }
                    Image(systemName: deviceSymbol)
                        .frame(width: 24)
                        .foregroundStyle(.secondary)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(title)
                            .font(.callout.weight(.medium))
                            .lineLimit(1)
                        Text(subtitle)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    Spacer()
                    if let storage {
                        Text(storage.heldLabel)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    Image(systemName: "chevron.right")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.secondary)
                        .rotationEffect(.degrees(expanded ? 90 : 0))
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            if expanded {
                VStack(alignment: .leading, spacing: 8) {
                    IrisDriveCopyButton(title: "Copy Device ID", systemImage: "doc.on.doc") {
                        irisDriveCopyToPasteboard(peer.npub)
                    }
                    .buttonStyle(.borderless)
                    .font(.caption)
                    if let storage { DeviceStorageDetails(device: storage) }
                    DetailRow(label: "Role", value: peer.roleLabel)
                    if let root = peer.rootCID {
                        DetailRow(label: "Root", value: root, copyable: true)
                    }
                    if let generation = peer.dckGeneration {
                        DetailRow(label: "Key generation", value: "\(generation)")
                    }
                    if let published = peer.publishedAt {
                        DetailRow(label: "Updated", value: irisDriveDateString(published))
                    }
                    if canRenamePeer || canManagePeer {
                        HStack(spacing: 8) {
                            if canRenamePeer {
                                Button {
                                    renameLabel = title
                                    showRenameDialog = true
                                } label: {
                                    Label("Rename", systemImage: "pencil")
                                }
                            }
                            if peer.role == "admin" {
                                if adminCount > 1 {
                                    Button {
                                        controller.demoteAdmin(peer.npub)
                                    } label: {
                                        Label("Remove admin", systemImage: "person.badge.minus")
                                    }
                                }
                            } else {
                                Button {
                                    controller.appointAdmin(peer.npub)
                                } label: {
                                    Label("Make admin", systemImage: "person.badge.key")
                                }
                            }
                            Button(role: .destructive) {
                                showDeleteConfirmation = true
                            } label: {
                                Label("Remove", systemImage: "trash")
                            }
                        }
                        .buttonStyle(.bordered)
                    }
                }
                .padding(.top, 12)
            }
        }
        .padding(12)
        .background(Color(nsColor: .textBackgroundColor))
        .clipShape(RoundedRectangle(cornerRadius: 8))
        .confirmationDialog(
            "Remove \(title)?",
            isPresented: $showDeleteConfirmation,
            titleVisibility: .visible
        ) {
            Button("Remove", role: .destructive) {
                controller.deleteDevice(peer.npub)
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("This removes the device from Iris Drive and rotates access keys.")
        }
        .alert("Rename Device", isPresented: $showRenameDialog) {
            TextField("Device name", text: $renameLabel)
            Button("Save") {
                controller.renameDevice(peer.npub, label: renameLabel)
            }
            Button("Cancel", role: .cancel) {}
        }
    }

    private var deviceSymbol: String {
        if !peer.isDeviceActor { return "key.fill" }
        if peer.isCurrentDevice { return "desktopcomputer" }
        switch storage?.icon {
        case "phone": return "iphone"
        case "web": return "globe"
        case "computer": return "laptopcomputer"
        default: return "externaldrive.fill"
        }
    }

    private var title: String {
        peer.displayLabel
    }

    private var subtitle: String {
        if !peer.isDeviceActor {
            return [peer.roleLabel, peer.stateLabel]
                .filter { !$0.isEmpty }
                .joined(separator: " | ")
        }
        if peer.isCurrentDevice {
            return "\(connectionLabelForDisplay) | \(peer.roleLabel)"
        }
        return [peer.roleLabel, connectionLabelForDisplay].joined(separator: " | ")
    }

    private var canManagePeer: Bool {
        canManageDevices && !peer.isCurrentDevice && peer.role != "recovery"
    }

    private var canRenamePeer: Bool {
        canManageDevices && peer.isDeviceActor
    }

    private var peerOnlineForDisplay: Bool {
        peer.isCurrentDevice || peer.fipsOnline
    }

    private var connectionLabelForDisplay: String {
        peer.isCurrentDevice ? "This Device" : peer.connectionLabel
    }

}

private struct AppKeyLinkRequestRow: View {
    let request: IrisDriveAppKeyLinkRequestStatus
    let controller: AppDelegate
    let onReview: (String) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 12) {
                Image(systemName: "iphone.gen3")
                    .frame(width: 24)
                    .foregroundStyle(.secondary)
                VStack(alignment: .leading, spacing: 3) {
                    Text(request.label?.isEmpty == false ? request.label! : "New Device")
                        .font(.callout.weight(.medium))
                        .lineLimit(1)
                    IrisDriveCopyButton(title: "Copy Device ID", systemImage: "doc.on.doc") {
                        irisDriveCopyToPasteboard(request.deviceNpub)
                    }
                    .buttonStyle(.borderless)
                    .font(.caption)
                }
                Spacer()
                Button(role: .destructive) {
                    controller.rejectDevice(request.requestURL)
                } label: {
                    Label("Reject", systemImage: "xmark")
                }
                Button {
                    onReview(request.requestURL)
                } label: {
                    Label("Review", systemImage: "checkmark.circle")
                }
            }
        }
        .padding(12)
        .background(Color(nsColor: .textBackgroundColor))
        .clipShape(RoundedRectangle(cornerRadius: 8))
    }
}

private struct EndpointGroup: View {
    let title: String
    let values: [String]

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title)
                .font(.caption)
                .foregroundStyle(.secondary)
            if values.isEmpty {
                Text("None")
                    .foregroundStyle(.secondary)
            } else {
                ForEach(values, id: \.self) { value in
                    Text(value)
                        .font(.system(.callout, design: .monospaced))
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .textSelection(.enabled)
                }
            }
        }
    }
}

private struct FipsDiagnostics: View {
    let status: IrisDriveFipsStatus

    var body: some View {
        VStack(alignment: .leading, spacing: 7) {
            Text("Connectivity")
                .font(.caption)
                .foregroundStyle(.secondary)
            LazyVGrid(
                columns: [GridItem(.adaptive(minimum: 110), alignment: .leading)],
                alignment: .leading,
                spacing: 8
            ) {
                NetworkMetric(title: "State", value: status.stateLabel)
                NetworkMetric(title: "Roster", value: status.rosterLabel)
                NetworkMetric(title: "Other", value: "\(status.otherPeerCount)")
                NetworkMetric(title: "Direct", value: "\(status.directDeviceCount)")
                NetworkMetric(title: "Mesh", value: "\(status.meshDeviceCount)")
            }
            if let endpoint = status.endpointNpub, !endpoint.isEmpty {
                IrisDriveCopyButton(title: "Copy endpoint ID", systemImage: "doc.on.doc") {
                    irisDriveCopyToPasteboard(endpoint)
                }
            }
            if let scope = status.discoveryScope, !scope.isEmpty {
                Text(scope)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .textSelection(.enabled)
            }
            ForEach(status.peerStatuses) { peer in
                HStack(spacing: 8) {
                    Text(peer.displayName)
                        .font(.caption)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Text(peer.connectionLabel)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                .textSelection(.enabled)
            }
            if let error = status.error, !error.isEmpty {
                Text(error)
                    .font(.caption)
                    .foregroundStyle(.red)
                    .lineLimit(2)
                    .truncationMode(.tail)
            }
        }
    }
}

private struct NetworkMetric: View {
    let title: String
    let value: String

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title)
                .font(.caption2)
                .foregroundStyle(.secondary)
            Text(value)
                .font(.callout.weight(.medium))
                .lineLimit(1)
                .truncationMode(.middle)
        }
    }
}
