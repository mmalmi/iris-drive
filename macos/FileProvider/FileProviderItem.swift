import CryptoKit
import Foundation
import FileProvider
import ImageIO
import Security
import UniformTypeIdentifiers

private func fileProviderVersionData(_ value: String) -> Data { let data = Data(value.utf8); return data.count <= 128 ? data : Data(data.prefix(128)) }

final class FileProviderItem: NSObject, NSFileProviderItem {
    let itemIdentifier: NSFileProviderItemIdentifier
    let parentItemIdentifier: NSFileProviderItemIdentifier
    let filename: String
    let contentType: UTType
    let itemSize: NSNumber?
    let created: Date?
    let modified: Date?
    let itemVersion: NSFileProviderItemVersion
    let userInfo: [AnyHashable: Any]?

    init(
        itemIdentifier: NSFileProviderItemIdentifier,
        parentItemIdentifier: NSFileProviderItemIdentifier,
        filename: String,
        contentType: UTType,
        itemSize: NSNumber? = nil,
        created: Date? = nil,
        modified: Date? = nil,
        versionIdentifier: String = "iris-drive-provider-v1",
        canShare: Bool = false
    ) {
        self.itemIdentifier = itemIdentifier
        self.parentItemIdentifier = parentItemIdentifier
        self.filename = filename
        self.contentType = contentType
        self.itemSize = itemSize
        self.created = created
        self.modified = modified
        userInfo = canShare ? [IrisDriveFinderShare.itemUserInfoKey: true] : nil
        let version = fileProviderVersionData((canShare ? "share:" : "") + versionIdentifier)
        self.itemVersion = NSFileProviderItemVersion(
            contentVersion: version,
            metadataVersion: version
        )
    }

    var capabilities: NSFileProviderItemCapabilities {
        if contentType == .folder {
            return [
                .allowsReading,
                .allowsWriting,
                .allowsContentEnumerating,
                .allowsAddingSubItems,
                .allowsRenaming,
                .allowsReparenting,
                .allowsDeleting,
            ]
        }
        return [
            .allowsReading,
            .allowsWriting,
            .allowsRenaming,
            .allowsReparenting,
            .allowsDeleting,
        ]
    }

    var documentSize: NSNumber? {
        itemSize
    }

    var creationDate: Date? {
        created
    }

    var contentModificationDate: Date? {
        modified
    }
}

extension FileProviderItem {
    static func root(anchor: String? = nil) -> FileProviderItem {
        FileProviderItem(
            itemIdentifier: .rootContainer,
            parentItemIdentifier: .rootContainer,
            filename: "Iris Drive",
            contentType: .folder,
            versionIdentifier: "root:\(anchor ?? "initial")"
        )
    }

    static func trash(anchor: String? = nil) -> FileProviderItem {
        FileProviderItem(
            itemIdentifier: .trashContainer,
            parentItemIdentifier: .rootContainer,
            filename: ".Trash",
            contentType: .folder,
            versionIdentifier: "trash:\(anchor ?? "initial")"
        )
    }
}

final class FileProviderStorage {
    private let runtimeFileName = "fileprovider-runtime.json"
    private let snapshotFileName = "fileprovider-snapshot.json"
    private let debugLogFileName = "fileprovider-extension.log"
    private let pathPrefix = "path:"
    private let tempDirectoryName = "FileProviderTmp"
    private let contentCacheDirectoryName = "FileProviderContentCache"
    private let providerItemVersionPrefix = "iris-drive-provider-v2"
    private let providerListRetryDelays: [TimeInterval] = [0.15, 0.35, 0.75, 1.5]
    private let providerListCacheTTL: TimeInterval = 1.0
    private let minDisplayUnixSeconds: Int64 = 946_684_800
    private let providerListCacheLock = NSLock()
    private let providerPathCacheLock = NSLock()
    private let contentCacheLock = NSLock()
    private var providerListCache: (loadedAt: Date, refreshKey: String?, list: ProviderList)?
    private var providerPathCache: [String: String] = [:]
    private let profile: IrisDriveFileProviderProfile
    private let sharedSupportDirectory: URL
    private let configuredRuntime: Runtime?

    typealias Runtime = IrisDriveFileProviderProfile.Runtime

