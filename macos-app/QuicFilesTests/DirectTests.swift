import Foundation
import Testing
@testable import QuicFiles

/// Direct transfers: the daemon's JSON, and what the store makes of it.
struct DirectTests {
    @Test func pasteTransferKeyTakesOnlyAKeySomeoneElseMade() {
        let key = "qf1-" + String(repeating: "ab2c", count: 30)
        let none = { (_: String) in false }
        // As a chat app breaks it into lines.
        let broken = " " + key.prefix(50) + "\n  " + key.dropFirst(50) + "\n"
        #expect(PastedKey(String(broken), isOwn: none) == .receive(key))
        for other in [nil, "", "https://example.trycloudflare.com/abc#key", "qf1-short"] {
            guard case .problem = PastedKey(other, isOwn: none) else {
                Issue.record("\(other ?? "nothing") taken for a transfer key")
                continue
            }
        }
        guard case .problem(let why) = PastedKey(key, isOwn: { $0 == key }) else {
            Issue.record("this Mac's own key was taken")
            return
        }
        #expect(why.contains("recipient"))
    }

    /// A transfer key is read without regard to case, by the service as by the app: this Mac's own key,
    /// pasted back with its letters in another case, is still its own.
    @Test @MainActor
    func thisMacsOwnKeyIsKnownInAnyCase() {
        let store = DirectStore()
        store.updated(Self.transfer(.waiting))
        #expect(store.isOwn("qf1-abc"))
        #expect(store.isOwn(" QF1-ABC\n"))
        #expect(store.isOwn("Qf1-aBc"))
        #expect(!store.isOwn("qf1-abd"))
        #expect(!store.isOwn(""))
    }

    static let json = """
    {"type":"transfer_updated","transfer":{"id":"d1a2b3c4d","direction":"send","name":"Contract",
    "path":"/Users/me/Contract","transfer_key":"qf1-abc","reachable_from_internet":false,"state":"confirm_code",
    "code":"479 723","files":[{"path":"a.pdf","size":1200}],"total":1200,"done":0,"message":null,
    "saved":null,"created_at":1764800000}}
    """

    static func transfer(_ state: TransferState, id: String = "d1", direction: TransferDirection = .send) -> TransferInfo {
        TransferInfo(
            id: id, direction: direction, name: "Contract", path: "/tmp/Contract", transferKey: "qf1-abc",
            reachableFromInternet: false, state: state, code: "479 723",
            files: [TransferFile(path: "a.pdf", size: 1200)], total: 1200, done: 0, message: nil, saved: nil,
            createdAt: 1_764_800_000
        )
    }

