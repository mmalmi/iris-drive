import SwiftUI

enum IrisDriveWebHome {
    static func url(profileId: String?) -> URL {
        let home = URL(string: "https://drive.iris.to/")!
        guard let profileId, let uuid = UUID(uuidString: profileId) else { return home }
        return URL(string: "#/\(uuid.uuidString.lowercased())/main", relativeTo: home)!.absoluteURL
    }
}

struct DriveHomeActions: View {
    let openingFinder: Bool
    let appsAvailable: Bool
    let openFinder: () -> Void
    let openApps: () -> Void
    let openWeb: () -> Void
    let openMirrors: () -> Void

    var body: some View {
        Group {
            Button(action: openFinder) {
                Label(openingFinder ? "Opening Finder…" : "Open in Finder", systemImage: "folder.fill")
            }
            .buttonStyle(.borderedProminent)
            .controlSize(.large)
            .disabled(openingFinder)
            .accessibilityIdentifier("openDriveInFinder")
            .padding(.bottom, 22)

            DriveShortcut(title: "Mirrored folders", symbol: "arrow.triangle.2.circlepath",
                          indicator: "chevron.right", action: openMirrors)
                .accessibilityIdentifier("openMirroredFolders")
            DriveShortcut(title: "View on drive.iris.to", symbol: "safari.fill",
                          indicator: "arrow.up.right", action: openWeb)
                .accessibilityIdentifier("openDriveWeb")
            DriveShortcut(title: "Open Iris Apps", symbol: "square.grid.2x2.fill",
                          indicator: "arrow.up.right", action: openApps)
                .disabled(!appsAvailable)
                .accessibilityIdentifier("openIrisApps")
        }
    }
}

private struct DriveShortcut: View {
    let title: String
    let symbol: String
    let indicator: String
    let action: () -> Void

    @Environment(\.isEnabled) private var enabled
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 10) {
                Image(systemName: symbol)
                    .foregroundStyle(enabled ? Color.accentColor : Color.secondary)
                    .frame(width: 20)
                Text(title)
                Spacer(minLength: 12)
                Image(systemName: indicator)
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
            }
            .padding(.horizontal, 12)
            .frame(maxWidth: 292, minHeight: 40)
            .background(.primary.opacity(hovering && enabled ? 0.09 : 0.04),
                        in: RoundedRectangle(cornerRadius: 8))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(title)
        .onHover { hovering = $0 }
    }
}
