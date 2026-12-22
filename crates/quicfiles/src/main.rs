//! `quicfiles`: share a file or folder from this Mac with a private, temporary link.
//!
//! The sharing itself runs in `quicfilesd`, which this command starts when it is not running. `send`
//! follows its share until it ends (Ctrl-C stops it), or leaves it running with `--detach`.

mod desktop;
mod duration;
mod render;
mod secure;

use std::{path::PathBuf, time::Duration};

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand};
use quicfiles_core::{
    api::{ChangeShare, CreateShare, Event},
    control,
    follow::PENDING_LINK,
    util::human_size,
};

use quicfiles_client::Client;

use crate::render::say;

#[derive(Parser)]
#[command(
    version,
    about = "Share a file or folder from your computer with a private, temporary link"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Share a file or folder and print its link.
    Send(SendArgs),
    /// List the shares running now.
    List,
    /// Stop a share at once.
    Stop {
        /// The share's ID, as `list` shows it.
        #[arg(required_unless_present = "all")]
        id: Option<String>,
        /// Stop every share.
        #[arg(long, conflicts_with = "id")]
        all: bool,
    },
    /// Allow more downloads or more time on a running share.
    Extend {
        /// The share's ID, as `list` shows it.
        id: String,
        /// Allow this many more downloads.
        #[arg(long, default_value_t = 0)]
        downloads: u32,
        /// Keep the link working this much longer, such as 2h or 1d (at most 30d from now).
        #[arg(long, value_parser = duration::parse)]
        time: Option<Duration>,
    },
    /// Confidential files straight to another QuicFiles client on this network: end-to-end encrypted, direct, with no
    /// server, relay or Cloudflare in between.
    #[command(subcommand)]
    Secure(SecureCmd),
    /// Follow downloads on every share until Ctrl-C.
    Watch {
        /// Show a macOS notification when a download starts and finishes.
        #[arg(long)]
        notify: bool,
    },
    /// Show whether the daemon runs.
    Status,
    /// Stop every share and the daemon.
    Quit,
}

#[derive(Subcommand)]
enum SecureCmd {
    /// Offer a file or folder; prints a transfer key to give the recipient, then waits for them.
    Send {
        /// The file or folder to send. A folder is sent as its files, not as a zip.
        path: PathBuf,
        /// Of a folder, send only this part (a path inside it). Repeat for more.
        #[arg(long, value_name = "PATH")]
        only: Vec<PathBuf>,
        /// Listen on this UDP port, one you forwarded in your router to this machine.
        #[arg(long)]
        port: Option<u16>,
        /// Your public IP address, put in the transfer key with --port, when the router has a port forwarded.
        #[arg(long, value_name = "IP")]
        public: Option<std::net::IpAddr>,
    },
    /// Receive with the transfer key the sender gave you.
    Receive {
        /// The transfer key, starting with qf1-.
        transfer_key: String,
        /// The folder to save in; the current folder if left out.
        #[arg(long)]
        to: Option<PathBuf>,
        /// Accept the offer without asking.
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Args)]
struct SendArgs {
    /// The file or folder to share. A folder is sent as a zip.
    path: PathBuf,
    /// Stop sharing after this long, such as 30m, 2h or 1d (at most 30d).
    #[arg(long, default_value = "1h", value_parser = duration::parse)]
    expires: Duration,
    /// Stop sharing after this many completed downloads.
    #[arg(long, default_value_t = 1)]
    max_downloads: u32,
    /// Only this email address may open the link; Cloudflare emails it a one-time PIN first.
    /// Repeat for more addresses, or use *@example.com for a whole domain.
    #[arg(long = "allow", value_name = "EMAIL")]
    allow: Vec<String>,
    /// Ask for a passphrase that the recipient must type before downloading.
    #[arg(long)]
    passphrase: bool,
    /// Print the link as a QR code too, to open it on a phone.
    #[arg(long)]
    qr: bool,
    /// Show a macOS notification when a download starts and finishes.
    #[arg(long)]
    notify: bool,
    /// Do not copy the link to the clipboard.
    #[arg(long)]
    no_copy: bool,
    /// Leave the share running in the background and return at once.
    #[arg(long, short)]
    detach: bool,
    /// Serve on localhost only, with no public tunnel (for testing).
    #[arg(long)]
    local: bool,
    /// A plain link that Cloudflare can read, for a recipient without a current browser (curl, say).
    /// Without it, the file is end-to-end encrypted and the link carries the key after `#`.
    #[arg(long)]
    open: bool,
    /// A network link: served over HTTPS on this computer's own address, for a device on the same network
    /// with only curl (a router, a NAS). Prints, and copies, the curl command to paste on it. No Cloudflare,
    /// and no port opened in the router.
    #[arg(long, conflicts_with_all = ["local", "open", "allow", "passphrase", "qr"])]
    network: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    // iroh (for `secure`) builds reqwest with rustls and no crypto provider of its own; without one installed,
    // the first HTTP client panics. This client speaks only plain HTTP to the daemon on 127.0.0.1, so no TLS
    // is ever made with it: ring, which iroh brings already, is enough, post-quantum or not.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    match Cli::parse().cmd {
        Cmd::Send(args) => send(args).await,
        Cmd::List => list().await,
        Cmd::Stop { id, all } => stop(id, all).await,
        Cmd::Secure(SecureCmd::Send {
            path,
            only,
            port,
            public,
        }) => secure::send(path, only, port, public).await,
        Cmd::Secure(SecureCmd::Receive {
            transfer_key,
            to,
            yes,
        }) => secure::receive_cmd(transfer_key, to, yes).await,
        Cmd::Extend {
            id,
            downloads,
            time,
        } => extend(id, downloads, time).await,
        Cmd::Watch { notify } => watch(notify).await,
        Cmd::Status => status().await,
        Cmd::Quit => quit().await,
    }
}

