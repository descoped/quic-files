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
        Image(systemName: store.isTransferring ? "paperplane.fill" : "paperplane")
            .accessibilityLabel("QuicFiles")
            .onAppear {
                AppDelegate.registerOpenMainWindow { openWindow(id: MainWindowID.value) }
            }
    }
}
