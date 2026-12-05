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
    Listen, Manifest, Node, ReceiveEvent, SecretKey, SendEvent, Sender, Ticket, receive,
};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use crate::render::{progress_line, say};

pub async fn send(
    path: PathBuf,
    only: Vec<PathBuf>,
    port: Option<u16>,
    public: Option<IpAddr>,
) -> Result<()> {
    let public = match (public, port) {
        (Some(ip), Some(port)) => Some(SocketAddr::new(ip, port)),
        (Some(_), None) => bail!("--public needs --port: the port forwarded to this machine"),
        _ => None,
    };
    say("Reading and checksumming what you share…");
    let (node, _) = Node::ephemeral(&Listen { port, public }).await?;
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
    say("Give your friend this ticket, privately (it works once, and only while this runs):");
    say("");
    say(sender.ticket());
    say("");
    say(format!(
        "They run: quicfiles secure receive <ticket>. Reachable at: {}",
        sender
            .ticket()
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
            "Note: only machines on this network can reach you now. Your router did not open a port",
        );
        say(
            "(UPnP, NAT-PMP or PCP is off or missing) and this machine has no public address. For a",
        );
        say(
            "friend elsewhere, turn on UPnP or NAT-PMP in your router, or forward a UDP port to this",
        );
        say("machine and run again with --port <that port> --public <your public IP address>.");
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
                    "Someone connected with the ticket. Their code: {code}"
                ));
                ask("Does your friend read you the same code? Send only if it matches [y/N] ").await
            },
            tx,
        )
        .await;
    printer.abort();
    result?;
    say("");
    say("Sent. Your friend has every file, and each one matched its checksum.");
    Ok(())
}

async fn show_sending(mut rx: UnboundedReceiver<SendEvent>, sizes: Vec<u64>, total: u64) {
    let mut done_before: Vec<u64> = vec![0; sizes.len()];
    let mut last = Instant::now() - Duration::from_secs(1);
    let start = Instant::now();
    while let Some(event) = rx.recv().await {
        match event {
            SendEvent::Progress { index, offset } => {
                done_before[index] = offset;
                if last.elapsed() >= Duration::from_millis(200) {
                    last = Instant::now();
                    let at: u64 = done_before.iter().sum();
                    let speed = (at as f64 / start.elapsed().as_secs_f64().max(0.001)) as u64;
                    progress_line("Sending  ", at, total, speed);
                }
            }
            SendEvent::Offered { .. } => say("Code confirmed. Sending directly…"),
            SendEvent::Interrupted { reason } => say(format!(
                "The connection dropped ({reason}). Waiting for your friend to resume…"
            )),
            SendEvent::Refused { reason } => say(format!("Refused: {reason}. Still waiting…")),
            SendEvent::Confirm { .. } | SendEvent::Pushed | SendEvent::Unreachable { .. } => {}
        }
    }
}

pub async fn receive_cmd(ticket: String, to: Option<PathBuf>, yes: bool) -> Result<()> {
    let ticket: Ticket = ticket.parse()?;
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
    let ep = quicfiles_secure::net::endpoint(SecretKey::generate(), None).await?;
    let saved = receive(
        &ep,
        &ticket,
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
    let mut last = Instant::now() - Duration::from_secs(1);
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
                if last.elapsed() >= Duration::from_millis(200) {
                    last = Instant::now();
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
