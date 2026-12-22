//! `quicfiles secure`: confidential files straight to another QuicFiles client, with nobody between.

use std::{
    io::{BufRead, Write},
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use quicfiles_core::util::human_size;
use quicfiles_secure::{
    Listen, Manifest, Node, ReceiveEvent, SecretKey, SendEvent, Sender, TransferKey, receive,
};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use crate::render::{progress_line, say};

pub async fn send(
    path: PathBuf,
    only: Vec<PathBuf>,
    port: Option<u16>,
    public: Option<IpAddr>,
) -> Result<()> {
    let public = public_addr(public, port)?;
    say("Reading and checksumming what you share…");
    let (node, _) = Node::ephemeral(&Listen {
        port,
        public,
        loopback: false,
    })
    .await?;
    let sender = Sender::prepare(&node, &path, &only).await?;
    let m = sender.manifest();
    say(format!(
        "Ready to send {} ({} file{}, {}).",
        m.name,
        m.files.len(),
        if m.files.len() == 1 { "" } else { "s" },
        human_size(m.total())
    ));
    say("");
    say(
        "Give the recipient this transfer key, privately (it works once, and only while this runs):",
    );
    say("");
    say(sender.transfer_key());
    say("");
    say(format!(
        "They run: quicfiles secure receive <transfer-key>. Reachable at: {}",
        sender
            .transfer_key()
            .addrs
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    ));
    say("Nothing goes through a server: their machine connects to this one directly.");
    if !sender.reachable_from_internet() {
        say("");
        say(
            "Only machines on this network can connect: no port is opened in the router. For someone",
        );
        say("elsewhere, share a sealed link instead (quicfiles send).");
    }

    let total = m.total();
    let sizes: Vec<u64> = m.files.iter().map(|f| f.size).collect();
    let (tx, rx) = unbounded_channel();
    let printer = tokio::spawn(show_sending(rx, sizes, total));
    let result = sender
        .run(
            |code: String| async move {
                say("");
                say(format!(
                    "Someone connected with the transfer key. Their code: {code}"
                ));
                ask("Does the recipient read you the same code? Send only if it matches [y/N] ")
                    .await
            },
            tx,
        )
        .await;
    printer.abort();
    result?;
    say("");
    say("Sent. The recipient has every file, and each one matched its checksum.");
    Ok(())
}

/// The address the owner forwarded by hand (`--public` with `--port`), which opens the node to the internet:
/// only an address the internet can reach belongs there, as in the app's settings. A private one typed by
/// mistake would admit the internet for nothing.
fn public_addr(public: Option<IpAddr>, port: Option<u16>) -> Result<Option<SocketAddr>> {
    Ok(match (public, port) {
        (Some(_), Some(port)) if port < 1024 => bail!("the port must be 1024 or above"),
        (Some(ip), Some(_)) if !quicfiles_core::util::is_public(ip) => {
            bail!("{ip} is not a public address; leave out --public unless you forwarded the port")
        }
        (Some(ip), Some(port)) => Some(SocketAddr::new(ip, port)),
        (Some(_), None) => bail!("--public needs --port: the port forwarded to this machine"),
        _ => None,
    })
}

async fn show_sending(mut rx: UnboundedReceiver<SendEvent>, sizes: Vec<u64>, total: u64) {
    let mut done_before: Vec<u64> = vec![0; sizes.len()];
    let mut last: Option<Instant> = None;
    let start = Instant::now();
    while let Some(event) = rx.recv().await {
        match event {
            SendEvent::Progress { index, offset } => {
                done_before[index] = offset;
                if last.is_none_or(|t| t.elapsed() >= Duration::from_millis(200)) {
                    last = Some(Instant::now());
                    let at: u64 = done_before.iter().sum();
                    let speed = (at as f64 / start.elapsed().as_secs_f64().max(0.001)) as u64;
                    progress_line("Sending  ", at, total, speed);
                }
            }
            SendEvent::Offered { .. } => say("Code confirmed. Sending directly…"),
            SendEvent::Interrupted { reason } => say(format!(
                "The connection dropped ({reason}). Waiting for the recipient to resume…"
            )),
            SendEvent::Refused { reason } => say(format!("Refused: {reason}. Still waiting…")),
            SendEvent::Confirm { .. } | SendEvent::Pushed | SendEvent::Unreachable { .. } => {}
        }
    }
}

pub async fn receive_cmd(transfer_key: String, to: Option<PathBuf>, yes: bool) -> Result<()> {
    let transfer_key: TransferKey = transfer_key.parse()?;
    let dest = match to {
        Some(dir) => dir,
        None => std::env::current_dir()?,
    };
    if !dest.is_dir() {
        bail!("{} is not a folder", dest.display());
    }
    say("Connecting directly to the sender…");
    let (tx, rx) = unbounded_channel();
    let sizes = Arc::new(Mutex::new(Vec::new()));
    let printer = tokio::spawn(show_receiving(rx, sizes.clone()));
    let dest_shown = dest.display().to_string();
    // Receiving only connects out: an endpoint with a key for this transfer, and no port from the router.
    let ep = quicfiles_secure::net::endpoint(SecretKey::generate(), None, false).await?;
    let saved = receive(
        &ep,
        &transfer_key,
        &dest,
        |m: Manifest| async move {
            say("");
            say(format!(
                "The sender offers {} ({} file{}, {}), to save in {dest_shown}:",
                m.name,
                m.files.len(),
                if m.files.len() == 1 { "" } else { "s" },
                human_size(m.total())
            ));
            for f in m.files.iter().take(10) {
                say(format!("  {}  {}", f.path, human_size(f.size)));
            }
            if m.files.len() > 10 {
                say(format!("  … and {} more", m.files.len() - 10));
            }
            *sizes.lock().expect("sizes") = m.files.iter().map(|f| f.size).collect();
            yes || ask("Accept? [y/N] ").await
        },
        tx,
    )
    .await;
    printer.abort();
    match saved? {
        Some(path) => {
            say("");
            say(format!(
                "Received, and every file matched its checksum: {}",
                path.display()
            ));
        }
        None => say("Declined; nothing was saved."),
    }
    Ok(())
}

async fn show_receiving(mut rx: UnboundedReceiver<ReceiveEvent>, sizes: Arc<Mutex<Vec<u64>>>) {
    let mut last: Option<Instant> = None;
    let mut have: Vec<u64> = Vec::new();
    let start = Instant::now();
    while let Some(event) = rx.recv().await {
        match event {
            ReceiveEvent::Code { code } => {
                say(format!("Connected. Read this code to the sender: {code}"));
                say("Waiting for the sender to confirm it…");
            }
            ReceiveEvent::Progress { index, offset } => {
                let sizes = sizes.lock().expect("sizes").clone();
                have.resize(sizes.len(), 0);
                if let Some(h) = have.get_mut(index) {
                    *h = offset;
                }
                if last.is_none_or(|t| t.elapsed() >= Duration::from_millis(200)) {
                    last = Some(Instant::now());
                    let at: u64 = have.iter().sum();
                    let speed = (at as f64 / start.elapsed().as_secs_f64().max(0.001)) as u64;
                    progress_line("Receiving  ", at, sizes.iter().sum(), speed);
                }
            }
            ReceiveEvent::Verified { index } => {
                let sizes = sizes.lock().expect("sizes").clone();
                have.resize(sizes.len(), 0);
                if let (Some(h), Some(s)) = (have.get_mut(index), sizes.get(index)) {
                    *h = *s;
                }
            }
        }
    }
}

/// Asks a yes-or-no question on the terminal; anything but "y" or "yes" is no.
async fn ask(question: &str) -> bool {
    let question = question.to_owned();
    tokio::task::spawn_blocking(move || -> Result<bool> {
        print!("{question}");
        std::io::stdout().flush()?;
        let mut line = String::new();
        std::io::stdin()
            .lock()
            .read_line(&mut line)
            .context("cannot read the answer")?;
        Ok(matches!(line.trim().to_lowercase().as_str(), "y" | "yes"))
    })
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only an address the internet can reach opens the node to it, as in the app's settings: a private one
    /// typed by mistake would let the internet in for nothing, and port 0 is no port to forward.
    #[test]
    fn only_a_public_address_and_a_real_port_open_the_node_to_the_internet() {
        for ip in [
            "192.168.1.20",
            "10.0.0.1",
            "127.0.0.1",
            "100.70.1.1",
            "::ffff:192.168.1.20",
            "fd00::5",
        ] {
            let err = public_addr(Some(ip.parse().unwrap()), Some(47123)).unwrap_err();
            assert!(
                err.to_string().contains("not a public address"),
                "{ip}: {err}"
            );
        }
        assert!(public_addr(Some("203.0.113.10".parse().unwrap()), Some(0)).is_err());
        assert!(public_addr(Some("203.0.113.10".parse().unwrap()), Some(80)).is_err());
        for ip in ["203.0.113.10", "2001:db8::1"] {
            let ip: IpAddr = ip.parse().unwrap();
            assert_eq!(
                public_addr(Some(ip), Some(47123)).unwrap(),
                Some(SocketAddr::new(ip, 47123))
            );
        }
        assert_eq!(public_addr(None, Some(47123)).unwrap(), None);
        assert!(public_addr(Some("203.0.113.10".parse().unwrap()), None).is_err());
    }
}
