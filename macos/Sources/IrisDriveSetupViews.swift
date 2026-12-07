import SwiftUI

struct MacLogoutButton<Label: View>: View {
    let onConfirm: () -> Void
    @ViewBuilder let label: () -> Label
    @State private var showingConfirmation = false

    var body: some View {
        Button(role: .destructive) { showingConfirmation = true } label: { label() }
            .confirmationDialog("Log out of Iris Drive on this Mac?", isPresented: $showingConfirmation, titleVisibility: .visible) {
                Button("Log Out", role: .destructive, action: onConfirm)
                Button("Cancel", role: .cancel) {}
            }
    }
}

struct RevokedDeviceSetupView: View {
    @ObservedObject var status: IrisDriveStatus
    let controller: AppDelegate

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Device removed")
                .font(.title2.weight(.semibold))
            Text("This device no longer has access to Iris Drive.")
                .foregroundStyle(.secondary)
            if let device = status.deviceNpub, !device.isEmpty {
                keyedValue("Current Device ID", device)
            }
            if status.deviceNpub?.isEmpty == false {
                IrisDriveCopyButton(
                    title: "Copy Device ID",
                    systemImage: "doc.on.doc",
                    fillsWidth: true
                ) {
                    controller.copyDeviceKey()
                }
                .buttonStyle(.bordered)
            }
            MacLogoutButton(onConfirm: controller.logout) {
                buttonLabel("Log out", systemImage: "rectangle.portrait.and.arrow.right")
            }
            .buttonStyle(.bordered)
        }
    }

    private func keyedValue(_ title: String, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title)
                .font(.caption)
                .foregroundStyle(.secondary)
            Text(value)
                .font(.system(.caption, design: .monospaced))
                .lineLimit(2)
                .textSelection(.enabled)
        }
    }

    private func buttonLabel(_ title: String, systemImage: String) -> some View {
        HStack(spacing: 8) {
            Image(systemName: systemImage)
                .frame(width: 18)
            Text(title)
        }
        .frame(maxWidth: .infinity, minHeight: setupButtonMinHeight)
        .contentShape(Rectangle())
    }
}

struct AwaitingApprovalSetupView: View {
    @State private var showingCancelRequest = false
    @ObservedObject var status: IrisDriveStatus
    let controller: AppDelegate
    let openRecoveryPhrase: () -> Void
    let openSecretKey: () -> Void
    let openSigner: () -> Void

    private var requestURL: String? {
        guard let request = status.appKeyLinkRequestURL?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              !request.isEmpty
        else {
            return nil
        }
        return request
    }

    var body: some View {
        VStack(alignment: .center, spacing: 16) {
            ZStack {
                HStack {
                    Button {
                        showingCancelRequest = true
                    } label: {
                        Label("Back", systemImage: "chevron.left")
                    }
                    .buttonStyle(.borderless)
                    .accessibilityIdentifier("awaitingApprovalBack")
                    .confirmationDialog(
                        "Cancel this sign-in request?",
                        isPresented: $showingCancelRequest,
                        titleVisibility: .visible
                    ) {
                        Button("Cancel request", role: .destructive) { controller.logout() }
                        Button("Keep waiting", role: .cancel) {}
                    }
                    Spacer()
                }
                Text("Waiting for approval")
                    .font(.title2.weight(.semibold))
            }
            Text("Scan with a signed-in device, or sign in another way.")
                .font(.callout)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)

            HStack(alignment: .center, spacing: 28) {
                if let requestURL {
                    IrisDriveQRCodeView(value: requestURL)
                        .frame(width: 216, height: 216)
                }
                VStack(spacing: 10) {
                    if requestURL != nil {
                        IrisDriveCopyButton(
                            title: "Copy Request Link",
                            systemImage: "link",
                            fillsWidth: true
                        ) {
                            controller.copyAppKeyLinkRequest()
                        }
                        .buttonStyle(.borderedProminent)
                        Divider()
                            .padding(.vertical, 2)
                    }
                    Button(action: openRecoveryPhrase) {
                        actionLabel("Restore from recovery phrase", systemImage: "text.badge.checkmark")
                    }
                    .buttonStyle(.bordered)
                    Button(action: openSigner) {
                        actionLabel("Sign in with remote signer", systemImage: "signature")
                    }
                    .accessibilityIdentifier("openRemoteSigner")
                    .buttonStyle(.bordered)
                    Button(action: openSecretKey) {
                        actionLabel("Restore from secret key", systemImage: "key")
                    }
                    .buttonStyle(.bordered)
                }
                .frame(width: 268)
            }
            .frame(maxWidth: .infinity, alignment: .center)
        }
    }

    private func actionLabel(_ title: String, systemImage: String) -> some View {
        HStack(spacing: 8) {
            Image(systemName: systemImage)
                .frame(width: 18)
            Text(title)
        }
        .frame(maxWidth: .infinity, minHeight: setupButtonMinHeight)
        .contentShape(Rectangle())
    }
}

struct DriveCredentialSetupFields: View {
    let signer: Bool
    let controller: AppDelegate
    @State private var input = ""
    @State private var submitted = false
    private var valid: Bool {
        let value = input.trimmingCharacters(in: .whitespacesAndNewlines)
        return !value.isEmpty && (!signer || value.hasPrefix("bunker://"))
    }

    private func submit() {
        guard valid else { return }
        submitted = true
        controller.restoreProfile(recoverySecret: input)
    }

    var body: some View {
        SecureField(signer ? "Signer connection link (bunker://…)" : "nsec1... or hex secret key", text: $input)
            .accessibilityIdentifier(signer ? "remoteSignerInput" : "restoreSecretKeyInput")
            .onSubmit(submit)
        IrisDriveCopyButton(title: signer ? "Connect signer" : "Restore", fillsWidth: true, action: submit)
            .accessibilityIdentifier(signer ? "remoteSignerSubmit" : "restoreSecretKeySubmit")
            .buttonStyle(.borderedProminent)
            .disabled(!valid)
        if signer && submitted {
            Button("Open signer") { controller.signerInteraction(cancel: false) }
                .onDisappear { controller.signerInteraction(cancel: true) }
        }
    }
}

extension AppDelegate {
    func signerInteraction(cancel: Bool) {
        let method = cancel ? "cancel_signer_recovery" : "signer_approval_link"
        let json = desktopCore.dispatchJson("{\"type\":\"\(method)\"}")
        guard !cancel else { return }
        if let object = try? JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any],
           let value = object["signer_approval_url"] as? String, let url = URL(string: value), url.scheme == "https" {
            NSWorkspace.shared.open(url)
        } else {
            updateStatus("Check your signer for an approval request")
        }
    }
}
