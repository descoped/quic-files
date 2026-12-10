import AppKit
import Foundation
import Observation

/// The direct transfers: files straight to or from another QuicFiles, with nobody in between, and the
/// contacts they go to without transfer keys. They run in the daemon; this follows them through the events
/// `ShareStore` passes on, and keeps the finished transfers between launches.
@Observable
final class DirectStore {
    /// Oldest first.
    private(set) var transfers: [TransferInfo] = []
    /// Paired Macs and PCs, by name.
    private(set) var contacts: [ContactInfo] = []
    /// Pairings under way, oldest first.
    private(set) var pairings: [PairingInfo] = []
    /// This Mac as its contacts know it, once the daemon said.
    private(set) var me: MeInfo?
    /// What the last pairing came to, or why a contact action failed.
    var contactsMessage: String?
    /// The contact the next new share goes to, chosen from Contacts.
    var sendTo: String?
    private(set) var speed: [String: UInt64] = [:]
    /// Everything that happened to each transfer, oldest first.
    private(set) var log: [String: [ActivityEntry]] = [:]
    private(set) var isStarting = false
    var startError: String?
    /// Shown briefly after a transfer key is copied.
    private(set) var copiedID: String?

    /// The transfer keys received with, so a failed transfer can be tried again: it resumes where it stopped.
    private var transferKeys: [String: ReceiveDirect] = [:]
    /// The failed transfers being tried again now, by id.
    private(set) var retrying: Set<String> = []
    /// Why the last Try Again of a transfer was refused, by its id.
    private(set) var retryError: [String: String] = [:]

    /// The daemon to talk to; set by `ShareStore`.
    var client: () async throws -> DaemonClient = { throw DaemonError.message("The sharing service is not running.") }
    /// Called when a transfer needs the owner: to compare a code, or to take files. Or when one finished.
    var attention: (TransferInfo) -> Void = { _ in /* until ShareStore sets it */ }
    /// Called when the other side joined with an invite and the owner compares the code.
    var pairingAttention: (PairingInfo) -> Void = { _ in /* until ShareStore sets it */ }

    private let history: DirectHistory

    /// `persist: true` keeps finished transfers between launches; without it, in memory only (previews, tests).
    init(persist: Bool = false) {
        history = DirectHistory(defaults: persist ? .standard : nil)
        for ended in history.load() {
            transfers.append(ended.transfer)
            log[ended.transfer.id] = ended.activity
        }
    }

    private func saveHistory() {
        let finished = transfers.filter { $0.state.isFinished }
        history.save(finished.reversed().map { t in
            var kept = t
            kept.transferKey = nil
            return EndedTransfer(transfer: kept, activity: log[t.id] ?? [])
        })
    }

    var active: [TransferInfo] { transfers.filter { !$0.state.isFinished } }
    var isMoving: Bool { transfers.contains { $0.state == .transferring } }

    /// `text` is a transfer key this Mac made for sending: it goes to the recipient, it cannot be received here.
    func isOwn(_ text: String) -> Bool {
        let clean = text.filter { !$0.isWhitespace }.lowercased() // the service reads a key in any case, so here too
        return !clean.isEmpty && transfers.contains { $0.transferKey?.lowercased() == clean }
    }

    func transfer(_ id: String) -> TransferInfo? {
        transfers.first { $0.id == id }
    }

    /// Contacts, pairings and this Mac as the daemon has them, after (re)connecting.
    func reconcile(contacts: [ContactInfo], pairings: [PairingInfo], me: MeInfo) {
        self.contacts = contacts.sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
        self.pairings = pairings
        self.me = me
    }

    /// What the daemon has now, after (re)connecting: transfers it no longer has were lost with it.
    func reconcile(_ now: [TransferInfo]) {
        for i in transfers.indices where !transfers[i].state.isFinished && !now.contains(where: { $0.id == transfers[i].id }) {
            transfers[i].state = .lost
            transfers[i].message = "The sharing service stopped during the transfer."
            note(transfers[i].id, "exclamationmark.triangle", "The sharing service stopped during the transfer.")
        }
        for t in now {
            updated(t)
        }
    }

    func updated(_ new: TransferInfo) {
        let old = transfer(new.id)
        if let i = transfers.firstIndex(where: { $0.id == new.id }) {
            transfers[i] = new
        } else {
            transfers.append(new)
        }
        guard old?.state != new.state || old?.message != new.message else {
            return
        }
        if let line = Self.describe(new) {
            note(new.id, line.symbol, line.text)
        }
        if new.state.needsAnswer || (new.state.isFinished && old != nil && old?.state.isFinished == false) {
            attention(new)
        }
        if new.state.isFinished {
            speed[new.id] = nil
            saveHistory()
        }
    }

