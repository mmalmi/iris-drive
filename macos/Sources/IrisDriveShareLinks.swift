import AppKit
import SwiftUI

/// A folder this Mac asked to join from a link, still waiting to be let in.
struct IrisDrivePendingShareJoin: Identifiable, Equatable {
    let id: String
    let displayName: String
    let roleLabel: String

    init(json: [String: Any]) {
        id = json["share_id"] as? String ?? UUID().uuidString
        displayName = json["display_name"] as? String ?? "Shared folder"
        roleLabel = json["role_label"] as? String ?? ""
    }
}

/// A join link opened from a browser or another app, waiting for the user to confirm.
struct IrisDriveJoinLinkRequest: Identifiable, Equatable {
    let id = UUID()
    let link: String
    let displayName: String
    let guest: Bool

    var browserURL: URL? {
        if link.hasPrefix("https://drive.iris.to/") { return URL(string: link) }
        guard let route = link.range(of: "/share-join/") ?? link.range(of: "/share-invite/") else { return nil }
        return URL(string: "https://drive.iris.to/#" + link[route.lowerBound...])
    }
}

extension AppDelegate {
    /// Make (or reuse) the folder's link for `role` and copy it.
    func shareLink(shareId: String, role: String, create: Bool, completion: @escaping (String?) -> Void) {
        if screenshotFixtureMode {
            return completion("https://drive.iris.to/#/share-join/demo-\(role)")
        }
        dispatchNativeAction(
            ["type": create ? "create_share_join_link" : "get_share_join_link", "share_id": shareId, "role": role],
            progress: create ? "Creating link" : "Checking link",
            success: create ? "Link ready" : ""
        ) {
            completion(IrisDriveStatus.shared.lastShareInviteURL)
        } failure: { _ in
            completion(nil)
        }
    }

    func removeShareLink(
        shareId: String,
        role: String,
        keepContributors: [String] = [],
        completion: @escaping (Bool) -> Void
    ) {
        var action: [String: Any] = ["type": "remove_share_join_link", "share_id": shareId, "role": role]
        if !keepContributors.isEmpty {
            action["keep_contributors"] = keepContributors
        }
        dispatchNativeAction(
            action,
            progress: "Removing link",
            success: keepContributors.isEmpty ? "Link removed" : "Link removed; editors kept",
            completion: { completion(true) },
            failure: { _ in completion(false) }
        )
    }

    func promoteLinkContributor(shareId: String, profileId: String, completion: @escaping (Bool) -> Void) {
        dispatchNativeAction(
            ["type": "promote_link_contributor", "share_id": shareId, "profile_id": profileId],
            progress: "Adding editor",
            success: "Editor added",
            completion: { completion(true) },
            failure: { _ in completion(false) }
        )
    }

    func cancelShareJoin(shareId: String) {
        dispatchNativeAction(
            ["type": "cancel_share_join", "share_id": shareId],
            progress: "Cancelling",
            success: "No longer waiting to join"
        )
    }

    /// Take a shared folder out of My Drive on this Mac; access stays.
    func removeShareFromMyDrive(shareId: String, providerPaths: [String]) {
        dispatchNativeAction(
            ["type": "remove_share_shortcuts", "share_id": shareId],
            progress: "Removing from My Drive",
            success: "Removed from My Drive. It stays under Shares."
        ) { [weak self] in
            self?.signalFileProviderDomain(directoryPaths: providerPaths)
        }
    }

