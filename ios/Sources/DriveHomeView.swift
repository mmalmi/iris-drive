import SwiftUI

enum DriveUtility { case recent, details }

struct DriveToolsMenu: View {
    let recent: Bool
    let open: (DriveUtility) -> Void

    var body: some View {
        Menu {
            Button(recent ? "My Drive" : "Recent", systemImage: recent ? "folder.fill" : "clock.fill") {
                open(.recent)
            }
            Button("Drive details", systemImage: "info.circle.fill") { open(.details) }
        } label: { Label("Drive menu", systemImage: "line.3.horizontal") }
        .accessibilityIdentifier("driveMenu")
    }
}

struct DriveHomeView: View {
    @ObservedObject var model: IrisDriveMobileModel
    @State private var tab = DrivePage.drive
    @State private var recent = false
    @State private var showingDetails = false
    @StateObject private var recents: DriveRecentHistory
    @StateObject private var thumbnails = DriveThumbnails()

    init(model: IrisDriveMobileModel) {
        self.model = model
        _recents = StateObject(wrappedValue: DriveRecentHistory(directory: model.sharedContainerPath, profile: model.localProfileId))
    }

    @ViewBuilder private func page(_ item: DriveDestination) -> some View {
        switch item.id {
        case .drive:
            IrisDriveFilesView(model: model, recent: recent, visible: tab == .drive) { tool in
                switch tool {
                case .recent: recent.toggle()
                case .details:
                    model.isUtilitySheetPresented = true
                    showingDetails = true
                }
            }
            .id(recent)
        case .devices: NavigationStack { DevicesView(model: model) }
        case .shares: NavigationStack { SharesView(model: model) }
        case .backups: NavigationStack { BackupView(model: model) }
        case .settings: NavigationStack { SettingsView(model: model) }
        }
    }

    var body: some View {
        TabView(selection: $tab) {
            ForEach(model.navigation) { item in
                page(item)
                    .tabItem { Label(item.title, systemImage: item.id.symbol) }
                    .tag(item.id)
                    .badge(item.badge)
            }
        }
        .environmentObject(recents)
        .environmentObject(thumbnails)
        .sheet(isPresented: $showingDetails, onDismiss: { model.isUtilitySheetPresented = false }) {
            NavigationStack {
                DriveDetailsView(model: model) {
                    showingDetails = false
                    tab = .devices
                }
                .toolbar {
                    ToolbarItem(placement: .confirmationAction) {
                        Button("Done") { showingDetails = false }.accessibilityIdentifier("closeDriveTool")
                    }
                }
            }
            .deviceApprovalConfirmationDialog(model: model, enabled: model.isUtilitySheetPresented)
        }
        .onChange(of: tab) { _, selected in
            if selected != .drive { recent = false }
        }
        .onAppear { if model.shareDialogRequestId > 0 { tab = .shares } }
        .onDisappear { model.isUtilitySheetPresented = false }
        .onChange(of: model.webRoute != nil) { _, hasRoute in
            if hasRoute { showingDetails = false }
        }
        .onChange(of: model.pendingContentLink != nil) { _, hasLink in
            if hasLink { showingDetails = false }
        }
        .onChange(of: model.shareDialogRequestId) { _, _ in
            showingDetails = false
            tab = .shares
        }
    }
}
