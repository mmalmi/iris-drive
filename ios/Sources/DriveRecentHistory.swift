import CryptoKit
import Foundation
import Combine

/// Store a small device-local access history. Content keys and thumbnails never go into the history.
@MainActor
final class DriveRecentHistory: ObservableObject {
    @Published private(set) var paths: [String]
    private let file: URL

    init(directory: String, profile: String) {
        let scope = SHA256.hash(data: Data((directory + "\u{0}" + profile).utf8))
            .map { String(format: "%02x", $0) }.joined()
        file = URL.cachesDirectory.appendingPathComponent("drive-recent-" + scope + ".json")
        let stored = (try? Data(contentsOf: file)).flatMap { try? JSONDecoder().decode([String].self, from: $0) }
        paths = Array((stored ?? []).prefix(40))
    }

    func opened(_ path: String) {
        guard !path.isEmpty, paths.first != path else { return }
        paths = [path] + paths.filter { $0 != path }.prefix(39)
        if let data = try? JSONEncoder().encode(paths) {
            try? data.write(to: file, options: [.atomic, .completeFileProtection])
        }
    }

    func clear() {
        paths.removeAll()
        try? FileManager.default.removeItem(at: file)
    }
}

extension DriveBrowserFolder {
    /// Resolve history against the current profile's visible folders, once per parent.
    /// A vanished item drops out; an unavailable folder can be retried.
    func recentEntries(_ paths: [String]) throws -> [DriveBrowserListing.Entry] {
        let byParent = Dictionary(grouping: paths) { ($0 as NSString).deletingLastPathComponent }
        var entries: [String: DriveBrowserListing.Entry] = [:]
        for (parent, wanted) in byParent {
            try Task.checkCancellation()
            let folder = DriveBrowserFolder(directory: directory, profile: profile, path: parent)
            let names = Set(wanted)
            do {
                for entry in try folder.list().entries where names.contains(entry.path) { entries[entry.path] = entry }
            } catch let failure as DriveBrowserError where failure.error == "This folder is no longer available" {
                continue
            }
        }
        return paths.compactMap { entries[$0] }
    }
}