    /// `iris-drive://share` links fill in the folder to share. From Finder's
    /// "Share with Iris Drive…" the folder's share sheet opens straight away.
    func openShareDialog(_ url: URL, classification: [String: Any]) {
        let field = { (name: String) in
            (classification[name] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        }
        let sourcePath = field("share_source_path").trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        showControlPanel()
        guard !sourcePath.isEmpty else {
            updateStatus("Share folder path required")
            return
        }
        let fromFinder = IrisDriveFinderShare.accept(
            url,
            storage: IrisDriveFinderShare.storage(for: irisDriveFileProviderProfile)
        )
        IrisDriveStatus.shared.pendingShareDialog = IrisDriveShareDialogRequest(
            sourcePath: sourcePath,
            displayName: field("share_display_name"),
            recipientNpubHint: field("share_recipient_npub_hint"),
            recipientDisplayName: field("share_recipient_display_name"),
            recipientProfileId: field("share_recipient_profile_id"),
            fromFinder: fromFinder
        )
        if !fromFinder {
            updateStatus("Share folder selected")
        }
    }

    /// drive.iris.to join and invite links open the app's Join prompt.
    func handleShareLinkURL(_ url: URL, classification: [String: Any]) -> Bool {
        let kind = classification["kind"] as? String ?? ""
        guard kind == "share_join" || kind == "share_invite" else { return false }
        showControlPanel()
        guard classification["is_valid"] as? Bool ?? false else {
            updateStatus(classification["error"] as? String ?? "This link is not valid")
            return true
        }
        let name = (classification["share_display_name"] as? String ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        IrisDriveStatus.shared.pendingJoinLink = IrisDriveJoinLinkRequest(
            link: url.absoluteString,
            displayName: name.isEmpty ? "this shared folder" : name,
            guest: classification["guest"] as? Bool ?? false
        )
        return true
    }

    /// Open in the default browser itself, so a drive.iris.to link is not
    /// handed straight back to this app as a universal link.
    func openInWebBrowser(_ url: URL) {
        guard let browser = NSWorkspace.shared.urlForApplication(toOpen: URL(string: "http://example.com")!) else {
            updateStatus("No web browser found")
            return
        }
        NSWorkspace.shared.open([url], withApplicationAt: browser, configuration: NSWorkspace.OpenConfiguration())
    }

    func joinSharedFolder(_ link: String) {
        let link = link.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !link.isEmpty else {
            updateStatus("Paste a link to join")
            return
        }
        dispatchNativeAction(
            ["type": "accept_share_invite", "invite": link],
            progress: "Opening share",
            success: "Opening shared item"
        )
    }
}

/// Manage the independent guest links for this shared item.
struct InviteShareMemberSheet: View {
    let controller: AppDelegate
    @ObservedObject var status: IrisDriveStatus
    let share: IrisDriveShareStatus
    @Environment(\.dismiss) private var dismiss
    @State private var role = "reader"
    @State private var link = ""
    @State private var loading = false
    @State private var confirmingRemoveEditLink = false

    private var liveShare: IrisDriveShareStatus {
        status.shares.first(where: { $0.shareId == share.shareId }) ?? share
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Share “\(shareSheetName)”")
                .font(.title3.weight(.semibold))
            Group {
                if share.sourcePath.lowercased().hasSuffix(".irisform") {
                    HStack {
                        Button("Respond") { role = "reader" }
                        Spacer()
                        Menu("Form collaborators") {
                            Button("Edit form link") { role = "editor" }
                        }
                        .font(.footnote)
                    }
                    Text(role == "editor" ? "Edit form link" : "Response link").font(.caption)
                } else {
                    Picker("People with the link can", selection: $role) {
                        let item = share.sourcePath.lowercased()
                        Text("View").tag("reader")
                        if [".irisdoc", ".irissheet", ".irisslides"].contains(where: { item.hasSuffix($0) }) {
                            Text("Comment").tag("commenter")
                        }
                        Text("Edit").tag("editor")
                    }
                    .pickerStyle(.segmented)
                }
            }
            .disabled(loading)
            Group {
                if loading {
                    ProgressView()
                } else if link.isEmpty {
                    Button("Create link") { refreshLink(create: true) }
                } else {
                    IrisDriveQRCodeView(value: link)
                }
            }
            .frame(width: 180, height: 180)
            .frame(maxWidth: .infinity, alignment: .center)
            Text("Each link works in a browser or Drive while your device is offline.")
                .font(.callout)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            if liveShare.members.count > 1 {
                Text(shareSheetPeople)
                    .font(.callout)
            }
            if liveShare.canAdmin && !liveShare.linkContributors.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Edited via link")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.secondary)
                    ForEach(liveShare.linkContributors) { contributor in
                        HStack {
                            Text(contributor.name)
                                .font(.callout)
                            Spacer()
                            Button("Make editor") {
                                loading = true
                                controller.promoteLinkContributor(
                                    shareId: liveShare.shareId,
                                    profileId: contributor.profileId
                                ) { _ in
                                    loading = false
                                }
                            }
                            .buttonStyle(.bordered)
                            .controlSize(.small)
                            .disabled(loading)
                        }
                    }
                }
            }
            HStack {
                Button(role: .destructive) {
                    if role == "editor" && !liveShare.linkContributors.isEmpty {
                        confirmingRemoveEditLink = true
                    } else {
                        performRemoveLink(keepContributors: [])
                    }
                } label: {
                    Text("Remove link")
                }
                .disabled(loading || link.isEmpty)
                Spacer()
                IrisDriveCopyButton(title: "Copy link", systemImage: "link") {
                    irisDriveCopyToPasteboard(link, feedback: "Link copied")
                }
                .disabled(loading || link.isEmpty)
                Button("Done") { dismiss() }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
            }
        }
        .padding(20)
        .frame(width: 420)
        .onAppear { refreshLink() }
        .onChange(of: role) { _, _ in refreshLink() }
        .confirmationDialog("Remove edit link?", isPresented: $confirmingRemoveEditLink) {
            Button("Remove link & keep as editors") {
                performRemoveLink(keepContributors: liveShare.linkContributors.map(\.profileId))
            }
            Button("Remove link only", role: .destructive) {
                performRemoveLink(keepContributors: [])
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            let names = liveShare.linkContributors.map(\.name).joined(separator: ", ")
            Text("\(names) edited via this link. Keep them as permanent editors after removing the link?")
        }
    }

