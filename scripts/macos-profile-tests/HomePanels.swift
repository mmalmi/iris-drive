import AppKit
import SwiftUI
import Vision

/// Check the visible labels even when a temporary loss of the gateway disables
/// a button. An offscreen host exercises the production views without focus or AX permissions.
@MainActor
func checkHomePanels() throws {
    _ = NSApplication.shared
    NSApp.setActivationPolicy(.accessory)
    let frame = NSRect(x: 0, y: 0, width: 580, height: 440)
    let window = NSWindow(contentRect: frame, styleMask: [.borderless], backing: .buffered, defer: false)
    func labels<V: View>(_ view: V) throws -> String {
        let host = NSHostingView(rootView: view.frame(width: frame.width, height: frame.height).background(Color.white)
            .environment(\.locale, Locale(identifier: "en_US")).environment(\.colorScheme, .light))
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        guard let bitmap = host.bitmapImageRepForCachingDisplay(in: host.bounds) else { fatalError("Missing offscreen bitmap") }
        host.cacheDisplay(in: host.bounds, to: bitmap)
        guard let image = bitmap.cgImage else { fatalError("Missing rendered panel") }
        let request = VNRecognizeTextRequest()
        request.recognitionLanguages = ["en-US"]
        try VNImageRequestHandler(cgImage: image).perform([request])
        return (request.results ?? []).compactMap { $0.topCandidates(1).first?.string }.joined(separator: "\n")
    }

    for ready in [true, false, true] {
        let text = try labels(VStack {
            DriveHomeActions(openingFinder: false, appsAvailable: ready, openFinder: {}, openApps: {}, openWeb: {})
        })
        for title in ["Open in Finder", "Open Iris Apps", "View on drive.iris.to"] {
            check(text.contains(title), "Missing home action '\(title)' when gateway ready=\(ready). Rendered: \(text)")
        }
    }
    let failure = try labels(StartupLoadingPanelView(showLabel: true,
        phase: .failed(reason: "Permission denied", migrating: true), retry: {}, chooseFolder: {}))
    for title in ["Permission denied", "Try Again", "Choose Previous Drive Folder"] {
        check(failure.contains(title), "Missing migration recovery control '\(title)'. Rendered: \(failure)")
    }
    check(!failure.contains("Loading"), "A failed migration still shows Loading")
    print("Home panels passed: three stable actions across gateway changes and visible migration recovery")
}
