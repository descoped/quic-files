import AppKit
import SwiftUI

/// QuicFiles: drop a file or folder on its window and get a private link for it. It has a window with every
/// share and its history, a menu bar icon, and a "Share with Link" item in the Finder.
@main
struct QuicFilesApp: App {
    @NSApplicationDelegateAdaptor private var delegate: AppDelegate
    @AppStorage(AppSettings.showMenuBarIcon) private var showMenuBarIcon = true

    var body: some Scene {
        Window("QuicFiles", id: MainWindowID.value) {
            MainWindow()
                .environment(delegate.store)
        }
        .defaultSize(width: 880, height: 600)
        .commands { AppCommands(store: delegate.store, updates: delegate.updates) }

        Settings {
            SettingsView()
                .environment(delegate.store)
                .environment(delegate.updates)
        }

        MenuBarExtra(isInserted: $showMenuBarIcon) {
            MenuView()
                .environment(delegate.store)
        } label: {
            MenuBarLabel(store: delegate.store)
        }
        .menuBarExtraStyle(.window)
    }
}

/// The icon in the menu bar; registers the main window opener as soon as the app launches.
private struct MenuBarLabel: View {
    let store: ShareStore
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        Image(nsImage: MenuBarIcon.image(active: store.isTransferring))
            .accessibilityLabel("QuicFiles")
            .onAppear {
                AppDelegate.registerOpenMainWindow { openWindow(id: MainWindowID.value) }
            }
    }
}

/// Template menu bar mark matching the QuicFiles app icon: paperplane plus circular link badge.
enum MenuBarIcon {
    static let idle: NSImage = make(active: false)
    static let active: NSImage = make(active: true)

    static func image(active: Bool) -> NSImage {
        active ? Self.active : Self.idle
    }

    private static func make(active: Bool) -> NSImage {
        let size = NSSize(width: 22, height: 18)
        let image = NSImage(size: size, flipped: false) { rect in
            NSColor.black.set()
            let planeConfig = NSImage.SymbolConfiguration(pointSize: 14, weight: .medium)
            let planeName = active ? "paperplane.fill" : "paperplane"
            if let plane = NSImage(systemSymbolName: planeName, accessibilityDescription: nil)?
                .withSymbolConfiguration(planeConfig) {
                let planeSize = plane.size
                let origin = NSPoint(x: 0.5, y: rect.height - planeSize.height - 0.5)
                plane.draw(in: NSRect(origin: origin, size: planeSize), from: .zero, operation: .sourceOver, fraction: 1)
            }
            let radius: CGFloat = 4.8
            let center = NSPoint(x: rect.width - radius - 0.3, y: radius + 0.3)
            let haloRadius = radius + 1.0
            let haloRect = NSRect(
                x: center.x - haloRadius, y: center.y - haloRadius,
                width: haloRadius * 2, height: haloRadius * 2
            )
            NSGraphicsContext.current?.compositingOperation = .clear
            NSBezierPath(ovalIn: haloRect).fill()
            NSGraphicsContext.current?.compositingOperation = .sourceOver
            let badgeRect = NSRect(
                x: center.x - radius, y: center.y - radius,
                width: radius * 2, height: radius * 2
            )
            NSColor.black.setFill()
            NSBezierPath(ovalIn: badgeRect).fill()
            let linkConfig = NSImage.SymbolConfiguration(pointSize: 6.5, weight: .bold)
            if let link = NSImage(systemSymbolName: "link", accessibilityDescription: nil)?
                .withSymbolConfiguration(linkConfig) {
                let linkSize = link.size
                let linkRect = NSRect(
                    x: center.x - linkSize.width / 2, y: center.y - linkSize.height / 2,
                    width: linkSize.width, height: linkSize.height
                )
                link.draw(in: linkRect, from: .zero, operation: .destinationOut, fraction: 1)
            }
            return true
        }
        image.isTemplate = true
        return image
    }
}
