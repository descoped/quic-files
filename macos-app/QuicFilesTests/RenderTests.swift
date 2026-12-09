import AppKit
import SwiftUI
import Testing
@testable import QuicFiles

/// Draws the windows (the menu, the main window, the new-share form, direct transfers and contacts) with sample data
/// to PNGs, to look at the layout without clicking the menu bar, and for the site's pictures. Runs only when
/// `SNAPSHOT_DIR` is set (`TEST_RUNNER_SNAPSHOT_DIR=… xcodebuild test`).
struct RenderTests {
    nonisolated private static let dir = ProcessInfo.processInfo.environment["SNAPSHOT_DIR"]

    @Test(.enabled(if: dir != nil))
    func drawsTheWindows() async throws {
        let dir = try #require(Self.dir)
        let folder = FileManager.default.temporaryDirectory.appending(path: "Trip photos")
        for dir in ["Day 1/Raw", "Day 2"] {
            try FileManager.default.createDirectory(at: folder.appending(path: dir), withIntermediateDirectories: true)
        }
        for (file, kb) in [("Day 1/IMG_0001.jpg", 2400), ("Day 1/IMG_0002.jpg", 2100), ("Day 1/Raw/IMG_0001.dng", 24000),
                           ("Day 2/IMG_0103.jpg", 3100), ("Itinerary.pdf", 180)] {
            try Data(count: kb * 1000).write(to: folder.appending(path: file))
        }
        let form = NewShareView(item: .constant(folder)) { _ in }
            .padding(14)
            .frame(width: 400)
        for (name, appearance) in [("light", NSAppearance.Name.aqua), ("dark", .darkAqua)] {
            try await render(MenuView(), to: "\(dir)/menu-\(name).png", appearance: appearance)
            try await render(form, to: "\(dir)/form-\(name).png", appearance: appearance)
            for (page, selection) in [
                ("share", SidebarItem.share("6db31a8d")), ("ended", .ended("old1")), ("new", .newShare),
            ] {
                let store = ShareStore.preview()
                store.selection = selection
                try await render(
                    MainWindow(), store: store, size: NSSize(width: 900, height: 640),
                    to: "\(dir)/main-\(page)-\(name).png", appearance: appearance
                )
            }
        }
    }

    /// Each step of a direct transfer, in the main window.
    @Test(.enabled(if: dir != nil))
    func drawsDirectTransfers() async throws {
        let dir = try #require(Self.dir)
        let transferKey = "qf1-" + String(repeating: "pmrhg5dbor2cyitzmvzgg2lpnyrdu", count: 12)
        var steps: [(String, TransferInfo)] = []
        func step(_ name: String, _ state: TransferState, _ direction: TransferDirection = .send,
                  change: (inout TransferInfo) -> Void = { _ in }) {
            var t = DirectTests.transfer(state, id: name, direction: direction)
            t = TransferInfo(
                id: t.id, direction: t.direction, name: "Trip photos", path: "/Users/me/Pictures/Trip photos",
                transferKey: direction == .send ? transferKey : nil, reachableFromInternet: false, state: state,
                code: "479 723", files: [
                    TransferFile(path: "Day 1/IMG_0001.jpg", size: 2_400_000),
                    TransferFile(path: "Day 1/Raw/IMG_0001.dng", size: 24_000_000),
                    TransferFile(path: "Itinerary.pdf", size: 180_000),
                ], total: 26_580_000, done: 0, message: nil, saved: nil, createdAt: 1_764_800_000
            )
            change(&t)
            steps.append((name, t))
        }
        step("send-waiting", .waiting)
        step("send-confirm", .confirmCode)
        step("send-moving", .transferring) { $0.done = 11_000_000 }
        step("receive-code", .showCode, .receive)
        step("receive-offered", .offered, .receive) { $0.path = "/Users/me/Downloads" }
        step("receive-done", .done, .receive) { $0.saved = "/Users/me/Downloads/Trip photos" }
        step("receive-failed", .failed, .receive) {
            $0.message = "Could not reach the sender directly within 20 seconds."
        }
        for (name, t) in steps {
            let store = ShareStore.preview()
            for (_, other) in steps {
                store.direct.updated(other)
            }
            store.direct.progress(t.id, done: t.done, total: t.total, bytesPerSec: 4_200_000)
            store.selection = .transfer(t.id)
            try await render(
                MainWindow(), store: store, size: NSSize(width: 900, height: 700),
                to: "\(dir)/direct-\(name).png", appearance: .aqua
            )
        }
        let store = ShareStore.preview()
        store.selection = .receive
        try await render(MainWindow(), store: store, size: NSSize(width: 900, height: 640),
                         to: "\(dir)/direct-receive-pane.png", appearance: .aqua)
    }