async fn connect() -> Result<Client> {
    Ok(Client::connect(true).await?.expect("started on demand"))
}

async fn send(args: SendArgs) -> Result<()> {
    // Ask first, before any slow work.
    let passphrase = if args.passphrase {
        Some(ask_passphrase()?)
    } else {
        None
    };
    // The daemon runs elsewhere, so it needs the full path.
    let path = tokio::fs::canonicalize(&args.path)
        .await
        .with_context(|| format!("cannot find {}", args.path.display()))?;
    let req = CreateShare {
        path: path.clone(),
        expires_secs: args.expires.as_secs(),
        max_downloads: args.max_downloads,
        allow: args.allow,
        passphrase,
        local: args.local,
        include: Vec::new(),
        open: args.open,
        network: args.network,
    };
    quicfiles_core::engine::validate(&req)?;

    let client = connect().await?;
    say(match (path.is_dir(), args.network) {
        (true, true) => "Zipping the folder…",
        (false, true) => "Starting the network link…",
        (true, false) => "Zipping the folder and opening the tunnel…",
        (false, false) => "Opening the tunnel…",
    });
    // Followed from before the share is made: one that ends at once is still seen to end.
    let events = if args.detach {
        None
    } else {
        Some(client.events().await?)
    };
    let share = client.create(&req).await?;

    render::summary(&share);
    // A network link's command goes to the clipboard, ready to paste into the other machine's terminal.
    // A link that does not open yet does not: what is on the clipboard gets sent.
    let copy = share.curl.as_deref().unwrap_or(&share.link);
    if !args.no_copy && !share.pending && desktop::copy_to_clipboard(copy) {
        say(if share.curl.is_some() {
            "The curl command is on your clipboard."
        } else {
            "The link is on your clipboard."
        });
    }
    if args.qr {
        match desktop::qr_code(&share.link) {
            Some(code) => say(code),
            None => say("Could not draw a QR code for this link."),
        }
    }
    if share.pending {
        say(PENDING_LINK);
    }
    let Some(mut events) = events else {
        say(format!(
            "Sharing in the background as {id}. Stop it with: quicfiles stop {id}",
            id = share.id
        ));
        return Ok(());
    };

    let mut stopping = false;
    loop {
        tokio::select! {
            event = events.next() => {
                let Some(event) = event? else { bail!("lost the connection to quicfilesd") };
                // Its start has been told above.
                if event.share_id() == share.id
                    && !matches!(event, Event::ShareStarted { .. })
                    && render::event(&event, "", args.notify)
                {
                    return Ok(());
                }
            }
            _ = tokio::signal::ctrl_c(), if !stopping => {
                stopping = true;
                // Ctrl-C no longer ends this program by itself: a second one does, if the stop takes long.
                tokio::spawn(async {
                    if tokio::signal::ctrl_c().await.is_ok() {
                        std::process::exit(130);
                    }
                });
                if let Err(e) = client.stop(&share.id).await {
                    // Not when it had just ended by itself: its end is among the events still to read.
                    let shares = client.list().await;
                    if !shares.is_ok_and(|all| all.iter().all(|s| s.id != share.id)) {
                        return Err(e);
                    }
                }
            }
        }
    }
}

