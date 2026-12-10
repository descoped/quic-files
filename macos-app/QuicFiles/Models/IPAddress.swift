import Foundation

/// IP addresses as the service reads them (Rust's `std::net::IpAddr`), which is stricter than `inet_pton` or
/// the Network framework: IPv4 only as four decimal numbers without leading zeros (`010.0.0.1`, `203.0.113`
/// and `1` are refused), IPv6 without a zone (`fe80::1%en0`) or brackets.
nonisolated enum IPAddress {
    static func isValid(_ text: String) -> Bool {
        isIPv4(text) || ipv6Bytes(text) != nil
    }

    /// 127.0.0.0/8 or ::1, as Rust's `is_loopback`.
    static func isLoopback(_ text: String) -> Bool {
        if isIPv4(text) {
            return text.hasPrefix("127.")
        }
        return ipv6Bytes(text) == Array(repeating: 0, count: 15) + [1]
    }

    private static func isIPv4(_ text: some StringProtocol) -> Bool {
        let parts = text.split(separator: ".", omittingEmptySubsequences: false)
        return parts.count == 4 && parts.allSatisfy { part in
            (1...3).contains(part.count) && part.allSatisfy { $0.isASCII && $0.isNumber }
                && (part == "0" || part.first != "0") && (Int(part) ?? 256) <= 255
        }
    }

    private static func ipv6Bytes(_ text: String) -> [UInt8]? {
        guard text.contains(":"), text.allSatisfy({ $0.isASCII && ($0.isHexDigit || $0 == ":" || $0 == ".") }) else {
            return nil
        }
        // Four hex digits a group at most (inet_pton takes `00001`), and an IPv4 tail (`::ffff:203.0.113.10`)
        // is held to the IPv4 rules.
        let groups = text.split(separator: ":")
        guard groups.allSatisfy({ $0.count <= 4 || $0.contains(".") }) else {
            return nil
        }
        if text.contains("."), !isIPv4(groups.last ?? "") {
            return nil
        }
        var address = in6_addr()
        guard inet_pton(AF_INET6, text, &address) == 1 else {
            return nil
        }
        return withUnsafeBytes(of: address) { Array($0) }
    }
}

nonisolated extension MeInfo {
    /// The public address as typed, trimmed, when the service reads it as an IP address; nil when it would
    /// refuse it (or nothing is typed).
    static func publicAddress(_ typed: String) -> String? {
        let text = typed.trimmingCharacters(in: .whitespacesAndNewlines)
        return IPAddress.isValid(text) ? text : nil
    }
}
