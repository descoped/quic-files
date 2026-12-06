//! Runs one share from start to end: prepares the file, opens the tunnel, serves, and stops on the download
//! limit, the expiry, too many wrong passphrases, or by hand.

use std::{
    future::{Future, IntoFuture},
    net::SocketAddr,
    path::PathBuf,
    pin::Pin,
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail};
use axum::serve::Listener as _;
use tokio::{net::TcpListener, sync::broadcast, task::JoinHandle};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use crate::{
    api::{ChangeShare, CreateShare, EndReason, Event, ShareInfo},
    network,
    sealed::Seal,
    server::{self, Sealed, Share},
    source::{self, Source},
    tunnel,
    util::{now_secs, random_hex},
};

/// The longest a link may live.
pub const MAX_EXPIRY: Duration = Duration::from_secs(30 * 24 * 3600);

/// How long the tunnel outlives a share at least, so the link answers with a page saying it has ended rather
/// than Cloudflare's "Bad gateway".
const TUNNEL_LINGER: Duration = Duration::from_secs(30);

/// What may still be inside the tunnel when the last byte has left this Mac. The download goes at the
/// recipient's pace all the way (see `server`), but cloudflared and Cloudflare keep a window of their own in
/// flight: 16 MB, measured. The tunnel stays up until twice that would have drained at the recipient's speed.
const IN_FLIGHT: u64 = 32 << 20;

/// The longest the tunnel waits for a slow recipient to receive the end of a download.
const MAX_LINGER: Duration = Duration::from_secs(3600);

/// How long the tunnel stays up after sharing ends: long enough for the window in flight to reach a
/// recipient downloading at `bytes_per_sec`, and never less than `TUNNEL_LINGER`.
fn linger(bytes_per_sec: u64) -> Duration {
    let drain = IN_FLIGHT
        .checked_div(bytes_per_sec)
        .map_or(Duration::ZERO, Duration::from_secs);
    drain.clamp(TUNNEL_LINGER, MAX_LINGER)
}

/// Where a share listens: on loopback behind the tunnel (or for testing), or on the network over HTTPS.
enum Listening {
    Loopback(TcpListener),
    Network(network::TlsListener),
}

pub struct RunningShare {
    info: ShareInfo,
    share: Arc<Share>,
    cancel: CancellationToken,
}

impl RunningShare {
    /// Ended or ending: a change is refused because of the share, not because of what was asked.
    pub fn has_ended(&self) -> bool {
        self.share.ending()
    }

    pub fn id(&self) -> &str {
        &self.info.id
    }

    /// The share as it stands now.
    pub fn info(&self) -> ShareInfo {
        let mut info = self.info.clone();
        info.completed = self.share.completed.load(Ordering::SeqCst);
        info.max_downloads = self.share.max_downloads.load(Ordering::SeqCst);
        info.expires_at = self.share.expires_at.load(Ordering::SeqCst);
        info.active_downloads = self.share.progress.active();
        info
    }

    /// Stops sharing at once; downloads under way are cut off.
    pub fn stop(&self) {
        self.cancel.cancel();
    }

    /// Allows more downloads or more time, while sharing runs. A share that has ended stays ended.
    pub fn change(&self, change: &ChangeShare) -> Result<ShareInfo> {
        if change.add_downloads == 0 && change.extend_secs == 0 {
            bail!("nothing to change");
        }
        if self.share.ending() {
            bail!("this share has ended");
        }
        let max = self.share.max_downloads.load(Ordering::SeqCst);
        let new_max = max.saturating_add(change.add_downloads);
        if new_max > MAX_DOWNLOADS {
            bail!("a share allows at most {MAX_DOWNLOADS} downloads");
        }
        let expires = self.share.expires_at.load(Ordering::SeqCst);
        let new_expires = expires.saturating_add(change.extend_secs);
        if new_expires.saturating_sub(now_secs()) > MAX_EXPIRY.as_secs() {
            bail!("a link can work for at most 30 days from now");
        }
        self.share.max_downloads.store(new_max, Ordering::SeqCst);
        self.share.expires_at.store(new_expires, Ordering::SeqCst);
        self.share.changed.notify_one();
        let info = self.info();
        self.share.emit(Event::ShareChanged {
            share: info.clone(),
        });
        Ok(info)
    }
}

/// The most downloads one share allows.
pub const MAX_DOWNLOADS: u32 = 1000;

