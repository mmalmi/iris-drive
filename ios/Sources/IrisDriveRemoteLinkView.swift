import QuickLook
import SwiftUI
import UIKit

@_silgen_name("iris_drive_remote_link_inspect_json")
private func irisDriveRemoteLinkInspect(
    _ directory: UnsafePointer<CChar>, _ link: UnsafePointer<CChar>, _ subpath: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_remote_link_read_file_json")
private func irisDriveRemoteLinkReadFile(
    _ directory: UnsafePointer<CChar>, _ link: UnsafePointer<CChar>,
    _ subpath: UnsafePointer<CChar>, _ outputPath: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_remote_link_save_json")
private func irisDriveRemoteLinkSave(
    _ directory: UnsafePointer<CChar>, _ profile: UnsafePointer<CChar>,
    _ link: UnsafePointer<CChar>, _ subpath: UnsafePointer<CChar>,
    _ destParent: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

struct RemoteLinkEntry: Decodable, Identifiable, Hashable {
    let name: String
    let subpath: String
    let kind: String
    let size: UInt64
    let isDocument: Bool
    let documentKind: String?

    var id: String { subpath }
    var isDirectory: Bool { kind == "directory" }

    enum CodingKeys: String, CodingKey {
        case name, subpath, kind, size
        case isDocument = "is_document"
        case documentKind = "document_kind"
    }
}

struct RemoteLinkViewData: Decodable, Equatable {
    let kind: String
    let title: String
    let rootTitle: String
    let webUrl: String
    let currentSubpath: String
    let size: UInt64
    let isDocument: Bool
    let documentKind: String?
    let entries: [RemoteLinkEntry]

    var isDirectory: Bool { kind == "directory" }

    enum CodingKeys: String, CodingKey {
        case kind, title, size, entries
        case rootTitle = "root_title"
        case webUrl = "web_url"
        case currentSubpath = "current_subpath"
        case isDocument = "is_document"
        case documentKind = "document_kind"
    }
}

struct RemoteLinkFileOutput: Decodable {
    let path: String
    let name: String
    let size: UInt64
    let mimeType: String

    enum CodingKeys: String, CodingKey {
        case path, name, size
        case mimeType = "mime_type"
    }
}

struct RemoteLinkSaveOutput: Decodable {
    let path: String
    let kind: String
    let fileCount: Int

    enum CodingKeys: String, CodingKey {
        case path, kind
        case fileCount = "file_count"
    }
}

struct RemoteLinkService {
    let directory: String
    let profile: String

    func inspect(link: String, subpath: String) throws -> RemoteLinkViewData {
        try decode(irisDriveRemoteLinkInspect(directory, link, subpath))
    }

    func readFile(link: String, subpath: String, outputPath: String) throws -> RemoteLinkFileOutput {
        try decode(irisDriveRemoteLinkReadFile(directory, link, subpath, outputPath))
    }

    func save(link: String, subpath: String, destParent: String = "") throws -> RemoteLinkSaveOutput {
        try decode(irisDriveRemoteLinkSave(directory, profile, link, subpath, destParent))
    }

    private func decode<T: Decodable>(_ pointer: UnsafeMutablePointer<CChar>?) throws -> T {
        let data = Data(IrisDriveNativeProvider.takeString(pointer).utf8)
        do { return try JSONDecoder().decode(T.self, from: data) }
        catch {
            if let failure = try? JSONDecoder().decode(DriveBrowserError.self, from: data) {
                throw failure
            }
            throw error
        }
    }
}

struct IrisDriveRemoteLinkSheet: View {
    @ObservedObject var model: IrisDriveMobileModel
    let linkInput: NativeLinkInputClassification

    @Environment(\.dismiss) private var dismiss
    @State private var subpaths: [String] = []

    var body: some View {
        NavigationStack(path: $subpaths) {
            RemoteLinkLevelView(
                model: model,
                link: linkInput.normalizedInput,
                fallbackTitle: linkInput.openDisplayName.isEmpty ? "Shared link" : linkInput.openDisplayName,
                subpath: "",
                isRoot: true,
                onDismiss: { dismiss() }
            )
            .navigationDestination(for: String.self) { subpath in
                RemoteLinkLevelView(
                    model: model,
                    link: linkInput.normalizedInput,
                    fallbackTitle: (subpath as NSString).lastPathComponent,
                    subpath: subpath,
                    isRoot: false,
                    onDismiss: { dismiss() }
                )
            }
        }
    }
}

private struct RemoteLinkLevelView: View {
    @ObservedObject var model: IrisDriveMobileModel
    let link: String
    let fallbackTitle: String
    let subpath: String
    let isRoot: Bool
    let onDismiss: () -> Void

    @State private var data: RemoteLinkViewData?
    @State private var loading = true
    @State private var loadError: String?
    @State private var actionBusy: String?
    @State private var statusMessage: String?
    @State private var actionError: String?
    @State private var previewURL: URL?

    private var service: RemoteLinkService {
        RemoteLinkService(directory: model.sharedContainerPath, profile: model.localProfileId)
    }

    private var browserURL: String {
        if let web = data?.webUrl, !web.isEmpty { return web }
        return link
    }

    var body: some View {
        List {
            if let statusMessage {
                Section {
                    Label(statusMessage, systemImage: "checkmark.circle.fill")
                        .foregroundStyle(.green)
                }
            }
            if let actionError {
                Section {
                    Label(actionError, systemImage: "exclamationmark.triangle.fill")
                        .foregroundStyle(.red)
                }
            }
            if let actionBusy {
                Section {
                    HStack(spacing: 10) {
                        ProgressView()
                        Text(actionBusy)
                    }
                }
            }

            if loading && data == nil {
                Section {
                    HStack(spacing: 12) {
                        ProgressView()
                        Text("Opening in Iris Drive…")
                    }
                }
                Section {
                    openInBrowserButton
                }
            } else if let loadError, data == nil {
                Section {
                    Label(loadError, systemImage: "exclamationmark.triangle.fill")
                        .foregroundStyle(.red)
                    Button("Try again") { Task { await load() } }
                    openInBrowserButton
                }
            } else if let data {
                if data.isDirectory {
                    if data.isDocument {
                        Section {
                            Label("Iris document — open in browser to view or edit the full document.", systemImage: "doc.text.fill")
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                            openInBrowserButton
                        }
                    }
                    Section {
                        if data.entries.isEmpty {
                            Text("This folder is empty")
                                .foregroundStyle(.secondary)
                        } else {
                            ForEach(data.entries) { entry in
                                if entry.isDirectory {
                                    NavigationLink(value: entry.subpath) {
                                        entryRow(entry)
                                    }
                                } else {
                                    Button {
                                        Task { await openRemoteFile(entry.subpath, name: entry.name) }
                                    } label: {
                                        entryRow(entry)
                                    }
                                    .buttonStyle(.plain)
                                }
                            }
                        }
                    }
                } else {
                    Section {
                        VStack(alignment: .leading, spacing: 6) {
                            Label(data.title, systemImage: DriveFileKind(name: data.title, isDirectory: false).symbol)
                                .font(.headline)
                            Text(ByteCountFormatter.string(fromByteCount: Int64(clamping: data.size), countStyle: .file))
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                        .padding(.vertical, 4)

                        Button {
                            Task { await openRemoteFile(subpath, name: data.title) }
                        } label: {
                            Label("Preview file", systemImage: "eye.fill")
                        }
                        .accessibilityIdentifier("remoteLinkPreviewFile")

                        if model.isSetupComplete {
                            Button {
                                Task { await saveToDrive() }
                            } label: {
                                Label("Save to Drive", systemImage: "square.and.arrow.down.fill")
                            }
                            .accessibilityIdentifier("remoteLinkSaveToDrive")
                        }
                        openInBrowserButton
                    }
                }
            }
        }
        .navigationTitle(data?.title ?? fallbackTitle)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            if isRoot {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Close") { onDismiss() }
                }
            }
            ToolbarItemGroup(placement: .topBarTrailing) {
                if model.isSetupComplete, data != nil {
                    Button {
                        Task { await saveToDrive() }
                    } label: {
                        Label("Save to Drive", systemImage: "square.and.arrow.down.fill")
                    }
                    .disabled(actionBusy != nil)
                    .accessibilityIdentifier("remoteLinkToolbarSave")
                }
                Button {
                    model.openInExternalBrowser(browserURL)
                } label: {
                    Label("Open in browser", systemImage: "safari.fill")
                }
                .accessibilityIdentifier("remoteLinkOpenInBrowser")
            }
        }
        .task { await load() }
        .quickLookPreview($previewURL)
    }

    private var openInBrowserButton: some View {
        Button {
            model.openInExternalBrowser(browserURL)
        } label: {
            Label("Open in browser", systemImage: "safari.fill")
        }
        .accessibilityIdentifier("remoteLinkOpenInBrowserRow")
    }

    private func entryRow(_ entry: RemoteLinkEntry) -> some View {
        let kind = DriveFileKind(name: entry.name, isDirectory: entry.isDirectory)
        return HStack(spacing: 12) {
            Image(systemName: kind.symbol)
                .foregroundStyle(kind.tint)
                .frame(width: 26)
            VStack(alignment: .leading, spacing: 2) {
                Text(entry.name)
                    .foregroundStyle(.primary)
                    .lineLimit(2)
                if !entry.isDirectory {
                    Text(ByteCountFormatter.string(fromByteCount: Int64(clamping: entry.size), countStyle: .file))
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
            Spacer()
        }
    }

    @MainActor private func load() async {
        loading = true
        loadError = nil
        let svc = service
        let targetLink = link
        let targetSubpath = subpath
        do {
            data = try await Task.detached(priority: .userInitiated) {
                try svc.inspect(link: targetLink, subpath: targetSubpath)
            }.value
        } catch {
            loadError = error.localizedDescription
        }
        loading = false
    }

    @MainActor private func openRemoteFile(_ fileSubpath: String, name: String) async {
        actionBusy = "Downloading \(name)…"
        actionError = nil
        let svc = service
        let targetLink = link
        let safeName = name.replacingOccurrences(of: "/", with: "_")
        let destDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("iris-drive-remote-preview", isDirectory: true)
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        let dest = destDir.appendingPathComponent(safeName.isEmpty ? "file" : safeName)
        do {
            let out = try await Task.detached(priority: .userInitiated) {
                try svc.readFile(link: targetLink, subpath: fileSubpath, outputPath: dest.path)
            }.value
            previewURL = URL(fileURLWithPath: out.path)
        } catch {
            actionError = error.localizedDescription
        }
        actionBusy = nil
    }

    @MainActor private func saveToDrive() async {
        actionBusy = "Saving to Drive…"
        actionError = nil
        statusMessage = nil
        let svc = service
        let targetLink = link
        let targetSubpath = subpath
        do {
            let saved = try await Task.detached(priority: .userInitiated) {
                try svc.save(link: targetLink, subpath: targetSubpath)
            }.value
            statusMessage = "Saved to My Drive as “\(saved.path)”"
            model.refresh()
        } catch {
            actionError = error.localizedDescription
        }
        actionBusy = nil
    }
}