    private func performRemoveLink(keepContributors: [String]) {
        loading = true
        controller.removeShareLink(
            shareId: liveShare.shareId,
            role: role,
            keepContributors: keepContributors
        ) { removed in
            if removed { link = "" }
            loading = false
        }
    }

    private var shareSheetName: String {
        let name = share.displayName.trimmingCharacters(in: .whitespacesAndNewlines)
        return name.isEmpty ? "Shared folder" : name
    }

    private var shareSheetPeople: String {
        let names = liveShare.members
            .filter { $0.status != "revoked" && $0.profileId != status.profileId }
            .map { $0.displayName.isEmpty ? "Someone" : $0.displayName }
        return names.isEmpty ? "" : "Shared with " + names.joined(separator: ", ")
    }

    private func refreshLink(create: Bool = false) {
        link = ""
        loading = true
        let requested = role
        controller.shareLink(shareId: share.shareId, role: requested, create: create) { url in
            guard requested == role else { return }
            loading = false
            link = url ?? ""
        }
    }
}

/// Folders this Mac asked to join and is waiting to be let into.
struct PendingShareJoinRows: View {
    let joins: [IrisDrivePendingShareJoin]
    let onCancel: (IrisDrivePendingShareJoin) -> Void

    var body: some View {
        ForEach(joins) { join in
            HStack(spacing: 10) {
                ProgressView().controlSize(.small)
                VStack(alignment: .leading, spacing: 2) {
                    Text("Waiting to join “\(join.displayName)”")
                    Text("Drive checks your access when it syncs.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                Spacer()
                Button("Cancel") { onCancel(join) }
            }
            .padding(14)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Color(nsColor: .textBackgroundColor))
            .clipShape(RoundedRectangle(cornerRadius: 8))
        }
    }
}
