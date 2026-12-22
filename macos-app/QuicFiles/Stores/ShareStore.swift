import AppKit
import Foundation
import Observation
import OSLog

/// What the app knows: the daemon's shares, kept up to date from its events.
@Observable
final class ShareStore {
    enum Connection: Equatable {
        case connecting
        case ready
        case failed(String)
    }

    private static let log = Logger(subsystem: "io.descoped.quicfiles.app", category: "store")

    private(set) var connection: Connection = .connecting
    /// Files straight to or from another QuicFiles.
    let direct: DirectStore
    private(set) var shares: [ShareInfo] = []
    private(set) var transfers: [String: Transfer] = [:]
    /// The latest thing that happened to each share, in a few words.
    private(set) var activity: [String: String] = [:]
    /// Everything that happened to each running share, oldest first.
    private(set) var log: [String: [ActivityEntry]] = [:]
    /// Ended shares, newest first, kept between launches.
    private(set) var ended: [EndedShare] = [] {
        didSet { history.save(ended) }
    }
    /// What the main window shows.
    var selection: SidebarItem? = .newShare
    /// A file or folder waiting in the main window's new-share form.
    var newShareItem: URL?
    /// The daemon's version, once connected.
    private(set) var serviceVersion: String?
    private(set) var isCreating = false
    var createError: String?
    /// Shown briefly after the link of a new share is copied.
    private(set) var copiedShareID: String?
    private(set) var copiedWindowsShareID: String?

    var notificationsOn: Bool {
        didSet { history.defaults?.set(notificationsOn, forKey: "notificationsOn") }
    }

    /// Reaches the daemon, starting it if needed; a stand-in under tests.
    var connect: () async throws -> DaemonClient = { try await DaemonLauncher.connect() }
    private var client: DaemonClient?
    private var eventsTask: Task<Void, Never>?
    private let notifier = Notifier()
    private let history: HistoryStore

    var isTransferring: Bool { !transfers.isEmpty || direct.isMoving }

    var selectedShare: ShareInfo? {
        guard case .share(let id) = selection else {
            return nil
        }
        return shares.first { $0.id == id }
    }

    /// `persistHistory: false` keeps the history and the settings in memory, for previews and tests.
    init(persistHistory: Bool = true) {
        history = HistoryStore(defaults: persistHistory ? .standard : nil)
        notificationsOn = history.defaults?.object(forKey: "notificationsOn") as? Bool ?? true
        ended = history.load()
        direct = DirectStore(defaults: history.defaults)
        direct.client = { [unowned self] in try await currentClient() }
        direct.attention = { [weak self] in self?.needsAttention($0) }
        direct.pairingAttention = { [weak self] in self?.needsAttention($0) }
    }

    /// Connects, starting the daemon if needed, and follows its events. Reconnects when the connection drops.
    func start() {
        guard eventsTask == nil else {
            return
        }
        eventsTask = Task { [weak self] in
            while !Task.isCancelled {
                await self?.followDaemon()
                try? await Task.sleep(for: .seconds(2))
            }
        }
    }

    #if DEBUG
    /// For previews only: show the store as connected without a daemon.
    func markReadyForPreview() {
        connection = .ready
    }
    #endif

    func retry() {
        eventsTask?.cancel()
        eventsTask = nil
        connection = .connecting
        start()
    }

    private func followDaemon() async {
        do {
            let client = try await connect()
            self.client = client
            let events = client.events()
            let now = try await client.shares()
            // Shares the daemon no longer has ended while the app was not listening.
            for gone in shares where !now.contains(where: { $0.id == gone.id }) {
                shareEnded(gone.id, because: .serviceStopped)
            }
            for share in now where log[share.id] == nil {
                log[share.id] = [ActivityEntry(at: share.createdDate, symbol: "link", text: "Sharing started.")]
            }
            shares = now
            transfers = [:]
            direct.reconcile(try await client.transfers())
            direct.reconcile(
                contacts: try await client.contacts(),
                pairings: try await client.pairings(),
                me: try await client.me()
            )
            serviceVersion = try? await client.health().version
            try Task.checkCancellation()
            connection = .ready
            for try await event in events {
                apply(event)
            }
            Self.log.info("the event stream ended")
        } catch {
            // Cancelled by Try Again or Stop Sharing: a newer attempt owns the connection now. URLSession
            // throws its own URLError.cancelled then, not CancellationError.
            guard !Task.isCancelled, !(error is CancellationError), (error as? URLError)?.code != .cancelled else {
                return
            }
            Self.log.error("lost the daemon: \(error.localizedDescription)")
            connection = .failed(error.localizedDescription)
        }
        if !Task.isCancelled {
            client = nil
        }
    }

