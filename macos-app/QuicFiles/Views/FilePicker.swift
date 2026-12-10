import AppKit

/// The open panel for one file or folder to share.
enum FilePicker {
    /// Presents the file chooser as an in-window sheet when a host window is available, falling back to a modal panel.
    static func choose(preferMainWindow: Bool = false, completion: @escaping @MainActor (URL) -> Void) {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = false
        panel.prompt = "Share"
        panel.message = "Choose a file or folder to share with a link."
        NSApp.activate()
        let host = hostWindow(preferMainWindow: preferMainWindow)
        if let host, !(host is NSPanel), host.isVisible {
            if let sheet = host.attachedSheet {
                sheet.makeKeyAndOrderFront(nil)
                return
            }
            panel.beginSheetModal(for: host) { response in
                if response == .OK, let url = panel.url {
                    MainActor.assumeIsolated {
                        completion(url)
                    }
                }
            }
        } else if panel.runModal() == .OK, let url = panel.url {
            completion(url)
        }
    }

    private static func hostWindow(preferMainWindow: Bool) -> NSWindow? {
        if preferMainWindow, let main = NSApp.windows.first(where: {
            !($0 is NSPanel) && $0.isVisible && $0.identifier?.rawValue.hasPrefix(MainWindowID.value) == true
        }) {
            return main
        }
        return NSApp.keyWindow ?? NSApp.mainWindow
    }
}
