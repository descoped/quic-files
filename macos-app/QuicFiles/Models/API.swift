import Foundation

// The daemon's control API types, mirrored from `crates/quicfiles-core/src/api.rs`. The JSON uses snake_case;
// the coders below convert, so a field here is the Rust field in camelCase.

/// A share as the daemon reports it.
nonisolated struct ShareInfo: Codable, Identifiable, Equatable, Sendable {
    let id: String
    /// The name the recipient's browser saves the file as.
    let name: String
    /// What was shared, as given.
    let path: String
    let len: UInt64
    /// Number of files, when a folder was zipped.
    let zippedFiles: Int?
    let sha256: String
    let link: String
    /// Unix seconds.
    let createdAt: UInt64
    /// Unix seconds.
    var expiresAt: UInt64
    var maxDownloads: UInt32
    var completed: UInt32
    let allow: [String]
    let passphrase: Bool
    var activeDownloads: UInt32
    /// Sealed end to end: Cloudflare carries the file but cannot read it. False for a plain link (`--open`),
    /// a network link, and from a service older than sealed links, which made only plain ones.
    let sealed: Bool
    /// A network link's command for the other device's terminal: curl, pinned to this link's key.
    var curl: String?
    /// The same for a Windows terminal: `curl.exe`, as `curl` in Windows PowerShell is something else.
    var curlWindows: String?
    /// The link does not open yet: Cloudflare has not published its name. `link_ready` tells when it has.
    var pending = false

    /// What the app says of a link that is `pending`, in the place of the link: the words of the Rust apps'
    /// `PENDING_LINK`.
    static let pendingText = "Do not send this link yet: it does not open until Cloudflare has published its "
        + "address. That can take from a few minutes to half an hour, and QuicFiles tells you when it opens. To send "
        + "the file now, use Direct."

    /// What Copy puts on the clipboard: a network link's curl command, or the link.
    var copyText: String { curl ?? link }
    /// What the app says of a new link: what is on the clipboard, or that it is not there as it does not open yet.
    /// Nothing for one that opens only on this Mac.
    var copiedNote: String? {
        if curl != nil {
            return "curl command copied. Paste it into the other device's terminal."
        }
        if pending {
            return Self.pendingText
        }
        return isLocal ? nil : "Link copied."
    }
    var copyTitle: String {
        if pending {
            return "Copy Link Anyway"
        }
        return curl == nil ? "Copy Link" : "Copy curl Command"
    }

    var expiresDate: Date { Date(timeIntervalSince1970: TimeInterval(expiresAt)) }
    var createdDate: Date { Date(timeIntervalSince1970: TimeInterval(createdAt)) }

    /// Opens only on this Mac: a link made with `--local`, for testing. No tunnel, nothing leaves it.
    var isLocal: Bool { curl == nil && Self.isLoopbackLink(link) }

    /// Whether `link` goes to this machine: `localhost`, 127.0.0.0/8 or ::1.
    static func isLoopbackLink(_ link: String) -> Bool {
        let rest = link.range(of: "://").map { link[$0.upperBound...] } ?? link[...]
        let hostAndPort = rest.prefix { $0 != "/" && $0 != "#" }
        // "[::1]:8080", else "127.0.0.1:8080" or "localhost".
        let host = hostAndPort.hasPrefix("[")
            ? hostAndPort.dropFirst().prefix { $0 != "]" }
            : hostAndPort.prefix { $0 != ":" }
        return host == "localhost" || IPAddress.isLoopback(String(host))
    }
}

nonisolated extension ShareInfo {
    /// As the Rust type reads it: `sealed` is false when a service from before sealed links leaves it out.
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        name = try c.decode(String.self, forKey: .name)
        path = try c.decode(String.self, forKey: .path)
        len = try c.decode(UInt64.self, forKey: .len)
        zippedFiles = try c.decodeIfPresent(Int.self, forKey: .zippedFiles)
        sha256 = try c.decode(String.self, forKey: .sha256)
        link = try c.decode(String.self, forKey: .link)
        createdAt = try c.decode(UInt64.self, forKey: .createdAt)
        expiresAt = try c.decode(UInt64.self, forKey: .expiresAt)
        maxDownloads = try c.decode(UInt32.self, forKey: .maxDownloads)
        completed = try c.decode(UInt32.self, forKey: .completed)
        allow = try c.decode([String].self, forKey: .allow)
        passphrase = try c.decode(Bool.self, forKey: .passphrase)
        activeDownloads = try c.decode(UInt32.self, forKey: .activeDownloads)
        sealed = try c.decodeIfPresent(Bool.self, forKey: .sealed) ?? false
        curl = try c.decodeIfPresent(String.self, forKey: .curl)
        curlWindows = try c.decodeIfPresent(String.self, forKey: .curlWindows)
        pending = try c.decodeIfPresent(Bool.self, forKey: .pending) ?? false
    }
}

/// The body of `POST /v1/shares`.
nonisolated struct CreateShare: Encodable, Equatable, Sendable {
    var path: String
    var expiresSecs: UInt64
    var maxDownloads: UInt32
    var allow: [String]
    var passphrase: String?
    var local: Bool = false
    /// For a folder: only these, relative to it. Empty shares all of it.
    var include: [String] = []
    /// Served over HTTPS on this Mac's network address, for a device with only curl; no Cloudflare.
    var network: Bool = false
}

/// The body of `PATCH /v1/shares/{id}`: more downloads or more time for a running share.
nonisolated struct ChangeShare: Encodable, Equatable, Sendable {
    var addDownloads: UInt32 = 0
    var extendSecs: UInt64 = 0
}

