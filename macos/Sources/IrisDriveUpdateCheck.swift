import Foundation
import SwiftUI

struct IrisDriveUpdateCheck {
    let available: Bool
    let tag: String
    let asset: String

    init(_ result: [String: Any]) throws {
        if let error = result["error"] as? String, !error.isEmpty {
            throw CheckError(message: error)
        }
        guard result["verified"] as? Bool == true,
              let available = result["available"] as? Bool,
              let tag = result["tag"] as? String, !tag.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        else { throw CheckError(message: "Could not verify the release announcement") }
        self.available = available
        self.tag = tag
        self.asset = (result["asset"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
    }

    var statusText: String {
        if !available { return "Newest release seen: \(tag)" }
        return asset.isEmpty ? "Update \(tag) found without a macOS asset" : "Update \(tag) available"
    }

    private struct CheckError: LocalizedError {
        let message: String
        var errorDescription: String? { message }
    }
}

/// The install steps as the core words them. The shell only renders this.
struct DesktopUpdateView: Decodable, Equatable {
    var step = "idle"
    var active = false
    var busy = false
    var title = ""
    var detail = ""
    var progress: Double?
    var primaryAction = "install"
    var primaryLabel = "Install"
    var secondaryAction = ""
    var secondaryLabel = ""
    var quit = false
    var downloadPath = ""

    static let idle = DesktopUpdateView()

    init() {}

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        step = try container.decodeIfPresent(String.self, forKey: .step) ?? step
        active = try container.decodeIfPresent(Bool.self, forKey: .active) ?? false
        busy = try container.decodeIfPresent(Bool.self, forKey: .busy) ?? false
        title = try container.decodeIfPresent(String.self, forKey: .title) ?? ""
        detail = try container.decodeIfPresent(String.self, forKey: .detail) ?? ""
        progress = try container.decodeIfPresent(Double.self, forKey: .progress)
        primaryAction = try container.decodeIfPresent(String.self, forKey: .primaryAction) ?? ""
        primaryLabel = try container.decodeIfPresent(String.self, forKey: .primaryLabel) ?? ""
        secondaryAction = try container.decodeIfPresent(String.self, forKey: .secondaryAction) ?? ""
        secondaryLabel = try container.decodeIfPresent(String.self, forKey: .secondaryLabel) ?? ""
        quit = try container.decodeIfPresent(Bool.self, forKey: .quit) ?? false
        downloadPath = try container.decodeIfPresent(String.self, forKey: .downloadPath) ?? ""
    }

    var isFailed: Bool {
        step == "failed"
    }

    var isDone: Bool {
        step == "updated" || step == "up_to_date"
    }

    private enum CodingKeys: String, CodingKey {
        case step, active, busy, title, detail, progress, primaryAction, primaryLabel
        case secondaryAction, secondaryLabel, quit, downloadPath
    }
}

/// The install step, its detail and actions, as the core words them.
struct DesktopUpdateProgressRow: View {
    let view: DesktopUpdateView
    let checking: Bool
    let performAction: (String) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                if view.isFailed {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .foregroundStyle(.orange)
                } else if view.isDone {
                    Image(systemName: "checkmark.circle.fill")
                        .foregroundStyle(.green)
                } else if view.busy && view.progress == nil {
                    ProgressView()
                        .controlSize(.small)
                }
                Text(view.title)
                    .font(.callout)
                if view.busy, let progress = view.progress {
                    ProgressView(value: progress)
                        .progressViewStyle(.linear)
                        .frame(maxWidth: 220)
                }
                Spacer()
                if !view.secondaryAction.isEmpty {
                    Button(view.secondaryLabel) {
                        performAction(view.secondaryAction)
                    }
                }
                if !view.busy && !view.primaryAction.isEmpty {
                    Button(view.primaryLabel) {
                        performAction(view.primaryAction)
                    }
                    .disabled(checking)
                }
            }
            if !view.detail.isEmpty {
                Text(view.detail)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .textSelection(.enabled)
                    .lineLimit(3)
            }
        }
    }
}
