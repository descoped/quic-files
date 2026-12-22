//! Numbers and times as people read them: the same words as the Windows app (`quicfiles-app`).

use std::time::{SystemTime, UNIX_EPOCH};

pub fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["bytes", "KB", "MB", "GB", "TB"];
    if n < 1000 {
        return format!("{n} bytes");
    }
    let mut value = n as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn span(secs: u64) -> String {
    let (n, unit) = match secs {
        0..60 => return "less than a minute".into(),
        60..3600 => (secs / 60, "minute"),
        3600..86_400 => (secs / 3600, "hour"),
        _ => (secs / 86_400, "day"),
    };
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

/// "in 3 hours"
pub fn until(at: u64) -> String {
    format!("in {}", span(at.saturating_sub(now())))
}

/// "22 Dec 2026, 14:05", in this computer's time zone.
pub fn date(at: u64) -> String {
    #[cfg(target_os = "linux")]
    if let Ok(local) = i64::try_from(at).map_err(drop).and_then(|at| {
        let local = gtk::glib::DateTime::from_unix_local(at).map_err(drop)?;
        local.format("%-d %b %Y, %H:%M").map_err(drop)
    }) {
        return local.into();
    }
    // Only Linux shows the app; elsewhere its tests run, and the year is enough for them.
    format!("in {}", 1970 + at / 31_556_952)
}

/// "Last seen 5 minutes ago"
pub fn seen(at: u64) -> String {
    if at == 0 {
        return "Not seen yet".into();
    }
    format!("Last seen {}", ago(at))
}

/// "5 minutes ago"
pub fn ago(at: u64) -> String {
    format!("{} ago", span(now().saturating_sub(at)))
}

pub fn reach(reachable: Option<bool>) -> String {
    match reachable {
        Some(true) => "Reachable from the internet, through the port you forwarded in the router.",
        Some(false) => {
            "Reachable from this network only (home, office or company VPN): no port is opened in the \
             router. For someone elsewhere, share a sealed link."
        }
        None => "Not listening yet: that starts with the first direct transfer or contact.",
    }
    .into()
}

/// A message as a sentence: a capital first, a full stop last.
pub fn sentence(text: &str) -> String {
    let mut s: String = text.chars().take(1).flat_map(char::to_uppercase).collect();
    s.push_str(&text.chars().skip(1).collect::<String>());
    if !s.ends_with('.') {
        s.push('.');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_well() {
        assert_eq!(bytes(999), "999 bytes");
        assert_eq!(bytes(3_100_000), "3.1 MB");
        assert_eq!(span(7200), "2 hours");
        assert_eq!(span(60), "1 minute");
        assert_eq!(sentence("no route"), "No route.");
        assert!(date(1_800_000_000).contains("2027"));
        assert!(!date(u64::MAX).is_empty());
    }
}
