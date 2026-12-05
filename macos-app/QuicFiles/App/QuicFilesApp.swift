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
            Image(systemName: delegate.store.isTransferring ? "paperplane.fill" : "paperplane")
                .accessibilityLabel("QuicFiles")
        }
        .menuBarExtraStyle(.window)
    }
}
