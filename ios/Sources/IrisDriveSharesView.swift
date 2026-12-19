import SwiftUI

struct SharesView: View {
    @ObservedObject var model: IrisDriveMobileModel

    private enum TaskPage: Hashable { case create, join }
    @State private var task: TaskPage?
    @State private var handledRequest: UInt64 = 0
    @State private var createdShare: IrisDriveShare?

    var body: some View {
        Form {
            if !model.pendingShareJoins.isEmpty {
                Section("Waiting for access") {
                    PendingShareJoinRows(joins: model.pendingShareJoins) { join in
                        model.cancelShareJoin(shareId: join.shareId)
                    }
                }
            }
            Section(model.navigation.first(where: { $0.id == .shares })?.summary ?? "") {
                if model.shares.isEmpty && model.pendingShareJoins.isEmpty {
                    Text("No shared folders").foregroundStyle(.secondary)
                }
                ForEach(model.shares) { share in
                    NavigationLink {
                        ShareDetails(model: model, shareId: share.shareId)
                    } label: {
                        HStack {
                            Image(systemName: "folder.fill").foregroundStyle(.tint)
                            VStack(alignment: .leading) {
                                Text(shareDisplayName(share))
                                Text(share.row?.summary ?? "").font(.caption).foregroundStyle(.secondary)
                                if let notice = share.row?.notice, !notice.isEmpty {
                                    Label(notice, systemImage: "exclamationmark.triangle.fill")
                                        .font(.caption).foregroundStyle(.orange)
                                }
                            }
                        }
                    }
                }
            }
        }
        .navigationTitle("Shares")
        .toolbar {
            Button("Join") { task = .join }
            Button("New share") { task = .create }
        }
        .navigationDestination(item: $task) { page in
            switch page {
            case .create: createForm
            case .join: joinForm
            }
        }
        .sheet(item: $createdShare) { share in
            if !share.location.isEmpty {
                IrisDriveItemShareSheet(model: model, path: share.location)
            } else {
                ShareLinkSheet(model: model, share: share)
            }
        }
        .onAppear {
            if let id = model.shareSheetShareId {
                createdShare = model.shares.first { $0.shareId == id }
                model.shareSheetShareId = nil
            } else if model.shareDialogRequestId > 0 {
                revealRequestedAction()
            }
        }
        .onChange(of: model.shareDialogRequestId) { _, _ in revealRequestedAction() }
    }

    private var createForm: some View {
        Form {
            TextField("Folder in My Drive", text: $model.shareSourceInput)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .onSubmit { createShare() }
                .accessibilityIdentifier("shareSourceInput")
            if !model.shareableFolders.isEmpty {
                Menu {
                    ForEach(model.shareableFolders.prefix(200), id: \.self) { folder in
                        Button(folder) { model.shareSourceInput = folder }
                    }
                } label: {
                    Label("Choose folder", systemImage: "folder.fill")
                }
                .accessibilityIdentifier("shareFolderMenu")
            }
            Button {
                createShare()
            } label: {
                Label("Create Shared Folder", systemImage: "plus")
            }
            .disabled(model.shareSourceInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            .accessibilityIdentifier("createShareButton")
        }
        .navigationTitle("New share")
        .navigationBarTitleDisplayMode(.inline)
    }

    private func createShare() {
        model.createShare()
        if model.shareSheetShareId != nil { task = nil }
    }

    private var joinForm: some View {
        Form {
            TextField("Paste a drive.iris.to or share link", text: $model.shareInviteInput)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .onSubmit { openOrJoinLink() }
                .accessibilityIdentifier("shareInviteInput")
            let trimmedLink = model.shareInviteInput.trimmingCharacters(in: .whitespacesAndNewlines)
            Button {
                openOrJoinLink()
            } label: {
                Label("Open in Drive", systemImage: "tray.and.arrow.down.fill")
            }
            .disabled(trimmedLink.isEmpty)
            .accessibilityIdentifier("acceptShareInviteButton")
            if trimmedLink.lowercased().hasPrefix("https://") || trimmedLink.lowercased().hasPrefix("http://") {
                Button {
                    model.openInExternalBrowser(trimmedLink)
                } label: {
                    Label("Open in browser", systemImage: "safari.fill")
                }
                .accessibilityIdentifier("openShareLinkInBrowserButton")
            }
        }
        .navigationTitle("Join a shared folder")
        .navigationBarTitleDisplayMode(.inline)
    }

    private func openOrJoinLink() {
        let trimmed = model.shareInviteInput.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        task = nil
        let classified = IrisDriveNativeLinkInput.classify(trimmed)
        if classified.kind == "nhash_file" || classified.kind == "mutable_file" {
            model.shareInviteInput = ""
            model.openContentLink(classified)
            return
        }
        model.acceptShareInvite()
    }

    private func revealRequestedAction() {
        guard handledRequest != model.shareDialogRequestId else { return }
        handledRequest = model.shareDialogRequestId
        if !model.shareInviteInput.isEmpty { task = .join }
        else if !model.shareSourceInput.isEmpty { task = .create }
    }
}

private struct ShareDetails: View {
    @ObservedObject var model: IrisDriveMobileModel
    let shareId: String
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        Form {
            if let share = model.shares.first(where: { $0.shareId == shareId }) {
                ShareAccess(model: model, share: share)
            }
        }
        .navigationTitle(model.shares.first(where: { $0.shareId == shareId }).map(shareDisplayName) ?? "Shares")
        .navigationBarTitleDisplayMode(.inline)
        .onChange(of: model.shares.contains { $0.shareId == shareId }) { _, exists in
            if !exists { dismiss() }
        }
    }
}

