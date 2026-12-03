import FileProvider
import Foundation

@_silgen_name("iris_drive_browser_list_json")
private func irisDriveBrowserList(
    _ directory: UnsafePointer<CChar>, _ profile: UnsafePointer<CChar>, _ parent: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_browser_add_json")
private func irisDriveBrowserAdd(
    _ directory: UnsafePointer<CChar>, _ profile: UnsafePointer<CChar>, _ parent: UnsafePointer<CChar>,
    _ name: UnsafePointer<CChar>, _ source: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

struct DriveBrowserFolder: Hashable {
    let directory: String
    let profile: String
    let path: String

    var title: String { path.isEmpty ? "My Drive" : (path as NSString).lastPathComponent }

    func list() throws -> DriveBrowserListing {
        try decode(irisDriveBrowserList(directory, profile, path))
    }

    /// The file importer grants access to a URL owned by another provider. Coordinate
    /// its read so the provider can materialize it and keep the grant until Rust returns.
    func add(name: String, source: URL?) throws -> String {
        guard let source else {
            return try add(name: name, sourcePath: "")
        }
        let scoped = source.startAccessingSecurityScopedResource()
        defer { if scoped { source.stopAccessingSecurityScopedResource() } }
        var result: Result<String, Error>?
        var error: NSError?
        NSFileCoordinator().coordinate(readingItemAt: source, options: [], error: &error) { url in
            result = Result { try add(name: name, sourcePath: url.path) }
        }
        if let result { return try result.get() }
        throw error ?? CocoaError(.fileReadUnknown) as NSError
    }

    private func add(name: String, sourcePath: String) throws -> String {
        struct Added: Decodable { let path: String }
        let added: Added = try decode(irisDriveBrowserAdd(directory, profile, path, name, sourcePath))
        return added.path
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

struct DriveBrowserError: Decodable, LocalizedError {
    let error: String
    var errorDescription: String? { error }
}

struct DriveBrowserListing: Decodable {
    let entries: [Entry]
    let writable: Bool
    let folderAccess: String
    let folderAccessLabel: String
    let canShare: Bool

    init(
        entries: [Entry],
        writable: Bool,
        folderAccess: String = "private",
        folderAccessLabel: String = "Private",
        canShare: Bool = false
    ) {
        self.entries = entries
        self.writable = writable
        self.folderAccess = folderAccess
        self.folderAccessLabel = folderAccessLabel
        self.canShare = canShare
    }

    enum CodingKeys: String, CodingKey {
        case entries, writable
        case folderAccess = "folder_access"
        case folderAccessLabel = "folder_access_label"
        case canShare = "can_share"
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        entries = try container.decode([Entry].self, forKey: .entries)
        writable = try container.decode(Bool.self, forKey: .writable)
        folderAccess = try container.decodeIfPresent(String.self, forKey: .folderAccess) ?? "private"
        folderAccessLabel = try container.decodeIfPresent(String.self, forKey: .folderAccessLabel) ?? "Private"
        canShare = try container.decodeIfPresent(Bool.self, forKey: .canShare) ?? false
    }

    struct Entry: Decodable, Identifiable {
        let path: String
        let displayName: String
        let kind: String
        let size: UInt64
        let version: String
        let access: String
        let accessLabel: String
        let canShare: Bool

        var fileKind: DriveFileKind { DriveFileKind(name: displayName, isDirectory: isDirectory) }

        var id: String { path }
        var isDirectory: Bool { kind == "directory" }

        var accessSymbol: String? {
            switch access {
            case "public": "globe"
            case "link": "link"
            case "people": "person.2.fill"
            default: nil
            }
        }

        enum CodingKeys: String, CodingKey {
            case path, kind, size, version, access
            case displayName = "display_name"
            case accessLabel = "access_label"
            case canShare = "can_share"
        }

        init(from decoder: Decoder) throws {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            path = try container.decode(String.self, forKey: .path)
            displayName = try container.decode(String.self, forKey: .displayName)
            kind = try container.decode(String.self, forKey: .kind)
            size = try container.decode(UInt64.self, forKey: .size)
            version = try container.decode(String.self, forKey: .version)
            access = try container.decodeIfPresent(String.self, forKey: .access) ?? "private"
            accessLabel = try container.decodeIfPresent(String.self, forKey: .accessLabel) ?? "Private"
            canShare = try container.decodeIfPresent(Bool.self, forKey: .canShare) ?? true
        }
    }
}

extension IrisDriveMobileModel {
    func visibleFileURL(for path: String) async throws -> URL {
        guard isSetupComplete, let manager = NSFileProviderManager(for: irisDriveFileProviderDomain()) else {
            throw NSError(domain: NSFileProviderErrorDomain, code: NSFileProviderError.serverUnreachable.rawValue)
        }
        return try await withCheckedThrowingContinuation { continuation in
            manager.getUserVisibleURL(for: fileProviderIdentifier(for: path)) { url, error in
                if let url { continuation.resume(returning: url) }
                else { continuation.resume(throwing: error ?? CocoaError(.fileNoSuchFile)) }
            }
        }
    }
}
