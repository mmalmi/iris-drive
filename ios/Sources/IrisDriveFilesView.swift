import QuickLook
import SwiftUI
import UniformTypeIdentifiers

struct IrisDriveFilesView: View {
    @ObservedObject var model: IrisDriveMobileModel
    let recent: Bool
    let visible: Bool
    let openTools: (DriveUtility) -> Void
    @State private var folders: [String] = []

    var body: some View {
        NavigationStack(path: $folders) {
            folderView("")
                .navigationDestination(for: String.self) { folderView($0) }
        }
    }

    private func folderView(_ path: String) -> some View {
        DriveFolderView(model: model, folder: .init(directory: model.sharedContainerPath,
                                                    profile: model.localProfileId, path: path),
                        isCurrent: visible && path == (folders.last ?? ""), recent: recent && path.isEmpty,
                        openTools: openTools)
    }
}

private struct DriveFolderView: View {
    @ObservedObject var model: IrisDriveMobileModel
    @EnvironmentObject private var transfers: IrisDriveFileTransfers
    let folder: DriveBrowserFolder
    let isCurrent: Bool
    let recent: Bool
    let openTools: (DriveUtility) -> Void
    @EnvironmentObject private var history: DriveRecentHistory
    @AppStorage("drive.fileGrid") private var grid = false
    @Environment(\.dynamicTypeSize) private var typeSize

    @State private var listing: DriveBrowserListing?
    @State private var loadError: String?
    @State private var loadID = UUID()
    @State private var recordedVisit = false
    @State private var showingFolderPrompt = false
    @State private var folderName = ""
    @State private var showingPicker = false
    @State private var pickerDestination: DriveBrowserFolder?
    @State private var openingFile = false
    @State private var scopedPreview: DrivePreviewAccess?
    @State private var preview: URL?
    @State private var actionError: String?
    @State private var shareTarget: ShareSheetTarget?
    @State private var copyStatus: String?

