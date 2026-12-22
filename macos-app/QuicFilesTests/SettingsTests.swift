import AppKit
import SwiftUI
import Testing
@testable import QuicFiles

struct SettingsTests {
    /// Settings ▸ Direct opened while the service is away: it fills in once the service is there.
    @Test(.timeLimit(.minutes(1))) func directFillsInOnceTheServiceIsThere() async throws {
        let store = ShareStore(persistHistory: false)
        store.connect = { throw DaemonError.message("not yet") }
        let view = SettingsView(tab: .direct)
            .environment(store)
            .environment(UpdateStore.forThisApp(isTesting: true))
        let host = NSHostingView(rootView: view)
        let window = NSWindow(contentRect: .zero, styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        host.frame = NSRect(origin: .zero, size: host.fittingSize)
        func shows(_ text: String) -> Bool {
            func holds(_ view: NSView) -> Bool {
                (view as? NSTextField)?.stringValue == text || view.subviews.contains(where: holds)
            }
            host.layoutSubtreeIfNeeded()
            return holds(host)
        }
        try await Task.sleep(for: .milliseconds(500))
        #expect(!shows("Alex's Mac"))

        store.direct.reconcile(contacts: [], pairings: [], me: MeInfo(
            name: "Alex's Mac", port: 41000, public: nil, receiveDir: "/Users/me/Downloads"
        ))
        store.markReadyForPreview()
        for _ in 0..<50 where !shows("Alex's Mac") {
            try await Task.sleep(for: .milliseconds(100))
        }
        #expect(shows("Alex's Mac"))
        window.close()
    }
}
