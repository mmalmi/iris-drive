import SwiftUI

struct DeviceApprovalNotice: Identifiable, Equatable {
    let id = UUID()
    let title: String
    let message: String
}

func irisDriveShouldDeferIncomingURL(stateLoaded: Bool) -> Bool {
    !stateLoaded
}

func irisDriveShouldPresentDeviceApprovalAlert(
    enabled: Bool,
    sceneActive: Bool,
    stateLoaded: Bool,
    hasPendingRequest: Bool
) -> Bool {
    enabled && sceneActive && stateLoaded && hasPendingRequest
}

extension IrisDriveMobileModel {
    func handleIncomingDeviceApproval(url: URL, linkInput: NativeLinkInputClassification) {
        webRoute = nil
        pendingContentLink = nil
        if canAdminProfile, linkInput.isComplete {
            deviceApprovalNotice = nil
            requestDeviceApprovalConfirmation(url.absoluteString)
            return
        }
        let title = canAdminProfile ? "Invalid device invite" : "Open on a profile admin"
        let detail = canAdminProfile
            ? (linkInput.error.isEmpty ? url.absoluteString : linkInput.error)
            : "Open this request on a profile admin device, or scan an invite link to join."
        statusTitle = title
        statusDetail = detail
        deviceApprovalNotice = DeviceApprovalNotice(title: title, message: detail)
    }

    func processDeferredIncomingURLIfNeeded() {
        guard stateLoaded, let url = deferredIncomingURL else { return }
        deferredIncomingURL = nil
        handle(url: url)
    }

    func requestDeviceApprovalConfirmation(_ request: String) {
        let request = request.trimmingCharacters(in: .whitespacesAndNewlines)
        guard canAdminProfile, IrisDriveNativeLinkInput.isCompleteDeviceApproval(request) else {
            return
        }
        pendingDeviceApprovalRequest = request
    }

    func cancelDeviceApprovalConfirmation() {
        pendingDeviceApprovalRequest = nil
    }

    func dismissDeviceApprovalNotice() {
        deviceApprovalNotice = nil
    }

    func approvePendingDevice() {
        guard let request = pendingDeviceApprovalRequest else { return }
        pendingDeviceApprovalRequest = nil
        Task { await approveDevice(request: request, label: "") }
    }
}

private struct DeviceApprovalPresentationKey: Equatable {
    let enabled: Bool
    let sceneActive: Bool
    let stateLoaded: Bool
    let request: String?
    let noticeId: UUID?
}

private struct DeviceApprovalConfirmationModifier: ViewModifier {
    @ObservedObject var model: IrisDriveMobileModel
    let enabled: Bool
    @Environment(\.scenePhase) private var scenePhase
    @State private var presentingApproval = false
    @State private var presentingNotice = false

    private var presentationKey: DeviceApprovalPresentationKey {
        DeviceApprovalPresentationKey(
            enabled: enabled,
            sceneActive: scenePhase == .active,
            stateLoaded: model.stateLoaded,
            request: model.pendingDeviceApprovalRequest,
            noticeId: model.deviceApprovalNotice?.id
        )
    }

    func body(content: Content) -> some View {
        content
            .background(
                Color.clear
                    .alert("Approve this device?", isPresented: $presentingApproval) {
                        Button("Cancel", role: .cancel) {
                            model.cancelDeviceApprovalConfirmation()
                        }
                        Button("Approve") {
                            model.approvePendingDevice()
                        }
                    } message: {
                        Text("This will add the joining device to Iris Drive.")
                    }
                    .alert(
                        model.deviceApprovalNotice?.title ?? "Device approval",
                        isPresented: $presentingNotice
                    ) {
                        Button("OK", role: .cancel) {
                            model.dismissDeviceApprovalNotice()
                        }
                    } message: {
                        Text(model.deviceApprovalNotice?.message ?? "")
                    }
            )
            .task(id: presentationKey) {
                let shouldShowApproval = irisDriveShouldPresentDeviceApprovalAlert(
                    enabled: enabled,
                    sceneActive: scenePhase == .active,
                    stateLoaded: model.stateLoaded,
                    hasPendingRequest: model.pendingDeviceApprovalRequest != nil
                )
                let shouldShowNotice = enabled
                    && scenePhase == .active
                    && model.stateLoaded
                    && !shouldShowApproval
                    && model.deviceApprovalNotice != nil

                if !shouldShowApproval {
                    presentingApproval = false
                }
                if !shouldShowNotice {
                    presentingNotice = false
                }
                guard shouldShowApproval || shouldShowNotice else { return }
                // Yield past cold-launch view transitions or simultaneous modal
                // dismissals so UIKit presents the alert on the active window.
                await Task.yield()
                guard !Task.isCancelled else { return }
                if shouldShowApproval {
                    presentingApproval = true
                } else if shouldShowNotice {
                    presentingNotice = true
                }
            }
    }
}

extension View {
    func deviceApprovalConfirmationDialog(
        model: IrisDriveMobileModel,
        enabled: Bool = true
    ) -> some View {
        modifier(DeviceApprovalConfirmationModifier(model: model, enabled: enabled))
    }
}
