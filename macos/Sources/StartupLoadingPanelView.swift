import SwiftUI

enum DriveStartupPhase: Equatable {
    case loading, migrating
    case failed(reason: String, migrating: Bool)

    func showsStartup(stateLoaded: Bool) -> Bool {
        switch self {
        case .loading: return !stateLoaded
        case .migrating, .failed: return true
        }
    }

    /// Only a completed adoption (including a confirmed absent source) may
    /// continue into setup or open the profile.
    static func attemptMigration(report: (Self) -> Void, adopt: () throws -> Void) -> Bool {
        report(.migrating)
        do {
            try adopt()
            report(.loading)
            return true
        } catch {
            report(.failed(reason: error.localizedDescription, migrating: true))
            return false
        }
    }
}

struct StartupLoadingPanelView: View {
    let showLabel: Bool
    let phase: DriveStartupPhase
    let retry: () -> Void
    let chooseFolder: () -> Void

    var body: some View {
        VStack(spacing: 14) {
            Spacer()
            Image("BrandIcon")
                .resizable()
                .interpolation(.high)
                .frame(width: 88, height: 88)
            Text("Iris Drive")
                .font(.largeTitle.bold())
            switch phase {
            case .loading:
                if showLabel {
                    ProgressView().controlSize(.small)
                    Text("Loading").foregroundStyle(.secondary)
                }
            case .migrating:
                ProgressView().controlSize(.small)
                Text("Moving your previous Drive…").font(.headline)
                Text("Allow access if macOS asks.").foregroundStyle(.secondary)
            case let .failed(reason, migrating):
                Text(migrating ? "Couldn’t move your previous Drive" : "Couldn’t open your Drive")
                    .font(.headline)
                Text(reason).foregroundStyle(.secondary)
                    .textSelection(.enabled).multilineTextAlignment(.center)
                HStack {
                    Button("Try Again", action: retry)
                    if migrating {
                        Button("Choose Previous Drive Folder…", action: chooseFolder)
                            .buttonStyle(.borderedProminent)
                    }
                }
            }
            Spacer()
        }
        .padding(32)
        .frame(minWidth: 520, minHeight: 420)
    }
}
