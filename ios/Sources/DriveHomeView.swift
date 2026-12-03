import SwiftUI

enum DriveUtility: String, Identifiable, CaseIterable {
    case devices = "Devices", backup = "Backup", details = "Drive details", settings = "Settings"
    var id: Self { self }

    var symbol: String {
        switch self {
        case .devices: "desktopcomputer"
        case .backup: "externaldrive.fill"
        case .details: "info.circle"
        case .settings: "gearshape.fill"
        }
    }
}

struct DriveToolsMenu: View {
    let open: (DriveUtility) -> Void

    var body: some View {
        Menu {
            ForEach(DriveUtility.allCases) { item in
                Button(item.rawValue, systemImage: item.symbol) { open(item) }
            }
        } label: { Label("Drive menu", systemImage: "line.3.horizontal") }
        .accessibilityIdentifier("driveMenu")
    }
}

struct DriveHomeView: View {
    @ObservedObject var model: IrisDriveMobileModel
    @State private var tab = HomeTab.drive
    @State private var utility: DriveUtility?
    @StateObject private var recents: DriveRecentHistory
    @StateObject private var thumbnails = DriveThumbnails()
    private enum HomeTab { case drive, recent, shared }

    init(model: IrisDriveMobileModel) {
        self.model = model
        _recents = StateObject(wrappedValue: DriveRecentHistory(directory: model.sharedContainerPath, profile: model.localProfileId))
    }

    private func openUtility(_ item: DriveUtility) {
        model.isUtilitySheetPresented = true
        utility = item
    }

    var body: some View {
        TabView(selection: $tab) {
            IrisDriveFilesView(model: model, recent: false, visible: tab == .drive, openTools: openUtility)
                .tabItem { Label("My Drive", systemImage: "folder.fill") }.tag(HomeTab.drive)
            IrisDriveFilesView(model: model, recent: true, visible: tab == .recent, openTools: openUtility)
                .tabItem { Label("Recent", systemImage: "clock.fill") }.tag(HomeTab.recent)
            NavigationStack {
                SharesView(model: model)
                    .toolbar {
                        ToolbarItem(placement: .topBarLeading) { DriveToolsMenu(open: openUtility) }
                    }
            }
            .tabItem { Label("Shared", systemImage: "person.2.fill") }.tag(HomeTab.shared)
        }
        .environmentObject(recents)
        .environmentObject(thumbnails)
        .sheet(item: $utility, onDismiss: { model.isUtilitySheetPresented = false }) { item in
            NavigationStack {
                Group {
                    switch item {
                    case .devices: DevicesView(model: model)
                    case .backup: BackupView(model: model)
                    case .settings: SettingsView(model: model)
                    case .details: DriveDetailsView(model: model) { utility = .devices }
                    }
                }
                .toolbar {
                    ToolbarItem(placement: .confirmationAction) {
                        Button("Done") { utility = nil }.accessibilityIdentifier("closeDriveTool")
                    }
                }
            }
            .deviceApprovalConfirmationDialog(model: model, enabled: model.isUtilitySheetPresented)
        }
        .onAppear { if model.shareDialogRequestId > 0 { tab = .shared } }
        .onDisappear { model.isUtilitySheetPresented = false }
        .onChange(of: model.webRoute != nil) { _, hasRoute in
            if hasRoute { utility = nil }
        }
        .onChange(of: model.pendingContentLink != nil) { _, hasLink in
            if hasLink { utility = nil }
        }
        .onChange(of: model.shareDialogRequestId) { _, _ in
            utility = nil
            tab = .shared
        }
    }
}
