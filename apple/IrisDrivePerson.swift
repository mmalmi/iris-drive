import SwiftUI

struct IrisDrivePerson: Codable, Equatable {
    let avatarPNG: String
    let badge: String
    let indirect: Bool

    enum CodingKeys: String, CodingKey {
        case avatarPNG = "avatar_png"
        case badge, indirect
    }

    init(json: Any?) {
        let data = json as? [String: Any]
        avatarPNG = data?["avatar_png"] as? String ?? ""
        badge = data?["badge"] as? String ?? ""
        indirect = data?["indirect"] as? Bool ?? false
    }

    var avatar: Image? {
        guard let data = Data(base64Encoded: avatarPNG) else { return nil }
        #if os(macOS)
        return NSImage(data: data).map { Image(nsImage: $0) }
        #else
        return UIImage(data: data).map { Image(uiImage: $0) }
        #endif
    }
}

struct DrivePersonLabel: View {
    let person: IrisDrivePerson?
    let name: String
    var detail = ""
    var size: CGFloat = 24

    var body: some View {
        HStack(spacing: 9) {
            (person?.avatar ?? Image(systemName: "person.crop.circle.fill"))
                .resizable()
                .renderingMode(.original)
                .scaledToFit()
                .frame(width: size, height: size)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 4) {
                    Text(name)
                        .foregroundStyle(.primary)
                        .lineLimit(1)
                    if let person, !person.badge.isEmpty {
                        Image(systemName: "checkmark.circle.fill")
                            .symbolRenderingMode(.palette)
                            .foregroundStyle(.white, person.indirect ? Color.gray : Color.blue)
                            .font(.system(size: 14))
                            .accessibilityLabel(person.badge)
                            .help(person.badge)
                    }
                }
                if !detail.isEmpty {
                    Text(detail)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
            }
        }
        .accessibilityElement(children: .combine)
    }
}
