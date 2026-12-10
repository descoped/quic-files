import CryptoKit
import Foundation
import Testing
@testable import QuicFiles

/// Runs the app's client against the real daemon inside the app: start it, share a file, download it, and
/// follow the events to the end. Runs only with a test folder of its own, so it never touches the owner's
/// shares: `TEST_RUNNER_QUICFILES_HOME=/tmp/x xcodebuild test`.
@Suite(.serialized)
struct LiveDaemonTests {
    nonisolated private static let home = ProcessInfo.processInfo.environment["QUICFILES_HOME"]

    nonisolated private static func base64url(_ text: String) -> Data? {
        var b64 = text.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
        b64 += String(repeating: "=", count: (4 - b64.count % 4) % 4)
        return Data(base64Encoded: b64)
    }

    @Test(.enabled(if: home != nil), .timeLimit(.minutes(1)))
    func sharesAndDownloadsThroughTheDaemon() async throws {
        let client = try await DaemonLauncher.connect()
        let file = FileManager.default.temporaryDirectory.appending(path: "live test.txt")
        try Data(repeating: 65, count: 300_000).write(to: file)

        let events = client.events()
        let share = try await client.create(CreateShare(
            path: file.path, expiresSecs: 600, maxDownloads: 1, allow: [], passphrase: nil, local: true
        ))
        #expect(share.name == "live test.txt")
        #expect(share.len == 300_000)
        #expect(share.sealed && share.isLocal)
        #expect(try await client.shares().contains { $0.id == share.id })

        // Sealed: the key is after `#`, and the pieces open with it as the recipient's browser opens them.
        let parts = share.link.split(separator: "#", maxSplits: 1).map(String.init)
        try #require(parts.count == 2)
        let base = try #require(URL(string: parts[0]))
        let key = SymmetricKey(data: try #require(Self.base64url(parts[1])))
        let (sealedMeta, _) = try await URLSession.shared.data(from: base.appending(path: "meta"))
        let meta = try JSONSerialization.jsonObject(
            with: try AES.GCM.open(AES.GCM.SealedBox(combined: sealedMeta), using: key,
                                   authenticating: Data("quicfiles sealed 1 meta".utf8))
        ) as? [String: Any]
        #expect(meta?["name"] as? String == "live test.txt")
        #expect(meta?["chunks"] as? Int == 1)
        let (piece, _) = try await URLSession.shared.data(from: base.appending(path: "chunk/0"))
        // Piece 0, and the last: its place (8 bytes, big-endian) and 1.
        let aad = Data("quicfiles sealed 1 chunk".utf8) + Data([0, 0, 0, 0, 0, 0, 0, 0, 1])
        let data = try AES.GCM.open(AES.GCM.SealedBox(combined: piece), using: key, authenticating: aad)
        #expect(data == Data(repeating: 65, count: 300_000))

        var seen: [String] = []
        for try await event in events {
            switch event {
            case .downloadStarted(let id, _, _) where id == share.id: seen.append("started")
            case .downloadCompleted(let id, _, _) where id == share.id: seen.append("completed")
            case .shareEnded(let id, let reason) where id == share.id:
                seen.append("ended")
                #expect(reason == .limitReached)
            default: break
            }
            if seen.last == "ended" {
                break
            }
        }
        #expect(seen == ["started", "completed", "ended"])
        #expect(try await client.shares().isEmpty)
        try await client.shutdown()
    }

    /// A network link, as the router gets it: the curl command the app copies, run in a shell, fetches the
    /// file over HTTPS from this Mac's own network address, checked against the link's key.
    @Test(.enabled(if: home != nil), .timeLimit(.minutes(1)))
    func sharesWithCurlOnTheNetwork() async throws {
        let client = try await DaemonLauncher.connect()
        let file = FileManager.default.temporaryDirectory.appending(path: "router's firmware.bin")
        let bytes = Data((0..<300_000).map { UInt8($0 % 251) })
        try bytes.write(to: file)

        let events = client.events()
        let share = try await client.create(CreateShare(
            path: file.path, expiresSecs: 600, maxDownloads: 1, allow: [], passphrase: nil, network: true
        ))
        let curl = try #require(share.curl)
        #expect(!share.sealed && !share.isLocal)
        #expect(share.copyText == curl)
        #expect(share.link.hasPrefix("https://"))
        #expect(curl.contains("--pinnedpubkey 'sha256//"))
        // Downloads under a name of the link's own, and renames it once all of it is there.
        #expect(curl.contains("-o 'router'\\''s firmware.bin.quicfiles-\(share.id)'"))
        #expect(curl.hasSuffix("&& mv -f -- 'router'\\''s firmware.bin.quicfiles-\(share.id)' 'router'\\''s firmware.bin'"))
        let windows = try #require(share.curlWindows)
        #expect(windows.hasPrefix("curl.exe -fk --pinnedpubkey \"sha256//"))
        #expect(windows.contains("-o \"router's firmware.bin\""))

        let folder = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let shell = Process()
        shell.executableURL = URL(fileURLWithPath: "/bin/sh")
        shell.arguments = ["-c", curl]
        shell.currentDirectoryURL = folder
        try shell.run()
        shell.waitUntilExit()
        #expect(shell.terminationStatus == 0)
        #expect(try Data(contentsOf: folder.appending(path: "router's firmware.bin")) == bytes)

        for try await event in events {
            if case .shareEnded(let id, let reason) = event, id == share.id {
                #expect(reason == .limitReached)
                break
            }
        }
        try await client.shutdown()
    }

    /// A folder from this Mac to another QuicFiles through two daemons, the way the app does it: first with a transfer key
    /// (the code both sides see, the owner's two answers, every file checked), then the two pair, and the
    /// next folder goes to the contact without a transfer key or a code.
    @Test(.enabled(if: home != nil), .timeLimit(.minutes(1)))
    func sendsDirectlyThroughTheDaemon() async throws {
        let client = try await DaemonLauncher.connect()
        let (other, otherProcess) = try await startOther()
        defer { otherProcess.terminate() }
        let root = FileManager.default.temporaryDirectory.appending(path: "direct live test \(UUID().uuidString)")
        let folder = root.appending(path: "Trip")
        let inbox = root.appending(path: "Inbox")
        try FileManager.default.createDirectory(at: folder.appending(path: "Day 1"), withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: inbox, withIntermediateDirectories: true)
        try Data(repeating: 7, count: 2_000_000).write(to: folder.appending(path: "Day 1/a.jpg"))
        try Data("hello".utf8).write(to: folder.appending(path: "notes.txt"))
        defer { try? FileManager.default.removeItem(at: root) }

        let store = DirectStore()
        store.client = { client }
        let theirs = DirectStore()
        theirs.client = { other }
        let following = Task {
            for try await event in client.events() {
                store.apply(event)
            }
        }
        let theirFollowing = Task {
            for try await event in other.events() {
                theirs.apply(event)
            }
        }
        defer {
            following.cancel()
            theirFollowing.cancel()
        }
        try await Task.sleep(for: .milliseconds(200))

        try await sendWithTransferKey(store, theirs, folder: folder, inbox: inbox)
        let mine = Side(client: client, store: store)
        try await pairAndPush(mine, Side(client: other, store: theirs), folder: folder, inbox: inbox)
        #expect(try await client.transfers().isEmpty)
        try await client.shutdown()
        try await other.shutdown()
    }

    /// With a transfer key: our own is refused here, plainly; the other side shows the same code, both answer,
    /// and every file arrives checked.
    private func sendWithTransferKey(_ store: DirectStore, _ theirs: DirectStore, folder: URL, inbox: URL) async throws {
        // Our own transfer key is refused here, plainly.
        let sending = try #require(await store.send(SendDirect(path: folder.path)), "\(store.startError ?? "")")
        let transferKey = try #require(sending.transferKey)
        #expect(sending.files.count == 2)
        #expect(await store.receive(transferKey: transferKey, into: inbox) == nil)
        #expect(store.startError?.contains("your own transfer key") == true)

        // With a transfer key: a code on both sides.
        let receiving = try #require(await theirs.receive(transferKey: transferKey, into: inbox), "\(theirs.startError ?? "")")
        let asked = try await until(store, sending.id, .confirmCode)
        let shown = try await until(theirs, receiving.id, .showCode)
        #expect(asked.code != nil)
        #expect(asked.code == shown.code)
        store.answer(asked, accept: true)
        let offered = try await until(theirs, receiving.id, .offered)
        #expect(offered.name == "Trip")
        theirs.answer(offered, accept: true)
        let received = try await until(theirs, receiving.id, .done)
        _ = try await until(store, sending.id, .done)
        #expect(received.saved == inbox.appending(path: "Trip").path)
        #expect(try Data(contentsOf: inbox.appending(path: "Trip/Day 1/a.jpg")).count == 2_000_000)
        #expect(try String(contentsOf: inbox.appending(path: "Trip/notes.txt"), encoding: .utf8) == "hello")

    }

    /// The two pair (we invite, the other joins, we compare the code), and the folder goes to the contact
    /// without a transfer key or a code.
    private func pairAndPush(_ mine: Side, _ them: Side, folder: URL, inbox: URL) async throws {
        let (client, store, other, theirs) = (mine.client, mine.store, them.client, them.store)
        var otherMe = try await other.me()
        otherMe.name = "Kari's PC"
        otherMe.receiveDir = inbox.path
        _ = try await other.setMe(otherMe)
        let invite = try await client.invite()
        _ = try await other.join(try #require(invite.invite))
        let joining = try await untilPairing(theirs, .showCode)
        let confirming = try await untilPairing(store, .confirmCode)
        #expect(confirming.peer == "Kari's PC")
        #expect(confirming.code == joining.code)
        store.answer(confirming, accept: true)
        while store.contacts.isEmpty || theirs.contacts.isEmpty {
            try await Task.sleep(for: .milliseconds(50))
        }
        let kari = try #require(store.contacts.first)

        // To the contact: no transfer key, no code; they take it or not.
        let pushed = try #require(await store.send(SendDirect(path: folder.path, to: kari.id)), "\(store.startError ?? "")")
        #expect(pushed.contact == "Kari's PC")
        #expect(!pushed.givesTransferKey)
        while !theirs.transfers.contains(where: { $0.state == .offered && $0.contact != nil }) {
            try await Task.sleep(for: .milliseconds(50))
        }
        let offer = try #require(theirs.transfers.first { $0.state == .offered })
        theirs.answer(offer, accept: true)
        let arrived = try await until(theirs, offer.id, .done)
        let sent = try await until(store, pushed.id, .done)
        #expect(sent.code == nil)
        // The same files are already there, checked: kept, not saved twice.
        #expect(arrived.saved == inbox.appending(path: "Trip").path)
    }

    /// One machine: its daemon and the app's store following it.
    private struct Side {
        let client: DaemonClient
        let store: DirectStore
    }

    /// A second daemon, in a folder of its own: the other QuicFiles.
    private func startOther() async throws -> (DaemonClient, Process) {
        let home = try #require(Self.home) + "-other"
        try? FileManager.default.removeItem(atPath: home)
        try FileManager.default.createDirectory(atPath: home, withIntermediateDirectories: true)
        let process = Process()
        process.executableURL = DaemonLauncher.bundledDaemon
        process.environment = ["QUICFILES_HOME": home, "HOME": NSHomeDirectory()]
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        try process.run()
        for _ in 0..<50 {
            try await Task.sleep(for: .milliseconds(100))
            if let data = FileManager.default.contents(atPath: home + "/control.json"),
               let control = try? JSONDecoder().decode(ControlInfo.self, from: data) {
                let client = DaemonClient(control: control)
                if (try? await client.health()) != nil {
                    return (client, process)
                }
            }
        }
        process.terminate()
        throw DaemonError.message("the second daemon did not start")
    }

    private func untilPairing(_ store: DirectStore, _ state: PairingState) async throws -> PairingInfo {
        while true {
            if let p = store.pairings.first(where: { $0.state == state }) {
                return p
            }
            if let message = store.contactsMessage {
                throw DaemonError.message(message)
            }
            try await Task.sleep(for: .milliseconds(50))
        }
    }

    /// Waits until the transfer reaches `state`; fails at once if it fails.
    private func until(_ store: DirectStore, _ id: String, _ state: TransferState) async throws -> TransferInfo {
        while true {
            if let t = store.transfer(id) {
                if t.state == state {
                    return t
                }
                if t.state == .failed || t.state == .cancelled {
                    throw DaemonError.message("\(t.direction) \(t.state): \(t.message ?? "")")
                }
            }
            try await Task.sleep(for: .milliseconds(50))
        }
    }
}

extension LiveDaemonTests {
    /// Try Again on a receive that did not finish: when the service refuses it (the folder it went to is gone,
    /// say), the reason is on that transfer, not on a form nobody looks at; and a second click while the first
    /// is under way starts nothing more.
    @Test(.enabled(if: home != nil), .timeLimit(.minutes(1)))
    func tryAgainSaysWhyAndStartsOnce() async throws {
        let client = try await DaemonLauncher.connect()
        let (other, otherProcess) = try await startOther()
        defer { otherProcess.terminate() }
        let root = FileManager.default.temporaryDirectory.appending(path: "try again \(UUID().uuidString)")
        let folder = root.appending(path: "Notes")
        let inbox = root.appending(path: "Inbox")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: inbox, withIntermediateDirectories: true)
        try Data("hello".utf8).write(to: folder.appending(path: "notes.txt"))
        defer { try? FileManager.default.removeItem(at: root) }

        let sending = try await other.sendDirect(SendDirect(path: folder.path))
        let store = DirectStore()
        store.client = { client }
        let transferKey = try #require(sending.transferKey)
        let first = try #require(await store.receive(transferKey: transferKey, into: inbox), "\(store.startError ?? "")")
        // The service stopped during it, as when it was quit.
        try await client.cancelTransfer(first.id)
        store.reconcile([])
        let lost = try #require(store.transfer(first.id))
        #expect(lost.state == .lost && store.canRetry(lost))

        try FileManager.default.removeItem(at: inbox)
        #expect(await store.retry(lost) == nil)
        #expect(store.log[lost.id]?.last?.text.contains("is not a folder") == true)
        #expect(store.retryError[lost.id]?.contains("is not a folder") == true)
        #expect(store.startError == nil)

        try FileManager.default.createDirectory(at: inbox, withIntermediateDirectories: true)
        async let once = store.retry(lost)
        async let twice = store.retry(lost)
        let started = await [once, twice].compactMap(\.self)
        #expect(started.count == 1)
        #expect(store.transfers.filter { $0.direction == .receive }.count == 1)
        for t in started {
            try? await client.cancelTransfer(t.id)
        }
        try? await other.cancelTransfer(sending.id)
        try await client.shutdown()
        try await other.shutdown()
    }

    /// What Settings takes as a public address the service reads; what Settings refuses, the service could not
    /// read either: it answers 422, which the app can only put down to another version.
    @Test(.enabled(if: home != nil), .timeLimit(.minutes(1)))
    func theServiceReadsEveryPublicAddressSettingsTakes() async throws {
        let client = try await DaemonLauncher.connect()
        let me = try await client.me()
        func unreadable(_ address: String) async -> Bool {
            var asked = me
            asked.public = address
            do {
                _ = try await client.setMe(asked)
                return false
            } catch {
                return error.localizedDescription.contains("another version")
            }
        }
        for typed in ["203.0.113.10", " 198.51.100.7\n", "2001:db8::1", "::ffff:203.0.113.10", "::1", "0.0.0.0"] {
            let address = try #require(MeInfo.publicAddress(typed))
            #expect(await !unreadable(address), "\(typed)")
        }
        for typed in ["1", "203.0.113", "010.0.0.1", "1.2.3.04", "fe80::1%en0", "2001:db8::1%lo0", "00001::1"] {
            #expect(MeInfo.publicAddress(typed) == nil, "\(typed)")
            #expect(await unreadable(typed), "\(typed)")
        }
        _ = try await client.setMe(me)
        try await client.shutdown()
    }
}
