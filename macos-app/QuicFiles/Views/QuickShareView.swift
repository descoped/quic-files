import AppKit
import SwiftUI

/// The small window a file from the Finder opens: the share's options, then its link.
struct QuickShareView: View {
    @Environment(ShareStore.self) private var store
    let item: URL
    /// How many more items were selected in the Finder; only the first is shared.
    let alsoSelected: Int
    let close: () -> Void
    @State private var created: ShareInfo?

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let created {
                if let ended = store.ended.first(where: { $0.id == created.id }) {
                    // Stopped here or elsewhere, downloaded, expired, locked or failed: the link no longer works.
                    Label("Sharing ended", systemImage: "stop.circle.fill")
                        .font(.headline)
                        .foregroundStyle(.secondary)
                    Text("\(created.name): the link no longer works. \(ended.reason.sentence)")
                        .font(.callout)
                        .fixedSize(horizontal: false, vertical: true)
                } else {
                    // Running; or, while the service connection reloads, briefly missing from the list.
                    let share = store.shares.first { $0.id == created.id } ?? created
                    Label(
                        share.curl == nil ? "The link is on your clipboard" : "The curl command is on your clipboard",
                        systemImage: "checkmark.circle.fill"
                    )
                        .font(.headline)
                        .foregroundStyle(.green)
                    ShareRow(share: share)
                    Text("You can close this window: the share keeps running, and the menu bar icon shows how it goes.")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                HStack {
                    Spacer()
                    Button("Done", action: close)
                        .keyboardShortcut(.defaultAction)
                }
            } else {
                if alsoSelected > 0 {
                    Text(
                        "Only \(item.lastPathComponent) is shared, not the \(alsoSelected) other "
                            + "item\(alsoSelected == 1 ? "" : "s") selected. To send several, put them in a folder "
                            + "and share the folder."
                    )
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                }
                NewShareView(item: Binding(get: { item }, set: { if $0 == nil { close() } })) { created = $0 }
            }
        }
        .padding(16)
        .frame(width: 420)
    }
}

/// Opens one "Share with Link" window per file the Finder hands over, and keeps each until it closes.
final class QuickShareWindows: NSObject, NSWindowDelegate {
    private let store: ShareStore
    private var open: [NSWindow] = []

    init(store: ShareStore) {
        self.store = store
    }

    func open(_ item: URL, alsoSelected: Int) {
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 420, height: 300),
            styleMask: [.titled, .closable], backing: .buffered, defer: false
        )
        window.title = "Share with Link"
        window.isReleasedWhenClosed = false
        window.delegate = self
        let view = QuickShareView(item: item, alsoSelected: alsoSelected) { [weak window] in window?.close() }
            .environment(store)
        let host = NSHostingView(rootView: view)
        host.sizingOptions = [.preferredContentSize]
        window.contentView = host
        window.center()
        open.append(window)
        AppDelegate.activateForWindow()
        window.makeKeyAndOrderFront(nil)
    }

    func windowWillClose(_ notification: Notification) {
        open.removeAll { $0 === notification.object as? NSWindow }
    }
}
