//! Runs one share from start to end: prepares the file, opens the tunnel, serves, and stops on the download
//! limit, the expiry, too many wrong passphrases, or by hand.

use std::{
    future::{Future, IntoFuture},
    net::SocketAddr,
    path::PathBuf,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail};
use axum::serve::Listener as _;
use tokio::{net::TcpListener, sync::broadcast, task::JoinHandle};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use crate::{
    api::{ChangeShare, CreateShare, EndReason, Event, ShareInfo},
    network,
    progress::Progress,
    sealed::Seal,
    server::{self, Sealed, Share},
    source::{self, Source},
    tunnel,
    util::{now_secs, random_hex, validate_local_path},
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

/// How long the tunnel stays up after sharing ends: long enough for the window in flight to reach the
/// recipient of the download that completed last, at the speed it went, and never less than
/// `TUNNEL_LINGER`. A download that was cut off has nothing in flight worth the wait.
fn linger(progress: &Progress) -> Duration {
    let Some((since, speed)) = progress.last_completed() else {
        return TUNNEL_LINGER;
    };
    let drain = IN_FLIGHT
        .checked_div(speed)
        .map_or(Duration::ZERO, Duration::from_secs);
    drain
        .min(MAX_LINGER)
        .saturating_sub(since)
        .max(TUNNEL_LINGER)
}

/// How long making a link waits for its name to be published. Mostly it is by then; else the link is given as
/// `pending`.
const NAME_WAIT: Duration = Duration::from_secs(3);

/// Where a share listens: on loopback behind the tunnel (or for testing), or on the network over HTTPS.
enum Listening {
    Loopback(TcpListener),
    Network(network::TlsListener),
}

pub struct RunningShare {
    info: ShareInfo,
    pending: AtomicBool,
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
        info.pending = self.pending.load(Ordering::SeqCst);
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
        self.share
            .unless_ending(|| self.apply(change))
            .context("this share has ended")?
    }

    fn apply(&self, change: &ChangeShare) -> Result<ShareInfo> {
        let max = self.share.max_downloads.load(Ordering::SeqCst);
        let new_max = max.saturating_add(change.add_downloads);
        if new_max > MAX_DOWNLOADS {
            bail!("a share allows at most {MAX_DOWNLOADS} downloads");
        }
        let expires = self.share.expires_at.load(Ordering::SeqCst);
        let new_expires = expires.saturating_add(change.extend_secs);
        // Only for more time: once the clock has stepped back, a link of 30 days is already past them.
        if change.extend_secs > 0 && new_expires.saturating_sub(now_secs()) > MAX_EXPIRY.as_secs() {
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
    validate_local_path(&req.path)?;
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
    if let Some(bad) = req.allow.iter().find(|a| !is_email_like(a)) {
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

/// One address, `name@example.com`, or a whole domain, `*@example.com`: one `@`, something before it and a
/// dotted domain after it, and nothing that separates addresses (as the Mac app's `Format.isEmailLike`).
fn is_email_like(entry: &str) -> bool {
    if entry.contains(|c: char| c.is_whitespace() || c == ',' || c == ';') {
        return false;
    }
    entry.split_once('@').is_some_and(|(name, domain)| {
        !name.is_empty()
            && !domain.contains('@')
            && domain.contains('.')
            && !domain.starts_with('.')
            && !domain.ends_with('.')
    })
}

/// Starts a share and returns once its link works, or is `pending`: it works but for its name, which
/// Cloudflare has yet to publish; `LinkReady` is sent when it has. The returned task ends when sharing ends, with the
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

    let (listener, base, mut tunnel, pin) = if req.network {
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

    let pending = tunnel.is_some() && !tunnel::is_published(&base, NAME_WAIT).await;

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
        pending,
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
        pending: AtomicBool::new(pending),
        share: share.clone(),
        cancel: cancel.clone(),
    });
    share.emit(Event::ShareStarted {
        share: running.info(),
    });

    let naming = pending.then(|| {
        let running = running.clone();
        tokio::spawn(async move {
            tunnel::published(&base).await;
            running.pending.store(false, Ordering::SeqCst);
            running.share.emit(Event::LinkReady {
                id: running.share.id.clone(),
            });
        })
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
                            if share.end_if(EndReason::Expired, Share::expired) {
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
        let mut tunnel_exited = false;
        tokio::select! {
            // Stopped by hand first: the stop also ends the server above, often before this is polled, and
            // a stop must never read as the server having ended for no reason.
            biased;
            _ = cancel.cancelled() => {
                share.set_end_reason(EndReason::Stopped);
                share.stopped.store(true, Ordering::SeqCst);
            }
            result = serve => {
                if result.is_err() {
                    share.set_end_reason(EndReason::Failed);
                }
            }
            // cloudflared exited: the link leads nowhere any more, though the server above still runs.
            _ = exits(tunnel.as_mut().map(|(_, child)| child)) => {
                share.set_end_reason(EndReason::Failed);
                share.stopped.store(true, Ordering::SeqCst);
                tunnel_exited = true;
            }
        }
        // Nothing to linger for when the tunnel itself is gone.
        let tunnel = tunnel.filter(|_| !tunnel_exited);
        ticker.abort();
        if let Some(naming) = naming {
            naming.abort();
        }
        share.source.delete_zip();
        // A finished download has left this Mac but may still be on its way through Cloudflare, so the
        // tunnel stays up a little longer. Nothing new gets through: the server above has closed, and in its
        // place the link answers with a page saying why it ended.
        if let Some((local, mut tunnel)) = tunnel {
            let share = share.clone();
            lingering.spawn(async move {
                let wait = linger(&share.progress);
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

/// Ends when the tunnel's cloudflared exits; never without a tunnel.
async fn exits(tunnel: Option<&mut tokio::process::Child>) {
    match tunnel {
        Some(child) => {
            let _ = child.wait().await;
        }
        None => std::future::pending().await,
    }
}

/// Reports progress twice a second while a download runs, and ends a sealed download that was left between
/// pieces.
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
        share.end_idle_downloads(now_secs());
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
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A local, open share of `path`: no tunnel, and the file goes out as it is.
    fn local(path: PathBuf) -> CreateShare {
        CreateShare {
            path,
            expires_secs: 3600,
            max_downloads: 1,
            allow: Vec::new(),
            passphrase: None,
            local: true,
            include: Vec::new(),
            open: true,
            network: false,
        }
    }

    /// The status of a request to the share's own link plus `rest`, or None when nothing listens any more.
    async fn status(link: &str, method: &str, rest: &str, body: &str) -> Option<u16> {
        let (host, token) = link
            .strip_prefix("http://")
            .and_then(|l| l.split_once('/'))
            .unwrap();
        let mut conn = tokio::net::TcpStream::connect(host).await.ok()?;
        let head = format!(
            "{method} /{token}{rest} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\
             Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        conn.write_all(head.as_bytes()).await.ok()?;
        let mut raw = Vec::new();
        conn.read_to_end(&mut raw).await.ok()?;
        std::str::from_utf8(raw.get(9..12)?).ok()?.parse().ok()
    }

    fn files_in(dir: &std::path::Path) -> usize {
        std::fs::read_dir(dir).unwrap().count()
    }

    #[derive(Debug, Clone, Copy)]
    enum Ending {
        ByHand,
        Quit,
        Downloaded,
        Expired,
        WrongPassphrases,
    }

    /// However a share of a folder ends, it ends whole: the task gives the reason, `ShareEnded` says it,
    /// the zip is gone from the scratch folder, and nothing answers on the link's port any more.
    #[tokio::test]
    async fn a_folder_share_leaves_nothing_behind_however_it_ends() {
        for ending in [
            Ending::ByHand,
            Ending::Quit,
            Ending::Downloaded,
            Ending::Expired,
            Ending::WrongPassphrases,
        ] {
            let dir = tempfile::tempdir().unwrap();
            let folder = dir.path().join("Trip");
            std::fs::create_dir_all(folder.join("day 1")).unwrap();
            std::fs::write(folder.join("day 1/a.jpg"), [1u8; 4000]).unwrap();
            std::fs::write(folder.join("notes.txt"), "hello").unwrap();
            let scratch = dir.path().join("zips");
            std::fs::create_dir(&scratch).unwrap();
            let mut req = local(folder);
            match ending {
                Ending::Expired => req.expires_secs = 1,
                Ending::WrongPassphrases => req.passphrase = Some("correct horse".into()),
                _ => {}
            }
            let (events, mut seen) = broadcast::channel(256);
            let (parent, tasks) = (CancellationToken::new(), TaskTracker::new());
            let (running, task) = start(req, "s1".into(), scratch.clone(), events, &parent, &tasks)
                .await
                .unwrap();
            let link = running.info().link;
            assert_eq!(files_in(&scratch), 1, "the folder is zipped while shared");
            assert_eq!(running.info().zipped_files, Some(2));

            let expected = match ending {
                Ending::ByHand => {
                    running.stop();
                    EndReason::Stopped
                }
                Ending::Quit => {
                    parent.cancel();
                    EndReason::Stopped
                }
                Ending::Downloaded => {
                    assert_eq!(status(&link, "GET", "/download", "").await, Some(200));
                    EndReason::LimitReached
                }
                Ending::Expired => EndReason::Expired,
                Ending::WrongPassphrases => {
                    for _ in 0..5 {
                        status(&link, "POST", "/unlock", "passphrase=guess").await;
                    }
                    EndReason::Locked
                }
            };
            let reason = tokio::time::timeout(Duration::from_secs(10), task)
                .await
                .unwrap_or_else(|_| panic!("{ending:?}: the share did not end"))
                .unwrap();
            assert_eq!(reason, expected, "{ending:?}");
            assert!(running.has_ended(), "{ending:?}");
            assert_eq!(files_in(&scratch), 0, "{ending:?}: the zip is left behind");
            assert_eq!(
                status(&link, "GET", "", "").await,
                None,
                "{ending:?}: the link still answers"
            );
            let mut ended = None;
            while let Ok(event) = seen.try_recv() {
                if let Event::ShareEnded { id, reason } = event {
                    ended = Some((id, reason));
                }
            }
            assert_eq!(ended, Some(("s1".into(), expected)), "{ending:?}");
        }
    }

    /// Stop, as the service's control API calls it: from a task of its own on a runtime of several threads.
    /// However the threads fall, a share stopped by hand says it was stopped, never that it failed.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_share_stopped_by_hand_always_says_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin");
        std::fs::write(&path, [1u8; 100]).unwrap();
        let mut failed = 0;
        for i in 0..100 {
            let (events, _seen) = broadcast::channel(64);
            let (parent, tasks) = (CancellationToken::new(), TaskTracker::new());
            let (running, task) = start(
                local(path.clone()),
                format!("s{i}"),
                dir.path().into(),
                events,
                &parent,
                &tasks,
            )
            .await
            .unwrap();
            tokio::time::sleep(Duration::from_millis(2)).await;
            tokio::spawn(async move { running.stop() }).await.unwrap();
            if task.await.unwrap() != EndReason::Stopped {
                failed += 1;
            }
        }
        assert_eq!(failed, 0, "{failed} of 100 stops ended as something else");
    }

    /// A running share takes more downloads and more time, within the same limits as a new one, and the
    /// more it is given is what it then allows. A share that has ended takes nothing.
    #[tokio::test]
    async fn a_running_share_is_extended_within_the_limits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin");
        std::fs::write(&path, [7u8; 1000]).unwrap();
        // Seconds to spare: expiry is in whole seconds, so a second boundary passing must not end it early.
        let mut req = local(path);
        req.expires_secs = 3;
        let (events, _seen) = broadcast::channel(256);
        let (parent, tasks) = (CancellationToken::new(), TaskTracker::new());
        let (running, mut task) =
            start(req, "s1".into(), dir.path().into(), events, &parent, &tasks)
                .await
                .unwrap();
        let link = running.info().link;
        let change = |add_downloads, extend_secs| {
            running.change(&ChangeShare {
                add_downloads,
                extend_secs,
            })
        };

        assert!(change(0, 0).is_err());
        assert!(change(MAX_DOWNLOADS, 0).is_err(), "past the most downloads");
        assert!(
            change(u32::MAX, 0).is_err(),
            "past the most downloads, by overflow"
        );
        assert!(
            change(0, MAX_EXPIRY.as_secs()).is_err(),
            "past 30 days from now"
        );
        assert!(
            change(0, u64::MAX).is_err(),
            "past 30 days from now, by overflow"
        );
        assert_eq!(
            running.info().max_downloads,
            1,
            "a refused change changes nothing"
        );

        let before = running.info().expires_at;
        let info = change(1, 60).unwrap();
        assert_eq!((info.max_downloads, info.expires_at), (2, before + 60));
        // Past the first expiry, it still runs.
        assert!(
            tokio::time::timeout(Duration::from_secs(4), &mut task)
                .await
                .is_err()
        );
        assert_eq!(status(&link, "GET", "/download", "").await, Some(200));
        assert_eq!(status(&link, "GET", "/download", "").await, Some(200));
        let reason = tokio::time::timeout(Duration::from_secs(10), task)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(reason, EndReason::LimitReached);
        assert!(change(1, 0).unwrap_err().to_string().contains("ended"));
    }

    /// The clock was set back after a link of 30 days was made: it still takes one more download, only no
    /// more time.
    #[tokio::test]
    async fn a_clock_set_back_does_not_refuse_one_more_download() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin");
        std::fs::write(&path, [7u8; 1000]).unwrap();
        let (events, _seen) = broadcast::channel(64);
        let (parent, tasks) = (CancellationToken::new(), TaskTracker::new());
        let (running, _task) = start(
            local(path),
            "s1".into(),
            dir.path().into(),
            events,
            &parent,
            &tasks,
        )
        .await
        .unwrap();
        let expires = now_secs() + MAX_EXPIRY.as_secs() + 60;
        running.share.expires_at.store(expires, Ordering::SeqCst);
        let change = |add_downloads, extend_secs| {
            running.change(&ChangeShare {
                add_downloads,
                extend_secs,
            })
        };
        assert_eq!(change(1, 0).unwrap().max_downloads, 2);
        assert!(change(0, 1).is_err(), "past 30 days from now");
        running.stop();
    }

    /// Changes sent at once all count, and none comes after the share has ended: an app would list the
    /// ended link again.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn changes_at_once_all_count_and_none_after_the_end() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin");
        std::fs::write(&path, [7u8; 1000]).unwrap();
        for i in 0..50 {
            let (events, mut seen) = broadcast::channel(256);
            let (parent, tasks) = (CancellationToken::new(), TaskTracker::new());
            let (running, task) = start(
                local(path.clone()),
                format!("s{i}"),
                dir.path().into(),
                events,
                &parent,
                &tasks,
            )
            .await
            .unwrap();
            let add = |times: u32| {
                let running = running.clone();
                std::thread::spawn(move || {
                    let one = ChangeShare {
                        add_downloads: 1,
                        extend_secs: 0,
                    };
                    (0..times).filter(|_| running.change(&one).is_ok()).count()
                })
            };
            let done: usize = [add(10), add(10), add(10), add(10)]
                .into_iter()
                .map(|t| t.join().unwrap())
                .sum();
            assert_eq!((done, running.info().max_downloads), (40, 41));

            let late = add(40);
            running.stop();
            task.await.unwrap();
            late.join().unwrap();
            let mut ended = false;
            while let Ok(event) = seen.try_recv() {
                assert!(!ended, "after the end: {event:?}");
                ended = matches!(event, Event::ShareEnded { .. });
            }
            assert!(ended);
        }
    }

    #[test]
    fn a_new_share_is_checked_before_anything_is_done() {
        let ok = local(PathBuf::from("/tmp/a.bin"));
        assert!(validate(&ok).is_ok());
        /// What a case does to a request that is fine, to make it one that is not.
        type Spoil = fn(&mut CreateShare);
        let cases: [(&str, Spoil); 15] = [
            ("relative path", |r| r.path = "a.bin".into()),
            ("a way out of the folder", |r| {
                r.path = "/tmp/x/../../etc/passwd".into()
            }),
            ("no downloads", |r| r.max_downloads = 0),
            ("too many downloads", |r| {
                r.max_downloads = MAX_DOWNLOADS + 1
            }),
            ("no time", |r| r.expires_secs = 0),
            ("past 30 days", |r| {
                r.expires_secs = MAX_EXPIRY.as_secs() + 1
            }),
            ("network and local", |r| (r.network, r.local) = (true, true)),
            ("network with a passphrase", |r| {
                (r.network, r.local, r.passphrase) = (true, false, Some("123456".into()));
            }),
            ("network with email access", |r| {
                (r.network, r.local, r.allow) = (true, false, vec!["a@example.com".into()]);
            }),
            ("local with email access", |r| {
                r.allow = vec!["a@example.com".into()]
            }),
            ("not an address", |r| {
                (r.local, r.allow) = (false, vec!["example.com".into()])
            }),
            ("two in one", |r| {
                (r.local, r.allow) = (false, vec!["a@example.com,c@example.org".into()])
            }),
            ("space around", |r| {
                (r.local, r.allow) = (false, vec![" a@example.com".into()])
            }),
            ("short passphrase", |r| r.passphrase = Some("12345".into())),
            ("short in characters, long in bytes", |r| {
                r.passphrase = Some("øøøøø".into())
            }),
        ];
        for (what, change) in cases {
            let mut req = ok.clone();
            change(&mut req);
            assert!(validate(&req).is_err(), "{what}");
        }
        let mut fine = ok.clone();
        (fine.local, fine.allow, fine.passphrase) = (
            false,
            vec!["a@example.com".into(), "*@example.com".into()],
            Some("øøøøøø".into()),
        );
        assert!(validate(&fine).is_ok());
        assert_eq!(MAX_EXPIRY, Duration::from_secs(30 * 24 * 3600));
        let mut edge = ok;
        (edge.max_downloads, edge.expires_secs) = (MAX_DOWNLOADS, MAX_EXPIRY.as_secs());
        assert!(validate(&edge).is_ok());
    }

    /// Email access takes whole addresses or a whole `*@domain`, one to an entry, as the Mac app does; what
    /// Cloudflare would not read as one is refused before the folder is zipped.
    #[test]
    fn email_access_takes_one_address_or_domain_to_an_entry() {
        let with = |entry: &str| {
            let mut req = local(PathBuf::from("/tmp/a.bin"));
            (req.local, req.allow) = (false, vec![entry.to_owned()]);
            validate(&req)
        };
        for good in [
            "name@example.com",
            "*@example.org",
            "first.last@mail.example.co.uk",
        ] {
            assert!(with(good).is_ok(), "{good}");
        }
        for bad in [
            "@",
            "alice@",
            "@example.com",
            "a@b@example.com",
            "a@example",
            "a@.example.com",
            "a@example.com.",
            "a@example.com b@example.com",
            "a@example.com;b@example.com",
            "a@example.com,b@example.com",
            "a@exam\tple.com",
            "example.com",
        ] {
            assert!(with(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_tunnel_waits_for_a_slow_recipient() {
        let progress = Progress::new(1000);
        let at = |bytes_per_sec| {
            progress.set_speed(bytes_per_sec);
            progress.download_completed();
            linger(&progress)
        };
        // None completed: one cut off by a stop, however slow, holds nothing up.
        progress.set_speed(1);
        assert_eq!(linger(&progress), TUNNEL_LINGER);

        assert_eq!(at(0), TUNNEL_LINGER);
        assert_eq!(at(10 << 20), TUNNEL_LINGER);
        // 100 KB/s takes over five minutes to receive the window in flight.
        assert!(at(100 << 10) > Duration::from_secs(300));
        let longest = at(1);
        assert!(longest <= MAX_LINGER && longest > MAX_LINGER - Duration::from_secs(60));
        // Nor does a slow one cut off after a fast one that completed.
        assert_eq!(at(10 << 20), TUNNEL_LINGER);
        progress.set_speed(1);
        assert_eq!(linger(&progress), TUNNEL_LINGER);
    }
}
