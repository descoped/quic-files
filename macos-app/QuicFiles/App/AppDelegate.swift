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
    /// Reopens the main SwiftUI window when the app is reopened from Spotlight or Applications.
    private static var openMainWindow: (() -> Void)?
    /// Set once termination is under way so closing windows do not toggle activation policy or re-terminate.
    private var isTerminating = false

    /// Registers SwiftUI's `openWindow` action for reopening the main window while running in the menu bar.
    static func registerOpenMainWindow(_ action: @escaping () -> Void) {
        openMainWindow = action
    }

    /// Switches back to a regular Dock app and activates it before showing a window.
    static func activateForWindow() {
        guard !isTesting else {
            return
        }
        if NSApp.activationPolicy() != .regular {
            NSApp.setActivationPolicy(.regular)
        }
        NSApp.activate()
    }

    /// Quits at once: the owner has already said what happens to the shares.
    static func quitWithoutAsking() {
        quitDecided = true
        NSApp.terminate(nil)
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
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
        // Sync activation policy once the initial Window scene has mounted (handles login-item and Sparkle relaunches).
        Task { @MainActor [weak self] in
            self?.syncActivationPolicy(closing: nil)
        }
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
            running.first { $0.processIdentifier != myPID && !$0.isTerminated }?.activate()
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

    @objc private func handleReopenRequest(_ notification: Notification) {
        reopenMainWindow()
    }

    private func reopenMainWindow() {
        Self.activateForWindow()
        if !hasOpenAppWindow() {
            Self.openMainWindow?()
        }
    }

    /// Closing the last window leaves the app in the menu bar.
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        false
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if !isTesting {
            reopenMainWindow()
        }
        return true
    }

    func applicationWillTerminate(_ notification: Notification) {
        isTerminating = true
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard !isTesting else {
            return .terminateNow
        }
        let ask = UserDefaults.standard.object(forKey: AppSettings.askOnQuit) as? Bool ?? true
        let question = QuitQuestion(
            links: store.shares.count,
            transfers: store.direct.active.count,
            pairings: store.direct.pairings.filter { !$0.state.isFinished }.count
        )
        let action = QuitAction.decide(
            connected: store.connection == .ready,
            question: question,
            askOnQuit: ask,
            quitDecided: Self.quitDecided
        )
        switch action {
        case .quitKeepingService:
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
            isTerminating = true
            return .terminateNow
        case .alertSecondButtonReturn:
            return stopServiceAndTerminate(sender)
        default:
            let showMenuBarIcon = UserDefaults.standard.object(forKey: AppSettings.showMenuBarIcon) as? Bool ?? true
            if !hasOpenAppWindow(), !showMenuBarIcon {
                Self.activateForWindow()
                Self.openMainWindow?()
            }
            return .terminateCancel
        }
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
                NSApp.setActivationPolicy(.regular)
                NSApp.activate()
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

/// Whether this process should continue launching given the PIDs already running for the bundle.
nonisolated enum SingleInstance {
    static func shouldContinue(currentPID: pid_t, runningPIDs: [pid_t]) -> Bool {
        !runningPIDs.contains { $0 != currentPID }
    }
}

/// How the app appears in the Dock and Force Quit given open windows and the menu bar icon setting.
nonisolated enum WindowLifecycle: Equatable {
    /// A real app window is open: show in the Dock and app switcher.
    case regular
    /// No app window is open, and the menu bar icon is shown: stay as a menu bar agent (hidden from Dock and Force Quit).
    case accessory
    /// No app window is open, and the menu bar icon is hidden: quit the app cleanly.
    case terminate

    static func state(hasOpenWindow: Bool, showMenuBarIcon: Bool) -> WindowLifecycle {
        if hasOpenWindow {
            return .regular
        }
        return showMenuBarIcon ? .accessory : .terminate
    }
}

/// What quitting does given whether anything is active in the service and whether to ask first.
nonisolated enum QuitAction: Equatable {
    /// Nothing is active: stop the sharing service too, then quit cleanly.
    case stopServiceAndQuit
    /// Something is active and asking is on: ask whether to keep sharing or stop sharing.
    case ask(QuitQuestion)
    /// Something is active and asking is off (or quit was already decided): quit without stopping the service again.
    case quitKeepingService

    static func decide(
        connected: Bool,
        question: QuitQuestion?,
        askOnQuit: Bool,
        quitDecided: Bool
    ) -> QuitAction {
        if quitDecided || !connected {
            return .quitKeepingService
        }
        guard let question else {
            return .stopServiceAndQuit
        }
        return askOnQuit ? .ask(question) : .quitKeepingService
    }
}

/// What quitting asks when something runs through the service: links, direct transfers, invites. Stop
/// Sharing stops the service, which ends all of them, so the question names each.
nonisolated struct QuitQuestion: Equatable {
    let title: String
    let text: String

    init?(links: Int, transfers: Int, pairings: Int) {
        guard links + transfers + pairings > 0 else {
            return nil
        }
        title = links + transfers + pairings == 1
            ? "Keep sharing after you quit?"
            : "Keep sharing \(links + transfers + pairings) items after you quit?"
        var ends: [String] = []
        if links > 0 {
            ends.append(links == 1 ? "the link stops working" : "every link stops working")
        }
        if transfers > 0 {
            ends.append(transfers == 1 ? "the direct transfer under way ends" : "the \(transfers) direct transfers under way end")
        }
        if pairings > 0 {
            ends.append(pairings == 1 ? "the invite waiting stops working" : "the \(pairings) invites waiting stop working")
        }
        let last = ends.removeLast()
        let list = ends.isEmpty ? last : ends.joined(separator: ", ") + " and " + last
        text = "They go on while QuicFiles is closed, and the app shows them again when you open it. "
            + "If you stop sharing, \(list) at once."
    }
}
