import AppKit
import OSLog

/// Owns the store, takes files from the Finder (the "Share with Link" service, a file dropped on the app's
/// icon, `open -a "QuicFiles" <file>`), and asks before quitting while files are shared.
final class AppDelegate: NSObject, NSApplicationDelegate {
    private static let log = Logger(subsystem: "io.descoped.quicfiles.app", category: "finder")

    let store: ShareStore = {
        if !AppDelegate.isTesting {
            OldSettings.adopt()
        }
        return ShareStore()
    }()
    /// New releases, from the latest GitHub release's feed.
    let updates = UpdateStore.forThisApp(isTesting: AppDelegate.isTesting)
    private lazy var windows = QuickShareWindows(store: store)

    /// Under unit tests the app is only a host; it must not start the daemon, nor check for updates.
    private static var isTesting: Bool { ProcessInfo.processInfo.environment["XCTestConfigurationFilePath"] != nil }
    private var isTesting: Bool { Self.isTesting }
    /// Set once the owner has chosen how to quit, so the question is not asked twice.
    private static var quitDecided = false

    /// Quits at once: the owner has already said what happens to the shares.
    static func quitWithoutAsking() {
        quitDecided = true
        NSApp.terminate(nil)
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        guard !isTesting else {
            return
        }
        store.start()
        NSApp.servicesProvider = self
        NSUpdateDynamicServices()
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        let ask = UserDefaults.standard.object(forKey: AppSettings.askOnQuit) as? Bool ?? true
        guard !Self.quitDecided, !isTesting, ask, !store.shares.isEmpty else {
            return .terminateNow
        }
        let count = store.shares.count
        let alert = NSAlert()
        alert.messageText = count == 1 ? "Keep sharing after you quit?" : "Keep sharing \(count) items after you quit?"
        alert.informativeText = "The links keep working while QuicFiles is closed, and the app shows them again "
            + "when you open it. Stopping makes every link stop working at once."
        alert.addButton(withTitle: "Keep Sharing")
        alert.addButton(withTitle: "Stop Sharing").hasDestructiveAction = true
        alert.addButton(withTitle: "Cancel")
        alert.showsSuppressionButton = true
        alert.suppressionButton?.title = "Always keep sharing, don't ask again"
        let answer = alert.runModal()
        if alert.suppressionButton?.state == .on, answer == .alertFirstButtonReturn {
            UserDefaults.standard.set(false, forKey: AppSettings.askOnQuit)
        }
        switch answer {
        case .alertFirstButtonReturn:
            return .terminateNow
        case .alertSecondButtonReturn:
            Task {
                await store.stopService()
                sender.reply(toApplicationShouldTerminate: true)
            }
            return .terminateLater
        default:
            return .terminateCancel
        }
    }

    func application(_ application: NSApplication, open urls: [URL]) {
        share(urls.filter(\.isFileURL))
    }

    /// The Finder's Services menu: "Share with Link". The selector is named in Info.plist (NSMessage).
    @objc func shareWithLink(
        _ pasteboard: NSPasteboard, userData: String?, error: AutoreleasingUnsafeMutablePointer<NSString?>
    ) {
        let urls = pasteboard.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true])
            as? [URL] ?? []
        guard !urls.isEmpty else {
            error.pointee = "QuicFiles got no file to share." as NSString
            return
        }
        share(urls)
    }

    private func share(_ urls: [URL]) {
        guard let first = urls.first else {
            return
        }
        Self.log.info("sharing \(urls.count) item(s) from the Finder")
        windows.open(first, alsoSelected: urls.count - 1)
    }
}

/// The settings and history the app kept while it was called Share Files, under its old identifier.
nonisolated enum OldSettings {
    static let oldDomain = "io.descoped.sharefiles.app"
    /// Set once they have been taken over, so that it happens once.
    static let adoptedKey = "adoptedShareFilesSettings"

    /// Takes them over once, before anything reads them. What the old app kept wins over what this one has
    /// (such as window sizes it saved before), and the old ones are then removed.
    static func adopt(
        into defaults: UserDefaults = .standard,
        domain: String? = Bundle.main.bundleIdentifier,
        from oldDomain: String = oldDomain
    ) {
        guard let domain else {
            return
        }
        let mine = defaults.persistentDomain(forName: domain) ?? [:]
        guard mine[adoptedKey] == nil, let old = defaults.persistentDomain(forName: oldDomain), !old.isEmpty else {
            return
        }
        var merged = mine.merging(old) { _, theirs in theirs }
        merged[adoptedKey] = true
        defaults.setPersistentDomain(merged, forName: domain)
        defaults.removePersistentDomain(forName: oldDomain)
    }
}
