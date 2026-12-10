import Foundation

// Direct transfers in the daemon's control API, mirrored from `crates/quicfiles-core/src/api.rs`: files straight
// to or from another QuicFiles, end to end encrypted, with nobody in between.

nonisolated enum TransferDirection: String, Codable, Sendable {
    case send
    case receive
}

nonisolated enum TransferState: String, Codable, Sendable {
    /// Sending: waiting for the recipient to connect with the transfer key. Receiving: connecting to the sender.
    case waiting
    /// Sending: someone connected with the transfer key; the owner checks the code with the recipient.
    case confirmCode = "confirm_code"
    /// Receiving: connected; the owner reads the code to the sender, who confirms it.
    case showCode = "show_code"
    /// Receiving: the sender confirmed; the owner decides whether to take the files.
    case offered
    case transferring
    /// Every file arrived and matched its checksum.
    case done
    case failed
    case cancelled
    /// Not from the daemon: the transfer was gone when the app reconnected.
    case lost

    var isFinished: Bool { [.done, .failed, .cancelled, .lost].contains(self) }
    /// The owner has to answer before the transfer goes on.
    var needsAnswer: Bool { self == .confirmCode || self == .offered }
}

nonisolated struct TransferFile: Codable, Identifiable, Equatable, Sendable {
    let path: String
    let size: UInt64
    var id: String { path }
}

/// A direct transfer as the daemon reports it.
nonisolated struct TransferInfo: Codable, Identifiable, Equatable, Sendable {
    let id: String
    let direction: TransferDirection
    /// What is sent; when receiving, empty until the sender offers.
    var name: String
    /// Sending: what is sent. Receiving: the folder to save in.
    var path: String
    /// Sending: the transfer key to give the recipient.
    var transferKey: String?
    let reachableFromInternet: Bool
    var state: TransferState
    /// The code the two compare, once someone connected.
    var code: String?
    var files: [TransferFile]
    var total: UInt64
    var done: UInt64
    /// The latest thing that happened, or why it failed.
    var message: String?
    /// Receiving: where it was saved.
    var saved: String?
    let createdAt: UInt64
    /// The contact on the other side, by the name the owner knows it by.
    var contact: String?
    /// Sending: whether the owner gives the transfer key: always without a contact; with one, only when the
    /// contact could not be reached directly.
    var showTransferKey: Bool?

    var fraction: Double { total == 0 ? 0 : min(1, Double(done) / Double(total)) }
    var title: String { name.isEmpty ? "From \(peer)" : name }
    /// Who is on the other side, for a sentence.
    var peer: String { contact ?? (direction == .send ? "the recipient" : "the sender") }
    var givesTransferKey: Bool { direction == .send && (showTransferKey ?? (contact == nil)) }
    /// Where to show it in the Finder: what was saved, or sent.
    var finderPath: String { saved ?? path }
}

nonisolated extension TransferInfo {
    /// A service from before 0.3, which the app keeps while it is busy, names the transfer key `ticket`.
    private enum OldKeys: String, CodingKey {
        case ticket
        case showTicket
    }

    init(from decoder: any Decoder) throws {
        let keys = try decoder.container(keyedBy: CodingKeys.self)
        let old = try decoder.container(keyedBy: OldKeys.self)
        id = try keys.decode(String.self, forKey: .id)
        direction = try keys.decode(TransferDirection.self, forKey: .direction)
        name = try keys.decode(String.self, forKey: .name)
        path = try keys.decode(String.self, forKey: .path)
        transferKey = try keys.decodeIfPresent(String.self, forKey: .transferKey)
            ?? old.decodeIfPresent(String.self, forKey: .ticket)
        reachableFromInternet = try keys.decode(Bool.self, forKey: .reachableFromInternet)
        state = try keys.decode(TransferState.self, forKey: .state)
        code = try keys.decodeIfPresent(String.self, forKey: .code)
        files = try keys.decode([TransferFile].self, forKey: .files)
        total = try keys.decode(UInt64.self, forKey: .total)
        done = try keys.decode(UInt64.self, forKey: .done)
        message = try keys.decodeIfPresent(String.self, forKey: .message)
        saved = try keys.decodeIfPresent(String.self, forKey: .saved)
        createdAt = try keys.decode(UInt64.self, forKey: .createdAt)
        contact = try keys.decodeIfPresent(String.self, forKey: .contact)
        showTransferKey = try keys.decodeIfPresent(Bool.self, forKey: .showTransferKey)
            ?? old.decodeIfPresent(Bool.self, forKey: .showTicket)
    }
}

