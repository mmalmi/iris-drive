import SwiftUI
import UIKit

extension IrisDriveMobileModel {
    var lastShareInvite: String {
        lastState?.ui.lastShareInvite ?? ""
    }

    /// Folders this phone asked to join and is waiting to be let into.
    var pendingShareJoins: [NativePendingShareJoin] {
        lastState?.ui.pendingShareJoins ?? []
    }

    /// Read the selected link, or create it when requested.
    func shareLink(shareId: String, role: String, create: Bool = false) -> String {
        dispatch(["type": create ? "create_share_join_link" : "get_share_join_link", "share_id": shareId, "role": role])
        return lastShareInvite
    }

    /// My Drive folders a share can start from.
    var shareableFolders: [String] {
        lastState?.ui.shareableFolders ?? []
    }

    /// Take a shared folder out of My Drive on this phone; access stays.
    func removeShareFromMyDrive(shareId: String) {
        dispatch(["type": "remove_share_shortcuts", "share_id": shareId])
    }

    func cancelShareJoin(shareId: String) {
        dispatch(["type": "cancel_share_join", "share_id": shareId])
    }

    func removeShareLink(shareId: String, role: String) async -> Bool {
        let state = await dispatchInBackground(
            ["type": "remove_share_join_link", "share_id": shareId, "role": role],
            invalidatePendingState: true
        )
        return state?.error.isEmpty == true
    }

    /// drive.iris.to join and invite links open Shares with the link ready to join.
    func handleShareLink(_ linkInput: NativeLinkInputClassification, url: URL) -> Bool {
        guard linkInput.kind == "share_join" || linkInput.kind == "share_invite" else { return false }
        guestJoinName = linkInput.isValid && linkInput.guest == true ? linkInput.shareDisplayName : nil
        shareInviteInput = url.absoluteString
        shareDialogRequestId &+= 1
        let name = linkInput.shareDisplayName.isEmpty ? "this shared folder" : "“\(linkInput.shareDisplayName)”"
        statusTitle = linkInput.isValid ? "Join \(name)?" : "This link is not valid"
        statusDetail = linkInput.isValid ? "Open this link to access the shared item." : linkInput.error
        return true
    }
}

/// Manage the independent guest links for this shared item.
struct ShareLinkSheet: View {
    @ObservedObject var model: IrisDriveMobileModel
    let share: IrisDriveShare
    @Environment(\.dismiss) private var dismiss
    @State private var role = "reader"
    @State private var link = ""
    @State private var removing = false

    var body: some View {
        NavigationStack {
            Form {
                Section {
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
                    .accessibilityIdentifier("shareLinkRole")
                } footer: {
                    Text("Each link works in a browser or Drive while your device is offline.")
                }
                Section {
                    if let url = URL(string: link), !link.isEmpty {
                        ShareLink(item: url) {
                            Label("Send link", systemImage: "square.and.arrow.up")
                        }
                        .accessibilityIdentifier("shareLinkSend")
                        Button {
                            model.copyToClipboard(link, feedback: "Link copied")
                        } label: {
                            Label("Copy link", systemImage: "link")
                        }
                        .accessibilityIdentifier("shareLinkCopy")
                    } else {
                        Button("Create link") { link = model.shareLink(shareId: share.shareId, role: role, create: true) }
                            .accessibilityIdentifier("shareLinkCreate")
                    }
                }
                if share.members.count > 1 {
                    Section("People") {
                        ForEach(share.members.filter { $0.status != "revoked" }) { member in
                            LabeledContent(
                                member.profileId == model.localProfileId ? "You" : (member.displayName.isEmpty ? "Someone" : member.displayName),
                                value: member.roleLabel.isEmpty ? member.role : member.roleLabel
                            )
                        }
                    }
                }
                if !link.isEmpty {
                    Button("Remove link", role: .destructive) {
                        removing = true
                        Task {
                            if await model.removeShareLink(shareId: share.shareId, role: role) {
                                link = ""
                            }
                            removing = false
                        }
                    }
                }
            }
            .disabled(removing)
            .navigationTitle("Share “\(share.displayName.isEmpty ? "Shared folder" : share.displayName)”")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { dismiss() }
                }
            }
            .onAppear { link = model.shareLink(shareId: share.shareId, role: role) }
            .onChange(of: role) { _, newRole in
                link = model.shareLink(shareId: share.shareId, role: newRole)
            }
        }
    }
}

struct PendingShareJoinRows: View {
    let joins: [NativePendingShareJoin]
    let onCancel: (NativePendingShareJoin) -> Void

    var body: some View {
        ForEach(joins) { join in
            HStack(spacing: 12) {
                ProgressView()
                VStack(alignment: .leading, spacing: 2) {
                    Text("Waiting to join “\(join.displayName)”")
                    Text("Drive checks your access when it syncs.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
            .accessibilityIdentifier("pendingShareJoin")
            .swipeActions {
                Button("Cancel", role: .destructive) { onCancel(join) }
            }
        }
    }
}
