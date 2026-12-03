import Foundation
import UIKit

struct PendingContentLink: Identifiable {
    let id = UUID()
    let linkInput: NativeLinkInputClassification

    var label: String {
        let displayName = linkInput.openDisplayName.trimmingCharacters(in: .whitespacesAndNewlines)
        return displayName.isEmpty ? "file" : displayName
    }

    var title: String {
        "Open \(label)?"
    }
}

extension IrisDriveMobileModel {
    func openContentLink(_ linkInput: NativeLinkInputClassification) {
        let displayName = linkInput.openDisplayName.trimmingCharacters(in: .whitespacesAndNewlines)
        let label = displayName.isEmpty ? "file" : displayName
        guard linkInput.isValid else {
            statusTitle = "Could not open \(label)"
            statusDetail = linkInput.error.isEmpty ? linkInput.normalizedInput : linkInput.error
            persist()
            return
        }
        pendingContentLink = PendingContentLink(linkInput: linkInput)
        statusTitle = "Opened \(label)"
        statusDetail = "Iris Drive"
        persist()
    }

    func openPendingContentLink() {
        guard let pending = pendingContentLink else { return }
        pendingContentLink = nil
        openInExternalBrowser(pending.linkInput.normalizedInput)
    }

    func savePendingContentLink() {
        guard let pending = pendingContentLink else { return }
        pendingContentLink = nil
        saveContentLink(pending.linkInput)
    }

    func cancelPendingContentLink() {
        pendingContentLink = nil
    }

    /// Open a `drive.iris.to` (or any https) URL in the user's system browser.
    /// On iOS, calling `UIApplication.shared.open` from within the app opens
    /// Safari / the default browser rather than looping back via Universal Links.
    func openInExternalBrowser(_ rawURL: String) {
        let trimmed = rawURL.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let url = URL(string: trimmed) else { return }
        UIApplication.shared.open(url, options: [.universalLinksOnly: false])
    }

    private func saveContentLink(_ linkInput: NativeLinkInputClassification) {
        let displayName = linkInput.openDisplayName.trimmingCharacters(in: .whitespacesAndNewlines)
        let label = displayName.isEmpty ? "file" : displayName
        statusTitle = "Saving \(label)"
        statusDetail = linkInput.normalizedInput
        let state = dispatch([
            "type": "import_content_link",
            "link": linkInput.normalizedInput,
        ])
        let error = state?.error.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if error.isEmpty {
            statusTitle = "Saved \(label)"
            statusDetail = "Iris Drive"
        }
        persist()
    }
}
