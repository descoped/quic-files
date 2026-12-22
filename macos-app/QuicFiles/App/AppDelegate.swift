import AppKit
import OSLog

/// Owns the store, takes files from the Finder (the "Share with Link" service, a file dropped on the app's
/// icon, `open -a "QuicFiles" <file>`), and asks before quitting while files are shared.
final class AppDelegate: NSObject, NSApplicationDelegate {
    private static let log = Logger(subsystem: "io.descoped.quicfiles.app", category: "finder")
    /// Posted when a second copy of QuicFiles launches so the running instance reopens its window instead.
    private static let reopenNotification = Notification.Name("io.descoped.quicfiles.app.reopen")

    let store: ShareStore = {
        if !AppDelegate.isTesting {
            OldSettings.adopt()
        }
        return ShareStore(persistHistory: !AppDelegate.isTesting)
    }()
    /// New releases, from the latest GitHub release's feed.
    let updates = UpdateStore.forThisApp(isTesting: AppDelegate.isTesting)
    private lazy var windows = QuickShareWindows(store: store)

    /// Under unit tests the app is only a host; it must not start the daemon, nor check for updates.
    private static var isTesting: Bool { ProcessInfo.processInfo.environment["XCTestConfigurationFilePath"] != nil }
    private var isTesting: Bool { Self.isTesting }
    /// Set once the owner has chosen how to quit, so the question is not asked twice.
    private static var quitDecided = false
    /// Reopens the main SwiftUI window when the app is reopened from Spotlight or Applications.
    private static var openMainWindow: (() -> Void)?
    /// Set once termination is under way so closing windows do not toggle activation policy or re-terminate.
    private var isTerminating = false

    /// Registers SwiftUI's `openWindow` action for reopening the main window while running in the menu bar.
    static func registerOpenMainWindow(_ action: @escaping () -> Void) {
        openMainWindow = action
    }

    /// Switches back to a regular Dock app and brings the app and its window to the front.
    static func activateForWindow() {
        guard !isTesting else {
            return
        }
        let wasAccessory = NSApp.activationPolicy() != .regular
        if wasAccessory {
            NSApp.setActivationPolicy(.regular)
        }
        NSApp.activate()
        bringAppWindowToFront()
        if wasAccessory {
            // Re-activate once WindowServer finishes the .accessory -> .regular switch and SwiftUI presents the window.
            Task { @MainActor in
                NSApp.activate()
                bringAppWindowToFront()
            }
        }
    }

    /// Deminiaturizes and orders the frontmost visible app window key.
    private static func bringAppWindowToFront() {
        let candidate = NSApp.orderedWindows.first { isAppWindow($0) && $0.isVisible }
            ?? NSApp.windows.first { isAppWindow($0) && ($0.isVisible || $0.isMiniaturized) }
        guard let window = candidate else {
            return
        }
        if window.isMiniaturized {
            window.deminiaturize(nil)
        }
        window.makeKeyAndOrderFront(nil)
    }

    /// Closes the menu bar popover NSPanel (the only key NSPanel when called from MenuView actions).
    static func dismissMenuBarPanel() {
        guard !isTesting else {
            return
        }
        if let panel = NSApp.keyWindow as? NSPanel, panel.isVisible {
            panel.close()
        }
    }

    func applicationDidFinishLaunching(_: Notification) {
        guard !isTesting else {
            return
        }
        guard enforceSingleInstance() else {
            return
        }
        store.start()
        NSApp.servicesProvider = self
        NSUpdateDynamicServices()
        observeWindows()
        observeReopenRequests()
    }

