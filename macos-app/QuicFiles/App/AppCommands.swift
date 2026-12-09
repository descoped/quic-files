import SwiftUI

/// The menus: Check for Updates…, File ▸ New Share…, the Share menu for the share chosen in the window, and
/// Help.
struct AppCommands: Commands {
    let store: ShareStore
    let updates: UpdateStore
    @Environment(\.openWindow) private var openWindow

    var body: some Commands {
        CommandGroup(after: .appInfo) {
            if updates.isAvailable {
                Button("Check for Updates…") {
                    updates.check()
                }
                .disabled(!updates.canCheck)
            }
        }
        CommandGroup(replacing: .newItem) {
            Button("New Share…") {
                showMainWindow()
                if let url = FilePicker.choose() {
                    store.startNewShare(url)
                }
            }
            .keyboardShortcut("n")
            Button("Receive with a Transfer Key…") {
                showMainWindow()
                store.selection = .receive
            }
            .keyboardShortcut("n", modifiers: [.command, .option])
        }
        CommandMenu("Share") {
            Button(store.selectedShare?.copyTitle ?? "Copy Link") { store.selectedShare.map(store.copy) }
                .keyboardShortcut("c", modifiers: [.command, .shift])
                .disabled(store.selectedShare == nil)
            if let share = store.selectedShare, share.curlWindows != nil {
                Button("Copy curl Command for Windows") { store.copyForWindows(share) }
            }
            Button("Show in Finder") { store.selectedShare.map { reveal($0.path) } }
                .keyboardShortcut("r")
                .disabled(store.selectedShare == nil)
            Divider()
            Button("Stop Sharing") { store.selectedShare.map(store.stop) }
                .keyboardShortcut(.delete)
                .disabled(store.selectedShare == nil)
            Button("Stop All Shares") { store.stopAll() }
                .disabled(store.shares.isEmpty)
        }
        CommandGroup(before: .appTermination) {
            Button("Quit and Stop Service") {
                store.quitAndStopSharing()
            }
            .keyboardShortcut("q", modifiers: [.command, .option])
        }
        CommandGroup(replacing: .help) {
            Button("Show the Service's Log") {
                NSWorkspace.shared.activateFileViewerSelecting([DaemonClient.logFile])
            }
        }
    }

    private func showMainWindow() {
        AppDelegate.activateForWindow()
        openWindow(id: MainWindowID.value)
    }
}

enum MainWindowID {
    static let value = "main"
}