async fn list() -> Result<()> {
    let Some(client) = Client::connect(false).await? else {
        say("Nothing is shared.");
        return Ok(());
    };
    let shares = client.list().await?;
    if shares.is_empty() {
        say("Nothing is shared.");
        return Ok(());
    }
    let rows: Vec<[String; 7]> = shares
        .iter()
        .map(|s| {
            [
                s.id.clone(),
                s.name.clone(),
                human_size(s.len),
                format!("{} of {}", s.completed, s.max_downloads),
                render::remaining(s.expires_at),
                render::access(s),
                s.link.clone(),
            ]
        })
        .collect();
    let head = [
        "ID",
        "NAME",
        "SIZE",
        "DOWNLOADS",
        "EXPIRES IN",
        "ACCESS",
        "LINK",
    ]
    .map(String::from);
    let widths: Vec<usize> = (0..7)
        .map(|i| {
            std::iter::once(&head)
                .chain(&rows)
                .map(|r| r[i].chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    for row in std::iter::once(&head).chain(&rows) {
        let line: Vec<String> = row
            .iter()
            .zip(&widths)
            .map(|(cell, w)| format!("{cell:<w$}"))
            .collect();
        say(line.join("  ").trim_end());
    }
    // A network link is used through its curl command, which the table has no room for, and which a
    // share left running with --detach cannot be got back from anywhere else on the command line.
    for s in &shares {
        if let Some(curl) = &s.curl {
            say(format!("\n{}  {curl}", s.id));
            if let Some(windows) = &s.curl_windows {
                say(format!("{}  {windows}", " ".repeat(s.id.chars().count())));
            }
        }
    }
    Ok(())
}

async fn stop(id: Option<String>, all: bool) -> Result<()> {
    let Some(client) = Client::connect(false).await? else {
        bail!("nothing is shared");
    };
    let ids: Vec<String> = if all {
        client.list().await?.into_iter().map(|s| s.id).collect()
    } else {
        id.into_iter().collect()
    };
    for id in &ids {
        client.stop(id).await?;
        say(format!("Stopped {id}."));
    }
    if ids.is_empty() {
        say("Nothing is shared.");
    }
    Ok(())
}

async fn extend(id: String, downloads: u32, time: Option<Duration>) -> Result<()> {
    let Some(client) = Client::connect(false).await? else {
        bail!("nothing is shared");
    };
    let change = ChangeShare {
        add_downloads: downloads,
        extend_secs: time.map_or(0, |t| t.as_secs()),
    };
    if change.add_downloads == 0 && change.extend_secs == 0 {
        bail!("say what to add: --downloads 1, --time 1d, or both");
    }
    let share = client.change(&id, &change).await?;
    say(format!(
        "{id} now allows {} download(s), {} done, and works for {}.",
        share.max_downloads,
        share.completed,
        render::remaining(share.expires_at)
    ));
    Ok(())
}

async fn watch(notify: bool) -> Result<()> {
    let client = connect().await?;
    let mut events = client.events().await?;
    say("Watching every share; Ctrl-C to stop watching (the shares keep running).");
    loop {
        tokio::select! {
            event = events.next() => {
                let Some(event) = event? else { bail!("lost the connection to quicfilesd") };
                render::event(&event, &format!("{}  ", event.share_id()), notify);
            }
            _ = tokio::signal::ctrl_c() => return Ok(()),
        }
    }
}

async fn status() -> Result<()> {
    match Client::connect(false).await? {
        Some(client) => {
            let health = client.health().await?;
            let n = client.list().await?.len();
            say(format!(
                "quicfilesd {} is running (pid {}) with {n} share{}.",
                health.version,
                health.pid,
                if n == 1 { "" } else { "s" }
            ));
            say(format!("Log: {}", control::log_file()?.display()));
        }
        None => say("quicfilesd is not running."),
    }
    Ok(())
}

async fn quit() -> Result<()> {
    match Client::connect(false).await? {
        Some(client) => {
            client.shutdown().await?;
            say("quicfilesd is stopping; every link stops working.");
        }
        None => say("quicfilesd is not running."),
    }
    Ok(())
}

fn ask_passphrase() -> Result<String> {
    let first = rpassword::prompt_password("Passphrase for the download page: ")
        .context("cannot read a passphrase; --passphrase needs a terminal")?;
    if first.chars().count() < 6 {
        bail!("the passphrase must be at least 6 characters");
    }
    let again = rpassword::prompt_password("Type it again: ")?;
    if first != again {
        bail!("the passphrases do not match");
    }
    Ok(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A browser cannot check a network link's key, so a QR code for a phone is refused with it.
    #[test]
    fn a_network_link_has_no_qr_code() {
        assert!(Cli::try_parse_from(["quicfiles", "send", "f", "--network", "--qr"]).is_err());
        assert!(Cli::try_parse_from(["quicfiles", "send", "f", "--network"]).is_ok());
        assert!(Cli::try_parse_from(["quicfiles", "send", "f", "--qr"]).is_ok());
    }
}
