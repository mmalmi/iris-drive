import SwiftUI

extension View {
    func contentLinkConfirmationDialog(model: IrisDriveMobileModel) -> some View {
        sheet(item: Binding(
            get: { model.pendingContentLink },
            set: { value in
                if value == nil {
                    model.cancelPendingContentLink()
                }
            }
        )) { pending in
            IrisDriveRemoteLinkSheet(model: model, linkInput: pending.linkInput)
        }
    }
}
