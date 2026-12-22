import Foundation

/// The few ways the app writes sizes, times and access.
nonisolated enum Format {
    static func bytes(_ n: UInt64) -> String {
        ByteCountFormatter.string(fromByteCount: Int64(clamping: n), countStyle: .file)
    }

    /// Time left until `date`, as "2d 3h", "3h 12m", "45m" or "less than a minute".
    static func timeLeft(until date: Date, now: Date = Date()) -> String {
        let secs = Int(date.timeIntervalSince(now))
        guard secs >= 60 else {
            return "less than a minute"
        }
        let (d, h, m) = (secs / 86_400, secs % 86_400 / 3600, secs % 3600 / 60)
        if d > 0 {
            return "\(d)d \(h)h"
        }
        if h > 0 {
            return "\(h)h \(m)m"
        }
        return "\(m)m"
    }

    static func downloads(_ share: ShareInfo) -> String {
        "\(share.completed) of \(share.maxDownloads) download\(share.maxDownloads == 1 ? "" : "s")"
    }

    /// "Email PIN", "Passphrase", both, or nil when the link alone opens it.
    static func access(_ share: ShareInfo) -> String? {
        var parts: [String] = []
        if !share.allow.isEmpty {
            parts.append("Email PIN")
        }
        if share.passphrase {
            parts.append("Passphrase")
        }
        return parts.isEmpty ? nil : parts.joined(separator: " + ")
    }

    /// Email addresses from what the owner typed: separated by commas, spaces or new lines.
    static func emails(from text: String) -> [String] {
        text.split(whereSeparator: { $0 == "," || $0 == ";" || $0.isWhitespace })
            .map(String.init)
            .filter { !$0.isEmpty }
    }

    /// True for "name@example.com" and "*@example.com".
    static func isEmailLike(_ text: String) -> Bool {
        let parts = text.split(separator: "@", omittingEmptySubsequences: false)
        return parts.count == 2 && !parts[0].isEmpty && parts[1].contains(".") && !parts[1].hasPrefix(".")
            && !parts[1].hasSuffix(".")
    }

    /// At least 6 characters, counted as the service counts them (Rust's `chars`): by Unicode scalar, so an
    /// emoji of several parts is more than one.
    static func isPassphraseLongEnough(_ text: String) -> Bool {
        text.unicodeScalars.count >= 6
    }
}

/// How long a new link lives.
nonisolated enum Expiry: Int, CaseIterable, Identifiable, Sendable {
    case hour = 3600
    case day = 86_400
    case week = 604_800
    case month = 2_592_000

    var id: Int { rawValue }

    var label: String {
        switch self {
        case .hour: "1 hour"
        case .day: "1 day"
        case .week: "7 days"
        case .month: "30 days"
        }
    }
}