    /// Ensures only one QuicFiles instance runs at a time, even across different bundle paths.
    private func enforceSingleInstance() -> Bool {
        guard let bundleID = Bundle.main.bundleIdentifier else {
            return true
        }
        let myPID = ProcessInfo.processInfo.processIdentifier
        let running = NSRunningApplication.runningApplications(withBundleIdentifier: bundleID)
        let otherPIDs = running.filter { !$0.isTerminated }.map(\.processIdentifier)
        guard SingleInstance.shouldContinue(currentPID: myPID, runningPIDs: otherPIDs) else {
            DistributedNotificationCenter.default().postNotificationName(
                Self.reopenNotification, object: bundleID, userInfo: nil, deliverImmediately: true
            )
            if let existing = running.first(where: { $0.processIdentifier != myPID && !$0.isTerminated }) {
                NSApp.yieldActivation(to: existing)
                existing.activate()
            }
            Self.quitDecided = true
            isTerminating = true
            NSApp.terminate(nil)
            return false
        }
        return true
    }

    private func observeReopenRequests() {
        guard let bundleID = Bundle.main.bundleIdentifier else {
            return
        }
        DistributedNotificationCenter.default().addObserver(
            self, selector: #selector(handleReopenRequest(_:)), name: Self.reopenNotification, object: bundleID
        )
    }

    @objc private func handleReopenRequest(_: Notification) {
        reopenMainWindow()
    }

    private func reopenMainWindow() {
        Self.activateForWindow()
        if !hasOpenAppWindow() {
            Self.openMainWindow?()
            Task { @MainActor in
                NSApp.activate()
                Self.bringAppWindowToFront()
            }
        }
    }

    /// Closing the last window leaves the app in the menu bar.
    func applicationShouldTerminateAfterLastWindowClosed(_: NSApplication) -> Bool {
        false
    }

    func applicationShouldHandleReopen(_: NSApplication, hasVisibleWindows _: Bool) -> Bool {
        if !isTesting {
            reopenMainWindow()
        }
        return true
    }

    func applicationWillTerminate(_: Notification) {
        isTerminating = true
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard !isTesting else {
            return .terminateNow
        }
        let ask = UserDefaults.standard.object(forKey: AppSettings.askOnQuit) as? Bool ?? true
        let showMenuBarIcon = UserDefaults.standard.object(forKey: AppSettings.showMenuBarIcon) as? Bool ?? true
        let question = QuitQuestion(
            links: store.shares.count,
            transfers: store.direct.active.count,
            pairings: store.direct.pairings.filter { !$0.state.isFinished }.count,
            showMenuBarIcon: showMenuBarIcon
        )
        let action = QuitAction.decide(
            connected: store.connection == .ready,
            question: question,
            askOnQuit: ask,
            quitDecided: Self.quitDecided,
            forUpdate: updates.isRelaunching
        )
        switch action {
        case .quitOnly:
            isTerminating = true
            return .terminateNow
        case .stopServiceAndQuit:
            return stopServiceAndTerminate(sender)
        case .ask(let question):
            return askBeforeQuit(question, sender: sender)
        }
    }

    private func askBeforeQuit(_ question: QuitQuestion, sender: NSApplication) -> NSApplication.TerminateReply {
        NSApp.activate()
        let alert = NSAlert()
        alert.messageText = question.title
        alert.informativeText = question.text
        alert.addButton(withTitle: "Cancel")
        alert.addButton(withTitle: "Stop Sharing & Quit").hasDestructiveAction = true
        if alert.runModal() == .alertSecondButtonReturn {
            return stopServiceAndTerminate(sender)
        }
        let showMenuBarIcon = UserDefaults.standard.object(forKey: AppSettings.showMenuBarIcon) as? Bool ?? true
        if !hasOpenAppWindow(), !showMenuBarIcon {
            Self.activateForWindow()
            Self.openMainWindow?()
        }
        return .terminateCancel
    }