nonisolated enum EndReason: String, Codable, Sendable {
    case limitReached = "limit_reached"
    case expired
    case stopped
    case locked
    case failed
    /// Not from the daemon: the share was gone when the app reconnected, as when the service was quit.
    case serviceStopped = "service_stopped"

    var sentence: String {
        switch self {
        case .limitReached: "The download limit was reached."
        case .expired: "The link expired."
        case .stopped: "You stopped it."
        case .locked: "Someone typed a wrong passphrase five times."
        case .failed: "Something went wrong."
        case .serviceStopped: "The sharing service stopped."
        }
    }

    /// A few words, for the sidebar.
    var short: String {
        switch self {
        case .limitReached: "Downloaded"
        case .expired: "Expired"
        case .stopped: "Stopped"
        case .locked: "Locked"
        case .failed: "Failed"
        case .serviceStopped: "Service stopped"
        }
    }
}

/// One event from `GET /v1/events`.
nonisolated enum DaemonEvent: Decodable, Equatable, Sendable {
    case shareStarted(ShareInfo)
    case downloadStarted(id: String, from: String, resumedAtPercent: UInt64?)
    /// `sent` is the furthest byte sent.
    case progress(id: String, sent: UInt64, len: UInt64, bytesPerSec: UInt64)
    case downloadCompleted(id: String, completed: UInt32, maxDownloads: UInt32)
    case downloadInterrupted(id: String, percent: UInt64)
    case wrongPassphrase(id: String, count: UInt32, max: UInt32)
    case shareEnded(id: String, reason: EndReason)
    /// The owner allowed more downloads or more time.
    case shareChanged(ShareInfo)
    /// Cloudflare has published the name of a link that was `pending`: it opens now.
    case linkReady(id: String)
    /// A direct transfer started or changed state.
    case transferUpdated(TransferInfo)
    /// Twice a second while a direct transfer moves bytes.
    case transferProgress(id: String, done: UInt64, total: UInt64, bytesPerSec: UInt64)
    /// A pairing started or changed state.
    case pairingUpdated(PairingInfo)
    /// The contacts, all of them, after one was added, renamed, removed or seen.
    case contactsChanged([ContactInfo])
    /// A kind this version of the app does not know; a newer daemon may send it.
    case unknown(String)

    fileprivate enum Keys: String, CodingKey {
        case type, share, id, from, resumedAtPercent, sent, len, bytesPerSec
        case completed, maxDownloads, percent, count, max, reason, transfer, done, total, pairing, contacts
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        let type = try c.decode(String.self, forKey: .type)
        func id() throws -> String { try c.decode(String.self, forKey: .id) }
        switch type {
        case "share_started", "share_changed":
            let share = try c.decode(ShareInfo.self, forKey: .share)
            self = type == "share_started" ? .shareStarted(share) : .shareChanged(share)
        case "link_ready":
            self = .linkReady(id: try id())
        case "download_started":
            self = .downloadStarted(
                id: try id(),
                from: try c.decode(String.self, forKey: .from),
                resumedAtPercent: try c.decodeIfPresent(UInt64.self, forKey: .resumedAtPercent)
            )
        case "progress":
            self = .progress(
                id: try id(),
                sent: try c.decode(UInt64.self, forKey: .sent),
                len: try c.decode(UInt64.self, forKey: .len),
                bytesPerSec: try c.decode(UInt64.self, forKey: .bytesPerSec)
            )
        case "download_completed":
            self = .downloadCompleted(
                id: try id(),
                completed: try c.decode(UInt32.self, forKey: .completed),
                maxDownloads: try c.decode(UInt32.self, forKey: .maxDownloads)
            )
        case "download_interrupted":
            self = .downloadInterrupted(id: try id(), percent: try c.decode(UInt64.self, forKey: .percent))
        case "wrong_passphrase":
            self = .wrongPassphrase(
                id: try id(),
                count: try c.decode(UInt32.self, forKey: .count),
                max: try c.decode(UInt32.self, forKey: .max)
            )
        case "transfer_updated", "transfer_progress", "pairing_updated", "contacts_changed":
            self = try Self.transferEvent(type, c)
        case "share_ended":
            self = .shareEnded(id: try id(), reason: try c.decode(EndReason.self, forKey: .reason))
        default:
            self = .unknown(type)
        }
    }
}

nonisolated extension DaemonEvent {
    private static func transferEvent(_ type: String, _ c: KeyedDecodingContainer<Keys>) throws -> DaemonEvent {
        switch type {
        case "transfer_updated":
            return .transferUpdated(try c.decode(TransferInfo.self, forKey: .transfer))
        case "pairing_updated":
            return .pairingUpdated(try c.decode(PairingInfo.self, forKey: .pairing))
        case "contacts_changed":
            return .contactsChanged(try c.decode([ContactInfo].self, forKey: .contacts))
        default:
            break
        }
        return .transferProgress(
            id: try c.decode(String.self, forKey: .id),
            done: try c.decode(UInt64.self, forKey: .done),
            total: try c.decode(UInt64.self, forKey: .total),
            bytesPerSec: try c.decode(UInt64.self, forKey: .bytesPerSec)
        )
    }
}

nonisolated struct Health: Decodable, Sendable {
    let version: String
    let pid: UInt32
}

nonisolated struct APIErrorBody: Decodable, Sendable {
    let error: String
}

/// Where the daemon says how to reach it: `control.json`.
nonisolated struct ControlInfo: Decodable, Sendable {
    let port: UInt16
    let token: String
    let pid: UInt32
}

nonisolated enum APICoding {
    static func decoder() -> JSONDecoder {
        let d = JSONDecoder()
        d.keyDecodingStrategy = .convertFromSnakeCase
        return d
    }

    static func encoder() -> JSONEncoder {
        let e = JSONEncoder()
        e.keyEncodingStrategy = .convertToSnakeCase
        return e
    }
}
