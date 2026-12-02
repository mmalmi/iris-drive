import AVFoundation
import PDFKit
import UniformTypeIdentifiers

enum DriveProviderThumbnail {
    static func supports(_ type: UTType, bytes: UInt64?) -> Bool {
        if type.conforms(to: .image) { return true }
        // Avoid downloading a whole large document or movie for its thumbnail.
        guard let bytes, bytes > 0, bytes <= 32 * 1024 * 1024 else { return false }
        return type.conforms(to: .pdf) || type.conforms(to: .movie) || type.conforms(to: .video)
    }

    /// The provider owns this materialized temporary file for the duration of the request.
    static func documentOrMovie(at url: URL, type: UTType, pixels: Int) async throws -> CGImage? {
        let edge = min(2048, max(1, pixels))
        let bounds = CGSize(width: edge, height: edge)
        if type.conforms(to: .pdf) {
            let document = PDFDocument(url: url)
            return document?.page(at: 0)?.thumbnail(of: bounds, for: .cropBox).cgImage
        }
        let frames = AVAssetImageGenerator(asset: AVURLAsset(url: url))
        frames.appliesPreferredTrackTransform = true
        frames.maximumSize = bounds
        return try await withTaskCancellationHandler {
            try await frames.image(at: .zero).image
        } onCancel: { frames.cancelAllCGImageGeneration() }
    }
}
