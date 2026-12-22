import Foundation

/// One thing that happened to a share, for its activity log.
nonisolated struct ActivityEntry: Codable, Identifiable, Equatable, Sendable {
    var id = UUID()
    let at: Date
    /// An SF Symbol.
    let symbol: String
    let text: String
}

/// A share that has ended, kept in the history so the owner sees what happened to it.
nonisolated struct EndedShare: Codable, Identifiable, Equatable, Sendable {
    let id: String
    let name: String
    let path: String
    let len: UInt64
    let zippedFiles: Int?
    let completed: UInt32
    let maxDownloads: UInt32
    let createdAt: Date
    let reason: EndReason
    let at: Date
    let activity: [ActivityEntry]

    init(_ share: ShareInfo, reason: EndReason, at: Date, activity: [ActivityEntry]) {
        id = share.id
        name = share.name
        path = share.path
        len = share.len
        zippedFiles = share.zippedFiles
        completed = share.completed
        maxDownloads = share.maxDownloads
        createdAt = Date(timeIntervalSince1970: TimeInterval(share.createdAt))
        self.reason = reason
        self.at = at
        self.activity = activity
    }
}

/// What the sidebar of the main window can show.
nonisolated enum SidebarItem: Hashable, Sendable {
    case newShare
    /// Receive with a transfer key from the sender.
    case receive
    /// Contacts: pair with another QuicFiles, and the ones paired.
    case contacts
    /// A direct transfer, by its id.
    case transfer(String)
    case share(String)
    case ended(String)
}

/// One entry of a saved list, or nil when it does not decode: one bad entry (written by another version,
/// say) costs that entry, not the whole history.
nonisolated struct Lossy<T: Decodable>: Decodable {
    let value: T?

    init(from decoder: Decoder) throws {
        value = try? T(from: decoder)
    }
}

/// The history of ended shares, kept in the app's defaults between launches.
nonisolated struct HistoryStore {
    static let limit = 100
    private let key = "endedShares"
    /// Nil keeps the history in memory only: for previews and tests.
    let defaults: UserDefaults?

    func load() -> [EndedShare] {
        guard let data = defaults?.data(forKey: key) else {
            return []
        }
        return (try? JSONDecoder().decode([Lossy<EndedShare>].self, from: data))?.compactMap(\.value) ?? []
    }

    func save(_ ended: [EndedShare]) {
        guard let defaults else {
            return
        }
        if let data = try? JSONEncoder().encode(Array(ended.prefix(Self.limit))) {
            defaults.set(data, forKey: key)
        }
    }
}

/// A finished direct transfer, kept in the history with what happened to it.
nonisolated struct EndedTransfer: Codable, Sendable {
    let transfer: TransferInfo
    let activity: [ActivityEntry]

    fileprivate var holdsSecrets: Bool { transfer.transferKey != nil || transfer.code != nil }

    fileprivate var withoutSecrets: EndedTransfer {
        var kept = transfer
        kept.transferKey = nil
        kept.code = nil
        return EndedTransfer(transfer: kept, activity: activity)
    }
}

/// Finished direct transfers, newest first, kept in the app's defaults between launches. Transfer keys and
/// codes are not kept: they are secrets, and a finished transfer has no use for them.
nonisolated struct DirectHistory {
    static let limit = 100
    private let key = "endedTransfers"
    let defaults: UserDefaults?

    func load() -> [EndedTransfer] {
        guard let data = defaults?.data(forKey: key) else {
            return []
        }
        let ended = (try? JSONDecoder().decode([Lossy<EndedTransfer>].self, from: data))?.compactMap(\.value) ?? []
        if ended.contains(where: \.holdsSecrets) {
            save(ended) // versions up to 0.3.8 kept the code: remove it from the disk now
        }
        return ended.reversed().map(\.withoutSecrets)
    }

    func save(_ ended: [EndedTransfer]) {
        guard let defaults else {
            return
        }
        if let data = try? JSONEncoder().encode(ended.prefix(Self.limit).map(\.withoutSecrets)) {
            defaults.set(data, forKey: key)
        }
    }
}
