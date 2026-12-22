//! What the terminal shows: log lines, and one progress line that rewrites itself.

use std::{
    fmt::Display,
    io::{IsTerminal, Write},
    time::{SystemTime, UNIX_EPOCH},
};

use quicfiles_core::{
    api::{Event, ShareInfo},
    util::human_size,
};

use crate::desktop;

/// Prints a log line, first clearing a progress line that may be on screen.
pub fn say(msg: impl Display) {
    let mut out = std::io::stdout().lock();
    if out.is_terminal() {
        let _ = write!(out, "\r\x1b[2K");
    }
    let _ = writeln!(out, "{msg}");
}

/// Redraws the progress line, if stdout is a terminal.
pub fn progress_line(prefix: &str, at: u64, len: u64, speed: u64) {
    let mut out = std::io::stdout().lock();
    if out.is_terminal() {
        let _ = write!(out, "\r\x1b[2K{prefix}{}", bar_line(at, len, speed));
        let _ = out.flush();
    }
}

pub fn bar_line(at: u64, len: u64, speed: u64) -> String {
    const WIDTH: u64 = 20;
    let filled = (at * WIDTH).checked_div(len).unwrap_or(WIDTH);
    let bar: String = (0..WIDTH)
        .map(|i| if i < filled { '█' } else { '░' })
        .collect();
    let pct = (at * 100).checked_div(len).unwrap_or(100);
    format!(
        "▕{bar}▏ {pct:>3}%  {} / {}  {}/s",
        human_size(at),
        human_size(len),
        human_size(speed)
    )
}

pub fn summary(share: &ShareInfo) {
    let what = match share.zipped_files {
        Some(n) => format!(
            "{} ({}, {n} files zipped)",
            share.name,
            human_size(share.len)
        ),
        None => format!("{} ({})", share.name, human_size(share.len)),
    };
    say(format!("Sharing  {what}"));
    say(format!("SHA-256  {}", share.sha256));
    say(format!("Link     {}", share.link));
    if let Some(curl) = &share.curl {
        say(format!("Run      {curl}"));
        if let Some(windows) = &share.curl_windows {
            say(format!("Windows  {windows}"));
        }
        say(
            "         On a device on this network: it checks this link's key, and run again, resumes.",
        );
    }
    let access = access(share);
    if access != "link" {
        say(format!("Access   {access}"));
    }
    say(format!(
        "Stops after {} completed download{}, in {}, or when stopped.",
        share.max_downloads,
        if share.max_downloads == 1 { "" } else { "s" },
        remaining(share.expires_at)
    ));
}

pub fn access(share: &ShareInfo) -> String {
    let mut parts = Vec::new();
    if !share.allow.is_empty() {
        parts.push(format!("only {} (email PIN)", share.allow.join(", ")));
    }
    if share.passphrase {
        parts.push("passphrase".to_owned());
    }
    if parts.is_empty() {
        "link".to_owned()
    } else {
        parts.join(" + ")
    }
}

/// Time left until `expires_at` (Unix seconds), as "2d 3h", "3h 12m" or "45m".
pub fn remaining(expires_at: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let secs = expires_at.saturating_sub(now);
    let (d, h, m) = (secs / 86400, secs % 86400 / 3600, secs % 3600 / 60);
    match (d, h) {
        (0, 0) if m == 0 => format!("{secs}s"),
        (0, 0) => format!("{m}m"),
        (0, _) => format!("{h}h {m}m"),
        _ => format!("{d}d {h}h"),
    }
}

/// Shows one event. `prefix` names the share when several are watched. Returns true when the share ended.
pub fn event(event: &Event, prefix: &str, notify: bool) -> bool {
    let tell = |msg: String| {
        say(format!("{prefix}{msg}"));
        if notify {
            desktop::notify(&msg);
        }
    };
    match event {
        Event::ShareStarted { share } => say(format!(
            "{prefix}Started sharing {} at {}",
            share.name, share.link
        )),
        Event::LinkReady { .. } => tell("The link opens now.".into()),
        Event::ShareChanged { share } => say(format!(
            "{prefix}Now allows {} download(s), for {}.",
            share.max_downloads,
            remaining(share.expires_at)
        )),
        Event::DownloadStarted {
            from,
            resumed_at_percent: None,
            ..
        } => tell(format!("Download started from {from}.")),
        Event::DownloadStarted {
            from,
            resumed_at_percent: Some(p),
            ..
        } => say(format!("{prefix}Download resumed at {p}% from {from}.")),
        Event::Progress {
            sent,
            len,
            bytes_per_sec,
            ..
        } => progress_line(prefix, *sent, *len, *bytes_per_sec),
        Event::DownloadCompleted {
            completed,
            max_downloads,
            ..
        } => tell(format!(
            "Download complete ({completed} of {max_downloads})."
        )),
        Event::DownloadInterrupted { percent, .. } => say(format!(
            "{prefix}Download interrupted at {percent}%; it can resume."
        )),
        Event::WrongPassphrase { count, max, .. } => {
            say(format!("{prefix}Wrong passphrase ({count} of {max})."))
        }
        // Direct transfers are followed by `quicfiles secure`, not here.
        Event::TransferUpdated { .. }
        | Event::TransferProgress { .. }
        | Event::PairingUpdated { .. }
        | Event::ContactsChanged { .. } => {}
        Event::ShareEnded { reason, .. } => {
            tell(format!(
                "Sharing ended because {}; the link no longer works.",
                reason.describe()
            ));
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_bar() {
        assert_eq!(
            bar_line(50_000_000, 100_000_000, 2_000_000),
            "▕██████████░░░░░░░░░░▏  50%  50.0 MB / 100.0 MB  2.0 MB/s"
        );
    }
}