    @Test
    func decodesTransferEvents() throws {
        let event = try APICoding.decoder().decode(DaemonEvent.self, from: Data(Self.json.utf8))
        guard case .transferUpdated(let t) = event else {
            Issue.record("decoded as \(event)")
            return
        }
        #expect(t.state == .confirmCode)
        #expect(t.code == "479 723")
        #expect(t.reachableFromInternet == false)
        #expect(t.files.first?.size == 1200)
        let progress = #"{"type":"transfer_progress","id":"d1","done":600,"total":1200,"bytes_per_sec":300}"#
        #expect(try APICoding.decoder().decode(DaemonEvent.self, from: Data(progress.utf8))
            == .transferProgress(id: "d1", done: 600, total: 1200, bytesPerSec: 300))
    }

    /// Quitting stops the service and ends direct transfers and invites too, so the prompt names each.
    @Test
    func quittingAsksAboutTransfersAndInvitesToo() throws {
        #expect(QuitQuestion(links: 0, transfers: 0, pairings: 0) == nil)
        let transfer = try #require(QuitQuestion(links: 0, transfers: 1, pairings: 0))
        #expect(transfer.title == "Stop sharing and quit?")
        #expect(transfer.text.contains("the direct transfer under way ends at once."))
        #expect(transfer.text.contains("keep sharing in the menu bar"))
        let noMenuBar = try #require(QuitQuestion(links: 1, transfers: 0, pairings: 0, showMenuBarIcon: false))
        #expect(!noMenuBar.text.contains("menu bar"))
        let all = try #require(QuitQuestion(links: 2, transfers: 3, pairings: 1))
        #expect(all.title == "Stop sharing 6 items and quit?")
        #expect(all.text.contains("every link stops working, the 3 direct transfers under way end and "
            + "the invite waiting stops working at once."))
    }

    /// A service from before 0.3, kept while busy, still names the transfer key `ticket`.
    @Test
    func readsTheTransferKeyByItsOldName() throws {
        let old = Self.json
            .replacingOccurrences(of: "\"transfer_key\"", with: "\"ticket\"")
            .replacingOccurrences(of: "\"created_at\"", with: "\"show_ticket\":true,\"created_at\"")
        guard case .transferUpdated(let t) = try APICoding.decoder().decode(DaemonEvent.self, from: Data(old.utf8)) else {
            Issue.record("not a transfer")
            return
        }
        #expect(t.transferKey == "qf1-abc")
        #expect(t.showTransferKey == true)
        #expect(t.givesTransferKey)
    }

    @Test
    func asksForAttentionWhenTheOwnerMustAnswerAndWhenItEnds() {
        let store = DirectStore()
        var called: [TransferState] = []
        store.attention = { called.append($0.state) }
        store.updated(Self.transfer(.waiting))
        store.updated(Self.transfer(.confirmCode))
        store.updated(Self.transfer(.transferring))
        store.progress("d1", done: 600, total: 1200, bytesPerSec: 300)
        #expect(store.transfer("d1")?.fraction == 0.5)
        store.updated(Self.transfer(.done))
        #expect(called == [.confirmCode, .done])
        #expect(store.log["d1"]?.count == 4)
        #expect(store.speed["d1"] == nil)
    }

    @Test
    func aTransferTheServiceLostIsMarkedSoAndKept() throws {
        let suite = "quicfiles-test-\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let store = DirectStore(defaults: defaults)
        store.updated(Self.transfer(.done, id: "finished"))
        store.updated(Self.transfer(.transferring, id: "gone"))
        store.progress("gone", done: 600, total: 1200, bytesPerSec: 300)
        store.reconcile([])
        #expect(store.transfer("gone")?.state == .lost)
        #expect(store.transfer("finished")?.state == .done)
        #expect(store.speed["gone"] == nil)
        // The next launch still has it.
        #expect(DirectStore(defaults: defaults).transfer("gone")?.state == .lost)
    }

    @Test
    func recognisesTransferKeys() {
        let transferKey = "qf1-" + String(repeating: "abc234", count: 50)
        #expect(TransferKey.looksValid(transferKey))
        #expect(TransferKey.looksValid(String(transferKey.prefix(100)) + "\n  " + transferKey.dropFirst(100)))
        #expect(!TransferKey.looksValid("https://example.trycloudflare.com/abc"))
        #expect(!TransferKey.looksValid("qf1-short"))
    }

    @Test
    func decodesContactsAndPairings() throws {
        let pairing = #"{"type":"pairing_updated","pairing":{"id":"d9","role":"invite","state":"confirm_code","#
            + #""code":"123 456","invite":"qf1p-abc","peer":"Kari's PC","message":null,"created_at":1764800000}}"#
        guard case .pairingUpdated(let p) = try APICoding.decoder().decode(DaemonEvent.self, from: Data(pairing.utf8)) else {
            Issue.record("not a pairing")
            return
        }
        #expect(p.role == .invite && p.state == .confirmCode && p.peer == "Kari's PC")
        let contacts = #"{"type":"contacts_changed","contacts":[{"id":"ab12","name":"Kari's PC","#
            + #""addrs":["192.168.1.20:41000"],"paired_at":1764800000,"last_seen":1764800100}]}"#
        guard case .contactsChanged(let list) = try APICoding.decoder().decode(DaemonEvent.self, from: Data(contacts.utf8)) else {
            Issue.record("not contacts")
            return
        }
        #expect(list.map(\.name) == ["Kari's PC"])
        #expect(list.first?.lastSeen == 1_764_800_100)
        // MeInfo goes back as snake case, without the answer-only field when it is nil.
        let me = MeInfo(name: "Alex's Mac", port: 41000, public: nil, receiveDir: "/Users/me/Downloads")
        let body = try #require(String(data: try APICoding.encoder().encode(me), encoding: .utf8))
        #expect(body.contains(#""receive_dir""#) && !body.contains("reachable"))
    }

    @Test
    func aTransferKeyIsGivenOnlyWithoutAContactOrWhenTheContactCannotBeReached() {
        var t = Self.transfer(.waiting)
        #expect(t.givesTransferKey)
        t.contact = "Kari's PC"
        #expect(!t.givesTransferKey)
        t.showTransferKey = true
        #expect(t.givesTransferKey)
        #expect(t.peer == "Kari's PC")
        #expect(Self.transfer(.waiting, direction: .receive).givesTransferKey == false)
    }

    @Test
    func asksOnceWhenSomeoneJoinsAndTellsHowItEnded() {
        let store = DirectStore()
        var asked = 0
        store.pairingAttention = { _ in asked += 1 }
        let waiting = PairingInfo(id: "p1", role: .invite, state: .waiting, code: nil, invite: "qf1p-abc",
                                  peer: nil, message: nil, createdAt: 1)
        store.apply(.pairingUpdated(waiting))
        var confirm = waiting
        confirm.state = .confirmCode
        confirm.peer = "Kari's PC"
        store.apply(.pairingUpdated(confirm))
        store.apply(.pairingUpdated(confirm))
        #expect(asked == 1)
        #expect(store.pairings.count == 1)
        var done = confirm
        done.state = .done
        done.message = "Kari's PC is a contact now."
        store.apply(.pairingUpdated(done))
        #expect(store.pairings.isEmpty)
        #expect(store.contactsMessage == "Kari's PC is a contact now.")
    }

    /// "Not the Same" (or a joiner gone before the end) puts the invite back to waiting: it shows again, and the
    /// next person who joins is asked about once more.
    @Test
    func aDeclinedCodeGoesBackToTheInvite() {
        let store = DirectStore()
        var asked: [String?] = []
        store.pairingAttention = { asked.append($0.peer) }
        var pairing = PairingInfo(id: "p1", role: .invite, state: .confirmCode, code: "123 456", invite: "qf1p-abc",
                                  peer: "Someone", message: nil, createdAt: 1)
        store.apply(.pairingUpdated(pairing))
        pairing.state = .waiting
        pairing.code = nil
        pairing.peer = nil
        pairing.message = "The codes were not the same. The invite still works."
        store.apply(.pairingUpdated(pairing))
        #expect(store.pairings.first?.state == .waiting)
        #expect(store.pairings.first?.invite == "qf1p-abc")
        pairing.state = .confirmCode
        pairing.code = "654 321"
        pairing.peer = "Kari's PC"
        store.apply(.pairingUpdated(pairing))
        #expect(asked == ["Someone", "Kari's PC"])
    }

    @Test
    func finishedTransfersAreKeptWithoutTheirTransferKeysAndCodes() throws {
        let suite = "quicfiles-test-\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let history = DirectHistory(defaults: defaults)
        let older = EndedTransfer(transfer: Self.transfer(.done, id: "old"), activity: [])
        let newer = EndedTransfer(transfer: Self.transfer(.failed, id: "new"), activity: [
            ActivityEntry(at: Date(), symbol: "xmark", text: "It failed."),
        ])
        history.save([newer, older])
        let loaded = history.load()
        #expect(loaded.map(\.transfer.id) == ["old", "new"])
        #expect(loaded.last?.activity.first?.text == "It failed.")
        let kept = try #require(defaults.data(forKey: "endedTransfers").flatMap { String(data: $0, encoding: .utf8) })
        #expect(!kept.contains("qf1-abc") && !kept.contains("479 723"))
    }

    /// Versions up to 0.3.8 kept the code: it leaves the disk when the history is read, not at the next transfer.
    @Test
    func aCodeAnOlderVersionKeptIsRemoved() throws {
        let suite = "quicfiles-test-\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let old = EndedTransfer(transfer: Self.transfer(.done), activity: [])
        defaults.set(try JSONEncoder().encode([old]), forKey: "endedTransfers")
        let loaded = DirectHistory(defaults: defaults).load()
        #expect(loaded.map(\.transfer.id) == ["d1"])
        #expect(loaded.first?.transfer.code == nil && loaded.first?.transfer.transferKey == nil)
        let kept = try #require(defaults.data(forKey: "endedTransfers").flatMap { String(data: $0, encoding: .utf8) })
        #expect(kept.contains("d1") && !kept.contains("qf1-abc") && !kept.contains("479 723"))
    }

    /// One entry that no longer reads costs that entry, not the whole history.
    @Test
    func aBadHistoryEntryCostsOnlyItself() throws {
        let suite = "quicfiles-test-\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let history = DirectHistory(defaults: defaults)
        history.save([
            EndedTransfer(transfer: Self.transfer(.done, id: "kept"), activity: []),
            EndedTransfer(transfer: Self.transfer(.done, id: "spoilt"), activity: []),
        ])
        let data = try #require(defaults.data(forKey: "endedTransfers"))
        var entries = try #require(try JSONSerialization.jsonObject(with: data) as? [Any])
        entries[1] = ["something": "else"]
        defaults.set(try JSONSerialization.data(withJSONObject: entries), forKey: "endedTransfers")
        #expect(history.load().map(\.transfer.id) == ["kept"])
    }
}