    private func stopServiceAndTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        isTerminating = true
        Task {
            await store.stopService()
            sender.reply(toApplicationShouldTerminate: true)
        }
        return .terminateLater
    }

    private func observeWindows() {
        let center = NotificationCenter.default
        center.addObserver(self, selector: #selector(windowWillClose(_:)), name: NSWindow.willCloseNotification, object: nil)
        center.addObserver(
            self, selector: #selector(windowDidActivate(_:)), name: NSWindow.didBecomeKeyNotification, object: nil
        )
        center.addObserver(
            self, selector: #selector(windowDidActivate(_:)), name: NSWindow.didBecomeMainNotification, object: nil
        )
    }

    @objc private func windowWillClose(_ notification: Notification) {
        guard let window = notification.object as? NSWindow, Self.isAppWindow(window) else {
            return
        }
        syncActivationPolicy(closing: window)
    }

    @objc private func windowDidActivate(_ notification: Notification) {
        guard let window = notification.object as? NSWindow, Self.isAppWindow(window) else {
            return
        }
        syncActivationPolicy(closing: nil)
    }

    private func hasOpenAppWindow(closing: NSWindow? = nil) -> Bool {
        NSApp.windows.contains { window in
            window !== closing && Self.isAppWindow(window) && (window.isVisible || window.isMiniaturized)
        }
    }

    private static func isAppWindow(_ window: NSWindow) -> Bool {
        !(window is NSPanel) && window.level == .normal && window.styleMask.contains(.titled)
    }

    private func syncActivationPolicy(closing: NSWindow?) {
        guard !isTesting, !isTerminating else {
            return
        }
        let showMenuBarIcon = UserDefaults.standard.object(forKey: AppSettings.showMenuBarIcon) as? Bool ?? true
        switch WindowLifecycle.state(hasOpenWindow: hasOpenAppWindow(closing: closing), showMenuBarIcon: showMenuBarIcon) {
        case .regular:
            if NSApp.activationPolicy() != .regular {
                Self.activateForWindow()
            }
        case .accessory:
            if NSApp.activationPolicy() != .accessory {
                NSApp.setActivationPolicy(.accessory)
            }
        case .terminate:
            // Defer termination past the current window-close callback so AppKit finishes closing first.
            Task { @MainActor in
                NSApp.terminate(nil)
            }
        }
    }

    func application(_: NSApplication, open urls: [URL]) {
        share(urls.filter(\.isFileURL))
    }

    /// The Finder's Services menu: "Share with Link". The selector is named in Info.plist (NSMessage).
    @objc func shareWithLink(
        _ pasteboard: NSPasteboard, userData _: String?, error: AutoreleasingUnsafeMutablePointer<NSString?>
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

/// The main window, shown from the menu bar panel or the Finder's share window.
extension AppDelegate {
    /// Opens the main window, or brings it to the front, from anywhere: the menu bar panel or the Finder's
    /// "Share with Link" window, which leave the app in the background. Returns once it is on screen (or after
    /// a second), so a window closed next is never the last one: that would drop the app from the Dock, or quit
    /// it when the menu bar icon is hidden.
    static func showMainWindow(_ open: () -> Void) async {
        dismissMenuBarPanel()
        // Activate first, before the window exists, so the switch from accessory to a regular app is under way;
        // the main window is put in front below, once it is on screen.
        activateForWindow()
        // The opener a scene registered works from a window AppKit made, too; `open` before one has.
        if let openMainWindow {
            openMainWindow()
        } else {
            open()
        }
        let deadline = ContinuousClock.now + .seconds(1)
        while mainWindow() == nil, ContinuousClock.now < deadline {
            try? await Task.sleep(for: .milliseconds(50))
        }
        if let window = mainWindow() {
            if window.isMiniaturized {
                window.deminiaturize(nil)
            }
            window.makeKeyAndOrderFront(nil)
        }
    }

    /// The main window, when it is on screen or in the Dock.
    private static func mainWindow() -> NSWindow? {
        NSApp.windows.first { window in
            isAppWindow(window) && window.identifier?.rawValue.hasPrefix(MainWindowID.value) == true
                && (window.isVisible || window.isMiniaturized)
        }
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
