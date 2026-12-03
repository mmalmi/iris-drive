import XCTest
import UIKit
@testable import IrisDriveIOS

final class DriveBrowserFolderTests: XCTestCase {
    func testFileKindsAndThumbnailEligibility() {
        let cases: [(String, DriveFileKind)] = [
            ("Photos.JPG", .image), ("Film.mov", .video), ("Contract.pdf", .pdf),
            ("Budget.xlsx", .spreadsheet), ("Deck.pptx", .presentation),
            ("Recording.m4a", .audio), ("Files.zip", .archive), ("Readme.txt", .text),
            ("No extension", .file),
        ]
        for (name, kind) in cases {
            XCTAssertEqual(DriveFileKind(name: name, isDirectory: false), kind, name)
            XCTAssertNotNil(UIImage(systemName: kind.symbol), name)
            XCTAssertEqual(kind.previewsContent, [.image, .video, .pdf].contains(kind), name)
        }
        XCTAssertEqual(DriveFileKind(name: "Pictures.jpg", isDirectory: true), .folder)
    }

    @MainActor
    func testImageHasRealThumbnail() async throws {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString + ".png")
        defer { try? FileManager.default.removeItem(at: url) }
        let bytes = UIGraphicsImageRenderer(size: CGSize(width: 320, height: 160)).pngData { drawing in
            UIColor.systemOrange.setFill()
            drawing.fill(CGRect(x: 0, y: 0, width: 320, height: 160))
        }
        try bytes.write(to: url)
        let representation = await DriveThumbnails.thumbnail(at: url, scale: 2)
        let thumbnail = try XCTUnwrap(representation)
        XCTAssertEqual(thumbnail.type, .thumbnail)
        XCTAssertGreaterThan(thumbnail.cgImage.width, thumbnail.cgImage.height)
    }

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
        XCTAssertEqual(try root.recentEntries([added, "Gone", folder.path, "Gone/old.txt"]).map(\.path),
                       [added, folder.path])
        let output = directory.appendingPathComponent("download.txt")
        _ = IrisDriveNativeProvider.read(dataDir: profileDir, path: added, outputPath: output.path)
        XCTAssertEqual(try Data(contentsOf: output), try Data(contentsOf: source))

        let staleFolder = DriveBrowserFolder(directory: profileDir, profile: "different profile", path: folder.path)
        XCTAssertThrowsError(try staleFolder.add(name: "Other.txt", source: source))
        XCTAssertEqual(try folder.list().entries.count, 1)

        // Share folder & file directly from mobile browser + open read-only copy natively
        let shareService = DriveShareService(directory: profileDir, profile: profile)
        let folderInfo = try shareService.info(path: folder.path)
        XCTAssertTrue(folderInfo.isDir)
        XCTAssertTrue(folderInfo.canSharePeople)
        XCTAssertEqual(folderInfo.linkAccess, "off")

        let (joinUrl, afterJoin) = try shareService.createJoinLink(path: folder.path, role: "editor")
        XCTAssertTrue(joinUrl.hasPrefix("https://drive.iris.to/#/share-join/"))
        XCTAssertEqual(afterJoin.access, "people")
        XCTAssertEqual(try root.list().entries.first?.access, "people")

        let afterLink = try shareService.setLinkAccess(path: folder.path, access: "link")
        XCTAssertEqual(afterLink.linkAccess, "link")
        XCTAssertTrue((afterLink.linkUrl ?? "").contains("?k="))

        let fileInfo = try shareService.info(path: added)
        XCTAssertFalse(fileInfo.isDir)
        XCTAssertFalse(fileInfo.canSharePeople)
        XCTAssertEqual(fileInfo.effectiveLinkAccess, "link")

        let copyUrl = try shareService.publishCopyLink(path: folder.path)
        let remoteService = RemoteLinkService(directory: profileDir, profile: profile)
        let remoteView = try remoteService.inspect(link: copyUrl, subpath: "")
        XCTAssertTrue(remoteView.isDirectory)
        XCTAssertEqual(remoteView.webUrl, copyUrl)
        XCTAssertEqual(remoteView.entries.map(\.name), ["Notes.txt"])

        let saved = try remoteService.save(link: copyUrl, subpath: "")
        XCTAssertEqual(saved.kind, "directory")
        XCTAssertEqual(saved.path, "Trip (2)")
    }
}
