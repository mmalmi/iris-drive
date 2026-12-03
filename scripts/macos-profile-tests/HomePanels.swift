import AppKit
import SwiftUI

/// Observe the production controls after SwiftUI resolves the conditional body.
private struct ActionCountLayout: Layout {
    let count: Binding<Int>
    private let stack = VStackLayout()

    func makeCache(subviews: Subviews) -> VStackLayout.Cache {
        stack.makeCache(subviews: subviews)
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout VStackLayout.Cache) -> CGSize {
        count.wrappedValue = subviews.count
        return stack.sizeThatFits(proposal: proposal, subviews: subviews, cache: &cache)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout VStackLayout.Cache) {
        stack.placeSubviews(in: bounds, proposal: proposal, subviews: subviews, cache: &cache)
    }
}

@MainActor
func checkHomePanels() {
    _ = NSApplication.shared
    NSApp.setActivationPolicy(.accessory)
    let frame = NSRect(x: 0, y: 0, width: 580, height: 440)
    let window = NSWindow(contentRect: frame, styleMask: [.borderless], backing: .buffered, defer: false)
    for ready in [true, false, true] {
        var count = 0
        let host = NSHostingView(rootView: ActionCountLayout(count: Binding(get: { count }, set: { count = $0 })) {
            DriveHomeActions(openingFinder: false, appsAvailable: ready, openFinder: {}, openApps: {}, openWeb: {})
        })
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        _ = host.fittingSize
        check(count == 3, "Expected three home controls with gateway ready=\(ready), got \(count)")
    }
    print("Home panels passed: three controls with and without a ready gateway")
}