    func apply(_ event: DaemonEvent) {
        switch event {
        case .shareStarted(let share):
            added(share)
        case .shareChanged(let share):
            changed(share)
        case .linkReady(let id):
            update(id) { $0.pending = false }
            record(id, "link", "The link opens now.")
            tell("The link opens now", "You can send the link for \(name(id)).")
        case let .downloadStarted(id, from, resumed):
            downloadStarted(id, from: from, resumedAt: resumed)
        case let .progress(id, sent, len, speed):
            transfers[id] = Transfer(sent: sent, len: len, bytesPerSec: speed)
        case let .downloadCompleted(id, completed, max):
            update(id) {
                $0.completed = completed
                $0.activeDownloads = $0.activeDownloads.saturatingDecrement()
            }
            transfers[id] = nil
            record(id, "checkmark.circle", "Download \(completed) of \(max) complete.")
            tell("Download complete", "\(name(id)) arrived (\(completed) of \(max)).")
        case let .downloadInterrupted(id, percent):
            downloadInterrupted(id, at: percent)
        case let .wrongPassphrase(id, count, max):
            record(id, "key", "Wrong passphrase typed (\(count) of \(max)).")
        case let .shareEnded(id, reason):
            shareEnded(id, because: reason)
        case .transferUpdated, .transferProgress, .pairingUpdated, .contactsChanged, .unknown:
            direct.apply(event)
        }
    }

    private func downloadStarted(_ id: String, from: String, resumedAt: UInt64?) {
        update(id) { $0.activeDownloads += 1 }
        if let resumedAt {
            record(id, "arrow.clockwise.circle", "Download resumed at \(resumedAt)% from \(from).")
        } else {
            record(id, "arrow.down.circle", "Download started from \(from).")
            tell("Download started", "\(name(id)) is downloading from \(from).")
        }
    }

    private func downloadInterrupted(_ id: String, at percent: UInt64) {
        update(id) { $0.activeDownloads = $0.activeDownloads.saturatingDecrement() }
        if shares.first(where: { $0.id == id })?.activeDownloads == 0 {
            transfers[id] = nil
        }
        record(id, "pause.circle", "Download interrupted at \(percent)%; it can resume.")
    }

    private func shareEnded(_ id: String, because reason: EndReason) {
        if let share = shares.first(where: { $0.id == id }) {
            record(id, "stop.circle", "Sharing ended. \(reason.sentence)")
            let entry = EndedShare(share, reason: reason, at: Date(), activity: log[id] ?? [])
            ended = Array(([entry] + ended.filter { $0.id != id }).prefix(HistoryStore.limit))
            if reason != .stopped {
                tell("Sharing ended", "\(share.name): \(reason.sentence)")
            }
        }
        shares.removeAll { $0.id == id }
        transfers[id] = nil
        activity[id] = nil
        log[id] = nil
        if selection == .share(id) {
            selection = .ended(id)
        }
    }

    private func changed(_ new: ShareInfo) {
        guard let old = shares.first(where: { $0.id == new.id }) else {
            return
        }
        update(new.id) {
            $0.maxDownloads = new.maxDownloads
            $0.expiresAt = new.expiresAt
        }
        if new.maxDownloads != old.maxDownloads {
            record(new.id, "plus.circle", "Now allows \(new.maxDownloads) downloads.")
        }
        if new.expiresAt != old.expiresAt {
            let until = new.expiresDate.formatted(date: .abbreviated, time: .shortened)
            record(new.id, "clock.badge.checkmark", "Now works until \(until).")
        }
    }

    private func added(_ share: ShareInfo) {
        guard !shares.contains(where: { $0.id == share.id }) else {
            return
        }
        shares.append(share)
        if log[share.id] == nil {
            log[share.id] = [ActivityEntry(at: share.createdDate, symbol: "link", text: "Sharing started.")]
        }
    }

    /// Notes what happened to a share: its latest line and its activity log.
    private func record(_ id: String, _ symbol: String, _ text: String) {
        activity[id] = text
        log[id, default: []].append(ActivityEntry(at: Date(), symbol: symbol, text: text))
    }

