import Foundation
import Testing
@testable import QuicFiles

@Suite("One version, the updater, and the service that follows the app")
struct VersionTests {
    @Test("Versions compare by the numbers between the dots")
    func comparesVersions() {
        #expect(AppVersion.isOlder("0.2.0", than: "0.3.0"))
        #expect(AppVersion.isOlder("0.9.0", than: "0.10.0"))
        #expect(AppVersion.isOlder("1.2", than: "1.2.1"))
        #expect(!AppVersion.isOlder("1.2", than: "1.2.0"))
        #expect(!AppVersion.isOlder("0.3.0", than: "0.3.0"))
        #expect(!AppVersion.isOlder("0.10.0", than: "0.9.0"))
    }

    @Test("The app's version and build number are the one version")
    func oneVersion() {
        let info = Bundle.main.infoDictionary ?? [:]
        let version = info["CFBundleShortVersionString"] as? String
        #expect(version == AppVersion.current)
        #expect(info["CFBundleVersion"] as? String == version, "the build number is the version, so each release is greater")
        #expect(AppVersion.title == "QuicFiles \(AppVersion.current)")
    }

    @Test("A trial's feed is taken only from this Mac")
    func trialFeed() {
        #expect(UpdateStore.trialFeed("http://127.0.0.1:8000/appcast.xml") == "http://127.0.0.1:8000/appcast.xml")
        #expect(UpdateStore.trialFeed("http://localhost:8000/appcast.xml") != nil)
        #expect(UpdateStore.trialFeed("https://example.com/appcast.xml") == nil)
        #expect(UpdateStore.trialFeed("http://127.0.0.1.example.com/appcast.xml") == nil)
        #expect(UpdateStore.trialFeed("file:///tmp/appcast.xml") == nil)
        #expect(UpdateStore.trialFeed(nil) == nil)
    }

    @Test("Without the update key, or under tests, the app does not check")
    func notAvailable() {
        #expect(!UpdateStore(isAllowed: true, publicKey: "", feedOverride: nil).isAvailable)
        #expect(!UpdateStore(isAllowed: true, publicKey: "$(SPARKLE_PUBLIC_KEY)", feedOverride: nil).isAvailable)
        #expect(!UpdateStore(isAllowed: false, publicKey: "abc=", feedOverride: nil).isAvailable)
        #expect(!UpdateStore.forThisApp(isTesting: true).isAvailable)
    }

    @Test("The release feed and the update key are in the app")
    func feedAndKey() {
        let info = Bundle.main.infoDictionary ?? [:]
        #expect(info["SUFeedURL"] as? String == "https://github.com/descoped/quic-files/releases/latest/download/appcast.xml")
        #expect(info["SURequireSignedFeed"] as? Bool == true)
        let key = info["SUPublicEDKey"] as? String ?? ""
        #expect(!key.isEmpty && !key.hasPrefix("$("))
    }

    @Test("An older, idle service is replaced by the app's own; a busy one or another build of one version is not")
    func serviceFollowsTheApp() {
        #expect(ServiceFollow.replaces(running: "0.2.0", app: "0.3.0", busy: false))
        #expect(!ServiceFollow.replaces(running: "0.2.0", app: "0.3.0", busy: true))
        #expect(!ServiceFollow.replaces(running: "0.3.0", app: "0.3.0", busy: false))
        #expect(!ServiceFollow.replaces(running: "0.4.0", app: "0.3.0", busy: false))
    }

    @Test("The old app's settings and history are taken over once, and win over this one's")
    func takesOverOldSettings() {
        let defaults = UserDefaults.standard
        let (old, new) = ("test.quicfiles.old.\(UUID())", "test.quicfiles.new.\(UUID())")
        defer {
            defaults.removePersistentDomain(forName: old)
            defaults.removePersistentDomain(forName: new)
        }
        defaults.setPersistentDomain(["endedShares": "history", "window": "old"], forName: old)
        defaults.setPersistentDomain(["window": "new", "only": "mine"], forName: new)
        OldSettings.adopt(into: defaults, domain: new, from: old)
        let taken = defaults.persistentDomain(forName: new) ?? [:]
        #expect(taken["endedShares"] as? String == "history")
        #expect(taken["window"] as? String == "old")
        #expect(taken["only"] as? String == "mine")
        #expect(defaults.persistentDomain(forName: old)?.isEmpty ?? true)
        // Old settings that turn up again later are not taken twice.
        defaults.setPersistentDomain(["endedShares": "again"], forName: old)
        OldSettings.adopt(into: defaults, domain: new, from: old)
        #expect(defaults.persistentDomain(forName: new)?["endedShares"] as? String == "history")
    }

