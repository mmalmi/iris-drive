import AppKit
import SwiftUI

/// Observe the production controls after SwiftUI resolves the conditional body.
private struct ActionCountLayout: Layout {
    let count: Binding<Int>

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        count.wrappedValue = subviews.count
        let sizes = subviews.map { $0.sizeThatFits(.unspecified) }
        return CGSize(width: sizes.map(\.width).max() ?? 0, height: sizes.reduce(0) { $0 + $1.height })
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var top = bounds.minY
        for subview in subviews {
            let size = subview.sizeThatFits(.unspecified)
            subview.place(at: CGPoint(x: bounds.minX, y: top), anchor: .topLeading, proposal: ProposedViewSize(size))
            top += size.height
        }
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
            DriveHomeActions(openingFinder: false, appsAvailable: ready, openFinder: {}, openApps: {}, openWeb: {}, openMirrors: {})
        })
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        _ = host.fittingSize
        check(count == 4, "Expected direct Finder, mirrored folders, web and Iris Apps buttons with gateway ready=\(ready), got \(count)")
    }
    print("Home actions passed with and without a ready gateway")
}
