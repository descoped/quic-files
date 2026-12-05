import Foundation

// Direct transfers in the daemon's control API, mirrored from `crates/quicfiles-core/src/api.rs`: files straight
// to or from a friend's QuicFiles, end to end encrypted, with nobody in between.

nonisolated enum TransferDirection: String, Codable, Sendable {
    case send
    case receive
}

nonisolated enum TransferState: String, Codable, Sendable {
    /// Sending: waiting for the friend to connect with the ticket. Receiving: connecting to the sender.
    case waiting
    /// Sending: someone connected with the ticket; the owner checks the code with the friend.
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
    /// Sending: the ticket to give the friend.
    var ticket: String?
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
    /// Sending: whether the owner gives the ticket: always without a contact; with one, only when the
    /// contact could not be reached directly.
    var showTicket: Bool?

    var fraction: Double { total == 0 ? 0 : min(1, Double(done) / Double(total)) }
    var title: String { name.isEmpty ? "From \(friend)" : name }
    /// Who is on the other side, for a sentence.
    var friend: String { contact ?? "a friend" }
    var givesTicket: Bool { direction == .send && (showTicket ?? (contact == nil)) }
    /// Where to show it in the Finder: what was saved, or sent.
    var finderPath: String { saved ?? path }
}

/// The body of `POST /v1/transfers/send`.
nonisolated struct SendDirect: Encodable, Equatable, Sendable {
    var path: String
    /// For a folder: only these, relative to it. Empty sends all of it.
    var include: [String] = []
    /// A contact (by id) to push to; without one, the owner gives the ticket.
    var to: String?
}

/// The body of `POST /v1/transfers/receive`.
nonisolated struct ReceiveDirect: Encodable, Equatable, Sendable {
    var ticket: String
    var dest: String
}

/// The body of `POST /v1/transfers/{id}/answer`.
nonisolated struct TransferAnswer: Encodable, Sendable {
    var accept: Bool
}

nonisolated enum Ticket {
    /// Whether `text` looks like a QuicFiles ticket; spaces and line breaks from chat apps are allowed.
    static func looksValid(_ text: String) -> Bool {
        let clean = text.filter { !$0.isWhitespace }.lowercased()
        return clean.hasPrefix("qf1-") && clean.count > 40
            && clean.dropFirst(4).allSatisfy { $0.isLetter || $0.isNumber }
    }
}

// MARK: Contacts and pairing

/// A Mac or PC paired with this one: files go between them directly, without tickets or codes.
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
    /// This Mac joins with a friend's invite.
    case join
}

nonisolated enum PairingState: String, Codable, Sendable {
    /// Inviting: waiting for the friend. Joining: connecting.
    case waiting
    /// Inviting: the friend connected; the owner checks the code with the friend.
    case confirmCode = "confirm_code"
    /// Joining: the owner reads the code to the friend.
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
    /// Inviting: the invite to give the friend.
    let invite: String?
    /// The friend's name, once known.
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
    /// With a capital first letter, for a name that starts a sentence ("a friend" → "A friend").
    nonisolated var capitalizedFirst: String { prefix(1).uppercased() + dropFirst() }
}
