import SwiftUI
import UIKit

@_silgen_name("iris_drive_browser_share_info_json")
private func irisDriveBrowserShareInfo(
    _ directory: UnsafePointer<CChar>, _ profile: UnsafePointer<CChar>, _ path: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_browser_share_create_join_link_json")
private func irisDriveBrowserShareCreateJoinLink(
    _ directory: UnsafePointer<CChar>, _ profile: UnsafePointer<CChar>,
    _ path: UnsafePointer<CChar>, _ role: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_browser_share_remove_join_link_json")
private func irisDriveBrowserShareRemoveJoinLink(
    _ directory: UnsafePointer<CChar>, _ profile: UnsafePointer<CChar>,
    _ path: UnsafePointer<CChar>, _ role: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_browser_share_remove_join_link_keeping_json")
private func irisDriveBrowserShareRemoveJoinLinkKeeping(
    _ directory: UnsafePointer<CChar>, _ profile: UnsafePointer<CChar>,
    _ path: UnsafePointer<CChar>, _ role: UnsafePointer<CChar>,
    _ keepContributorsJson: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_browser_share_promote_link_contributor_json")
private func irisDriveBrowserSharePromoteLinkContributor(
    _ directory: UnsafePointer<CChar>, _ profile: UnsafePointer<CChar>,
    _ path: UnsafePointer<CChar>, _ contributorProfileId: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_browser_share_disable_join_links_json")
private func irisDriveBrowserShareDisableJoinLinks(
    _ directory: UnsafePointer<CChar>, _ profile: UnsafePointer<CChar>, _ path: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_browser_share_add_person_json")
private func irisDriveBrowserShareAddPerson(
    _ directory: UnsafePointer<CChar>, _ profile: UnsafePointer<CChar>,
    _ path: UnsafePointer<CChar>, _ pubkey: UnsafePointer<CChar>,
    _ role: UnsafePointer<CChar>, _ displayName: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_browser_share_set_member_role_json")
private func irisDriveBrowserShareSetMemberRole(
    _ directory: UnsafePointer<CChar>, _ profile: UnsafePointer<CChar>,
    _ path: UnsafePointer<CChar>, _ memberProfileId: UnsafePointer<CChar>,
    _ role: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_browser_share_remove_member_json")
private func irisDriveBrowserShareRemoveMember(
    _ directory: UnsafePointer<CChar>, _ profile: UnsafePointer<CChar>,
    _ path: UnsafePointer<CChar>, _ memberProfileId: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_browser_share_set_link_access_json")
private func irisDriveBrowserShareSetLinkAccess(
    _ directory: UnsafePointer<CChar>, _ profile: UnsafePointer<CChar>,
    _ path: UnsafePointer<CChar>, _ access: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_browser_share_publish_copy_link_json")
private func irisDriveBrowserSharePublishCopyLink(
    _ directory: UnsafePointer<CChar>, _ profile: UnsafePointer<CChar>, _ path: UnsafePointer<CChar>
) -> UnsafeMutablePointer<CChar>?

@_silgen_name("iris_drive_search_share_people_json")
private func irisDriveSearchSharePeople(
    _ directory: UnsafePointer<CChar>, _ query: UnsafePointer<CChar>, _ limit: UInt32
) -> UnsafeMutablePointer<CChar>?

struct DriveShareSearchContact: Decodable, Identifiable, Equatable {
    let pubkey: String
    let npub: String
    let displayName: String
    let nip05: String?
    let followDistance: UInt32?
    let followedByFriends: Int

    var id: String { pubkey }

    var subtitle: String {
        if followDistance == 1 { return "You follow them" }
        if followedByFriends > 0 {
            return followedByFriends == 1
                ? "Followed by 1 friend"
                : "Followed by \(followedByFriends) friends"
        }
        if let nip05, !nip05.isEmpty { return nip05 }
        guard npub.count > 18 else { return npub }
        return "\(npub.prefix(12))…\(npub.suffix(6))"
    }

    enum CodingKeys: String, CodingKey {
        case pubkey, npub, nip05
        case displayName = "display_name"
        case followDistance = "follow_distance"
        case followedByFriends = "followed_by_friends"
    }
}

struct DriveShareMember: Decodable, Identifiable, Equatable {
    let profileId: String
    let displayName: String
    let npub: String
    let role: String
    let roleLabel: String
    let isSelf: Bool
    let canChangeRole: Bool
    let canRevoke: Bool

    var id: String { profileId }

    enum CodingKeys: String, CodingKey {
        case npub, role
        case profileId = "profile_id"
        case displayName = "display_name"
        case roleLabel = "role_label"
        case isSelf = "is_self"
        case canChangeRole = "can_change_role"
        case canRevoke = "can_revoke"
    }
}

struct DriveShareLinkContributor: Decodable, Identifiable, Equatable {
    let profileId: String
    let displayName: String
    let npub: String

    var id: String { profileId }

    enum CodingKeys: String, CodingKey {
        case npub
        case profileId = "profile_id"
        case displayName = "display_name"
    }
}

struct DriveItemShareInfo: Decodable, Equatable {
    let path: String
    let displayName: String
    let isDir: Bool
    let isDocument: Bool
    let access: String
    let accessLabel: String
    let accessDetail: String
    let canSharePeople: Bool
    let insideSharedFolder: String?
    let shareId: String?
    let canAdmin: Bool
    let joinLinkEditor: String?
    let joinLinkReader: String?
    let joinLinkCommenter: String?
    let members: [DriveShareMember]
    let linkContributors: [DriveShareLinkContributor]
    let canSetLinkAccess: Bool
    let linkAccess: String
    let linkUrl: String?
    let effectiveLinkAccess: String
    let effectiveLinkUrl: String?
    let inheritedFromPath: String?
    let copyLink: String

    enum CodingKeys: String, CodingKey {
        case path, access, members
        case displayName = "display_name"
        case isDir = "is_dir"
        case isDocument = "is_document"
        case accessLabel = "access_label"
        case accessDetail = "access_detail"
        case canSharePeople = "can_share_people"
        case insideSharedFolder = "inside_shared_folder"
        case shareId = "share_id"
        case canAdmin = "can_admin"
        case joinLinkEditor = "join_link_editor"
        case joinLinkReader = "join_link_reader"
        case joinLinkCommenter = "join_link_commenter"
        case linkContributors = "link_contributors"
        case canSetLinkAccess = "can_set_link_access"
        case linkAccess = "link_access"
        case linkUrl = "link_url"
        case effectiveLinkAccess = "effective_link_access"
        case effectiveLinkUrl = "effective_link_url"
        case inheritedFromPath = "inherited_from_path"
        case copyLink = "copy_link"
    }
}

struct DriveShareService {
    let directory: String
    let profile: String

    private struct ShareInfoEnvelope: Decodable {
        let shareInfo: DriveItemShareInfo
        let url: String?
        enum CodingKeys: String, CodingKey {
            case url
            case shareInfo = "share_info"
        }
    }

    private struct CopyLinkEnvelope: Decodable {
        let url: String
    }

    func info(path: String) throws -> DriveItemShareInfo {
        try decode(irisDriveBrowserShareInfo(directory, profile, path))
    }

    func createJoinLink(path: String, role: String) throws -> (String, DriveItemShareInfo) {
        let res: ShareInfoEnvelope = try decode(irisDriveBrowserShareCreateJoinLink(directory, profile, path, role))
        return (res.url ?? "", res.shareInfo)
    }

    func removeJoinLink(path: String, role: String, keepContributors: [String] = []) throws -> DriveItemShareInfo {
        if keepContributors.isEmpty {
            let res: ShareInfoEnvelope = try decode(irisDriveBrowserShareRemoveJoinLink(directory, profile, path, role))
            return res.shareInfo
        }
        let encoded = String(data: try JSONEncoder().encode(keepContributors), encoding: .utf8) ?? "[]"
        let res: ShareInfoEnvelope = try decode(
            irisDriveBrowserShareRemoveJoinLinkKeeping(directory, profile, path, role, encoded)
        )
        return res.shareInfo
    }

    func promoteLinkContributor(path: String, contributorProfileId: String) throws -> DriveItemShareInfo {
        let res: ShareInfoEnvelope = try decode(
            irisDriveBrowserSharePromoteLinkContributor(directory, profile, path, contributorProfileId)
        )
        return res.shareInfo
    }

    func addPerson(path: String, pubkey: String, role: String, displayName: String = "") throws -> DriveItemShareInfo {
        let res: ShareInfoEnvelope = try decode(irisDriveBrowserShareAddPerson(directory, profile, path, pubkey, role, displayName))
        return res.shareInfo
    }

    func setMemberRole(path: String, memberProfileId: String, role: String) throws -> DriveItemShareInfo {
        let res: ShareInfoEnvelope = try decode(irisDriveBrowserShareSetMemberRole(directory, profile, path, memberProfileId, role))
        return res.shareInfo
    }

    func removeMember(path: String, memberProfileId: String) throws -> DriveItemShareInfo {
        let res: ShareInfoEnvelope = try decode(irisDriveBrowserShareRemoveMember(directory, profile, path, memberProfileId))
        return res.shareInfo
    }

    func setLinkAccess(path: String, access: String) throws -> DriveItemShareInfo {
        let res: ShareInfoEnvelope = try decode(irisDriveBrowserShareSetLinkAccess(directory, profile, path, access))
        return res.shareInfo
    }

    func publishCopyLink(path: String) throws -> String {
        let res: CopyLinkEnvelope = try decode(irisDriveBrowserSharePublishCopyLink(directory, profile, path))
        return res.url
    }

    func searchPeople(query: String, limit: UInt32 = 8) throws -> [DriveShareSearchContact] {
        struct SearchEnvelope: Decodable {
            let contacts: [DriveShareSearchContact]
        }
        let res: SearchEnvelope = try decode(irisDriveSearchSharePeople(directory, query, limit))
        return res.contacts
    }

    private func decode<T: Decodable>(_ pointer: UnsafeMutablePointer<CChar>?) throws -> T {
        let data = Data(IrisDriveNativeProvider.takeString(pointer).utf8)
        do { return try JSONDecoder().decode(T.self, from: data) }
        catch {
            if let failure = try? JSONDecoder().decode(DriveBrowserError.self, from: data) {
                throw failure
            }
            throw error
        }
    }
}

struct ShareSheetTarget: Identifiable, Hashable {
    let path: String
    var id: String { path }
}

struct IrisDriveItemShareSheet: View {
    @ObservedObject var model: IrisDriveMobileModel
    let path: String
    var onChanged: () -> Void = {}

    @Environment(\.dismiss) private var dismiss
    @State private var tab = ShareTab.people
    @State private var info: DriveItemShareInfo?
    @State private var loading = true
    @State private var busyMessage: String?
    @State private var errorMessage: String?
    @State private var statusMessage: String?
    @State private var joinRole = "reader"
    @State private var personKey = ""
    @State private var personRole = "editor"
    @State private var personSuggestions: [DriveShareSearchContact] = []
    @State private var searchingPeople = false
    @State private var confirmingPublic = false
    @State private var confirmingRemoveEditLink = false
    @State private var publishedCopyLink: String?

    private enum ShareTab: String, CaseIterable {
        case people = "Share"
        case copy = "Read-only copy"
    }

    private var service: DriveShareService {
        DriveShareService(directory: model.sharedContainerPath, profile: model.localProfileId)
    }

    var body: some View {
        NavigationStack {
            Group {
                if loading && info == nil {
                    ProgressView("Loading sharing options…")
                } else if let info {
                    Form {
                        if let errorMessage {
                            Section {
                                Label(errorMessage, systemImage: "exclamationmark.triangle.fill")
                                    .foregroundStyle(.red)
                            }
                        }
                        if let statusMessage {
                            Section {
                                Label(statusMessage, systemImage: "checkmark.circle.fill")
                                    .foregroundStyle(.green)
                            }
                        }
                        if info.canSharePeople {
                            Section {
                                Picker("Mode", selection: $tab) {
                                    Text("Share").tag(ShareTab.people)
                                    Text("Read-only copy").tag(ShareTab.copy)
                                }
                                .pickerStyle(.segmented)
                                .accessibilityIdentifier("shareModePicker")
                            }
                        }
                        if tab == .people || !info.canSharePeople {
                            if info.canSharePeople {
                                peopleSections(info)
                            }
                            generalAccessSection(info)
                            if !info.canSharePeople {
                                copyLinkSection(info)
                            }
                        } else {
                            copyLinkSection(info)
                        }
                    }
                    .disabled(busyMessage != nil)
                } else {
                    ContentUnavailableView(
                        "Couldn’t load sharing",
                        systemImage: "exclamationmark.triangle.fill",
                        description: Text(errorMessage ?? "Try again.")
                    )
                }
            }
            .overlay(alignment: .bottom) {
                if let busyMessage {
                    HStack(spacing: 10) {
                        ProgressView()
                        Text(busyMessage).font(.footnote)
                    }
                    .padding(.horizontal, 14)
                    .padding(.vertical, 10)
                    .background(.regularMaterial, in: Capsule())
                    .padding(.bottom, 16)
                }
            }
            .navigationTitle(info.map { "Share “\($0.displayName)”" } ?? "Share")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { dismiss() }
                }
            }
            .task { await loadInfo() }
            .task(id: personKey) { await searchPeople() }
            .alert("Make public?", isPresented: $confirmingPublic) {
                Button("Cancel", role: .cancel) {}
                Button("Make public") {
                    Task { await updateLinkAccess("public") }
                }
            } message: {
                Text("Anyone can find and open this item without a secret link.")
            }
            .confirmationDialog("Remove edit link?", isPresented: $confirmingRemoveEditLink) {
                let contributors = info?.linkContributors ?? []
                Button("Remove link & keep as editors") {
                    Task { await removeJoinLink(keepContributors: contributors.map(\.profileId)) }
                }
                Button("Remove link only", role: .destructive) {
                    Task { await removeJoinLink(keepContributors: []) }
                }
                Button("Cancel", role: .cancel) {}
            } message: {
                let names = (info?.linkContributors ?? []).map(\.displayName).joined(separator: ", ")
                Text("\(names) edited via this link. Keep them as permanent editors after removing the link?")
            }
        }
    }

    @ViewBuilder
    private func peopleSections(_ info: DriveItemShareInfo) -> some View {
        if info.canAdmin {
            Section {
                Group {
                    if info.path.lowercased().hasSuffix(".irisform") {
                        HStack {
                            Button("Respond") { joinRole = "reader" }
                            Spacer()
                            Menu("Form collaborators") {
                                Button("Edit form link") { joinRole = "editor" }
                            }
                            .font(.footnote)
                        }
                        Text(joinRole == "editor" ? "Edit form link" : "Response link").font(.caption)
                    } else {
                        Picker("Link permission", selection: $joinRole) {
                            let item = info.path.lowercased()
                            Text("View").tag("reader")
                            if [".irisdoc", ".irissheet", ".irisslides"].contains(where: { item.hasSuffix($0) }) {
                                Text("Comment").tag("commenter")
                            }
                            Text("Edit").tag("editor")
                        }
                        .pickerStyle(.segmented)
                    }
                }
                .accessibilityIdentifier("itemShareJoinRole")

                let activeLink = joinRole == "editor" ? info.joinLinkEditor : joinRole == "commenter" ? info.joinLinkCommenter : info.joinLinkReader
                if let activeLink, let url = URL(string: activeLink) {
                    ShareLink(item: url) {
                        Label("Send link", systemImage: "square.and.arrow.up.fill")
                    }
                    .accessibilityIdentifier("itemShareSendJoinLink")
                    Button {
                        model.copyToClipboard(activeLink, feedback: "Link copied")
                        statusMessage = "Link copied"
                    } label: {
                        Label("Copy link", systemImage: "link")
                    }
                    .accessibilityIdentifier("itemShareCopyJoinLink")
                } else {
                    Button {
                        Task { await createJoinLink() }
                    } label: {
                        Label("Create link", systemImage: "link.badge.plus")
                    }
                    .accessibilityIdentifier("itemShareCreateJoinLink")
                }

                if activeLink != nil {
                    Button("Remove link", role: .destructive) {
                        if joinRole == "editor" && !info.linkContributors.isEmpty {
                            confirmingRemoveEditLink = true
                        } else {
                            Task { await removeJoinLink() }
                        }
                    }
                }
            } header: {
                Text("Share by link")
            } footer: {
                Text("Each link works in a browser or Drive while your device is offline.")
            }

            Section("Add person") {
                TextField("Search name, nip05, or npub1…", text: $personKey)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .accessibilityIdentifier("itemShareAddPersonInput")
                Picker("Role", selection: $personRole) {
                    Text("View").tag("reader")
                    Text("Edit").tag("editor")
                    Text("Admin").tag("admin")
                }
                .pickerStyle(.segmented)
                if searchingPeople && personSuggestions.isEmpty {
                    HStack(spacing: 8) {
                        ProgressView()
                        Text("Searching Nostr social graph…")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
                ForEach(personSuggestions) { contact in
                    Button {
                        Task { await addPerson(key: contact.npub, displayName: contact.displayName) }
                    } label: {
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(contact.displayName)
                                    .foregroundStyle(.primary)
                                Text(contact.subtitle)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                            Spacer()
                            Image(systemName: "person.badge.plus")
                                .foregroundStyle(.tint)
                        }
                    }
                }
                Button {
                    Task { await addPerson() }
                } label: {
                    Label("Add person", systemImage: "person.badge.plus")
                }
                .disabled(personKey.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                .accessibilityIdentifier("itemShareAddPersonButton")
            }
        }

        if info.canAdmin && !info.linkContributors.isEmpty {
            Section("Edited via link") {
                ForEach(info.linkContributors) { contributor in
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(contributor.displayName)
                            if !contributor.npub.isEmpty {
                                Text(shortKey(contributor.npub))
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                        }
                        Spacer()
                        Button("Make editor") {
                            Task { await promoteContributor(contributor) }
                        }
                        .buttonStyle(.bordered)
                        .controlSize(.small)
                    }
                }
            }
        }

        if !info.members.isEmpty {
            Section("People with access") {
                ForEach(info.members) { member in
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(member.isSelf ? "\(member.displayName) (You)" : member.displayName)
                            if !member.npub.isEmpty {
                                Text(shortKey(member.npub))
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                        }
                        Spacer()
                        if member.canChangeRole {
                            Menu(member.roleLabel) {
                                Button("View") { Task { await changeRole(member, role: "reader") } }
                                Button("Edit") { Task { await changeRole(member, role: "editor") } }
                                Button("Admin") { Task { await changeRole(member, role: "admin") } }
                                if member.canRevoke {
                                    Divider()
                                    Button("Remove", role: .destructive) {
                                        Task { await removeMember(member) }
                                    }
                                }
                            }
                        } else {
                            Text(member.roleLabel)
                                .foregroundStyle(.secondary)
                        }
                    }
                }
            }
        }
    }

    @ViewBuilder
    private func generalAccessSection(_ info: DriveItemShareInfo) -> some View {
        Section {
            if info.canSetLinkAccess {
                Picker(
                    "Access",
                    selection: Binding(
                        get: { info.linkAccess },
                        set: { next in
                            if next == info.linkAccess { return }
                            if next == "public" {
                                confirmingPublic = true
                            } else {
                                Task { await updateLinkAccess(next) }
                            }
                        }
                    )
                ) {
                    Label("Restricted", systemImage: "lock.fill").tag("off")
                    Label("Anyone with the link", systemImage: "link").tag("link")
                    Label("Public", systemImage: "globe").tag("public")
                }
                .accessibilityIdentifier("generalAccessPicker")
            } else {
                LabeledContent("Access", value: info.accessLabel)
            }

            if let inherited = info.inheritedFromPath, info.linkAccess == "off" {
                Label("Opened through “\(inherited)”", systemImage: "folder.fill")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }

            if let activeURL = info.linkUrl ?? info.effectiveLinkUrl,
               let url = URL(string: activeURL), !activeURL.isEmpty {
                ShareLink(item: url) {
                    Label("Share link", systemImage: "square.and.arrow.up.fill")
                }
                .accessibilityIdentifier("generalAccessShareLink")
                Button {
                    model.copyToClipboard(activeURL, feedback: "Link copied")
                    statusMessage = "Link copied"
                } label: {
                    Label("Copy link", systemImage: "doc.on.doc.fill")
                }
                .accessibilityIdentifier("generalAccessCopyLink")
                if info.canSetLinkAccess && info.linkAccess != "off" {
                    Button("Remove link", role: .destructive) { Task { await updateLinkAccess("off") } }
                }
            }
        } header: {
            Text("General access")
        } footer: {
            Text(info.accessDetail)
        }
    }

    @ViewBuilder
    private func copyLinkSection(_ info: DriveItemShareInfo) -> some View {
        Section {
            let link = publishedCopyLink ?? info.copyLink
            if let publishedCopyLink, let url = URL(string: publishedCopyLink) {
                ShareLink(item: url) {
                    Label("Send copy link", systemImage: "square.and.arrow.up.fill")
                }
                .accessibilityIdentifier("copyLinkShare")
                Button {
                    model.copyToClipboard(publishedCopyLink, feedback: "Copy link copied")
                    statusMessage = "Copy link copied"
                } label: {
                    Label("Copy link", systemImage: "doc.on.doc.fill")
                }
                .accessibilityIdentifier("copyLinkCopy")
            } else {
                Button {
                    Task { await publishAndCopyLink() }
                } label: {
                    Label("Create & copy read-only link", systemImage: "doc.on.doc.fill")
                }
                .accessibilityIdentifier("copyLinkPublish")
                if let url = URL(string: link), !link.isEmpty {
                    Text(link)
                        .font(.caption2.monospaced())
                        .foregroundStyle(.secondary)
                        .lineLimit(2)
                }
            }
        } header: {
            Text("Read-only copy")
        } footer: {
            Text("Creates a fixed snapshot link anyone can view without signing in. Future edits won’t change it.")
        }
    }

    private func shortKey(_ value: String) -> String {
        guard value.count > 20 else { return value }
        return "\(value.prefix(12))…\(value.suffix(6))"
    }

    @MainActor private func loadInfo() async {
        loading = true
        errorMessage = nil
        let svc = service
        let targetPath = path
        do {
            info = try await Task.detached(priority: .userInitiated) {
                try svc.info(path: targetPath)
            }.value
        } catch {
            errorMessage = error.localizedDescription
        }
        loading = false
    }

    @MainActor private func runAction(_ label: String, work: @escaping () throws -> DriveItemShareInfo) async {
        busyMessage = label
        errorMessage = nil
        statusMessage = nil
        do {
            let updated = try await Task.detached(priority: .userInitiated, operation: work).value
            info = updated
            model.refresh()
            onChanged()
        } catch {
            errorMessage = error.localizedDescription
        }
        busyMessage = nil
    }

    @MainActor private func createJoinLink() async {
        let svc = service
        let targetPath = path
        let role = joinRole
        busyMessage = "Creating invite link…"
        errorMessage = nil
        do {
            let (url, updated) = try await Task.detached(priority: .userInitiated) {
                try svc.createJoinLink(path: targetPath, role: role)
            }.value
            info = updated
            if !url.isEmpty {
                model.copyToClipboard(url, feedback: "Link copied")
                statusMessage = "Invite link created and copied"
            }
            model.refresh()
            onChanged()
        } catch {
            errorMessage = error.localizedDescription
        }
        busyMessage = nil
    }

    @MainActor private func removeJoinLink(keepContributors: [String] = []) async {
        let svc = service
        let targetPath = path
        let selectedRole = joinRole
        await runAction("Removing link…") {
            try svc.removeJoinLink(path: targetPath, role: selectedRole, keepContributors: keepContributors)
        }
        if errorMessage == nil {
            statusMessage = keepContributors.isEmpty ? "Link removed" : "Link removed; editors kept"
        }
    }

    @MainActor private func promoteContributor(_ contributor: DriveShareLinkContributor) async {
        let svc = service
        let targetPath = path
        let contributorId = contributor.profileId
        await runAction("Adding editor…") {
            try svc.promoteLinkContributor(path: targetPath, contributorProfileId: contributorId)
        }
        if errorMessage == nil { statusMessage = "\(contributor.displayName) is now an editor" }
    }

    @MainActor private func searchPeople() async {
        let trimmed = personKey.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            personSuggestions = []
            searchingPeople = false
            return
        }
        searchingPeople = true
        try? await Task.sleep(nanoseconds: 200_000_000)
        guard !Task.isCancelled else { return }
        let svc = service
        let results = (try? await Task.detached(priority: .userInitiated) {
            try svc.searchPeople(query: trimmed, limit: 6)
        }.value) ?? []
        guard !Task.isCancelled else { return }
        searchingPeople = false
        personSuggestions = results
    }

    @MainActor private func addPerson(key overrideKey: String? = nil, displayName: String = "") async {
        let svc = service
        let targetPath = path
        let key = (overrideKey ?? personKey).trimmingCharacters(in: .whitespacesAndNewlines)
        let role = personRole
        await runAction("Finding person and granting access…") {
            try svc.addPerson(path: targetPath, pubkey: key, role: role, displayName: displayName)
        }
        if errorMessage == nil {
            personKey = ""
            personSuggestions = []
            statusMessage = displayName.isEmpty ? "Person added" : "Added \(displayName)"
        }
    }

    @MainActor private func changeRole(_ member: DriveShareMember, role: String) async {
        let svc = service
        let targetPath = path
        let memberId = member.profileId
        await runAction("Updating role…") {
            try svc.setMemberRole(path: targetPath, memberProfileId: memberId, role: role)
        }
    }

    @MainActor private func removeMember(_ member: DriveShareMember) async {
        let svc = service
        let targetPath = path
        let memberId = member.profileId
        await runAction("Removing person…") {
            try svc.removeMember(path: targetPath, memberProfileId: memberId)
        }
    }

    @MainActor private func updateLinkAccess(_ access: String) async {
        let svc = service
        let targetPath = path
        await runAction(access == "off" ? "Turning link off…" : "Publishing link…") {
            try svc.setLinkAccess(path: targetPath, access: access)
        }
        if errorMessage == nil, access != "off", let url = info?.linkUrl, !url.isEmpty {
            model.copyToClipboard(url, feedback: "Link copied")
            statusMessage = "Link ready and copied"
        }
    }

    @MainActor private func publishAndCopyLink() async {
        let svc = service
        let targetPath = path
        busyMessage = "Uploading snapshot…"
        errorMessage = nil
        do {
            let url = try await Task.detached(priority: .userInitiated) {
                try svc.publishCopyLink(path: targetPath)
            }.value
            publishedCopyLink = url
            model.copyToClipboard(url, feedback: "Read-only link copied")
            statusMessage = "Read-only link copied"
        } catch {
            errorMessage = error.localizedDescription
        }
        busyMessage = nil
    }
}