    /// Follows the daemon's events about direct transfers; others are not for this.
    func apply(_ event: DaemonEvent) {
        switch event {
        case .transferUpdated(let transfer):
            updated(transfer)
        case let .transferProgress(id, done, total, speed):
            progress(id, done: done, total: total, bytesPerSec: speed)
        case .pairingUpdated(let pairing):
            pairingUpdated(pairing)
        case .contactsChanged(let contacts):
            self.contacts = contacts.sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
        default:
            break
        }
    }

    func progress(_ id: String, done: UInt64, total: UInt64, bytesPerSec: UInt64) {
        guard let i = transfers.firstIndex(where: { $0.id == id }) else {
            return
        }
        transfers[i].done = done
        transfers[i].total = total
        speed[id] = bytesPerSec
    }

    /// A line for the activity log, for each state a transfer reaches.
    static func describe(_ t: TransferInfo) -> (symbol: String, text: String)? {
        let sending = t.direction == .send
        switch t.state {
        case .waiting:
            if let message = t.message {
                return ("info.circle", message)
            }
            return sending
                ? ("ticket", "Ready. Waiting for the recipient to connect with the transfer key.")
                : ("antenna.radiowaves.left.and.right", "Connecting directly to the sender…")
        case .confirmCode:
            return ("person.badge.key", "Someone connected with the transfer key. Check the code with the recipient.")
        case .showCode:
            return ("person.badge.key", "Connected. Read the code to the sender.")
        case .offered:
            return ("tray.and.arrow.down", "\(t.peer.capitalizedFirst) offers \(t.title).")
        case .transferring:
            return ("arrow.left.arrow.right", sending ? (t.message ?? "Sending directly.") : "Receiving directly.")
        case .done:
            return ("checkmark.seal", sending
                ? "Sent. \(t.peer.capitalizedFirst) has every file, and each matched its checksum."
                : "Received. Every file matched its checksum.")
        case .failed:
            return ("exclamationmark.triangle", t.message ?? "It failed.")
        case .cancelled:
            return ("xmark.circle", t.message ?? "Cancelled.")
        case .lost:
            return nil
        }
    }

    private func note(_ id: String, _ symbol: String, _ text: String) {
        guard log[id]?.last?.text != text else {
            return
        }
        log[id, default: []].append(ActivityEntry(at: Date(), symbol: symbol, text: text))
    }

    // MARK: What the windows ask

    /// Lists and checksums what is sent and returns the transfer with its transfer key; nil when it failed, with
    /// the reason in `startError`.
    func send(_ request: SendDirect) async -> TransferInfo? {
        await starting { try await $0.sendDirect(request) }
    }

    func receive(transferKey: String, into folder: URL) async -> TransferInfo? {
        let request = ReceiveDirect(transferKey: transferKey, dest: folder.standardizedFileURL.path)
        let started = await starting { try await $0.receiveDirect(request) }
        if let started {
            transferKeys[started.id] = request
        }
        return started
    }

    /// Tries a failed receive again with the same transfer key, once at a time; what already arrived is kept.
    func retry(_ t: TransferInfo) async -> TransferInfo? {
        guard let request = transferKeys[t.id], !retrying.contains(t.id) else {
            return nil
        }
        retrying.insert(t.id)
        retryError[t.id] = nil
        defer { retrying.remove(t.id) }
        do {
            let again = try await client().receiveDirect(request)
            updated(again)
            transferKeys[again.id] = request
            log[again.id] = (log[t.id] ?? []) + [ActivityEntry(at: Date(), symbol: "arrow.clockwise", text: "Trying again.")]
            forget(t.id)
            return again
        } catch {
            retryError[t.id] = error.localizedDescription
            note(t.id, "exclamationmark.triangle", "Could not try again: \(error.localizedDescription)")
            return nil
        }
    }

    func canRetry(_ t: TransferInfo) -> Bool {
        t.direction == .receive && (t.state == .failed || t.state == .lost) && transferKeys[t.id] != nil
    }

    func answer(_ t: TransferInfo, accept: Bool) {
        Task {
            do {
                try await client().answer(t.id, accept: accept)
            } catch {
                note(t.id, "exclamationmark.triangle", error.localizedDescription)
            }
        }
    }

