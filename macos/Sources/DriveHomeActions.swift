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
            .disabled(openingFinder)
            .accessibilityIdentifier("openDriveInFinder")

            Menu {
                Button(action: openMirrors) { Label("Mirrored folders", systemImage: "folder.fill.badge.plus") }
                Divider()
                Button(action: openWeb) { Label("View on drive.iris.to", systemImage: "safari") }
                Button(action: openApps) { Label("Open Iris Apps", systemImage: "square.grid.2x2.fill") }
                    .disabled(!appsAvailable)
            } label: {
                Label("More", systemImage: "ellipsis.circle.fill").labelStyle(.iconOnly)
            }
            .menuStyle(.borderlessButton)
            .menuIndicator(.hidden)
            .fixedSize()
        }
        .controlSize(.large)
    }
}
