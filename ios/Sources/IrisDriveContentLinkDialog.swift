import SwiftUI

extension View {
    func contentLinkConfirmationDialog(
        model: IrisDriveMobileModel,
        enabled: Bool = true
    ) -> some View {
        sheet(item: Binding(
            get: { enabled ? model.pendingContentLink : nil },
            set: { value in
                if value == nil, enabled {
                    model.cancelPendingContentLink()
                }
            }
        )) { pending in
            IrisDriveRemoteLinkSheet(model: model, linkInput: pending.linkInput)
        }
    }
}
