import QuickLookThumbnailing
import SwiftUI
import UniformTypeIdentifiers

enum DriveFileKind {
    case folder, image, video, audio, pdf, spreadsheet, presentation, archive, text, file

    init(name: String, isDirectory: Bool) {
        if isDirectory { self = .folder; return }
        let ext = (name as NSString).pathExtension.lowercased()
        guard let type = UTType(filenameExtension: ext) else { self = .file; return }
        if type.conforms(to: .image) { self = .image }
        else if type.conforms(to: .movie) || type.conforms(to: .video) { self = .video }
        else if type.conforms(to: .audio) { self = .audio }
        else if type.conforms(to: .pdf) { self = .pdf }
        else if type.conforms(to: .spreadsheet) || ["xlsx", "xls", "ods", "csv", "numbers"].contains(ext) { self = .spreadsheet }
        else if type.conforms(to: .presentation) || ["pptx", "ppt", "odp", "key"].contains(ext) { self = .presentation }
        else if type.conforms(to: .archive) { self = .archive }
        else if type.conforms(to: .text) || ["doc", "docx", "odt", "pages", "md"].contains(ext) { self = .text }
        else { self = .file }
    }

    var symbol: String {
        switch self {
        case .folder: "folder.fill"
        case .image: "photo.fill"
        case .video: "film.fill"
        case .audio: "waveform"
        case .pdf: "doc.richtext.fill"
        case .spreadsheet: "tablecells.fill"
        case .presentation: "rectangle.on.rectangle.angled"
        case .archive: "doc.zipper"
        case .text: "doc.text.fill"
        case .file: "doc.fill"
        }
    }

    var tint: Color {
        switch self {
        case .folder, .file: .secondary
        case .image: .teal
        case .video, .audio: .purple
        case .pdf: .red
        case .spreadsheet: .green
        case .presentation: .orange
        case .archive: .brown
        case .text: .blue
        }
    }

    var previewsContent: Bool { self == .image || self == .video || self == .pdf }
}

@MainActor
final class DriveThumbnails: ObservableObject {
    private let images = NSCache<NSString, UIImage>()

    init() { images.totalCostLimit = 12 * 1024 * 1024 }

    func image(for entry: DriveBrowserListing.Entry, profile: String, model: IrisDriveMobileModel, scale: CGFloat) async -> UIImage? {
        // Scrolling into view must not materialize an arbitrarily large remote original.
        guard entry.fileKind.previewsContent, entry.size > 0, entry.size <= 32 * 1024 * 1024,
              model.isSetupComplete, model.localProfileId == profile else { return nil }
        let key = "\(entry.path)\u{0}\(entry.version)\u{0}\(scale)" as NSString
        if let cached = images.object(forKey: key) { return cached }
        guard let url = try? await model.visibleFileURL(for: entry.path),
              !Task.isCancelled, model.localProfileId == profile else { return nil }
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        guard let result = await Self.thumbnail(at: url, scale: scale),
              !Task.isCancelled, model.localProfileId == profile else { return nil }
        images.setObject(result.uiImage, forKey: key, cost: result.cgImage.bytesPerRow * result.cgImage.height)
        return result.uiImage
    }

    static func thumbnail(at url: URL, scale: CGFloat) async -> QLThumbnailRepresentation? {
        let request = QLThumbnailGenerator.Request(fileAt: url, size: CGSize(width: 180, height: 128),
                                                   scale: scale, representationTypes: .thumbnail)
        return await withTaskCancellationHandler {
            try? await QLThumbnailGenerator.shared.generateBestRepresentation(for: request)
        } onCancel: { QLThumbnailGenerator.shared.cancel(request) }
    }
}

struct DriveFileLabel: View {
    let entry: DriveBrowserListing.Entry
    let grid: Bool
    let profile: String
    let model: IrisDriveMobileModel
    let detail: String?
    @EnvironmentObject private var thumbnails: DriveThumbnails
    @Environment(\.displayScale) private var scale
    @State private var thumbnail: UIImage?

    private var symbol: some View {
        Image(systemName: entry.fileKind.symbol)
            .foregroundStyle(entry.fileKind.tint)
            .accessibilityHidden(true)
    }

    @ViewBuilder
    private var accessIcon: some View {
        if let symbol = entry.accessSymbol {
            Image(systemName: symbol)
                .font(.caption)
                .foregroundStyle(.secondary)
                .accessibilityLabel(entry.accessLabel)
        }
    }

    var body: some View {
        if grid && entry.isDirectory {
            HStack(spacing: 10) {
                symbol.font(.body)
                Text(entry.displayName).font(.subheadline.weight(.medium))
                    .foregroundStyle(.primary).lineLimit(2)
                Spacer(minLength: 2)
                accessIcon
            }
            .padding(.horizontal, 12)
            .frame(maxWidth: .infinity, minHeight: 50, alignment: .leading)
            .background(Color(uiColor: .secondarySystemBackground), in: RoundedRectangle(cornerRadius: 12))
            .contentShape(Rectangle())
        } else if grid {
            VStack(alignment: .leading, spacing: 0) {
                ZStack {
                    Color(uiColor: .secondarySystemBackground)
                    if let thumbnail {
                        Image(uiImage: thumbnail).resizable().scaledToFit()
                    } else { symbol.font(.system(size: 36)) }
                }
                .frame(maxWidth: .infinity).frame(height: 106)
                .clipped()
                HStack(spacing: 7) {
                    if thumbnail != nil { symbol.font(.footnote) }
                    Text(entry.displayName).font(.subheadline.weight(.medium)).lineLimit(2)
                    Spacer(minLength: 2)
                    accessIcon
                }
                .frame(maxWidth: .infinity, minHeight: 46, alignment: .leading)
                .padding(.horizontal, 10)
            }
            .foregroundStyle(.primary)
            .background(Color(uiColor: .systemBackground), in: RoundedRectangle(cornerRadius: 12))
            .clipShape(RoundedRectangle(cornerRadius: 12))
            .overlay { RoundedRectangle(cornerRadius: 12).strokeBorder(.quaternary) }
            .task(id: entry.version) {
                thumbnail = nil
                let image = await thumbnails.image(for: entry, profile: profile, model: model, scale: scale)
                if !Task.isCancelled { thumbnail = image }
            }
        } else {
            HStack(spacing: 12) {
                symbol.font(.title3).frame(width: 30)
                VStack(alignment: .leading, spacing: 3) {
                    Text(entry.displayName).foregroundStyle(.primary).lineLimit(2)
                    if let detail { Text(detail).font(.caption).foregroundStyle(.secondary).lineLimit(1) }
                }
                Spacer(minLength: 4)
                accessIcon
                if entry.isDirectory {
                    Image(systemName: "chevron.right").font(.caption.weight(.semibold)).foregroundStyle(.tertiary)
                }
            }
            .frame(minHeight: 50)
            .contentShape(Rectangle())
        }
    }
}
