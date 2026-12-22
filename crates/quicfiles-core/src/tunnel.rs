//! The Cloudflare quick tunnel that makes the local server reachable from the internet.

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
};

/// Windows' process creation flag for a console program that gets no console window.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// What to do when there is no `cloudflared` to start, here.
const NOT_STARTED: &str = if cfg!(target_os = "macos") {
    "cannot start cloudflared; install it with `brew install cloudflared`"
} else if cfg!(windows) {
    "cannot start cloudflared; install it with `winget install Cloudflare.cloudflared`"
} else {
    "cannot start cloudflared; install it from https://pkg.cloudflare.com"
};

/// Starts `cloudflared` with a quick tunnel to `local` and returns the public https URL it prints. With
/// `allow` set, Cloudflare lets only those email addresses through, after a one-time PIN sent to them.
/// The tunnel closes when the returned child is dropped; when the child exits, the link leads nowhere.
pub async fn open(local: SocketAddr, allow: &[String]) -> Result<(String, Child)> {
    let mut cmd = Command::new(cloudflared_path());
    cmd.args([
        "tunnel",
        "--no-autoupdate",
        "--url",
        &format!("http://{local}"),
    ]);
    if !allow.is_empty() {
        cmd.args(["--allowed-mail", &allow.join(",")]);
    }
    // cloudflared is a console program, and the service runs without a console on Windows: without this,
    // Windows opens a console window for it with every link.
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let mut child = cmd
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context(NOT_STARTED)?;

    let mut lines =
        BufReader::new(child.stderr.take().context("no stderr from cloudflared")?).lines();
    let mut log = Vec::new();
    let find_url = async {
        while let Some(line) = lines.next_line().await? {
            if let Some(url) = trycloudflare_url(&line) {
                return Ok(url);
            }
            log.push(line);
        }
        bail!(
            "cloudflared stopped before it reported a tunnel URL:\n{}",
            log.join("\n")
        )
    };
    let url = tokio::time::timeout(Duration::from_secs(30), find_url)
        .await
        .context("cloudflared did not report a tunnel URL within 30 seconds")??;

    // The URL comes before the tunnel is connected. Handing it out then lets the first visitor reach a name
    // that does not resolve yet, and their resolver remembers that for minutes; so wait for the connection.
    let connected = async {
        while let Ok(Some(line)) = lines.next_line().await {
            if line.contains("Registered tunnel connection") {
                return true;
            }
            log.push(line);
        }
        false
    };
    // Past the wait the link is handed out anyway: the tunnel may still come up. A cloudflared that has
    // stopped (its log ended) will not, and its link would lead nowhere.
    if let Ok(false) = tokio::time::timeout(Duration::from_secs(20), connected).await {
        bail!(
            "cloudflared stopped before the tunnel connected:\n{}",
            log.join("\n")
        );
    }

    // Keep reading cloudflared's log, or its pipe fills up and it stalls.
    tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
    Ok((url, child))
}

/// `cloudflared` from `$QUICFILES_CLOUDFLARED`, beside this program (the Mac app carries its own in
/// `Contents/Helpers`), the PATH, or Homebrew's folders. An app started from the Finder runs with a PATH that
/// has no Homebrew folder, so those are searched too.
pub fn cloudflared_path() -> PathBuf {
    if let Some(path) = std::env::var_os("QUICFILES_CLOUDFLARED") {
        return PathBuf::from(path);
    }
    let own_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(PathBuf::from));
    let path = std::env::var_os("PATH").unwrap_or_default();
    find_cloudflared(own_dir.into_iter().chain(std::env::split_paths(&path)))
}

/// Where `cloudflared` is installed besides `PATH`: Homebrew's folders, or where winget puts it.
const KNOWN_DIRS: &[&str] = if cfg!(windows) {
    &[
        r"C:\Program Files (x86)\cloudflared",
        r"C:\Program Files\cloudflared",
    ]
} else {
    &["/opt/homebrew/bin", "/usr/local/bin"]
};

/// The first `cloudflared` in `dirs`, then in the usual places; else the bare name.
fn find_cloudflared(dirs: impl Iterator<Item = PathBuf>) -> PathBuf {
    let name = format!("cloudflared{}", std::env::consts::EXE_SUFFIX);
    dirs.chain(KNOWN_DIRS.iter().map(PathBuf::from))
        .map(|dir| dir.join(&name))
        .find(|p| is_executable(p))
        .unwrap_or_else(|| PathBuf::from(&name))
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// On Windows, a file is run by its name: an `.exe` that is there will do.
#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

fn trycloudflare_url(line: &str) -> Option<String> {
    let start = line.find("https://")?;
    let url: String = line[start..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '/' | '.' | '-'))
        .collect();
    let url = url.trim_end_matches('.').to_owned();
    // cloudflared also logs its API host, which is not the tunnel.
    (url.ends_with(".trycloudflare.com") && url != "https://api.trycloudflare.com").then_some(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_tunnel_url_in_cloudflared_log() {
        let line = "2026-12-04T20:00:00Z INF |  https://quiet-river-1234.trycloudflare.com                 |";
        assert_eq!(
            trycloudflare_url(line).as_deref(),
            Some("https://quiet-river-1234.trycloudflare.com")
        );
        assert_eq!(
            trycloudflare_url(
                "INF Requesting new quick Tunnel on https://api.trycloudflare.com..."
            ),
            None
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_cloudflared_beside_the_program_comes_first() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let own = dir.path().join("cloudflared");
        std::fs::write(&own, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&own, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            find_cloudflared([dir.path().to_path_buf()].into_iter()),
            own
        );
    }
}