pub fn validate(req: &CreateShare) -> Result<()> {
    if !req.path.is_absolute() {
        bail!("the path must be absolute: {}", req.path.display());
    }
    if req.max_downloads == 0 || req.max_downloads > MAX_DOWNLOADS {
        bail!("the download limit must be between 1 and {MAX_DOWNLOADS}");
    }
    if req.expires_secs == 0 || Duration::from_secs(req.expires_secs) > MAX_EXPIRY {
        bail!("the expiry must be between 1 second and 30 days");
    }
    if req.network && (req.local || req.passphrase.is_some() || !req.allow.is_empty()) {
        bail!(
            "a network link is for curl on this network: it takes no passphrase or email access, \
             and cannot be local only"
        );
    }
    if req.local && !req.allow.is_empty() {
        bail!(
            "email access works through the Cloudflare tunnel, so it cannot be used with a local share"
        );
    }
    if let Some(bad) = req
        .allow
        .iter()
        .find(|a| !a.contains('@') || a.contains(',') || a.trim() != *a)
    {
        bail!("not an email address or *@domain: {bad:?}");
    }
    if req
        .passphrase
        .as_ref()
        .is_some_and(|p| p.chars().count() < 6)
    {
        bail!("the passphrase must be at least 6 characters");
    }
    Ok(())
}

