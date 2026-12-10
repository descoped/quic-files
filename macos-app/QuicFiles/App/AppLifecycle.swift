import Foundation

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

/// What quitting does given whether the service is connected and whether anything is active.
nonisolated enum QuitAction: Equatable {
    /// Stop the sharing service and quit cleanly.
    case stopServiceAndQuit
    /// Something is active and asking is on: ask whether to stop sharing and quit or cancel.
    case ask(QuitQuestion)
    /// Duplicate instance exiting, daemon not connected yet, or installing an update: quit without touching the
    /// service.
    case quitOnly

    static func decide(
        connected: Bool,
        question: QuitQuestion?,
        askOnQuit: Bool,
        quitDecided: Bool,
        forUpdate: Bool = false
    ) -> QuitAction {
        // An update leaves the service and what it shares running; the new app takes it over once idle.
        if quitDecided || !connected || forUpdate {
            return .quitOnly
        }
        guard let question else {
            return .stopServiceAndQuit
        }
        return askOnQuit ? .ask(question) : .stopServiceAndQuit
    }
}

/// What quitting asks when something runs through the service: links, direct transfers, invites. Quitting
/// stops the service, which ends all of them, so the question names each.
nonisolated struct QuitQuestion: Equatable {
    let title: String
    let text: String

    init?(links: Int, transfers: Int, pairings: Int, showMenuBarIcon: Bool = true) {
        guard links + transfers + pairings > 0 else {
            return nil
        }
        let count = links + transfers + pairings
        title = count == 1
            ? "Stop sharing and quit?"
            : "Stop sharing \(count) items and quit?"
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
        let base = "Quitting stops the sharing service, so \(list) at once."
        text = showMenuBarIcon
            ? "\(base) Close the window instead to keep sharing in the menu bar."
            : base
    }
}