/// The body of `POST /v1/transfers/send`.
nonisolated struct SendDirect: Encodable, Equatable, Sendable {
    var path: String
    /// For a folder: only these, relative to it. Empty sends all of it.
    var include: [String] = []
    /// A contact (by id) to push to; without one, the owner gives the transfer key.
    var to: String?
}

/// The body of `POST /v1/transfers/receive`.
nonisolated struct ReceiveDirect: Encodable, Equatable, Sendable {
    var transferKey: String
    var dest: String
}

/// The body of `POST /v1/transfers/{id}/answer`.
nonisolated struct TransferAnswer: Encodable, Sendable {
    var accept: Bool
}

nonisolated enum TransferKey {
    /// Whether `text` looks like a QuicFiles transfer key; spaces and line breaks from chat apps are allowed.
    static func looksValid(_ text: String) -> Bool {
        let clean = text.filter { !$0.isWhitespace }.lowercased()
        return clean.hasPrefix("qf1-") && clean.count > 40
            && clean.dropFirst(4).allSatisfy { $0.isLetter || $0.isNumber }
    }
}

/// What "Paste Transfer Key" finds on the clipboard.
nonisolated enum PastedKey: Equatable {
    case receive(String)
    case problem(String)

    init(_ clipboard: String?, isOwn: (String) -> Bool) {
        let clean = (clipboard ?? "").filter { !$0.isWhitespace }
        if !TransferKey.looksValid(clean) {
            self = .problem("The clipboard holds no transfer key. Copy the whole key, which starts with qf1-.")
        } else if isOwn(clean) {
            self = .problem("This Mac made that transfer key for sending: give it to the recipient.")
        } else {
            self = .receive(clean)
        }
    }
}

// MARK: Contacts and pairing

/// A Mac or PC paired with this one: files go between them directly, without transfer keys or codes.
nonisolated struct ContactInfo: Codable, Identifiable, Equatable, Hashable, Sendable {
    let id: String
    var name: String
    /// Where it was last seen.
    let addrs: [String]
    /// Unix seconds.
    let pairedAt: UInt64
    let lastSeen: UInt64
}

/// This Mac as its contacts know it: `GET` and `PUT /v1/me`.
nonisolated struct MeInfo: Codable, Equatable, Sendable {
    var name: String
    /// The UDP port direct transfers use, the same every time so contacts find this Mac again.
    var port: UInt16
    /// The router's public address, when a port is forwarded by hand.
    var `public`: String?
    /// Where files from contacts are saved.
    var receiveDir: String
    /// Answers only: whether someone on another network can reach this Mac, once it has listened.
    var reachableFromInternet: Bool?
}

nonisolated enum PairingRole: String, Codable, Sendable {
    /// This Mac made the invite.
    case invite
    /// This Mac joins with an invite from the other side.
    case join
}

nonisolated enum PairingState: String, Codable, Sendable {
    /// Inviting: waiting for the other side. Joining: connecting.
    case waiting
    /// Inviting: the other side connected; the owner checks the code with them.
    case confirmCode = "confirm_code"
    /// Joining: the owner reads the code to the other side.
    case showCode = "show_code"
    case done
    case failed
    case cancelled

    var isFinished: Bool { [.done, .failed, .cancelled].contains(self) }
}

/// Two machines becoming contacts.
nonisolated struct PairingInfo: Codable, Identifiable, Equatable, Sendable {
    let id: String
    let role: PairingRole
    var state: PairingState
    var code: String?
    /// Inviting: the invite to give the other side.
    let invite: String?
    /// The other side's name, once known.
    var peer: String?
    var message: String?
    let createdAt: UInt64
}

/// The body of `POST /v1/pairings/join`.
nonisolated struct JoinPairing: Encodable, Sendable {
    var invite: String
}

/// The body of `PATCH /v1/contacts/{id}`.
nonisolated struct RenameContact: Encodable, Sendable {
    var name: String
}

nonisolated enum Invite {
    /// Whether `text` looks like a QuicFiles invite; spaces and line breaks from chat apps are allowed.
    static func looksValid(_ text: String) -> Bool {
        let clean = text.filter { !$0.isWhitespace }.lowercased()
        return clean.hasPrefix("qf1p-") && clean.count > 40
            && clean.dropFirst(5).allSatisfy { $0.isLetter || $0.isNumber }
    }
}

extension String {
    /// With a capital first letter, for a name that starts a sentence ("the recipient" → "The recipient").
    nonisolated var capitalizedFirst: String { prefix(1).uppercased() + dropFirst() }
}