private struct ShareAccess: View {
    @ObservedObject var model: IrisDriveMobileModel
    let share: IrisDriveShare
    @State private var showingInvite = false
    @State private var revokeTarget: IrisDriveShareMember?
    @State private var showingDeleteShare = false

    var body: some View {
        Section {
            Text(share.row?.summary ?? "").foregroundStyle(.secondary)
            if let notice = share.row?.notice, !notice.isEmpty {
                Label(notice, systemImage: "exclamationmark.triangle.fill").foregroundStyle(.orange)
            }
            HStack {
                if let title = share.row?.add {
                    Button {
                        model.addShareShortcut(shareId: share.shareId, displayName: shareDisplayName(share))
                    } label: {
                        Label(title, systemImage: "plus.rectangle.on.folder")
                    }
                    .accessibilityIdentifier("addShareToMyDrive")
                } else if let title = share.row?.open {
                    Button {
                        model.openShareFolder(share)
                    } label: {
                        Label(title, systemImage: "folder.fill")
                    }
                }
                if share.canAdmin {
                    Button {
                        showingInvite = true
                    } label: {
                        Label("Share", systemImage: "link")
                    }
                }
                Menu {
                    if let title = share.row?.remove {
                        Button(title) {
                            model.removeShareFromMyDrive(shareId: share.shareId)
                        }
                    }
                    if let title = share.row?.repair {
                        Button(title) { model.repairShareWraps(shareId: share.shareId) }
                    }
                    if let title = share.row?.exit {
                        Button(title + "…", role: .destructive) { showingDeleteShare = true }
                    }
                } label: {
                    Label("More", systemImage: "ellipsis.circle.fill")
                        .labelStyle(.iconOnly)
                }
                .accessibilityIdentifier("shareMoreMenu")
            }
            .buttonStyle(.bordered)
        }
        Section("People and access") {
            ForEach(share.members) { member in
                HStack {
                    DrivePersonLabel(person: member.person, name: member.name, detail: member.detail)
                    Spacer()
                    if member.canRevoke {
                        Button(role: .destructive) {
                            revokeTarget = member
                        } label: {
                            Label("Remove", systemImage: "person.fill.xmark")
                        }
                        .labelStyle(.iconOnly)
                    }
                }
            }
            ForEach(share.pendingInvites) { invite in
                DrivePersonLabel(person: invite.person, name: pendingInviteDisplayName(invite),
                                 detail: pendingInviteMetadata(invite))
            }
        }
        .sheet(isPresented: $showingInvite) {
            if !share.location.isEmpty {
                IrisDriveItemShareSheet(model: model, path: share.location)
            } else {
                ShareLinkSheet(model: model, share: share)
            }
        }
        .alert(
            "Remove access?",
            isPresented: Binding(
                get: { revokeTarget != nil },
                set: { presented in
                    if !presented {
                        revokeTarget = nil
                    }
                }
            ),
            presenting: revokeTarget
        ) { member in
            Button("Remove", role: .destructive) {
                model.revokeShareMember(shareId: share.shareId, profileId: member.profileId)
                revokeTarget = nil
            }
            Button("Cancel", role: .cancel) {
                revokeTarget = nil
            }
        } message: { member in
            Text("\(member.name) will no longer get changes to “\(shareDisplayName(share))”.")
        }
        .alert(share.owned ? "Stop sharing?" : "Leave shared folder?", isPresented: $showingDeleteShare) {
            Button(share.owned ? "Stop Sharing" : "Leave", role: .destructive) {
                model.deleteShare(shareId: share.shareId)
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text(share.owned
                ? "“\(shareDisplayName(share))” stays in your My Drive. People you shared it with keep what they have and get no further changes."
                : "“\(shareDisplayName(share))” is removed from this device. You can join again with a link.")
        }
    }
}

private func shareDisplayName(_ share: IrisDriveShare) -> String {
    share.displayName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        ? "Shared folder"
        : share.displayName
}

private func pendingInviteDisplayName(_ invite: IrisDrivePendingShareInvite) -> String {
    invite.displayName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        ? "Pending contact"
        : invite.displayName
}

private func pendingInviteMetadata(_ invite: IrisDrivePendingShareInvite) -> String {
    [
        invite.roleLabel.isEmpty ? invite.role : invite.roleLabel,
        invite.statusLabel.isEmpty ? invite.status : invite.statusLabel,
    ].joined(separator: " | ")
}
