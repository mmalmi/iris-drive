import SwiftUI

extension IrisDriveMobileModel {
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

    func approvePendingDevice() {
        guard let request = pendingDeviceApprovalRequest else { return }
        pendingDeviceApprovalRequest = nil
        Task { await approveDevice(request: request, label: "") }
    }
}

extension View {
    func deviceApprovalConfirmationDialog(
        model: IrisDriveMobileModel,
        enabled: Bool = true
    ) -> some View {
        alert(
            "Approve this device?",
            isPresented: Binding(
                get: { enabled && model.pendingDeviceApprovalRequest != nil },
                set: { if !$0, enabled { model.cancelDeviceApprovalConfirmation() } }
            )
        ) {
            Button("Cancel", role: .cancel) {
                model.cancelDeviceApprovalConfirmation()
            }
            Button("Approve") {
                model.approvePendingDevice()
            }
        } message: {
            Text("This will add the joining device to Iris Drive.")
        }
    }
}