    private struct RefreshKey: Equatable {
        let visible: Bool
        let folder: DriveBrowserFolder
        let root: String?
        let paths: [String]
        let revision: Int
        let connection: IrisDriveFileTransfers.Connection
    }

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 8) {
                notices
                if let listing {
                    if !listing.writable && !recent { Label("View only", systemImage: "lock.fill") }
                    if listing.entries.isEmpty && loadError == nil {
                        ContentUnavailableView(recent ? "No recent items" : "This folder is empty",
                            systemImage: recent ? "clock" : "folder",
                            description: recent ? Text("Files and folders you open on this device appear here.")
                                : listing.writable ? Text("Use Add to create a folder or upload a file.") : nil)
                    } else if grid {
                        if recent {
                            gridItems(listing.entries[...])
                        } else {
                            let folders = listing.entries.prefix(while: \.isDirectory)
                            gridItems(folders)
                            gridItems(listing.entries.dropFirst(folders.count))
                        }
                    } else {
                        ForEach(listing.entries) { entry in
                            item(entry)
                            Divider().padding(.leading, 42)
                        }
                    }
                } else if loadError == nil { ProgressView(recent ? "Loading recent items…" : "Loading folder…") }
            }
            .padding(.horizontal)
            .padding(.vertical, 8)
        }
        .navigationTitle(recent ? "Recent" : folder.title)
        .toolbar {
            if folder.path.isEmpty {
                ToolbarItem(placement: .topBarLeading) { DriveToolsMenu(recent: recent, open: openTools) }
            }
            ToolbarItemGroup(placement: .topBarTrailing) {
                if !folder.path.isEmpty && !recent && listing?.canShare == true {
                    Button {
                        shareTarget = ShareSheetTarget(path: folder.path)
                    } label: {
                        Label("Share folder", systemImage: "square.and.arrow.up.fill")
                    }
                    .accessibilityIdentifier("shareCurrentFolder")
                }
                Button { grid.toggle() } label: {
                    Label(grid ? "Show list" : "Show grid", systemImage: grid ? "list.bullet" : "square.grid.2x2")
                }
                .accessibilityIdentifier("driveLayout")
                if listing?.writable == true && loadError == nil {
                    Menu {
                        Button("Upload file", systemImage: "arrow.up.document") {
                            pickerDestination = folder
                            showingPicker = true
                        }
                        Button("Create folder", systemImage: "folder.badge.plus") {
                            folderName = ""
                            showingFolderPrompt = true
                        }
                    } label: { Label("Add", systemImage: "plus.circle.fill") }
                    .accessibilityIdentifier("addDriveItem")
                    .disabled(transfers.saving != nil)
                }
                if recent && !history.paths.isEmpty {
                    Menu {
                        Button("Clear recent items", role: .destructive) { history.clear() }
                    } label: { Label("Recent actions", systemImage: "ellipsis.circle") }
                }
            }
        }
        .task(id: RefreshKey(visible: isCurrent, folder: folder,
                             root: model.lastState?.ui.providerChangeKey, paths: recent ? history.paths : [], revision: transfers.revision,
                             connection: transfers.connection)) {
            if isCurrent { await loadFolder() }
        }
        .onChange(of: isCurrent) { _, visible in
            if !visible { recordedVisit = false }
        }
        .refreshable { await loadFolder() }
        .alert("Create folder", isPresented: $showingFolderPrompt) {
            TextField("Folder name", text: $folderName)
            Button("Cancel", role: .cancel) {}
            Button("Create") {
                actionError = nil
                transfers.add(to: folder, name: folderName, source: nil, model: model)
            }
            .disabled(folderName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        }
        .fileImporter(isPresented: $showingPicker, allowedContentTypes: [.data]) { result in
            defer { pickerDestination = nil }
            guard let destination = pickerDestination else { return }
            do {
                let url = try result.get()
                actionError = nil
                transfers.add(to: destination, name: url.lastPathComponent, source: url, model: model)
            } catch {
                if (error as NSError).code != NSUserCancelledError { actionError = error.localizedDescription }
            }
        }
        .quickLookPreview($preview)
        .onChange(of: preview) { _, url in
            if url == nil { scopedPreview = nil }
        }
        .sheet(item: $shareTarget) { target in
            IrisDriveItemShareSheet(model: model, path: target.path) {
                Task { await loadFolder() }
            }
        }
        .onChange(of: model.pendingDeviceApprovalRequest != nil) { _, hasApproval in
            guard hasApproval else { return }
            showingFolderPrompt = false
            showingPicker = false
            preview = nil
            shareTarget = nil
        }
    }

    @ViewBuilder private func gridItems(_ entries: ArraySlice<DriveBrowserListing.Entry>) -> some View {
        if !entries.isEmpty {
            let column = GridItem(.adaptive(minimum: typeSize.isAccessibilitySize ? 250 : 145),
                                  spacing: 12, alignment: .topLeading)
            LazyVGrid(columns: [column], alignment: .leading, spacing: 12) {
                ForEach(entries) { item($0) }
            }
        }
    }

    @ViewBuilder private var notices: some View {
        if let saving = transfers.saving { ProgressView(saving) }
        if transfers.syncing { ProgressView("Syncing changes…") }
        if !transfers.status.isEmpty {
            Label(transfers.status, systemImage: "icloud")
        } else if transfers.connection == .offline {
            Label("Offline", systemImage: "icloud.slash")
        }
        if let copyStatus {
            Label(copyStatus, systemImage: "checkmark.circle.fill")
                .font(.footnote)
                .foregroundStyle(.green)
        }
        if let message = actionError ?? transfers.saveError {
            Label(message, systemImage: "exclamationmark.triangle.fill")
                .foregroundStyle(.red)
        }
        if let loadError {
            Section {
                Text(loadError)
                Button("Try again") { Task { await loadFolder() } }
            } header: { Text(recent ? "Couldn’t load recent items" : "Couldn’t load this folder") }
        }
        if openingFile { ProgressView("Opening file…") }
    }

    @ViewBuilder private func item(_ entry: DriveBrowserListing.Entry) -> some View {
        let label = DriveFileLabel(entry: entry, grid: grid, profile: folder.profile, model: model,
                                   detail: detail(for: entry))
        let navOrOpen = Group {
            if entry.isDirectory {
                NavigationLink(value: entry.path) { label }
            } else {
                Button { openFile(entry) } label: { label }.disabled(openingFile)
            }
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("driveItem-\(entry.path)")

        Group {
            if grid {
                navOrOpen
            } else {
                HStack(spacing: 4) {
                    navOrOpen
                    Menu {
                        Button("Share", systemImage: "square.and.arrow.up.fill") {
                            shareTarget = ShareSheetTarget(path: entry.path)
                        }
                        Button("Copy read-only link", systemImage: "doc.on.doc.fill") {
                            copyReadOnlyLink(entry)
                        }
                    } label: {
                        Image(systemName: "ellipsis.circle.fill")
                            .font(.body)
                            .foregroundStyle(.secondary)
                            .frame(width: 36, height: 36)
                    }
                    .accessibilityLabel("Actions for \(entry.displayName)")
                    .accessibilityIdentifier("driveItemActions-\(entry.path)")
                }
            }
        }
        .contextMenu {
            Button("Share", systemImage: "square.and.arrow.up.fill") {
                shareTarget = ShareSheetTarget(path: entry.path)
            }
            Button("Copy read-only link", systemImage: "doc.on.doc.fill") {
                copyReadOnlyLink(entry)
            }
        }
    }

    private func copyReadOnlyLink(_ entry: DriveBrowserListing.Entry) {
        actionError = nil
        copyStatus = nil
        let service = DriveShareService(directory: folder.directory, profile: folder.profile)
        let targetPath = entry.path
        Task {
            do {
                let url = try await Task.detached(priority: .userInitiated) {
                    try service.publishCopyLink(path: targetPath)
                }.value
                model.copyToClipboard(url, feedback: "Read-only link copied")
                copyStatus = "Read-only link copied for \(entry.displayName)"
            } catch {
                actionError = error.localizedDescription
            }
        }
    }

    private func detail(for entry: DriveBrowserListing.Entry) -> String? {
        if recent {
            let parent = (entry.path as NSString).deletingLastPathComponent
            return parent.isEmpty ? "My Drive" : parent
        }
        guard !entry.isDirectory else { return nil }
        return ByteCountFormatter.string(fromByteCount: Int64(clamping: entry.size), countStyle: .file)
    }

    @MainActor private func loadFolder() async {
        let request = UUID()
        loadID = request
        let destination = folder
        do {
            let paths = recent ? history.paths : nil
            let work = Task.detached(priority: .userInitiated) {
                if let paths {
                    return try DriveBrowserListing(entries: destination.recentEntries(paths), writable: false)
                }
                return try destination.list()
            }
            let value = try await withTaskCancellationHandler { try await work.value } onCancel: { work.cancel() }
            guard !Task.isCancelled, loadID == request else { return }
            listing = value
            loadError = nil
            if !recent && !recordedVisit {
                recordedVisit = true
                history.opened(destination.path)
            }
        } catch {
            guard !Task.isCancelled, loadID == request else { return }
            listing = nil
            loadError = error.localizedDescription
        }
    }

    private func openFile(_ entry: DriveBrowserListing.Entry) {
        openingFile = true
        actionError = nil
        Task {
            defer { openingFile = false }
            do {
                let url = try await model.visibleFileURL(for: entry.path)
                if model.localProfileId == folder.profile {
                    scopedPreview = DrivePreviewAccess(url)
                    preview = url
                    history.opened(entry.path)
                }
            } catch { actionError = error.localizedDescription }
        }
    }
}

/// Keep a File Provider grant for Quick Look until its presentation is dismissed.
private final class DrivePreviewAccess {
    private let url: URL

    init?(_ url: URL) {
        guard url.startAccessingSecurityScopedResource() else { return nil }
        self.url = url
    }

    deinit { url.stopAccessingSecurityScopedResource() }
}
