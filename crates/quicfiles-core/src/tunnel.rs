//! The Cloudflare quick tunnel that makes the local server reachable from the internet.

use std::{
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::UdpSocket,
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

/// The name servers that hold the tunnels' names. They are asked themselves, never through a resolver: one
/// asked too early remembers "no such name", and the recipient's may be the same one. Should others hold them
/// one day, these refuse the question, which counts as no answer.
const NAME_SERVERS: &str = "kevin.ns.cloudflare.com:53,marjory.ns.cloudflare.com:53";

/// How long a name server gets to answer.
const ANSWER: Duration = Duration::from_secs(1);

/// How often the name servers are asked while a name is not there yet.
const ASK_EVERY: Duration = Duration::from_secs(3);

/// How often this machine's own resolver is asked instead, where the name servers cannot be reached: past the
/// minute it remembers a name that was not there. The first time too, so it is not asked too early either.
const LOOK_UP_EVERY: Duration = Duration::from_secs(65);

/// Whether the name of `url` is in the DNS within `wait`. Cloudflare connects a tunnel first and publishes its
/// name after that: mostly at once, but at times many minutes later, and until then the link opens nowhere.
pub async fn is_published(url: &str, wait: Duration) -> bool {
    let asking = async {
        while ask_name_servers(host(url)).await != Some(true) {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    };
    tokio::time::timeout(wait, asking).await.is_ok()
}

/// Returns once the name of `url` is in the DNS, however long that takes.
pub async fn published(url: &str) {
    let host = host(url);
    let mut looked_up = Instant::now();
    loop {
        match ask_name_servers(host).await {
            Some(true) => return,
            Some(false) => {}
            // A network that lets no DNS out but its own.
            None if looked_up.elapsed() >= LOOK_UP_EVERY => {
                let found = tokio::net::lookup_host((host, 443)).await;
                if found.is_ok_and(|mut addrs| addrs.next().is_some()) {
                    return;
                }
                looked_up = Instant::now();
            }
            None => {}
        }
        tokio::time::sleep(ASK_EVERY).await;
    }
}

fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split(['/', ':', '#']).next().unwrap_or_default()
}

/// Whether Cloudflare's name servers know `host`: only when each that answers does, as a recipient's resolver
/// may ask any of them. None when none answers. `$QUICFILES_NAME_SERVERS` names others, for the tests.
async fn ask_name_servers(host: &str) -> Option<bool> {
    let servers = std::env::var("QUICFILES_NAME_SERVERS").unwrap_or_else(|_| NAME_SERVERS.into());
    let mut known = None;
    for server in servers.split(',') {
        match ask(server, host).await {
            Some(false) => return Some(false),
            Some(true) => known = Some(true),
            None => {}
        }
    }
    known
}

/// Asks one name server for `host`'s address; None when it gives no answer of its own.
async fn ask(server: &str, host: &str) -> Option<bool> {
    let addrs: Vec<SocketAddr> = tokio::time::timeout(ANSWER, tokio::net::lookup_host(server))
        .await
        .ok()?
        .ok()?
        .collect();
    let v4 = addrs.iter().find(|a| a.is_ipv4());
    let v6 = addrs.iter().find(|a| a.is_ipv6());
    for addr in v4.into_iter().chain(v6) {
        if let Ok(Ok(Some(known))) = tokio::time::timeout(ANSWER, exchange(*addr, host)).await {
            return Some(known);
        }
    }
    None
}

async fn exchange(server: SocketAddr, host: &str) -> std::io::Result<Option<bool>> {
    let any: SocketAddr = if server.is_ipv4() {
        (Ipv4Addr::UNSPECIFIED, 0).into()
    } else {
        (Ipv6Addr::UNSPECIFIED, 0).into()
    };
    let socket = UdpSocket::bind(any).await?;
    // Connected, the socket takes packets from this server only.
    socket.connect(server).await?;
    let mut id = [0; 2];
    getrandom::fill(&mut id).map_err(std::io::Error::other)?;
    let query = query(id, host);
    socket.send(&query).await?;
    let mut buf = [0; 1500];
    let len = socket.recv(&mut buf).await?;
    Ok(read_answer(&query, &buf[..len]))
}

/// A DNS query (RFC 1035) for the IPv4 address of `host`.
fn query(id: [u8; 2], host: &str) -> Vec<u8> {
    // The id; no flags; one question, and no other records.
    let mut q = vec![id[0], id[1], 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in host.split('.') {
        q.push(label.len() as u8);
        q.extend(label.as_bytes());
    }
    // The end of the name, then type A, class IN.
    q.extend([0, 0, 1, 0, 1]);
    q
}

/// Whether `answer` says that the name in `query` exists. None for what is not an answer to it from the server
/// that holds the name: a network that answers DNS itself does so from its resolver.
fn read_answer(query: &[u8], answer: &[u8]) -> Option<bool> {
    let head = answer.get(..12)?;
    let is_response = head[2] & 0x80 != 0;
    let authoritative = head[2] & 0x04 != 0;
    let same_question = answer.get(12..query.len()) == Some(&query[12..]);
    if head[..2] != query[..2] || !is_response || !authoritative || !same_question {
        return None;
    }
    let answers = u16::from_be_bytes([head[6], head[7]]);
    match head[3] & 0x0f {
        0 => Some(answers > 0),
        // NXDOMAIN
        3 => Some(false),
        _ => None,
    }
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

    #[test]
    fn the_host_of_a_link() {
        assert_eq!(
            host("https://a-b.trycloudflare.com"),
            "a-b.trycloudflare.com"
        );
        assert_eq!(
            host("https://a-b.trycloudflare.com/t#k"),
            "a-b.trycloudflare.com"
        );
    }

    #[test]
    fn reads_a_name_servers_answer() {
        let q = query([7, 9], "a-b.example.com");
        assert_eq!(&q[12..], b"\x03a-b\x07example\x03com\0\0\x01\0\x01");
        let answer = |flags: [u8; 2], answers: u8| {
            let mut a = q.clone();
            (a[2], a[3], a[7]) = (flags[0], flags[1], answers);
            a
        };
        // Known, not there (NXDOMAIN), and there without an address.
        assert_eq!(read_answer(&q, &answer([0x84, 0], 2)), Some(true));
        assert_eq!(read_answer(&q, &answer([0x84, 3], 0)), Some(false));
        assert_eq!(read_answer(&q, &answer([0x84, 0], 0)), Some(false));
        // A refusal, a resolver's answer, the query itself, and another query's answer say nothing.
        assert_eq!(read_answer(&q, &answer([0x84, 5], 0)), None);
        assert_eq!(read_answer(&q, &answer([0x80, 3], 0)), None);
        assert_eq!(read_answer(&q, &q), None);
        assert_eq!(
            read_answer(&query([7, 8], "a-b.example.com"), &answer([0x84, 0], 2)),
            None
        );
        assert_eq!(
            read_answer(&query([7, 9], "a-c.example.com"), &answer([0x84, 0], 2)),
            None
        );
        // Cut short, at every length.
        for len in 0..q.len() {
            assert_eq!(read_answer(&q, &answer([0x84, 0], 2)[..len]), None);
        }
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
