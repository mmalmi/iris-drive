import QuickLook
import SwiftUI
import UniformTypeIdentifiers

struct IrisDriveFilesView: View {
    @ObservedObject var model: IrisDriveMobileModel
    let showDevices: () -> Void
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
                        isCurrent: path == (folders.last ?? ""), showDevices: showDevices)
    }
}

private struct DriveFolderView: View {
    @ObservedObject var model: IrisDriveMobileModel
    @EnvironmentObject private var transfers: IrisDriveFileTransfers
    let folder: DriveBrowserFolder
    let isCurrent: Bool
    let showDevices: () -> Void

    @State private var listing: DriveBrowserListing?
    @State private var loadError: String?
    @State private var loadID = UUID()
    @State private var showingFolderPrompt = false
    @State private var folderName = ""
    @State private var showingPicker = false
    @State private var pickerDestination: DriveBrowserFolder?
    @State private var openingFile = false
    @State private var scopedPreview: DrivePreviewAccess?
    @State private var preview: URL?
    @State private var actionError: String?

    private struct RefreshKey: Equatable {
        let visible: Bool
        let folder: DriveBrowserFolder
        let root: String?
        let revision: Int
        let connection: IrisDriveFileTransfers.Connection
    }

    var body: some View {
        List {
            if let saving = transfers.saving { ProgressView(saving) }
            if transfers.syncing { ProgressView("Syncing changes…") }
            if !transfers.status.isEmpty {
                Label(transfers.status, systemImage: "icloud")
            } else if transfers.connection == .offline {
                Label("Offline", systemImage: "icloud.slash")
            }
            if let message = actionError ?? transfers.saveError {
                Label(message, systemImage: "exclamationmark.triangle.fill")
                    .foregroundStyle(.red)
            }
            if let loadError {
                Section {
                    Text(loadError)
                    Button("Try again") { Task { await loadFolder() } }
                } header: { Text("Couldn’t load this folder") }
            }
            if openingFile { ProgressView("Opening file…") }
            if let listing {
                if !listing.writable { Label("View only", systemImage: "lock.fill") }
                if listing.entries.isEmpty && loadError == nil {
                    ContentUnavailableView("This folder is empty", systemImage: "folder",
                        description: listing.writable ? Text("Use Add to create a folder or upload a file.") : nil)
                } else {
                    ForEach(listing.entries) { entry in
                        if entry.isDirectory {
                            NavigationLink(value: entry.path) { row(entry) }
                                .accessibilityIdentifier("driveItem-\(entry.path)")
                        } else {
                            Button { openFile(entry) } label: { row(entry) }
                                .disabled(openingFile)
                                .accessibilityIdentifier("driveItem-\(entry.path)")
                        }
                    }
                }
            } else if loadError == nil {
                ProgressView("Loading folder…")
            }
        }
        .navigationTitle(folder.title)
        .toolbar {
            ToolbarItemGroup(placement: .topBarTrailing) {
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
                NavigationLink {
                    DriveDetailsView(model: model, showDevices: showDevices)
                } label: { Label("Drive details", systemImage: "info.circle") }
                .accessibilityIdentifier("driveDetails")
            }
        }
        .task(id: RefreshKey(visible: isCurrent, folder: folder,
                             root: model.lastState?.ui.providerChangeKey, revision: transfers.revision,
                             connection: transfers.connection)) {
            if isCurrent { await loadFolder() }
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
    }

    private func row(_ entry: DriveBrowserListing.Entry) -> some View {
        HStack {
            Label(entry.displayName, systemImage: entry.isDirectory ? "folder.fill" : "doc.fill")
            if !entry.isDirectory {
                Spacer()
                Text(ByteCountFormatter.string(fromByteCount: Int64(clamping: entry.size), countStyle: .file))
                    .font(.caption).foregroundStyle(.secondary)
            }
        }
    }

    @MainActor private func loadFolder() async {
        let request = UUID()
        loadID = request
        let destination = folder
        do {
            let value = try await Task.detached(priority: .userInitiated) { try destination.list() }.value
            guard !Task.isCancelled, loadID == request else { return }
            listing = value
            loadError = nil
        } catch {
            guard !Task.isCancelled, loadID == request else { return }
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