    func cancel(_ t: TransferInfo) {
        Task {
            do {
                try await client().cancelTransfer(t.id)
            } catch {
                note(t.id, "exclamationmark.triangle", error.localizedDescription)
            }
        }
    }

    func forget(_ id: String) {
        transfers.removeAll { $0.id == id }
        log[id] = nil
        speed[id] = nil
        transferKeys[id] = nil
        retryError[id] = nil
        saveHistory()
    }

    func clearFinished() {
        for t in transfers where t.state.isFinished {
            forget(t.id)
        }
    }

    func copyTransferKey(_ t: TransferInfo) {
        guard let transferKey = t.transferKey else {
            return
        }
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(transferKey, forType: .string)
        copiedID = t.id
        Task {
            try? await Task.sleep(for: .seconds(2))
            if copiedID == t.id {
                copiedID = nil
            }
        }
    }

    private func starting(_ call: (DaemonClient) async throws -> TransferInfo) async -> TransferInfo? {
        isStarting = true
        startError = nil
        defer { isStarting = false }
        do {
            let t = try await call(client())
            updated(t)
            return t
        } catch {
            startError = error.localizedDescription
            return nil
        }
    }
}

// MARK: Contacts and pairing

extension DirectStore {
    func contact(_ id: String) -> ContactInfo? {
        contacts.first { $0.id == id }
    }

    private func pairingUpdated(_ p: PairingInfo) {
        let old = pairings.first { $0.id == p.id }
        if p.state.isFinished {
            pairings.removeAll { $0.id == p.id }
            if p.state != .cancelled {
                contactsMessage = p.message
            }
            return
        }
        if let i = pairings.firstIndex(where: { $0.id == p.id }) {
            pairings[i] = p
        } else {
            pairings.append(p)
        }
        if p.state == .confirmCode, old?.state != .confirmCode {
            pairingAttention(p)
        }
    }

    /// Makes an invite; the pairing shows until the other side joined, or it is cancelled.
    func invite() {
        contacting { _ = try await $0.invite() }
    }

    func join(_ invite: String) {
        let clean = invite.filter { !$0.isWhitespace }
        contacting { _ = try await $0.join(clean) }
    }

    func answer(_ p: PairingInfo, accept: Bool) {
        contacting { try await $0.answerPairing(p.id, accept: accept) }
    }

    func cancel(_ p: PairingInfo) {
        contacting { try await $0.cancelPairing(p.id) }
    }

    func rename(_ c: ContactInfo, to name: String) {
        contacting { _ = try await $0.renameContact(c.id, to: name) }
    }

    func remove(_ c: ContactInfo) {
        contacting { try await $0.removeContact(c.id) }
    }

    /// Saves this Mac's name, port and folder for files from contacts; the error, if it failed.
    func save(_ new: MeInfo) async -> String? {
        do {
            me = try await client().setMe(new)
            return nil
        } catch {
            return error.localizedDescription
        }
    }

    /// Asks the daemon again, for whether this Mac can be reached now.
    func refreshMe() async {
        if let fresh = try? await client().me() {
            me = fresh
        }
    }

    private func contacting(_ call: @escaping (DaemonClient) async throws -> Void) {
        contactsMessage = nil
        Task {
            do {
                try await call(client())
            } catch {
                contactsMessage = error.localizedDescription
            }
        }
    }
}

/// A finished direct transfer, kept in the history with what happened to it.
nonisolated struct EndedTransfer: Codable, Sendable {
    let transfer: TransferInfo
    let activity: [ActivityEntry]
}

/// Finished direct transfers, newest first, kept in the app's defaults between launches. Transfer keys are not
/// kept: they are secrets, and a finished transfer has no use for one.
nonisolated struct DirectHistory {
    static let limit = 100
    private let key = "endedTransfers"
    let defaults: UserDefaults?

    func load() -> [EndedTransfer] {
        guard let data = defaults?.data(forKey: key) else {
            return []
        }
        let ended = (try? JSONDecoder().decode([Lossy<EndedTransfer>].self, from: data))?.compactMap(\.value) ?? []
        return ended.reversed()
    }

    func save(_ ended: [EndedTransfer]) {
        guard let defaults else {
            return
        }
        if let data = try? JSONEncoder().encode(Array(ended.prefix(Self.limit))) {
            defaults.set(data, forKey: key)
        }
    }
}
