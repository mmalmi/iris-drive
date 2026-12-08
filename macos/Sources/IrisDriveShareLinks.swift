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

    func addSharePerson(
        shareId: String,
        pubkey: String,
        role: String,
        displayName: String = "",
        completion: @escaping (String?) -> Void
    ) {
        dispatchNativeAction(
            [
                "type": "add_share_person",
                "share_id": shareId,
                "pubkey": pubkey.trimmingCharacters(in: .whitespacesAndNewlines),
                "role": role,
                "display_name": displayName.trimmingCharacters(in: .whitespacesAndNewlines),
            ],
            progress: "Looking up Nostr profile",
            success: "Person added to share",
            completion: { completion(nil) },
            failure: { error in completion(error.localizedDescription) }
        )
    }

    func searchSharePeople(
        query: String,
        limit: UInt32 = 8,
        completion: @escaping ([IrisDriveShareSearchContact]) -> Void
    ) {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            completion([])
            return
        }
        let dataDir = runtimePaths().configDirectory.path
        DispatchQueue.global(qos: .userInitiated).async {
            let results = IrisDriveDesktopCore.searchSharePeople(
                dataDir: dataDir,
                query: trimmed,
                limit: limit
            )
            DispatchQueue.main.async {
                completion(results)
            }
        }
    }

    func linkSocialProfile(signer: String, completion: @escaping (String?) -> Void) {
        dispatchNativeAction(
            [
                "type": "link_social_profile",
                "signer": signer.trimmingCharacters(in: .whitespacesAndNewlines),
                "label": "",
            ],
            progress: "Linking Nostr identity",
            success: "Nostr identity linked",
            completion: { completion(nil) },
            failure: { error in completion(error.localizedDescription) }
        )
    }

    func unlinkSocialProfile(pubkey: String) {
        dispatchNativeAction(
            ["type": "unlink_social_profile", "pubkey": pubkey],
            progress: "Unlinking Nostr identity",
            success: "Nostr identity unlinked"
        )
    }

    func revokeSocialProfileLink(signer: String, completion: @escaping (String?) -> Void) {
        dispatchNativeAction(
            [
                "type": "revoke_social_profile_link",
                "signer": signer.trimmingCharacters(in: .whitespacesAndNewlines),
                "profile_id": "",
            ],
            progress: "Publishing revocation",
            success: "Revocation published",
            completion: { completion(nil) },
            failure: { error in completion(error.localizedDescription) }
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
    @State private var personInput = ""
    @State private var personRole = "editor"
    @State private var addingPerson = false
    @State private var personFeedback = ""
    @State private var personError = ""
    @State private var personSuggestions: [IrisDriveShareSearchContact] = []
    @State private var searchingPeople = false
    @State private var searchGeneration = 0
    @State private var searchWorkItem: DispatchWorkItem?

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
            Divider()
            VStack(alignment: .leading, spacing: 6) {
                Text("Add people")
                    .font(.subheadline.weight(.medium))
                HStack(spacing: 8) {
                    TextField("Search name, nip05, or npub1...", text: $personInput)
                        .textFieldStyle(.roundedBorder)
                        .disableAutocorrection(true)
                        .disabled(addingPerson)
                    Picker("Role", selection: $personRole) {
                        Text("Editor").tag("editor")
                        Text("Reader").tag("reader")
                    }
                    .labelsHidden()
                    .frame(width: 92)
                    .disabled(addingPerson)
                    Button(addingPerson ? "Adding…" : "Add") {
                        addPerson(key: personInput, displayName: "")
                    }
                    .disabled(addingPerson || personInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
                if searchingPeople && personSuggestions.isEmpty {
                    HStack(spacing: 6) {
                        ProgressView().controlSize(.mini)
                        Text("Searching Nostr social graph…")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
                if !personSuggestions.isEmpty {
                    VStack(spacing: 0) {
                        ForEach(personSuggestions) { contact in
                            Button {
                                addPerson(key: contact.npub, displayName: contact.displayName)
                            } label: {
                                HStack {
                                    VStack(alignment: .leading, spacing: 1) {
                                        Text(contact.displayName)
                                            .font(.callout.weight(.medium))
                                            .foregroundStyle(.primary)
                                            .lineLimit(1)
                                        Text(contact.subtitle)
                                            .font(.caption)
                                            .foregroundStyle(.secondary)
                                            .lineLimit(1)
                                    }
                                    Spacer()
                                    Text("Add")
                                        .font(.caption.weight(.medium))
                                        .foregroundStyle(.secondary)
                                }
                                .padding(.horizontal, 8)
                                .padding(.vertical, 6)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .disabled(addingPerson)
                            if contact.id != personSuggestions.last?.id {
                                Divider()
                            }
                        }
                    }
                    .background(Color(nsColor: .textBackgroundColor))
                    .overlay(
                        RoundedRectangle(cornerRadius: 6)
                            .stroke(Color(nsColor: .separatorColor), lineWidth: 1)
                    )
                    .clipShape(RoundedRectangle(cornerRadius: 6))
                }
                if !personFeedback.isEmpty {
                    Text(personFeedback)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                if !personError.isEmpty {
                    Text(personError)
                        .font(.caption)
                        .foregroundStyle(.red)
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
        .onChange(of: personInput) { _, next in schedulePeopleSearch(next) }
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

    private func schedulePeopleSearch(_ rawQuery: String) {
        searchWorkItem?.cancel()
        searchWorkItem = nil
        searchGeneration += 1
        let generation = searchGeneration
        let trimmed = rawQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            personSuggestions = []
            searchingPeople = false
            return
        }
        searchingPeople = true
        let work = DispatchWorkItem {
            controller.searchSharePeople(query: trimmed, limit: 6) { results in
                guard generation == searchGeneration else { return }
                searchingPeople = false
                personSuggestions = results
            }
        }
        searchWorkItem = work
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.2, execute: work)
    }

    private func addPerson(key rawKey: String, displayName: String) {
        let key = rawKey.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !key.isEmpty, !addingPerson else { return }
        addingPerson = true
        personError = ""
        personFeedback = ""
        controller.addSharePerson(
            shareId: share.shareId,
            pubkey: key,
            role: personRole,
            displayName: displayName
        ) { error in
            addingPerson = false
            if let error, !error.isEmpty {
                personError = error
            } else {
                personInput = ""
                personSuggestions = []
                personFeedback = displayName.isEmpty ? "Added to share" : "Added \(displayName)"
            }
        }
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

/// Link or revoke a zero-authority Nostr `social_profile` identity via bunker:// or transient nsec.
struct MacSocialProfileSheet: View {
    let controller: AppDelegate
    @Environment(\.dismiss) private var dismiss
    @State private var mode = "link"
    @State private var signerInput = ""
    @State private var busy = false
    @State private var error = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Nostr identity")
                .font(.title3.weight(.semibold))
            Text("Link your existing Nostr key so friends can share folders with your Drive devices by npub. It has zero access to your files and cannot manage devices.")
                .font(.callout)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            Picker("Action", selection: $mode) {
                Text("Link key").tag("link")
                Text("Revoke old links").tag("revoke")
            }
            .pickerStyle(.segmented)
            .disabled(busy)
            SecureField("bunker://... or transient nsec1...", text: $signerInput)
                .textFieldStyle(.roundedBorder)
                .disabled(busy)
            Text("Used once to sign a kind 7368 fact event and immediately discarded. Never saved.")
                .font(.caption)
                .foregroundStyle(.secondary)
            if !error.isEmpty {
                Text(error)
                    .font(.caption)
                    .foregroundStyle(.red)
            }
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }
                    .disabled(busy)
                Button(busy ? "Signing…" : (mode == "link" ? "Link Nostr Identity" : "Publish Revocation")) {
                    submit()
                }
                .buttonStyle(.borderedProminent)
                .disabled(busy || signerInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
        }
        .padding(20)
        .frame(width: 420)
    }

    private func submit() {
        let input = signerInput.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !input.isEmpty, !busy else { return }
        busy = true
        error = ""
        let done: (String?) -> Void = { err in
            busy = false
            if let err, !err.isEmpty {
                error = err
            } else {
                signerInput = ""
                dismiss()
            }
        }
        if mode == "link" {
            controller.linkSocialProfile(signer: input, completion: done)
        } else {
            controller.revokeSocialProfileLink(signer: input, completion: done)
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
