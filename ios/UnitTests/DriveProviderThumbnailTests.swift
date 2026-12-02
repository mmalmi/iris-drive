import UIKit
import UniformTypeIdentifiers
import XCTest

final class DriveProviderThumbnailTests: XCTestCase {
    func testProviderAcceptsPhotosDocumentsAndSmallMovies() {
        XCTAssertTrue(DriveProviderThumbnail.supports(.png, bytes: 128))
        XCTAssertTrue(DriveProviderThumbnail.supports(.pdf, bytes: 96))
        XCTAssertTrue(DriveProviderThumbnail.supports(.quickTimeMovie, bytes: 4096))
        XCTAssertFalse(DriveProviderThumbnail.supports(.mpeg4Movie, bytes: 33 * 1024 * 1024))
        XCTAssertFalse(DriveProviderThumbnail.supports(.plainText, bytes: 96))
    }

    func testPDFProviderRendersThePage() async throws {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString + ".pdf")
        defer { try? FileManager.default.removeItem(at: url) }
        let page = CGRect(x: 0, y: 0, width: 160, height: 100)
        try UIGraphicsPDFRenderer(bounds: page).writePDF(to: url) { context in
            context.beginPage()
            context.cgContext.setFillColor(UIColor.systemGreen.cgColor)
            context.cgContext.fill(page)
        }
        let image = try await DriveProviderThumbnail.documentOrMovie(at: url, type: .pdf, pixels: 120)
        XCTAssertNotNil(image)
    }
}
