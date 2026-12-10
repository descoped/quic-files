//! Small helpers: tokens, sizes, escaping and the download header.

use anyhow::Result;

/// `n` random bytes as lowercase hex.
/// Unix seconds now.
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub fn random_hex(n: usize) -> Result<String> {
    let mut bytes = vec![0u8; n];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("no system randomness: {e}"))?;
    Ok(hex(&bytes))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Compares in time that does not depend on where the strings differ.
pub fn secret_matches(given: &str, expected: &str) -> bool {
    given.len() == expected.len()
        && given
            .bytes()
            .zip(expected.bytes())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0
}

/// `attachment` with an ASCII fallback name and the exact UTF-8 name (RFC 6266).
pub fn content_disposition(name: &str) -> String {
    let fallback: String = name
        .chars()
        .map(|c| {
            if c == ' ' || (c.is_ascii_graphic() && c != '"' && c != '\\') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let encoded: String = name
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    format!("attachment; filename=\"{fallback}\"; filename*=UTF-8''{encoded}")
}

pub fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// A size as people read it, in steps of 1000 (as the apps, the sealed page and Finder show it): one file
/// shows one size everywhere.
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["bytes", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} bytes")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Checks that a local path sent to the daemon is absolute and has no `..` components, so nothing is
/// resolved against the daemon's working directory or climbs out of the path the caller meant.
pub fn validate_local_path(path: &std::path::Path) -> Result<()> {
    if !path.is_absolute() {
        anyhow::bail!("the path must be absolute: {}", path.display());
    }
    if path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        anyhow::bail!("the path must not contain '..': {}", path.display());
    }
    Ok(())
}

/// An address the whole internet can route to one machine at: not private, not link-local, not loopback, not
/// a group (multicast) or broadcast address, which no connection ever comes from. Anything else is
/// public, so an address of a kind not named here (NAT64's `64:ff9b::/96`, which carries an internet host's
/// IPv4 address) is never taken for one on this network. An IPv4 address written as IPv6
/// (`::ffff:a.b.c.d`) is judged as the IPv4 address.
pub fn is_public(ip: std::net::IpAddr) -> bool {
    match ip.to_canonical() {
        std::net::IpAddr::V4(v4) => {
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
                // Carrier-grade NAT, 100.64.0.0/10: shared, not reachable from outside.
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0xc0) == 64))
        }
        std::net::IpAddr::V6(v6) => {
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || v6.is_unique_local()
                || v6.is_unicast_link_local())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_comparison() {
        assert!(secret_matches("abc", "abc"));
        assert!(!secret_matches("abd", "abc"));
        assert!(!secret_matches("ab", "abc"));
    }

    #[test]
    fn disposition_keeps_unicode_name() {
        assert_eq!(
            content_disposition("rapport ø.pdf"),
            "attachment; filename=\"rapport _.pdf\"; filename*=UTF-8''rapport%20%C3%B8.pdf"
        );
    }

    #[test]
    fn sizes() {
        assert_eq!(human_size(512), "512 bytes");
        assert_eq!(human_size(3_000_000), "3.0 MB");
        assert_eq!(human_size(1_500_000_000), "1.5 GB");
    }

    #[test]
    fn local_path_must_be_absolute_without_parent_dir() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("report.pdf");
        assert!(validate_local_path(&file).is_ok());
        assert!(validate_local_path(std::path::Path::new("relative/report.pdf")).is_err());
        assert!(validate_local_path(&dir.path().join("../other.pdf")).is_err());
    }
}