    @Test("The service's old folder moves to the new name once, and only when the new one is not there")
    func takesOverOldFolder() throws {
        let parent = FileManager.default.temporaryDirectory.appending(path: "home-\(UUID())")
        let old = parent.appending(path: "share-files")
        let new = parent.appending(path: "quicfiles")
        try FileManager.default.createDirectory(at: old, withIntermediateDirectories: true)
        try Data("{}".utf8).write(to: old.appending(path: "contacts.json"))
        DaemonLauncher.adoptOldHome(new)
        #expect(FileManager.default.fileExists(atPath: new.appending(path: "contacts.json").path))
        #expect(!FileManager.default.fileExists(atPath: old.path))
        try FileManager.default.createDirectory(at: old, withIntermediateDirectories: true)
        DaemonLauncher.adoptOldHome(new)
        #expect(FileManager.default.fileExists(atPath: old.path))
    }

    @Test("Closing the last window hides to the menu bar when shown, or quits when hidden")
    func windowLifecycle() {
        #expect(WindowLifecycle.state(hasOpenWindow: true, showMenuBarIcon: true) == .regular)
        #expect(WindowLifecycle.state(hasOpenWindow: true, showMenuBarIcon: false) == .regular)
        #expect(WindowLifecycle.state(hasOpenWindow: false, showMenuBarIcon: true) == .accessory)
        #expect(WindowLifecycle.state(hasOpenWindow: false, showMenuBarIcon: false) == .terminate)
    }

    @Test("Quitting stops the service, asks when busy if enabled, and skips the service for duplicate or unconnected exits")
    func quitAction() throws {
        #expect(
            QuitAction.decide(connected: true, question: nil, askOnQuit: true, quitDecided: false)
                == .stopServiceAndQuit
        )
        #expect(
            QuitAction.decide(connected: true, question: nil, askOnQuit: false, quitDecided: false)
                == .stopServiceAndQuit
        )
        #expect(
            QuitAction.decide(connected: false, question: nil, askOnQuit: true, quitDecided: false)
                == .quitOnly
        )
        // Quitting to install an update leaves the service, and what it shares, running.
        let busy = QuitQuestion(links: 1, transfers: 1, pairings: 0)
        for askOnQuit in [true, false] {
            #expect(
                QuitAction.decide(
                    connected: true, question: busy, askOnQuit: askOnQuit, quitDecided: false, forUpdate: true
                ) == .quitOnly
            )
        }
        let expected = try #require(QuitQuestion(links: 1, transfers: 0, pairings: 0))
        #expect(
            QuitAction.decide(connected: true, question: expected, askOnQuit: true, quitDecided: false)
                == .ask(expected)
        )
        #expect(
            QuitAction.decide(connected: true, question: expected, askOnQuit: false, quitDecided: false)
                == .stopServiceAndQuit
        )
        #expect(
            QuitAction.decide(connected: true, question: nil, askOnQuit: true, quitDecided: true)
                == .quitOnly
        )
    }

    @Test("The menu bar panel summarises active links, transfers and invites")
    func menuSummary() {
        #expect(
            MenuSummary.line(connection: .connecting, links: 0, transfers: 0, pairings: 0)
                == "Starting the sharing service…"
        )
        #expect(
            MenuSummary.line(connection: .failed("down"), links: 0, transfers: 0, pairings: 0)
                == "Sharing service unavailable"
        )
        #expect(MenuSummary.line(connection: .ready, links: 0, transfers: 0, pairings: 0) == "Ready to share")
        #expect(MenuSummary.line(connection: .ready, links: 1, transfers: 0, pairings: 0) == "1 link active")
        #expect(
            MenuSummary.line(connection: .ready, links: 2, transfers: 1, pairings: 1)
                == "2 links active · 1 transfer active · 1 invite waiting"
        )
    }

    @Test("Only one instance of QuicFiles is allowed to run at a time")
    func singleInstance() {
        #expect(SingleInstance.shouldContinue(currentPID: 100, runningPIDs: []))
        #expect(SingleInstance.shouldContinue(currentPID: 100, runningPIDs: [100]))
        #expect(!SingleInstance.shouldContinue(currentPID: 200, runningPIDs: [100, 200]))
    }
}
