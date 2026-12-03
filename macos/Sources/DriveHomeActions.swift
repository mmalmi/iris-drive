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

    var body: some View {
        Group {
            Button(action: openFinder) {
                Label(openingFinder ? "Opening Finder…" : "Open in Finder", systemImage: "folder.fill")
                    .frame(maxWidth: .infinity)
            }
            .buttonStyle(.borderedProminent)
            .controlSize(.large)
            .disabled(openingFinder)

            Button(action: openApps) {
                Label("Open Iris Apps", systemImage: "safari")
                    .frame(maxWidth: .infinity)
            }
            .buttonStyle(.bordered)
            .controlSize(.large)
            .disabled(!appsAvailable)

            Button(action: openWeb) {
                Label("View on drive.iris.to", systemImage: "safari")
                    .frame(maxWidth: .infinity)
            }
            .buttonStyle(.bordered)
            .controlSize(.large)
        }
    }
}