/// Starts a share and returns once its link works. The returned task ends when sharing ends, with the
/// reason; it has then sent `ShareEnded`.
/// A folder is zipped into `scratch`; the zip is deleted when sharing ends. Cancelling `parent` stops this
/// share, and its tunnel, at once. The tunnel that lingers after the share runs in `tasks`, so whoever waits
/// for `tasks` knows cloudflared has exited (on Windows its program file is free again).
pub async fn start(
    req: CreateShare,
    id: String,
    scratch: PathBuf,
    events: broadcast::Sender<Event>,
    parent: &CancellationToken,
    tasks: &TaskTracker,
) -> Result<(Arc<RunningShare>, JoinHandle<EndReason>)> {
    validate(&req)?;

    let path = req.path.clone();
    let include = req.include.clone();
    let source =
        tokio::task::spawn_blocking(move || Source::prepare(&path, &scratch, &include)).await??;
    let file = source.file.clone();
    let sha256 = tokio::task::spawn_blocking(move || source::sha256(&file))
        .await?
        .context("cannot compute the checksum")?;

    let (listener, base, tunnel, pin) = if req.network {
        // On this machine's network address only, over HTTPS with a key made for this link.
        let ip = network::local_address()?;
        let tls = network::Tls::new(ip)?;
        let listener = network::TlsListener::bind(ip, &tls).await?;
        let base = format!("https://{}", listener.local_addr()?);
        (
            Listening::Network(listener),
            base,
            None,
            Some(tls.pin().to_owned()),
        )
    } else {
        // On loopback only: the tunnel is the one way in from outside.
        let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await?;
        let local = listener.local_addr()?;
        if req.local {
            (
                Listening::Loopback(listener),
                format!("http://{local}"),
                None,
                None,
            )
        } else {
            let (url, child) = tunnel::open(local, &req.allow).await?;
            (
                Listening::Loopback(listener),
                url,
                Some((local, child)),
                None,
            )
        }
    };

    let token = random_hex(32)?;
    // Sealed unless asked otherwise: the key goes in the link after `#`, which no server ever sees. A
    // network link is not: curl cannot open sealed pieces, and nothing stands between the two machines.
    let seal = if req.open || req.network {
        None
    } else {
        Some(Seal::new()?)
    };
    let link = match &seal {
        Some(seal) => format!("{base}/{token}#{}", seal.key_text()),
        None => format!("{base}/{token}"),
    };
    let url = format!("{base}/{token}");
    let curl = pin
        .as_ref()
        .map(|pin| network::curl_command(&url, pin, &source.name, &id));
    let curl_windows = pin
        .as_ref()
        .map(|pin| network::curl_command_windows(&url, pin, &source.name));
    let sealed = seal
        .map(|seal| Sealed::new(seal, &source, &sha256))
        .transpose()?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let info = ShareInfo {
        id: id.clone(),
        name: source.name.clone(),
        path: req.path.clone(),
        len: source.len,
        zipped_files: source.zipped_files,
        sha256: sha256.clone(),
        link,
        created_at: now,
        expires_at: now + req.expires_secs,
        max_downloads: req.max_downloads,
        completed: 0,
        allow: req.allow.clone(),
        passphrase: req.passphrase.is_some(),
        active_downloads: 0,
        sealed: sealed.is_some(),
        curl,
        curl_windows,
    };
    let share = Arc::new(Share::new(
        id,
        source,
        sha256,
        token,
        req.max_downloads,
        now + req.expires_secs,
        req.passphrase,
        random_hex(32)?,
        !req.local,
        events,
        sealed,
    ));
    let cancel = parent.child_token();
    // Quitting the daemon cancels `parent`, which takes down even a tunnel that lingers.
    let quit = parent.clone();
    let lingering = tasks.clone();
    let running = Arc::new(RunningShare {
        info,
        share: share.clone(),
        cancel: cancel.clone(),
    });
    share.emit(Event::ShareStarted {
        share: running.info(),
    });

    let task = tokio::spawn(async move {
        let ticker = tokio::spawn(progress_ticker(share.clone()));
        // axum runs this in a task of its own, so it must also end when the share is stopped by hand;
        // otherwise it would hold the share, and the zip of a folder, until the expiry.
        let stop = {
            let share = share.clone();
            let cancel = cancel.clone();
            async move {
                // The owner may move the expiry, so it is read again each time it might have passed.
                loop {
                    let left = share
                        .expires_at
                        .load(Ordering::SeqCst)
                        .saturating_sub(now_secs());
                    tokio::select! {
                        // At most a minute at a time: the timer does not count the time the machine
                        // slept, so after a wake the share still ends within a minute of its expiry.
                        _ = tokio::time::sleep(Duration::from_secs(left.min(60))) => {
                            if now_secs() >= share.expires_at.load(Ordering::SeqCst) {
                                share.set_end_reason(EndReason::Expired);
                                break;
                            }
                        }
                        _ = share.changed.notified() => {}
                        _ = share.done.notified() => break,
                        _ = cancel.cancelled() => break,
                    }
                }
            }
        };
        // Ending on its own, sharing lets a download under way finish. Stopped by hand, it does not.
        let router = server::router(share.clone());
        let serve: Pin<Box<dyn Future<Output = std::io::Result<()>> + Send>> = match listener {
            Listening::Loopback(listener) => Box::pin(
                axum::serve(listener, router)
                    .with_graceful_shutdown(stop)
                    .into_future(),
            ),
            Listening::Network(listener) => Box::pin(
                axum::serve(
                    listener,
                    router.into_make_service_with_connect_info::<network::Peer>(),
                )
                .with_graceful_shutdown(stop)
                .into_future(),
            ),
        };
        tokio::select! {
            result = serve => {
                if result.is_err() {
                    share.set_end_reason(EndReason::Failed);
                }
            }
            _ = cancel.cancelled() => {
                share.set_end_reason(EndReason::Stopped);
                share.stopped.store(true, Ordering::SeqCst);
            }
        }
        ticker.abort();
        share.source.delete_zip();
        // A finished download has left this Mac but may still be on its way through Cloudflare, so the
        // tunnel stays up a little longer. Nothing new gets through: the server above has closed, and in its
        // place the link answers with a page saying why it ended.
        if let Some((local, mut tunnel)) = tunnel {
            let share = share.clone();
            lingering.spawn(async move {
                let wait = linger(share.progress.speed());
                let ended = async {
                    match TcpListener::bind(local).await {
                        Ok(listener) => {
                            let _ = axum::serve(listener, server::ended_router(share)).await;
                        }
                        // Cloudflare's own error page is shown instead; the link has ended either way.
                        Err(_) => std::future::pending().await,
                    }
                };
                tokio::select! {
                    _ = tokio::time::sleep(wait) => {}
                    _ = quit.cancelled() => {}
                    _ = ended => {}
                }
                // Ended and waited for, not only dropped: the service may be stopping for an update.
                let _ = tunnel.kill().await;
            });
        }
        let reason = share.end_reason();
        share.emit(Event::ShareEnded {
            id: share.id.clone(),
            reason,
        });
        reason
    });
    Ok((running, task))
}

/// Reports progress twice a second while a download runs.
async fn progress_ticker(share: Arc<Share>) {
    let mut interval = tokio::time::interval(Duration::from_millis(500));
    let mut last = (Instant::now(), share.progress.total_sent());
    let mut speed = 0.0;
    loop {
        interval.tick().await;
        let now = (Instant::now(), share.progress.total_sent());
        let secs = now.0.duration_since(last.0).as_secs_f64().max(0.001);
        // Smooth the speed so the number does not jump about.
        speed = 0.7 * speed + 0.3 * (now.1 - last.1) as f64 / secs;
        last = now;
        if share.progress.active() > 0 {
            share.progress.set_speed(speed as u64);
            share.emit(Event::Progress {
                id: share.id.clone(),
                sent: share.progress.furthest(),
                len: share.progress.len(),
                bytes_per_sec: speed as u64,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tunnel_waits_for_a_slow_recipient() {
        assert_eq!(linger(0), TUNNEL_LINGER);
        assert_eq!(linger(10 << 20), TUNNEL_LINGER);
        // 100 KB/s takes over five minutes to receive the window in flight.
        assert!(linger(100 << 10) > Duration::from_secs(300));
        assert_eq!(linger(1), MAX_LINGER);
    }
}