    /// Contacts, with someone joining and the code to compare, then an invite to give.
    @Test(.enabled(if: dir != nil))
    func drawsContacts() async throws {
        let dir = try #require(Self.dir)
        // To a contact: no transfer key, the contact's name.
        let contactStore = ShareStore.preview()
        var pushed = DirectTests.transfer(.waiting, id: "send-to-contact")
        pushed.contact = "Kari's PC"
        pushed.showTransferKey = false
        pushed.message = "Kari's PC has the list of files and decides whether to take it."
        contactStore.direct.updated(pushed)
        contactStore.selection = .transfer(pushed.id)
        try await render(MainWindow(), store: contactStore, size: NSSize(width: 900, height: 640),
                         to: "\(dir)/direct-send-to-contact.png", appearance: .aqua)

        let transferKey = "qf1-" + String(repeating: "pmrhg5dbor2cyitzmvzgg2lpnyrdu", count: 12)
        let contacts = ShareStore.preview()
        contacts.direct.reconcile(
            contacts: [
                ContactInfo(id: "a1", name: "Kari's PC", addrs: [], pairedAt: 1_764_800_000, lastSeen: 1_764_800_000),
                ContactInfo(id: "b2", name: "Mum's iMac", addrs: [], pairedAt: 1_764_000_000, lastSeen: 0),
            ],
            pairings: [
                PairingInfo(id: "p1", role: .invite, state: .confirmCode, code: "478 254", invite: "qf1p-abc",
                            peer: "Ola's Laptop", message: nil, createdAt: 1),
            ],
            me: MeInfo(name: "Alex's Mac", port: 41000, public: nil, receiveDir: "/Users/me/Downloads")
        )
        contacts.selection = .contacts
        try await render(MainWindow(), store: contacts, size: NSSize(width: 900, height: 700),
                         to: "\(dir)/contacts-confirm.png", appearance: .aqua)
        contacts.direct.reconcile(
            contacts: contacts.direct.contacts,
            pairings: [
                PairingInfo(id: "p2", role: .invite, state: .waiting, code: nil,
                            invite: "qf1p-" + String(transferKey.dropFirst(4)), peer: nil, message: nil, createdAt: 2),
            ],
            me: MeInfo(name: "Alex's Mac", port: 41000, public: nil, receiveDir: "/Users/me/Downloads")
        )
        try await render(MainWindow(), store: contacts, size: NSSize(width: 900, height: 700),
                         to: "\(dir)/contacts-invite.png", appearance: .aqua)
    }

    @Test(.enabled(if: dir != nil))
    func drawsSettings() async throws {
        let dir = try #require(Self.dir)
        let store = ShareStore.preview()
        store.direct.reconcile(
            contacts: [],
            pairings: [],
            me: MeInfo(
                name: "Alex's MacBook", port: 41000, public: nil,
                receiveDir: "/Users/me/Downloads", reachableFromInternet: false
            )
        )
        let updates = UpdateStore.forThisApp(isTesting: true)
        for tab in SettingsTab.allCases {
            try await render(
                SettingsView(tab: tab).environment(updates),
                store: store,
                to: "\(dir)/settings-\(tab.rawValue).png",
                appearance: .darkAqua
            )
        }
    }

    private func render(
        _ view: some View, store: ShareStore = .preview(), size fixed: NSSize? = nil, to path: String,
        appearance: NSAppearance.Name
    ) async throws {
        let host = NSHostingView(rootView: view.environment(store).background(.background))
        let size = fixed ?? host.fittingSize
        let window = NSWindow(
            contentRect: NSRect(origin: .zero, size: size), styleMask: [.borderless], backing: .buffered, defer: false
        )
        window.appearance = NSAppearance(named: appearance)
        window.contentView = host
        host.frame = NSRect(origin: .zero, size: size)
        window.orderFrontRegardless()
        try await Task.sleep(for: .milliseconds(400))
        host.layoutSubtreeIfNeeded()
        // The sidebar's selection is a material drawn only on screen; offscreen it comes out black. The plain
        // selection style is a solid accent-coloured row, which draws here as it does on screen.
        func plainSelection(_ view: NSView) {
            if let table = view as? NSTableView { table.selectionHighlightStyle = .regular }
            view.subviews.forEach(plainSelection)
        }
        plainSelection(host)
        host.layoutSubtreeIfNeeded()
        try await Task.sleep(for: .milliseconds(200))
        let rep = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: rep)
        window.orderOut(nil)
        try #require(rep.representation(using: .png, properties: [:])).write(to: URL(fileURLWithPath: path))
    }
}
