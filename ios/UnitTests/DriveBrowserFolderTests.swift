import XCTest
@testable import IrisDriveIOS

final class DriveBrowserFolderTests: XCTestCase {
    func testImportUsesSelectedFolderAndSurvivesReopening() throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let profileDir = directory.appendingPathComponent("profile").path
        let core = IrisDriveNativeCore(dataDir: profileDir, appVersion: "test")
        let json = core.dispatchJson(#"{"type":"create_profile","app_key_label":"Files test"}"#)
        let state = try JSONDecoder().decode(NativeAppState.self, from: Data(json.utf8))
        let profile = try XCTUnwrap(state.ui.profile?.profileId)
        _ = core.dispatchJson(#"{"type":"replace_relays","urls":[]}"#)
        _ = core.dispatchJson(#"{"type":"replace_blossom_servers","urls":[]}"#)

        let root = DriveBrowserFolder(directory: profileDir, profile: profile, path: "")
        let folder = DriveBrowserFolder(directory: profileDir, profile: profile,
                                       path: try root.add(name: "Trip", source: nil))
        XCTAssertTrue(try folder.list().entries.isEmpty)
        let source = directory.appendingPathComponent("Notes.txt")
        try Data("the original bytes".utf8).write(to: source)
        let added = try folder.add(name: source.lastPathComponent, source: source)
        XCTAssertEqual(added, "Trip/Notes.txt")
        XCTAssertFalse(try root.list().entries.contains { $0.path == added })
        let rows = try folder.list().entries
        XCTAssertEqual(rows.map(\.path), [added])
        XCTAssertEqual(rows.first?.size, 18)
        let output = directory.appendingPathComponent("download.txt")
        _ = IrisDriveNativeProvider.read(dataDir: profileDir, path: added, outputPath: output.path)
        XCTAssertEqual(try Data(contentsOf: output), try Data(contentsOf: source))

        let staleFolder = DriveBrowserFolder(directory: profileDir, profile: "different profile", path: folder.path)
        XCTAssertThrowsError(try staleFolder.add(name: "Other.txt", source: source))
        XCTAssertEqual(try folder.list().entries.count, 1)
    }
}