    /// Starts a share; the link (a network link's curl command) is copied to the clipboard once it works.
    /// Nil when it failed, with the reason in `createError`.
    func create(_ request: CreateShare) async -> ShareInfo? {
        isCreating = true
        createError = nil
        defer { isCreating = false }
        do {
            let client = try await currentClient()
            let share = try await client.create(request)
            added(share)
            if share.curl != nil {
                activity[share.id] = "curl command copied. Paste it into the other device's terminal."
            } else if share.pending {
                activity[share.id] = "Link copied. \(ShareInfo.pendingText)"
            } else if !request.local {
                activity[share.id] = "Link copied."
            }
            copy(share)
            return share
        } catch {
            createError = error.localizedDescription
            return nil
        }
    }

    /// Stops every share and the daemon.
    func stopService() async {
        eventsTask?.cancel()
        try? await (client ?? DaemonClient.fromControlFile())?.shutdown()
    }

    private func currentClient() async throws -> DaemonClient {
        if let client {
            return client
        }
        let client = try await connect()
        self.client = client
        return client
    }

    private func update(_ id: String, _ change: (inout ShareInfo) -> Void) {
        if let i = shares.firstIndex(where: { $0.id == id }) {
            change(&shares[i])
        }
    }

    private func name(_ id: String) -> String {
        shares.first { $0.id == id }?.name ?? "A file"
    }

    private func tell(_ title: String, _ body: String) {
        if notificationsOn {
            notifier.post(title: title, body: body)
        }
    }
}

/// What the windows ask of the store: the new-share form, the history and the clipboard.
extension ShareStore {
    /// Allows more downloads or more time on a running share.
    func change(_ share: ShareInfo, addDownloads: UInt32 = 0, extendSecs: UInt64 = 0) {
        Task {
            do {
                let new = try await currentClient().change(
                    share.id, ChangeShare(addDownloads: addDownloads, extendSecs: extendSecs)
                )
                changed(new)
            } catch {
                record(share.id, "exclamationmark.triangle", "Could not change it: \(error.localizedDescription)")
            }
        }
    }

    func stop(_ share: ShareInfo) {
        Task {
            do {
                try await currentClient().stop(share.id)
            } catch DaemonError.notFound { // it ended meanwhile; its end comes as an event
            } catch let error as DaemonError { // refused, so the service is still there
                record(share.id, "exclamationmark.triangle", "Could not stop it: \(error.localizedDescription)")
            } catch {
                connection = .failed(error.localizedDescription)
            }
        }
    }

    func stopAll() {
        for share in shares {
            stop(share)
        }
    }

    /// Opens the main window's new-share form for `url`.
    func startNewShare(_ url: URL?) {
        newShareItem = url
        selection = .newShare
    }

    func forget(_ id: String) {
        ended.removeAll { $0.id == id }
        if selection == .ended(id) {
            selection = .newShare
        }
    }

    func copy(_ share: ShareInfo) {
        put(share.copyText, marking: \.copiedShareID, share.id)
    }

    /// A network link's curl command for a Windows terminal.
    func copyForWindows(_ share: ShareInfo) {
        share.curlWindows.map { put($0, marking: \.copiedWindowsShareID, share.id) }
    }

    /// Puts `text` on the clipboard, and shows `id` as copied for two seconds.
    private func put(_ text: String, marking copied: ReferenceWritableKeyPath<ShareStore, String?>, _ id: String) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
        self[keyPath: copied] = id
        Task {
            try? await Task.sleep(for: .seconds(2))
            if self[keyPath: copied] == id {
                self[keyPath: copied] = nil
            }
        }
    }

    /// A direct transfer waits for the owner, or finished: show it, and say so when the app is not in front.
    func needsAttention(_ t: TransferInfo) {
        if t.state.needsAnswer {
            selection = .transfer(t.id)
        }
        let (title, body): (String, String)
        switch t.state {
        case .confirmCode:
            (title, body) = ("Check the code", "Someone connected to receive \(t.title). Compare the code with the recipient.")
        case .offered: (title, body) = ("Files offered", "\(t.peer.capitalizedFirst) offers \(t.title). Take it?")
        case .done: (title, body) = (t.direction == .send ? "Sent" : "Received", "\(t.title): every file matched its checksum.")
        case .failed: (title, body) = ("Transfer failed", "\(t.title): \(t.message ?? "it failed.")")
        default: return
        }
        if notificationsOn && !NSApp.isActive {
            notifier.post(title: title, body: body)
        }
    }

    /// The other side joined with an invite: the owner compares the code.
    func needsAttention(_ p: PairingInfo) {
        selection = .contacts
        if notificationsOn && !NSApp.isActive {
            notifier.post(title: "Check the code", body: "\(p.peer ?? "Someone") wants to become a contact. "
                + "Compare the code.")
        }
    }

    func clearEnded() {
        ended = []
        if case .ended = selection {
            selection = .newShare
        }
    }
}