    init(domain: NSFileProviderDomain, applicationSupportDirectory: URL? = nil) {
        profile = IrisDriveFileProviderProfile(domainIdentifier: domain.identifier.rawValue)
        sharedSupportDirectory = applicationSupportDirectory
            ?? IrisDriveAppGroup.applicationSupportDirectory(
                teamIdentifier: IrisDriveCodeSigning.currentTeamIdentifier()
            )
        if #available(macOS 15.0, *) {
            configuredRuntime = Runtime(userInfo: domain.userInfo)
        } else {
            configuredRuntime = nil
        }
    }

    func debugLog(_ message: String) {
        let clean = message.replacingOccurrences(of: "\n", with: "\\n")
        NSLog("Iris Drive FileProvider \(clean)")

        let formatter = ISO8601DateFormatter()
        let line = "\(formatter.string(from: Date())) \(clean)\n"
        guard let data = line.data(using: .utf8) else { return }

        let urls = [
            appGroupApplicationSupportDirectory()
                .appendingPathComponent(debugLogFileName, isDirectory: false),
        ]
        for url in urls {
            appendDebugLog(data, to: url)
        }
    }

    private func appendDebugLog(_ data: Data, to url: URL) {
        do {
            try FileManager.default.createDirectory(
                at: url.deletingLastPathComponent(),
                withIntermediateDirectories: true
            )
            if FileManager.default.fileExists(atPath: url.path) {
                let handle = try FileHandle(forWritingTo: url)
                defer { try? handle.close() }
                try handle.seekToEnd()
                try handle.write(contentsOf: data)
            } else {
                try data.write(to: url)
            }
        } catch {
            NSLog("Iris Drive FileProvider debug log write failed at \(url.path): \(error)")
        }
    }

    private struct ProviderList: Decodable {
        let anchor: String?
        let entries: [ProviderEntry]
        var shareActionPaths: Set<String>? = nil
        enum CodingKeys: String, CodingKey { case anchor, entries, shareActionPaths = "share_action_paths" }

        /// Sharing changes which folders offer Share without changing the tree.
        var changeAnchor: String? {
            guard let anchor, let paths = shareActionPaths, !paths.isEmpty else { return anchor }
            let digest = SHA256.hash(data: Data(paths.sorted().joined(separator: "\n").utf8))
            return anchor + "#" + digest.prefix(8).map { String(format: "%02x", $0) }.joined()
        }
    }

    private struct DaemonStatus: Decodable {
        let summary: DaemonStatusSummary?
        let updatedAt: Int64?

        enum CodingKeys: String, CodingKey {
            case summary
            case updatedAt = "updated_at"
        }
    }

    private struct DaemonStatusSummary: Decodable {
        let providerRefreshKey: String?

        enum CodingKeys: String, CodingKey {
            case providerRefreshKey = "provider_refresh_key"
        }
    }

    private struct ReimportResult: Decodable {
        enum Outcome: String, Decodable { case match, collision, absent, created }
        let outcome: Outcome
        let entry: ProviderEntry?
    }

    private struct ProviderEntry: Decodable {
        let path: String
        let parentPath: String
        let displayName: String
        let kind: String
        let size: UInt64
        let version: String?
        let modifiedAt: Int64?

        enum CodingKeys: String, CodingKey {
            case path
            case parentPath = "parent_path"
            case displayName = "display_name"
            case kind
            case size
            case version
            case modifiedAt = "modified_at"
        }
    }

    private struct ProviderSnapshot: Codable {
        let anchor: String
        let identifiers: [String]
    }

    private struct ProviderResolvedPath: Decodable {
        let parentPath: String
        let displayName: String
        let path: String
        let rootCid: String?
        let error: String?

        enum CodingKeys: String, CodingKey {
            case parentPath = "parent_path"
            case displayName = "display_name"
            case path
            case rootCid = "root_cid"
            case error
        }
    }

    var baseDirectory: URL {
        profile.storageDirectory(in: sharedSupportDirectory)
    }

    var configDirectory: URL {
        if let configured = runtime?.configDirectory, !configured.isEmpty {
            return URL(fileURLWithPath: configured, isDirectory: true)
        }
        return baseDirectory.appendingPathComponent("Config", isDirectory: true)
    }

    var runtime: Runtime? {
        if let configuredRuntime, runtimeIsUsable(configuredRuntime) {
            return configuredRuntime
        } else if configuredRuntime != nil {
            debugLog("configured runtime inaccessible; using runtime file")
        }
        for directory in runtimeDirectories {
            let url = directory.appendingPathComponent(runtimeFileName)
            guard let data = try? Data(contentsOf: url) else { continue }
            do {
                let candidate = try JSONDecoder().decode(Runtime.self, from: data)
                if runtimeIsUsable(candidate, requireReadable: !profile.isDefault) {
                    return candidate
                }
            } catch {
                NSLog("Iris Drive FileProvider runtime decode failed at \(url.path): \(error)")
            }
        }
        return nil
    }

    private func runtimeIsUsable(_ runtime: Runtime, requireReadable: Bool = true) -> Bool {
        guard profile.accepts(runtime, in: sharedSupportDirectory) else { return false }
        guard let config = runtime.configDirectory, !config.isEmpty else { return profile.isDefault }
        return !requireReadable || FileManager.default.isReadableFile(atPath: config)
    }

    private var runtimeDirectories: [URL] { [baseDirectory] }

    var idriveExecutable: String? {
        let extensionBundled = Bundle.main.bundleURL
            .appendingPathComponent("Contents", isDirectory: true)
            .appendingPathComponent("MacOS", isDirectory: true)
            .appendingPathComponent("idrive")
        if FileManager.default.isExecutableFile(atPath: extensionBundled.path) {
            return extensionBundled.path
        }

        if let configured = runtime?.idriveExecutable, !configured.isEmpty {
            if FileManager.default.isExecutableFile(atPath: configured) {
                return configured
            }
            debugLog("configured idrive helper unavailable at \(configured)")
        }

        let containingAppBundled = Bundle.main.bundleURL
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("MacOS", isDirectory: true)
            .appendingPathComponent("idrive")
        guard FileManager.default.isExecutableFile(atPath: containingAppBundled.path) else {
            debugLog("bundled idrive helper unavailable")
            return nil
        }
        return containingAppBundled.path
    }

    func item(for identifier: NSFileProviderItemIdentifier) throws -> FileProviderItem? {
        if identifier == .rootContainer || identifier == .workingSet {
            return .root(anchor: try requiredProviderList().anchor)
        }
        if identifier == .trashContainer {
            return .trash(anchor: try requiredProviderList().anchor)
        }
        let list = try requiredProviderList()
        guard let path = path(for: identifier),
              let entry = list.entries.first(where: { $0.path == path })
        else {
            return nil
        }
        return item(for: entry, in: list)
    }

    func path(for identifier: NSFileProviderItemIdentifier) -> String? {
        if identifier == .rootContainer || identifier == .workingSet {
            return ""
        }
        let raw = identifier.rawValue
        guard raw.hasPrefix(pathPrefix) else { return nil }
        let encoded = String(raw.dropFirst(pathPrefix.count))
        guard let data = Data(base64Encoded: encoded),
              let relative = String(data: data, encoding: .utf8)
        else {
            return nil
        }
        return normalizedProviderPath(relative)
    }

    func identifier(for path: String) -> NSFileProviderItemIdentifier {
        if path.isEmpty {
            return .rootContainer
        }
        let encoded = Data(path.utf8).base64EncodedString()
        return NSFileProviderItemIdentifier("\(pathPrefix)\(encoded)")
    }

    func children(of containerIdentifier: NSFileProviderItemIdentifier) throws -> [FileProviderItem] {
        if containerIdentifier == .trashContainer {
            debugLog("children parent=trash count=0")
            return []
        }
        guard let parent = path(for: containerIdentifier) else { return [] }
        let list = try requiredProviderList()
        let items = list.entries
            .filter { $0.parentPath == parent }
            .sorted { $0.path.localizedStandardCompare($1.path) == .orderedAscending }
            .map { item(for: $0, in: list) }
        debugLog("children parent=\(parent.isEmpty ? "/" : parent) count=\(items.count)")
        return items
    }

    func allItems() throws -> [FileProviderItem] {
        try allItemsAndAnchor().items
    }

    func allItemsAndAnchor() throws -> (items: [FileProviderItem], anchor: NSFileProviderSyncAnchor) {
        let list = try requiredProviderList()
        var items = [FileProviderItem]()
        if list.anchor != nil {
            items.append(.root(anchor: list.anchor))
            items.append(.trash(anchor: list.anchor))
        }
        items.append(contentsOf: list.entries.map { item(for: $0, in: list) })
        return (items, syncAnchor(for: list.changeAnchor))
    }

    func snapshotIdentifiers(from anchor: NSFileProviderSyncAnchor, current: NSFileProviderSyncAnchor) throws -> Set<String>? {
        if let snapshot = storedSnapshot(), Data(snapshot.anchor.utf8) == anchor.rawValue {
            return Set(snapshot.identifiers)
        }
        if anchor.rawValue == current.rawValue || anchor.rawValue == Data("bootstrap".utf8) { return nil }
        throw NSError(domain: NSFileProviderErrorDomain, code: NSFileProviderError.syncAnchorExpired.rawValue)
    }

    func storedSnapshotIdentifiers() -> Set<String> {
        guard let snapshot = storedSnapshot() else {
            return []
        }
        return Set(snapshot.identifiers)
    }

    func storedSnapshotAnchor() -> NSFileProviderSyncAnchor? {
        guard let snapshot = storedSnapshot() else {
            return nil
        }
        return syncAnchor(for: snapshot.anchor)
    }

    func currentProviderAnchor() -> NSFileProviderSyncAnchor {
        let list = providerList()
        guard list.anchor != nil else {
            return storedSnapshotAnchor() ?? bootstrapAnchor()
        }
        return syncAnchor(for: list.changeAnchor)
    }

    func bootstrapAnchor() -> NSFileProviderSyncAnchor {
        syncAnchor(for: "bootstrap")
    }

    private func storedSnapshot() -> ProviderSnapshot? {
        let url = snapshotURL()
        guard let data = try? Data(contentsOf: url),
              let snapshot = try? JSONDecoder().decode(ProviderSnapshot.self, from: data)
        else {
            return nil
        }
        guard snapshot.anchor != "unavailable" else {
            return nil
        }
        return snapshot
    }

    func hasStoredSnapshot() -> Bool {
        let url = snapshotURL()
        guard let data = try? Data(contentsOf: url) else { return false }
        return (try? JSONDecoder().decode(ProviderSnapshot.self, from: data)) != nil
    }

    func recordSnapshot(
        items: [FileProviderItem],
        anchor: NSFileProviderSyncAnchor
    ) {
        do {
            try FileManager.default.createDirectory(
                at: baseDirectory,
                withIntermediateDirectories: true
            )
            let anchorString = String(data: anchor.rawValue, encoding: .utf8) ?? "unavailable"
            guard anchorString != "unavailable" || !items.isEmpty else {
                try? FileManager.default.removeItem(at: snapshotURL())
                return
            }
            let snapshot = ProviderSnapshot(
                anchor: anchorString,
                identifiers: items
                    .map(\.itemIdentifier.rawValue)
                    .sorted()
            )
            let data = try JSONEncoder().encode(snapshot)
            try data.write(to: snapshotURL(), options: .atomic)
            debugLog("record snapshot anchor=\(anchorString) identifiers=\(snapshot.identifiers.count)")
        } catch {
            debugLog("snapshot write failed: \(error)")
        }
    }

    func createItem(
        template: NSFileProviderItem,
        contents: URL?,
        mayAlreadyExist: Bool
    ) throws -> FileProviderItem? {
        guard let parent = path(for: template.parentItemIdentifier) else {
            throw NSError.fileProviderErrorForNonExistentItem(withIdentifier: template.parentItemIdentifier)
        }
        let destination = try composedPath(parent: parent, name: template.filename)
        if mayAlreadyExist {
            let directory = (template.contentType ?? .data).conforms(to: .folder)
            var arguments = ["provider", "reimport", destination.path]
            if directory { arguments.append("--directory") }
            if let contents { arguments += ["--source", contents.path] }
            let data = try runIDrive(arguments: arguments, timeout: 120)
            let result = try JSONDecoder().decode(ReimportResult.self, from: data)
            switch result.outcome {
            case .match, .collision:
                guard let entry = result.entry else { throw providerError("Missing reimport item") }
                let existing = item(for: entry, in: providerList())
                if result.outcome == .collision { throw NSError.fileProviderErrorForCollision(with: existing) }
                return existing
            case .absent:
                debugLog("create mayAlreadyExist absent path=\(destination.path)")
                return nil
            case .created:
                invalidateProviderListCache()
                return optimisticItem(for: destination, template: template, contents: contents)
            }
        }
        let baseRootCid = mutationBaseRootCid()
        let mutationBaseRootCid = destination.rootCid ?? baseRootCid
        NSLog("Iris Drive FileProvider create path=\(destination.path) mayAlreadyExist=\(mayAlreadyExist)")
        invalidateProviderListCache()
        if (template.contentType ?? .data).conforms(to: .folder) {
            var arguments = ["provider", "mkdir", destination.path]
            appendBaseRootCid(mutationBaseRootCid, to: &arguments)
            _ = try runIDrive(arguments: arguments)
        } else if let contents {
            var arguments = ["provider", "write", destination.path, contents.path]
            appendBaseRootCid(mutationBaseRootCid, to: &arguments)
            _ = try runIDrive(arguments: arguments)
        } else {
            let empty = try emptyTemporaryFile()
            var arguments = ["provider", "write", destination.path, empty.path]
            appendBaseRootCid(mutationBaseRootCid, to: &arguments)
            _ = try runIDrive(arguments: arguments)
        }
        let item = optimisticItem(for: destination, template: template, contents: contents)
        invalidateProviderListCache()
        NSLog("Iris Drive FileProvider created path=\(destination.path) optimistic=true")
        return item
    }

    func modifyItem(
        _ item: NSFileProviderItem,
        changedFields: NSFileProviderItemFields,
        contents: URL?
    ) throws -> FileProviderItem? {
        guard let original = path(for: item.itemIdentifier), !original.isEmpty else {
            throw NSError.fileProviderErrorForNonExistentItem(withIdentifier: item.itemIdentifier)
        }
        let list = providerList()
        let baseRootCid = list.anchor
        guard let originalEntry = list.entries.first(where: { $0.path == original }) else {
            throw NSError.fileProviderErrorForNonExistentItem(withIdentifier: item.itemIdentifier)
        }
        NSLog("Iris Drive FileProvider modify path=\(original)")
        if changedFields.contains(.parentItemIdentifier),
           item.parentItemIdentifier == .trashContainer {
            try deleteItem(identifier: item.itemIdentifier)
            NSLog("Iris Drive FileProvider moved to trash path=\(original)")
            return nil
        }

        let parent: String
        if changedFields.contains(.parentItemIdentifier) {
            guard let resolvedParent = path(for: item.parentItemIdentifier) else {
                throw NSError.fileProviderErrorForNonExistentItem(
                    withIdentifier: item.parentItemIdentifier
                )
            }
            parent = resolvedParent
        } else {
            parent = originalEntry.parentPath
        }
        let name = changedFields.contains(.filename) ? item.filename : originalEntry.displayName
        let destination = try resolvedPath(
            parent: parent,
            name: name,
            excluding: original,
            baseRootCid: baseRootCid
        )
        let mutationBaseRootCid = destination.rootCid ?? baseRootCid
        invalidateProviderListCache()
        if destination.path != original {
            var arguments = ["provider", "rename", original, destination.path]
            appendBaseRootCid(mutationBaseRootCid, to: &arguments)
            _ = try runIDrive(arguments: arguments)
        }
        if let contents, !(item.contentType ?? .data).conforms(to: .folder) {
            var arguments = ["provider", "write", destination.path, contents.path]
            appendBaseRootCid(mutationBaseRootCid, to: &arguments)
            _ = try runIDrive(arguments: arguments)
        }
        let updated = optimisticItem(for: destination, template: item, contents: contents)
        invalidateProviderListCache()
        NSLog("Iris Drive FileProvider modified path=\(destination.path) optimistic=true")
        return updated
    }

    func deleteItem(identifier: NSFileProviderItemIdentifier) throws {
        guard let path = path(for: identifier), !path.isEmpty else {
            throw NSError.fileProviderErrorForNonExistentItem(withIdentifier: identifier)
        }
        NSLog("Iris Drive FileProvider delete path=\(path)")
        let baseRootCid = mutationBaseRootCid()
        invalidateProviderListCache()
        var arguments = ["provider", "delete", path]
        appendBaseRootCid(baseRootCid, to: &arguments)
        _ = try runIDrive(arguments: arguments)
        invalidateProviderListCache()
    }

    func contentsURL(for identifier: NSFileProviderItemIdentifier) throws -> URL {
        guard let path = path(for: identifier), !path.isEmpty else {
            throw NSError.fileProviderErrorForNonExistentItem(withIdentifier: identifier)
        }
        let list = providerList()
        if let entry = list.entries.first(where: { $0.path == path && $0.kind != "directory" }) {
            if let cached = try existingCachedContentsURL(for: entry, anchor: list.anchor) {
                debugLog("fetch contents cache hit path=\(path)")
                return cached
            }
            do {
                let cached = try cachedContentsURL(for: entry, anchor: list.anchor)
                debugLog("fetch contents private cache path=\(path)")
                return cached
            } catch {
                debugLog("fetch contents private cache failed path=\(path) error=\(error)")
            }
        }

        let directory = try temporaryDirectory()
        let output = directory
            .appendingPathComponent(UUID().uuidString, isDirectory: false)
            .appendingPathExtension((path as NSString).pathExtension)
        NSLog("Iris Drive FileProvider fetch contents path=\(path)")
        _ = try runIDrive(arguments: ["provider", "read", path, output.path])
        return output
    }

    func thumbnailData(
        for identifier: NSFileProviderItemIdentifier,
        requestedSize size: CGSize
    ) throws -> Data? {
        guard let item = try item(for: identifier) else {
            throw NSError.fileProviderErrorForNonExistentItem(withIdentifier: identifier)
        }
        guard item.contentType.conforms(to: .image) else {
            debugLog("thumbnail unsupported type identifier=\(identifier.rawValue)")
            return nil
        }

        let url = try contentsURL(for: identifier)
        let maxPixelSize = thumbnailMaxPixelSize(for: size)
        guard let source = CGImageSourceCreateWithURL(
            url as CFURL,
            [kCGImageSourceShouldCache: false] as CFDictionary
        ) else {
            debugLog("thumbnail source unavailable identifier=\(identifier.rawValue)")
            return nil
        }

        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageIfAbsent: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true,
            kCGImageSourceThumbnailMaxPixelSize: maxPixelSize,
        ]
        guard let image = CGImageSourceCreateThumbnailAtIndex(
            source,
            0,
            options as CFDictionary
        ) else {
            debugLog("thumbnail image unavailable identifier=\(identifier.rawValue)")
            return nil
        }

        let data = NSMutableData()
        guard let destination = CGImageDestinationCreateWithData(
            data,
            UTType.png.identifier as CFString,
            1,
            nil
        ) else {
            throw providerError("thumbnail destination unavailable")
        }
        CGImageDestinationAddImage(destination, image, nil)
        guard CGImageDestinationFinalize(destination) else {
            throw providerError("thumbnail encode failed")
        }
        debugLog("thumbnail generated identifier=\(identifier.rawValue) bytes=\(data.length)")
        return data as Data
    }

    private func item(for entry: ProviderEntry, in list: ProviderList) -> FileProviderItem {
        let isDirectory = entry.kind == "directory"
        let contentType: UTType = isDirectory
            ? UTType.folder
            : UTType(filenameExtension: (entry.displayName as NSString).pathExtension) ?? .data
        return FileProviderItem(
            itemIdentifier: identifier(for: entry.path),
            parentItemIdentifier: identifier(for: entry.parentPath),
            filename: entry.displayName,
            contentType: contentType,
            itemSize: isDirectory ? nil : NSNumber(value: entry.size),
            created: displayDate(from: entry.modifiedAt),
            modified: displayDate(from: entry.modifiedAt),
            versionIdentifier: providerItemVersionIdentifier(for: entry),
            canShare: isDirectory && list.shareActionPaths?.contains(entry.path) == true
        )
    }

    private func providerItemVersionIdentifier(for entry: ProviderEntry) -> String {
        let version = (entry.version ?? "").trimmingCharacters(in: .whitespacesAndNewlines); if let primary = version.split(separator: ":").first, !primary.isEmpty { return "\(providerItemVersionPrefix):entry:\(entry.kind):\(primary)" }
        return "\(providerItemVersionPrefix):fallback:\(entry.kind):\(entry.size):\(entry.modifiedAt ?? 0):\(entry.path.suffix(40))"
    }

    private func displayDate(from unixSeconds: Int64?) -> Date? {
        guard let unixSeconds, unixSeconds >= minDisplayUnixSeconds else { return nil }
        return Date(timeIntervalSince1970: TimeInterval(unixSeconds))
    }

    private func optimisticItem(
        for resolved: ProviderResolvedPath,
        template: NSFileProviderItem,
        contents: URL?
    ) -> FileProviderItem {
        let isDirectory = (template.contentType ?? .data).conforms(to: .folder)
        let size = isDirectory ? nil : NSNumber(value: fileSize(at: contents))
        let contentType = isDirectory
            ? UTType.folder
            : UTType(filenameExtension: (resolved.displayName as NSString).pathExtension) ?? .data
        return FileProviderItem(
            itemIdentifier: identifier(for: resolved.path),
            parentItemIdentifier: identifier(for: resolved.parentPath),
            filename: resolved.displayName,
            contentType: contentType,
            itemSize: size,
            created: Date(),
            modified: Date(),
            versionIdentifier: "\(providerItemVersionPrefix):optimistic:\(resolved.path):\(size?.stringValue ?? "dir")"
        )
    }

    private func requiredProviderList() throws -> ProviderList {
        let list = providerList()
        guard list.anchor != nil else { throw providerError("Drive contents are unavailable") }
        return list
    }

    private func providerList() -> ProviderList {
        if let cached = cachedProviderList() {
            debugLog("provider list cached anchor=\(cached.anchor ?? "nil") entries=\(cached.entries.count)")
            return cached
        }
        var lastError: Error?
        for (attempt, delay) in ([0.0] + providerListRetryDelays).enumerated() {
            if delay > 0 {
                Thread.sleep(forTimeInterval: delay)
            }
            do {
                let data = try runIDrive(arguments: ["provider", "list"])
                let list = try JSONDecoder().decode(ProviderList.self, from: data)
                storeProviderListCache(list)
                debugLog("provider list ok anchor=\(list.anchor ?? "nil") entries=\(list.entries.count)")
                return list
            } catch {
                lastError = error
                debugLog("provider list attempt \(attempt + 1) failed: \(error)")
            }
        }
        if let lastError {
            debugLog("provider list failed after retries: \(lastError)")
        }
        return ProviderList(anchor: nil, entries: [])
    }

    private func cachedProviderList() -> ProviderList? {
        let refreshKey = currentProviderRefreshKey()
        providerListCacheLock.lock()
        defer { providerListCacheLock.unlock() }
        guard let cached = providerListCache else {
            return nil
        }
        if let refreshKey, refreshKey == cached.refreshKey {
            return cached.list
        }
        guard Date().timeIntervalSince(cached.loadedAt) <= providerListCacheTTL else {
            return nil
        }
        return cached.list
    }

    private func mutationBaseRootCid() -> String? {
        if let anchor = cachedProviderList()?.anchor,
           providerRootCidLooksUsable(anchor) {
            return anchor
        }
        if let anchor = storedSnapshot()?.anchor.split(separator: "#").first.map(String.init),
           providerRootCidLooksUsable(anchor) {
            return anchor
        }
        return nil
    }

    private func providerRootCidLooksUsable(_ value: String) -> Bool {
        value.contains(":") && value != "bootstrap" && value != "unavailable"
    }

    private func appendBaseRootCid(_ rootCid: String?, to arguments: inout [String]) {
        guard let rootCid, !rootCid.isEmpty else { return }
        arguments.append("--base-root-cid")
        arguments.append(rootCid)
    }

    private func storeProviderListCache(_ list: ProviderList) {
        providerListCacheLock.lock()
        providerListCache = (Date(), currentProviderRefreshKey(), list)
        providerListCacheLock.unlock()
    }

    private func invalidateProviderListCache() {
        providerListCacheLock.lock()
        providerListCache = nil
        providerListCacheLock.unlock()
    }

    private func existingCachedContentsURL(for entry: ProviderEntry, anchor: String?) throws -> URL? {
        let url = contentCacheURL(for: entry, anchor: anchor)
        guard contentCacheFileMatches(url, entry: entry) else {
            return nil
        }
        return url
    }

    private func cachedContentsURL(for entry: ProviderEntry, anchor: String?) throws -> URL {
        contentCacheLock.lock()
        defer { contentCacheLock.unlock() }

        if let cached = try existingCachedContentsURL(for: entry, anchor: anchor) {
            return cached
        }

        let root = contentCacheRootURL(for: anchor)
        try FileManager.default.createDirectory(
            at: root,
            withIntermediateDirectories: true
        )
        _ = try runIDrive(arguments: ["provider", "hydrate-cache", root.path], timeout: 60)
        pruneContentCacheDirectories(keeping: root)

        let url = contentCacheURL(for: entry, anchor: anchor)
        guard contentCacheFileMatches(url, entry: entry) else {
            throw providerError("private cache missing \(entry.path)")
        }
        return url
    }

    private func contentCacheRootURL(for anchor: String?) -> URL {
        baseDirectory
            .appendingPathComponent(contentCacheDirectoryName, isDirectory: true)
            .appendingPathComponent(contentCacheKey(for: anchor), isDirectory: true)
    }

    private func contentCacheURL(for entry: ProviderEntry, anchor: String?) -> URL {
        var url = contentCacheRootURL(for: anchor)
        for component in entry.path.split(separator: "/") {
            url.appendPathComponent(String(component), isDirectory: false)
        }
        return url
    }

    private func contentCacheKey(for anchor: String?) -> String {
        let value = anchor ?? "unavailable"
        let encoded = Data(value.utf8)
            .base64EncodedString()
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "=", with: "")
        return encoded.isEmpty ? "empty" : encoded
    }

    private func contentCacheFileMatches(_ url: URL, entry: ProviderEntry) -> Bool {
        guard FileManager.default.isReadableFile(atPath: url.path),
              let values = try? url.resourceValues(forKeys: [.fileSizeKey, .isRegularFileKey]),
              values.isRegularFile == true,
              let size = values.fileSize
        else {
            return false
        }
        return UInt64(size) == entry.size
    }

    private func pruneContentCacheDirectories(keeping keepURL: URL) {
        let root = baseDirectory.appendingPathComponent(contentCacheDirectoryName, isDirectory: true)
        guard let entries = try? FileManager.default.contentsOfDirectory(
            at: root,
            includingPropertiesForKeys: nil
        ) else {
            return
        }
        let keepPath = keepURL.standardizedFileURL.path
        for url in entries where url.standardizedFileURL.path != keepPath {
            try? FileManager.default.removeItem(at: url)
        }
    }

    private func fileSize(at url: URL?) -> Int {
        guard let url,
              let values = try? url.resourceValues(forKeys: [.fileSizeKey]),
              let size = values.fileSize
        else {
            return 0
        }
        return size
    }

    private func thumbnailMaxPixelSize(for size: CGSize) -> Int {
        let requested = max(size.width, size.height)
        guard requested.isFinite, requested > 0 else {
            return 512
        }
        return min(2_048, max(64, Int(ceil(requested))))
    }

    private func syncAnchor(for anchor: String?) -> NSFileProviderSyncAnchor {
        NSFileProviderSyncAnchor(rawValue: Data((anchor ?? "unavailable").utf8))
    }

    private func snapshotURL() -> URL {
        baseDirectory.appendingPathComponent(snapshotFileName, isDirectory: false)
    }

    private func currentProviderRefreshKey() -> String? {
        let statusURL = configDirectory.appendingPathComponent(
            "daemon-status.json",
            isDirectory: false
        )
        guard let data = try? Data(contentsOf: statusURL),
              let status = try? JSONDecoder().decode(DaemonStatus.self, from: data),
              daemonStatusIsFresh(status),
              let key = status.summary?.providerRefreshKey?.trimmingCharacters(in: .whitespacesAndNewlines),
              !key.isEmpty
        else {
            return nil
        }
        // Sharing is kept in the config: it changes what Finder offers, not the tree.
        let config = configDirectory.appendingPathComponent("config.toml", isDirectory: false)
        let changed = try? config.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate
        return "\(key)@\(changed?.timeIntervalSince1970 ?? 0)"
    }

    private func daemonStatusIsFresh(_ status: DaemonStatus) -> Bool {
        guard let updatedAt = status.updatedAt else {
            return false
        }
        let now = Int64(Date().timeIntervalSince1970)
        return now >= updatedAt && now - updatedAt <= 15
    }

    private func runIDrive(arguments: [String], timeout: TimeInterval = 15) throws -> Data {
        guard profile.isDefault || runtime != nil else {
            throw providerError("FileProvider runtime is missing or invalid for this profile")
        }
        guard let executable = idriveExecutable, !executable.isEmpty else {
            throw providerError("bundled idrive helper unavailable")
        }

        debugLog(
            "run idrive executable=\(executable) config=\(configDirectory.path) args=\(arguments.joined(separator: " "))"
        )
        let process = Process()
        process.executableURL = URL(fileURLWithPath: executable)
        process.arguments = ["--config-dir", configDirectory.path] + arguments
        var environment = ProcessInfo.processInfo.environment
        environment["IRIS_DRIVE_CONFIG_DIR"] = configDirectory.path
        process.environment = environment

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
            process.terminate()
            Thread.sleep(forTimeInterval: 0.2)
            if process.isRunning {
                kill(process.processIdentifier, SIGKILL)
            }
            outputGroup.wait()
            debugLog("idrive timed out args=\(arguments.joined(separator: " "))")
            throw providerError("idrive command timed out")
        }

        process.waitUntilExit()
        outputGroup.wait()

        if process.terminationStatus != 0 {
            let message = String(data: errorOutput, encoding: .utf8) ?? "idrive provider failed"
            debugLog(
                "idrive failed status=\(process.terminationStatus) stderr=\(message.trimmingCharacters(in: .whitespacesAndNewlines))"
            )
            throw providerError(message.trimmingCharacters(in: .whitespacesAndNewlines))
        }
        debugLog("idrive ok bytes=\(output.count)")
        return output
    }

    private func emptyTemporaryFile() throws -> URL {
        let url = try temporaryDirectory()
            .appendingPathComponent(UUID().uuidString, isDirectory: false)
        FileManager.default.createFile(atPath: url.path, contents: Data())
        return url
    }

    private func temporaryDirectory() throws -> URL {
        let directory = baseDirectory.appendingPathComponent(tempDirectoryName, isDirectory: true)
        try FileManager.default.createDirectory(
            at: directory,
            withIntermediateDirectories: true
        )
        return directory
    }

    private func resolvedPath(
        parent: String,
        name: String,
        excluding: String = "",
        baseRootCid: String? = nil
    ) throws -> ProviderResolvedPath {
        var arguments = ["provider", "resolve-path", parent, name]
        if !excluding.isEmpty {
            arguments.append(excluding)
        }
        appendBaseRootCid(baseRootCid, to: &arguments)
        let data = try runIDrive(arguments: arguments)
        let resolved = try JSONDecoder().decode(ProviderResolvedPath.self, from: data)
        if let error = resolved.error, !error.isEmpty {
            throw providerError(error)
        }
        guard !resolved.path.isEmpty else {
            throw providerError("provider path resolver returned no path")
        }
        return resolved
    }

    private func composedPath(
        parent: String,
        name: String
    ) throws -> ProviderResolvedPath {
        let data = try runIDrive(arguments: ["provider", "compose-path", parent, name])
        let resolved = try JSONDecoder().decode(ProviderResolvedPath.self, from: data)
        if let error = resolved.error, !error.isEmpty {
            throw providerError(error)
        }
        guard !resolved.path.isEmpty else {
            throw providerError("provider path composer returned no path")
        }
        return resolved
    }

    private func normalizedProviderPath(_ path: String) -> String? {
        providerPathCacheLock.lock()
        if let cached = providerPathCache[path] {
            providerPathCacheLock.unlock()
            return cached
        }
        providerPathCacheLock.unlock()

        guard let data = try? runIDrive(arguments: ["provider", "normalize-path", path]),
              let resolved = try? JSONDecoder().decode(ProviderResolvedPath.self, from: data),
              resolved.error?.isEmpty != false,
              !resolved.path.isEmpty
        else {
            return nil
        }

        providerPathCacheLock.lock()
        providerPathCache[path] = resolved.path
        providerPathCacheLock.unlock()
        return resolved.path
    }

    private func appGroupApplicationSupportDirectory() -> URL { baseDirectory }

    private func providerError(_ message: String) -> NSError {
        NSError(
            domain: NSFileProviderErrorDomain,
            code: NSFileProviderError.serverUnreachable.rawValue,
            userInfo: [NSLocalizedDescriptionKey: message]
        )
    }

}
