//! The web side of one share: the page the link opens, the passphrase check and the download itself.
//!
//! A download counts when its last byte has been sent, not when it starts, so a download that drops can be
//! resumed (an HTTP Range request, or the next sealed piece) or tried again without using up the limit.
//!
//! A sealed share (the default; see [`crate::sealed`]) never sends the file, its name or its size in the
//! clear: the page holds nothing about the file, and the recipient's browser opens the sealed description
//! and pieces with the key from the link. Its plain download is not there at all.

use std::{
    collections::HashMap,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    task::{Context, Poll},
};

use axum::{
    Form, Router,
    body::{Body, Bytes},
    extract::{ConnectInfo, Path, State},
    http::{Extensions, HeaderMap, HeaderValue, Method, StatusCode, header},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use futures_core::Stream;
use serde::Deserialize;
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt},
    sync::{Notify, broadcast},
};
use tokio_util::io::ReaderStream;

use crate::{
    api::{EndReason, Event},
    claims::Claims,
    network::Peer,
    progress::Progress,
    sealed::{self, Meta, Seal},
    source::Source,
    util::{content_disposition, html_escape, human_size, secret_matches},
};

/// The recipient's page for a sealed share, and its worker that fetches, opens and keeps the pieces.
const SEALED_JS: &str = include_str!("web/sealed.js");
const SEALED_WORKER_JS: &str = include_str!("web/sealed-worker.js");
const LINK_JS: &str = include_str!("web/link.js");
/// The sealed page runs only its own scripts and talks only to this link.
const SEALED_CSP: &str = "default-src 'none'; script-src 'self'; worker-src 'self'; connect-src 'self'; \
style-src 'unsafe-inline'; img-src 'none'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'";
/// A piece asked for after this long without one starts a new download, for the owner's events.
const NEW_DOWNLOAD_AFTER_SECS: u64 = 60;
/// The cookie that tells one recipient's browser from another's.
const VISITOR: &str = "qf_visitor";

/// What a sealed share holds: its key and its description, sealed once.
pub struct Sealed {
    seal: Seal,
    meta: Bytes,
    /// The downloads under way, by recipient: a sealed download is many pieces, asked for one by one.
    downloads: Mutex<HashMap<String, Downloading>>,
}

/// One recipient's sealed download, from its first piece until it completes, is cut off or is left.
struct Downloading {
    /// Pieces being sent to them now.
    sending: u32,
    /// Unix seconds when a piece to them last started or ended.
    since: u64,
    /// How far into the file they have got.
    at: u64,
}

impl Sealed {
    pub fn new(seal: Seal, source: &Source, sha256: &str) -> anyhow::Result<Sealed> {
        let meta = seal.seal_meta(&Meta {
            name: source.name.clone(),
            size: source.len,
            chunk_size: sealed::CHUNK,
            chunks: sealed::chunks(source.len),
            sha256: sha256.to_owned(),
            zipped_files: source.zipped_files,
        })?;
        Ok(Sealed {
            seal,
            meta: meta.into(),
            downloads: Mutex::default(),
        })
    }
}

pub const MAX_WRONG_PASSPHRASES: u32 = 5;
const COOKIE: &str = "quicfiles_session";

pub struct Share {
    pub id: String,
    pub source: Source,
    pub sha256: String,
    pub token: String,
    /// The owner may raise it while sharing runs.
    pub max_downloads: AtomicU32,
    /// Unix seconds; the owner may move it later while sharing runs.
    pub expires_at: AtomicU64,
    /// Signalled when the owner changes the expiry.
    pub changed: Notify,
    pub completed: AtomicU32,
    /// Whose the downloads under way are.
    claims: std::sync::Mutex<Claims>,
    pub passphrase: Option<String>,
    pub wrong_passphrases: AtomicU32,
    /// Held from the lockout check to the count of a wrong guess, so guesses sent at once cannot all pass
    /// the check before any of them is counted.
    guessing: std::sync::Mutex<()>,
    /// The cookie value a browser gets once it has typed the right passphrase.
    pub session: String,
    /// Mark the cookie Secure; off only for plain-http local testing.
    pub https: bool,
    pub progress: Progress,
    pub events: broadcast::Sender<Event>,
    /// Signalled when sharing should end on its own: download limit reached, or too many wrong passphrases.
    pub done: Notify,
    /// Set when sharing is stopped by hand, or its tunnel has gone: downloads under way are cut off.
    pub stopped: AtomicBool,
    /// Set for a sealed share: the file goes out only in sealed pieces.
    pub sealed: Option<Sealed>,
    end_reason: Mutex<Option<EndReason>>,
}

impl Share {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: String,
        source: Source,
        sha256: String,
        token: String,
        max_downloads: u32,
        expires_at: u64,
        passphrase: Option<String>,
        session: String,
        https: bool,
        events: broadcast::Sender<Event>,
        sealed: Option<Sealed>,
    ) -> Share {
        let progress = Progress::new(source.len);
        Share {
            id,
            source,
            sha256,
            token,
            max_downloads: AtomicU32::new(max_downloads),
            expires_at: AtomicU64::new(expires_at),
            changed: Notify::new(),
            completed: AtomicU32::new(0),
            claims: std::sync::Mutex::default(),
            passphrase,
            wrong_passphrases: AtomicU32::new(0),
            guessing: std::sync::Mutex::new(()),
            session,
            https,
            progress,
            events,
            done: Notify::new(),
            stopped: AtomicBool::new(false),
            sealed,
            end_reason: Mutex::new(None),
        }
    }

    pub fn emit(&self, event: Event) {
        // No subscriber is fine: nobody is watching.
        let _ = self.events.send(event);
    }

    /// Records why sharing ends; the first reason given wins.
    pub fn set_end_reason(&self, reason: EndReason) {
        let mut r = self.end_reason.lock().expect("end reason lock");
        r.get_or_insert(reason);
    }

    /// Ends sharing for `reason` if it is `over`, asked while no change to the share can come between.
    pub fn end_if(&self, reason: EndReason, over: impl FnOnce(&Share) -> bool) -> bool {
        let mut r = self.end_reason.lock().expect("end reason lock");
        let over = over(self);
        if over {
            r.get_or_insert(reason);
        }
        over
    }

    /// Runs `change` unless sharing is ending: one change at a time, and sharing does not end until it is
    /// done, so that nothing is added to a share that has ended.
    pub fn unless_ending<T>(&self, change: impl FnOnce() -> T) -> Option<T> {
        let reason = self.end_reason.lock().expect("end reason lock");
        (reason.is_none() && !self.closed()).then(change)
    }

    pub fn end_reason(&self) -> EndReason {
        self.end_reason
            .lock()
            .expect("end reason lock")
            .unwrap_or(EndReason::Failed)
    }

    /// Ends, as interrupted, every sealed download whose recipient has asked for no piece for a while:
    /// they closed the page, or lost the connection for good. Should they come back, the next piece starts
    /// the download again, resumed.
    pub fn end_idle_downloads(&self, now: u64) {
        let Some(sealed) = &self.sealed else {
            return;
        };
        let mut downloads = sealed.downloads.lock().expect("downloads lock");
        downloads.retain(|_, d| {
            let left = d.sending == 0 && now.saturating_sub(d.since) > NEW_DOWNLOAD_AFTER_SECS;
            if left {
                self.interrupted(d.at);
            }
            !left
        });
    }

    /// A sealed piece for `who` starting at `at` goes out: it starts their download unless one is under
    /// way. The event is sent under the lock, so that it reaches the apps in the order the downloads change.
    fn piece_starts(&self, sealed: &Sealed, who: &str, at: u64, from: String) {
        let now = crate::util::now_secs();
        let mut downloads = sealed.downloads.lock().expect("downloads lock");
        let download = downloads.entry(who.to_owned()).or_insert_with(|| {
            self.emit(Event::DownloadStarted {
                id: self.id.clone(),
                from,
                resumed_at_percent: (at > 0).then(|| self.progress.percent(at)),
            });
            Downloading {
                sending: 0,
                since: now,
                at,
            }
        });
        download.sending += 1;
        download.since = now;
    }

    /// A sealed piece for `who` has ended, having got to `at`. Their download ends with it when it was the
    /// last piece (`DownloadCompleted` has been sent) or when it was cut off part way; else it goes on with
    /// the next piece.
    /// One piece at a time to a recipient (as `sealed-worker.js` fetches them) keeps the count exact: should
    /// pieces to one recipient ever go out side by side, a last piece that completes after another was cut
    /// off would send `DownloadCompleted` for a download that has already ended.
    fn piece_ended(&self, who: &str, at: u64, completed: bool, whole: bool) {
        let Some(sealed) = &self.sealed else {
            return;
        };
        let mut downloads = sealed.downloads.lock().expect("downloads lock");
        // Already ended, by another piece to them that was cut off.
        let Some(download) = downloads.get_mut(who) else {
            return;
        };
        download.sending = download.sending.saturating_sub(1);
        download.since = crate::util::now_secs();
        download.at = download.at.max(at);
        if completed || !whole {
            downloads.remove(who);
            if !completed {
                self.interrupted(at);
            }
        }
    }

    fn interrupted(&self, at: u64) {
        self.progress.download_ended();
        self.emit(Event::DownloadInterrupted {
            id: self.id.clone(),
            percent: self.progress.percent(at),
        });
    }

    fn finish_with(&self, reason: EndReason) {
        self.set_end_reason(reason);
        self.done.notify_one();
    }

    fn used_up(&self) -> bool {
        self.completed.load(Ordering::SeqCst) >= self.max_downloads.load(Ordering::SeqCst)
    }

    /// True once sharing is ending or has ended, for whatever reason.
    pub fn ending(&self) -> bool {
        self.closed() || self.end_reason.lock().expect("end reason lock").is_some()
    }

    fn locked(&self) -> bool {
        self.wrong_passphrases.load(Ordering::SeqCst) >= MAX_WRONG_PASSPHRASES
    }

    /// Past its expiry by the wall clock. The engine's timer ends the share too, but a timer does not count
    /// the time the machine slept, so every request checks the clock itself.
    pub fn expired(&self) -> bool {
        crate::util::now_secs() >= self.expires_at.load(Ordering::SeqCst)
    }

    fn closed(&self) -> bool {
        self.used_up() || self.locked() || self.expired() || self.stopped.load(Ordering::SeqCst)
    }

    /// Why a closed link no longer works: what ended it, or, while it is still ending, what closed it.
    fn closed_reason(&self) -> EndReason {
        if let Some(reason) = *self.end_reason.lock().expect("end reason lock") {
            return reason;
        }
        if self.locked() {
            EndReason::Locked
        } else if self.used_up() {
            EndReason::LimitReached
        } else if self.expired() {
            EndReason::Expired
        } else if self.stopped.load(Ordering::SeqCst) {
            EndReason::Stopped
        } else {
            EndReason::Failed
        }
    }

    fn unlocked(&self, headers: &HeaderMap) -> bool {
        if self.passphrase.is_none() {
            return true;
        }
        cookies(headers, COOKIE).any(|v| secret_matches(v, &self.session))
    }
}

/// A recipient's claim on one of the downloads left, for as long as one response to them lasts. Dropping it,
/// however the response ends, gives it back.
struct Held {
    share: Arc<Share>,
    /// None once their download has finished and been counted.
    who: Option<String>,
    /// Some of the file went out in this response.
    got: bool,
}

impl Held {
    /// None while the downloads left are all others' to finish.
    fn take(share: &Arc<Share>, who: String) -> Option<Held> {
        let mut claims = share.claims.lock().expect("claims lock");
        let left = share
            .max_downloads
            .load(Ordering::SeqCst)
            .saturating_sub(share.completed.load(Ordering::SeqCst));
        claims
            .take(&who, left, crate::util::now_secs())
            .then(|| Held {
                share: share.clone(),
                who: Some(who),
                got: false,
            })
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(who) = &self.who {
            self.share.claims.lock().expect("claims lock").let_go(
                who,
                self.got,
                crate::util::now_secs(),
            );
        }
    }
}

/// The values of the cookie `name` the request carries.
fn cookies<'a>(headers: &'a HeaderMap, name: &'a str) -> impl Iterator<Item = &'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .filter_map(move |(k, v)| (k == name).then_some(v))
}

/// Who a download is for: the browser the link's page marked, else (curl) the address it comes from.
fn recipient(headers: &HeaderMap, peer: Option<Peer>) -> String {
    cookies(headers, VISITOR).next().map_or_else(
        || downloader(headers, peer),
        |mark| format!("browser {mark}"),
    )
}

/// Marks a browser that does not carry a mark yet, so that two behind one address are two recipients.
fn mark(share: &Share, token: &str, headers: &HeaderMap, mut res: Response) -> Response {
    if cookies(headers, VISITOR).next().is_none()
        && let Ok(mark) = crate::util::random_hex(8)
    {
        let secure = if share.https { "; Secure" } else { "" };
        let cookie = format!("{VISITOR}={mark}; Path=/{token}; HttpOnly; SameSite=Lax{secure}");
        res.headers_mut().append(
            header::SET_COOKIE,
            HeaderValue::from_str(&cookie).expect("cookie is ASCII"),
        );
    }
    res
}

/// The answer to someone for whom no download is left while others' are under way.
fn busy() -> Response {
    page(
        StatusCode::LOCKED,
        "Someone else is downloading",
        "<h1>Someone else is downloading this</h1><p>Try again in a few minutes.</p>",
    )
}

pub fn router(share: Arc<Share>) -> Router {
    Router::new()
        .route("/{token}", get(landing))
        .route("/{token}/unlock", post(unlock))
        .route("/{token}/download", get(download))
        .route("/{token}/link.js", get(link_script))
        .route("/{token}/sealed.js", get(sealed_script))
        .route("/{token}/sealed-worker.js", get(sealed_worker))
        .route("/{token}/meta", get(sealed_meta))
        .route("/{token}/chunk/{index}", get(sealed_chunk))
        .fallback(|| async { StatusCode::NOT_FOUND })
        .with_state(share)
}

/// What answers the link for a short while after sharing has ended, while the tunnel is still up: a page
/// saying why the link stopped working, instead of Cloudflare's "Bad gateway". Only the link itself gets it;
/// any other path is still "not found", so the page tells nothing to someone guessing.
pub fn ended_router(share: Arc<Share>) -> Router {
    Router::new()
        .route("/{token}", get(ended))
        .route("/{token}/{*rest}", get(ended).post(ended))
        .fallback(|| async { StatusCode::NOT_FOUND })
        .with_state(share)
}

async fn ended(
    State(share): State<Arc<Share>>,
    Path(params): Path<Vec<(String, String)>>,
) -> Response {
    let token = params.first().map(|(_, v)| v.as_str()).unwrap_or_default();
    if !secret_matches(token, &share.token) {
        return StatusCode::NOT_FOUND.into_response();
    }
    ended_page(share.end_reason())
}

/// The page of a link that has stopped working, saying why. The open link page's script (web/link.js)
/// reads `reason`, `why` and the icon from it to say the same in place.
pub fn ended_page(reason: EndReason) -> Response {
    let (title, text, icon) = match reason {
        EndReason::LimitReached => (
            "This link has been used",
            "The file has been downloaded as many times as the sender allowed.",
            ICON_DONE,
        ),
        EndReason::Expired => (
            "This link has expired",
            "The time the sender set has run out.",
            ICON_CLOCK,
        ),
        EndReason::Stopped => (
            "This link was stopped",
            "The sender stopped sharing the file.",
            ICON_STOP,
        ),
        EndReason::Locked => (
            "This link was closed",
            "The wrong passphrase was typed too many times.",
            ICON_LOCK,
        ),
        EndReason::Failed => (
            "This link no longer works",
            "Something went wrong at the sender's end.",
            ICON_ALERT,
        ),
    };
    page(
        StatusCode::GONE,
        title,
        &format!(
            r#"<svg class="icon" viewBox="0 0 24 24" aria-hidden="true">{icon}</svg>
<h1 id="reason">{title}</h1><p id="why">{text}</p>
<p><button class="btn" type="button" disabled>No longer available</button></p>
<p class="note">Ask the sender for a new link if you still need it.</p>"#
        ),
    )
}

// Outline icons (24 by 24, drawn with the stroke) for the ended page.
const ICON_DONE: &str = r#"<circle cx="12" cy="12" r="9.5"/><path d="m8 12.5 2.7 2.7L16.2 9"/>"#;
const ICON_CLOCK: &str = r#"<circle cx="12" cy="12" r="9.5"/><path d="M12 7v5.2l3.3 2"/>"#;
const ICON_STOP: &str =
    r#"<circle cx="12" cy="12" r="9.5"/><rect x="9" y="9" width="6" height="6" rx="1"/>"#;
const ICON_LOCK: &str = r#"<rect x="5" y="10.5" width="14" height="10" rx="2"/><path d="M8.5 10.5V7.5a3.5 3.5 0 0 1 7 0v3"/>"#;
const ICON_ALERT: &str = r#"<circle cx="12" cy="12" r="9.5"/><path d="M12 7.5v5.5M12 16.5h.01"/>"#;

/// The page the link opens. Link previewers (chat apps, mail scanners) fetch this page but do not press its
/// button, so they never use up a download.
async fn landing(
    State(share): State<Arc<Share>>,
    Path(token): Path<String>,
    headers: HeaderMap,
) -> Response {
    if !secret_matches(&token, &share.token) {
        return StatusCode::NOT_FOUND.into_response();
    }
    if share.closed() {
        return gone(&share);
    }
    if !share.unlocked(&headers) {
        return passphrase_page(&share, &token, None, StatusCode::OK);
    }
    if share.sealed.is_some() {
        return mark(&share, &token, &headers, sealed_page(&token));
    }
    let name = html_escape(&share.source.name);
    let what = match share.source.zipped_files {
        Some(n) => format!(
            "{}, a folder of {n} file{} as a zip",
            human_size(share.source.len),
            plural(n)
        ),
        None => human_size(share.source.len),
    };
    let res = with_csp(page(
        StatusCode::OK,
        &share.source.name,
        &format!(
            r#"<h1>{name}</h1><p>{what}</p><p><a class="btn" id="dl" href="/{token}/download">Download</a>{GONE}</p>
{ENDED}
<p class="sum">SHA-256 to check the file arrived intact:<br><code>{sha}</code></p>
<script src="/{token}/link.js"></script>"#,
            sha = share.sha256
        ),
    ));
    mark(&share, &token, &headers, res)
}

#[derive(Deserialize)]
struct Unlock {
    passphrase: String,
}

async fn unlock(
    State(share): State<Arc<Share>>,
    Path(token): Path<String>,
    Form(form): Form<Unlock>,
) -> Response {
    if !secret_matches(&token, &share.token) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(expected) = &share.passphrase else {
        return Redirect::to(&format!("/{token}")).into_response();
    };
    let guess = share
        .guessing
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if share.closed() {
        return gone(&share);
    }
    if secret_matches(&form.passphrase, expected) {
        drop(guess);
        let secure = if share.https { "; Secure" } else { "" };
        let cookie = format!(
            "{COOKIE}={}; Path=/{token}; HttpOnly; SameSite=Lax{secure}",
            share.session
        );
        let mut res = Redirect::to(&format!("/{token}")).into_response();
        res.headers_mut().insert(
            header::SET_COOKIE,
            HeaderValue::from_str(&cookie).expect("cookie is ASCII"),
        );
        return res;
    }
    let wrong = share.wrong_passphrases.fetch_add(1, Ordering::SeqCst) + 1;
    drop(guess);
    share.emit(Event::WrongPassphrase {
        id: share.id.clone(),
        count: wrong,
        max: MAX_WRONG_PASSPHRASES,
    });
    if wrong >= MAX_WRONG_PASSPHRASES {
        share.finish_with(EndReason::Locked);
        return gone(&share);
    }
    let left = MAX_WRONG_PASSPHRASES - wrong;
    let msg = format!(
        "Wrong passphrase. {left} {} left.",
        if left == 1 { "try" } else { "tries" }
    );
    passphrase_page(&share, &token, Some(&msg), StatusCode::UNAUTHORIZED)
}

async fn download(
    State(share): State<Arc<Share>>,
    Path(token): Path<String>,
    method: Method,
    headers: HeaderMap,
    extensions: Extensions,
) -> Response {
    // A sealed share never sends the file in the clear.
    if !secret_matches(&token, &share.token) || share.sealed.is_some() {
        return StatusCode::NOT_FOUND.into_response();
    }
    if !share.unlocked(&headers) {
        return Redirect::to(&format!("/{token}")).into_response();
    }
    if share.closed() {
        return gone(&share);
    }

    let len = share.source.len;
    let etag = format!("\"{}\"", &share.sha256[..32]);
    // If-Range: resume only if the browser's partial copy is of this same file.
    let same_file = headers
        .get(header::IF_RANGE)
        .is_none_or(|v| v.as_bytes() == etag.as_bytes());
    let range = headers
        .get(header::RANGE)
        .filter(|_| same_file)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| parse_range(v, len));
    let (start, end) = match range {
        None => (0, len),
        Some(Ok(r)) => r,
        Some(Err(())) => {
            return (
                StatusCode::RANGE_NOT_SATISFIABLE,
                [(header::CONTENT_RANGE, format!("bytes */{len}"))],
            )
                .into_response();
        }
    };

    let mut res_headers = HeaderMap::new();
    let set = |h: &mut HeaderMap, k, v: String| {
        h.insert(
            k,
            HeaderValue::from_str(&v).expect("header values are ASCII"),
        );
    };
    set(
        &mut res_headers,
        header::CONTENT_TYPE,
        "application/octet-stream".into(),
    );
    set(
        &mut res_headers,
        header::CONTENT_LENGTH,
        (end - start).to_string(),
    );
    set(
        &mut res_headers,
        header::CONTENT_DISPOSITION,
        content_disposition(&share.source.name),
    );
    set(&mut res_headers, header::ACCEPT_RANGES, "bytes".into());
    set(&mut res_headers, header::ETAG, etag);
    set(&mut res_headers, header::CACHE_CONTROL, "no-store".into());
    let status = if range.is_some() {
        set(
            &mut res_headers,
            header::CONTENT_RANGE,
            format!("bytes {start}-{}/{len}", end - 1),
        );
        StatusCode::PARTIAL_CONTENT
    } else {
        StatusCode::OK
    };

    // HEAD asks about the file without fetching it.
    if method == Method::HEAD {
        return (status, res_headers).into_response();
    }

    // Only the very file that was shared: if something else is at its path now, nothing is sent.
    let Ok(mut file) = share.source.file.reopen_async().await else {
        return changed();
    };
    if start > 0 && file.seek(std::io::SeekFrom::Start(start)).await.is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }

    let peer = extensions.get::<ConnectInfo<Peer>>().map(|c| c.0);
    let Some(held) = Held::take(&share, recipient(&headers, peer)) else {
        return busy();
    };

    share.emit(Event::DownloadStarted {
        id: share.id.clone(),
        from: downloader(&headers, peer),
        resumed_at_percent: (start > 0).then(|| share.progress.percent(start)),
    });

    let stream = Tracked::new(
        share.clone(),
        None,
        held,
        Box::pin(ReaderStream::with_capacity(
            file.take(end - start),
            64 * 1024,
        )),
        start,
        end - start,
        end - start,
        end == len,
    );
    (status, res_headers, Body::from_stream(stream)).into_response()
}

/// Who downloads: on a network link, the address that connected; through the tunnel, as Cloudflare
/// reports it.
fn downloader(headers: &HeaderMap, peer: Option<Peer>) -> String {
    if let Some(Peer(addr)) = peer {
        return addr.ip().to_canonical().to_string();
    }
    headers
        .get("cf-connecting-ip")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("this computer")
        .to_owned()
}

/// On an open link page, what web/link.js shows once the link stops working: a disabled button in place
/// of Download, and why, as the ended page says it.
const GONE: &str =
    r#"<button class="btn" id="gone" type="button" disabled hidden>No longer available</button>"#;
const ENDED: &str = r#"<div class="ended" id="ended" role="status" hidden><div><strong id="ended-reason"></strong>
<span id="ended-why"></span></div></div>"#;

/// The recipient's page of a sealed share. It names nothing: the file's name and size are sealed, and the
/// page's script opens them with the key from the link.
fn sealed_page(token: &str) -> Response {
    with_csp(page(
        StatusCode::OK,
        "A shared file",
        &format!(
            r#"<h1 id="name">A shared file</h1><p id="what">Opening the link…</p>
<p><button class="btn" id="go" type="button" hidden>Download</button>{GONE}</p>
<p id="bar" hidden><progress id="progress" max="1000" value="0"></progress><br><span id="count"></span></p>
<p id="status" role="status"></p>
{ENDED}
<p id="after" hidden><button class="btn" id="save" type="button">Save again</button>
<button class="btn2" id="forget" type="button">Remove the browser's copy</button></p>
<p class="sum" id="sum" hidden>SHA-256 to check the file arrived intact:<br><code id="sha"></code></p>
<p class="note">End-to-end encrypted. The key is the part of the link after #, which your browser never sends
anywhere: the file passes through Cloudflare, but only this browser can open it.</p>
<noscript><p class="err">This page needs JavaScript: the file is encrypted, and your browser opens it.</p></noscript>
<script src="/{token}/sealed.js"></script>
<script src="/{token}/link.js"></script>"#
        ),
    ))
}

fn with_csp(mut res: Response) -> Response {
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(SEALED_CSP),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

async fn link_script(State(share): State<Arc<Share>>, Path(token): Path<String>) -> Response {
    if !secret_matches(&token, &share.token) {
        return StatusCode::NOT_FOUND.into_response();
    }
    js(LINK_JS)
}

async fn sealed_script(State(share): State<Arc<Share>>, Path(token): Path<String>) -> Response {
    script(&share, &token, SEALED_JS)
}

async fn sealed_worker(State(share): State<Arc<Share>>, Path(token): Path<String>) -> Response {
    script(&share, &token, SEALED_WORKER_JS)
}

fn script(share: &Share, token: &str, code: &'static str) -> Response {
    if !secret_matches(token, &share.token) || share.sealed.is_none() {
        return StatusCode::NOT_FOUND.into_response();
    }
    js(code)
}

fn js(code: &'static str) -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        code,
    )
        .into_response()
}

/// Checks a request for the sealed parts: this link, sealed, unlocked and still open.
fn sealed_gate<'a>(
    share: &'a Share,
    token: &str,
    headers: &HeaderMap,
) -> Result<&'a Sealed, Response> {
    let sealed = share
        .sealed
        .as_ref()
        .filter(|_| secret_matches(token, &share.token))
        .ok_or_else(|| StatusCode::NOT_FOUND.into_response())?;
    if !share.unlocked(headers) {
        return Err(StatusCode::UNAUTHORIZED.into_response());
    }
    if share.closed() {
        return Err(gone(share));
    }
    Ok(sealed)
}

async fn sealed_meta(
    State(share): State<Arc<Share>>,
    Path(token): Path<String>,
    headers: HeaderMap,
) -> Response {
    match sealed_gate(&share, &token, &headers) {
        Ok(sealed) => sealed_body(sealed.meta.clone()),
        Err(res) => res,
    }
}

/// Piece `index` of the file, sealed as it goes out. The download counts when the last piece has been sent.
async fn sealed_chunk(
    State(share): State<Arc<Share>>,
    Path((token, index)): Path<(String, u64)>,
    headers: HeaderMap,
) -> Response {
    let sealed = match sealed_gate(&share, &token, &headers) {
        Ok(sealed) => sealed,
        Err(res) => return res,
    };
    let size = share.source.len;
    let chunks = sealed::chunks(size);
    let Some((start, len)) = sealed::chunk_span(index, size) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let who = recipient(&headers, None);
    // Claimed before the piece is read and sealed, so that a refused recipient costs neither.
    let Some(held) = Held::take(&share, who.clone()) else {
        return busy();
    };
    // Only the very file that was shared: if something else is at its path now, nothing is sent.
    let Ok(mut file) = share.source.file.reopen_async().await else {
        return changed();
    };
    let mut plain = vec![0u8; len as usize];
    if file.seek(std::io::SeekFrom::Start(start)).await.is_err()
        || file.read_exact(&mut plain).await.is_err()
    {
        return changed();
    }
    let Ok(body) = sealed.seal.seal_chunk(index, chunks, &plain) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };

    // Pieces one recipient asks for one after another are one download: their first piece starts it, and
    // so does one after they had left off for a while.
    share.end_idle_downloads(crate::util::now_secs());
    share.piece_starts(sealed, &who, start, downloader(&headers, None));

    let body_len = body.len() as u64;
    let stream = Tracked::new(
        share.clone(),
        Some(who),
        held,
        Box::pin(Pieces {
            data: body.into(),
            at: 0,
        }),
        start,
        len,
        body_len,
        index + 1 == chunks,
    );
    sealed_response(body_len, Body::from_stream(stream))
}

fn sealed_body(bytes: Bytes) -> Response {
    sealed_response(bytes.len() as u64, Body::from(bytes))
}

fn sealed_response(len: u64, body: Body) -> Response {
    (
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
            (header::CONTENT_LENGTH, len.to_string()),
            (header::CACHE_CONTROL, "no-store".to_owned()),
        ],
        body,
    )
        .into_response()
}

/// A sealed piece, handed out a little at a time so its progress shows as it goes.
struct Pieces {
    data: Bytes,
    at: usize,
}

impl Stream for Pieces {
    type Item = std::io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.at == self.data.len() {
            return Poll::Ready(None);
        }
        let end = (self.at + (64 << 10)).min(self.data.len());
        let piece = self.data.slice(self.at..end);
        self.at = end;
        Poll::Ready(Some(Ok(piece)))
    }
}

type ByteStream = Pin<Box<dyn Stream<Item = std::io::Result<Bytes>> + Send>>;

/// Streams one response and keeps count: progress as bytes go out, and a completed download when the end of
/// the file has been sent. A plain response is a download of its own, which ends with it: completed, or
/// interrupted (cut off, or only a part of the file asked for). A sealed piece is part of its recipient's
/// download, which goes on from piece to piece.
struct Tracked {
    inner: ByteStream,
    share: Arc<Share>,
    /// The recipient, for a sealed piece.
    piece_for: Option<String>,
    /// The recipient's claim on this download.
    held: Held,
    /// Where in the file this response starts.
    base: u64,
    /// How much of the file it carries.
    plain_len: u64,
    /// The response's own length: more than `plain_len` when sealed.
    body_len: u64,
    sent: u64,
    /// Sending all of it completes a download: it carries the end of the file.
    completes: bool,
    finished: bool,
    /// Its last byte completed a download, and it has been counted.
    counted: bool,
}

impl Tracked {
    #[allow(clippy::too_many_arguments)]
    fn new(
        share: Arc<Share>,
        piece_for: Option<String>,
        held: Held,
        inner: ByteStream,
        base: u64,
        plain_len: u64,
        body_len: u64,
        completes: bool,
    ) -> Tracked {
        share.progress.begin();
        Tracked {
            inner,
            share,
            piece_for,
            held,
            base,
            plain_len,
            body_len,
            sent: 0,
            completes,
            finished: false,
            counted: false,
        }
    }

    /// How far into the file the recipient has got.
    fn offset(&self) -> u64 {
        self.base + self.sent.min(self.plain_len)
    }

    fn finish(&mut self) {
        if !self.finished {
            self.finished = true;
            if self.sent == self.body_len && self.completes {
                self.counted = true;
                completed(&self.share, &mut self.held);
            }
        }
    }
}

impl Stream for Tracked {
    type Item = std::io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.share.stopped.load(Ordering::SeqCst) {
            return Poll::Ready(Some(Err(std::io::Error::other("sharing was stopped"))));
        }
        let polled = self.inner.as_mut().poll_next(cx);
        match &polled {
            Poll::Ready(Some(Ok(chunk))) => {
                self.sent += chunk.len() as u64;
                self.held.got = true;
                let offset = self.offset();
                self.share.progress.sent(offset, chunk.len() as u64);
                // The server may stop polling once Content-Length bytes are out, so finish on the last byte.
                if self.sent == self.body_len {
                    self.finish();
                }
            }
            Poll::Ready(None) => self.finish(),
            _ => {}
        }
        polled
    }
}

impl Drop for Tracked {
    fn drop(&mut self) {
        self.share.progress.end();
        if self.counted {
            self.share.progress.download_ended();
        }
        let at = self.offset();
        match &self.piece_for {
            Some(who) => {
                let whole = self.sent == self.body_len;
                self.share.piece_ended(who, at, self.counted, whole);
            }
            None if !self.counted => self.share.interrupted(at),
            None => {}
        }
    }
}

fn completed(share: &Share, held: &mut Held) {
    let n = {
        // Counted and no longer held in one step, so nobody is let in between the two.
        let mut claims = share.claims.lock().expect("claims lock");
        if let Some(who) = held.who.take() {
            claims.done(&who);
        }
        share.completed.fetch_add(1, Ordering::SeqCst) + 1
    };
    share.progress.download_completed();
    let max = share.max_downloads.load(Ordering::SeqCst);
    share.emit(Event::DownloadCompleted {
        id: share.id.clone(),
        completed: n,
        max_downloads: max,
    });
    if share.end_if(EndReason::LimitReached, Share::used_up) {
        share.done.notify_one();
    }
}

/// A single byte range: `bytes=a-b`, `bytes=a-` or `bytes=-n`, as a half-open `(start, end)`. `None` means
/// serve the whole file (no range, or one this server does not handle, such as several ranges);
/// `Some(Err(()))` means the range lies outside the file.
fn parse_range(value: &str, len: u64) -> Option<Result<(u64, u64), ()>> {
    let spec = value.trim().strip_prefix("bytes=")?.trim();
    if spec.contains(',') {
        return None;
    }
    let (a, b) = spec.split_once('-')?;
    let (start, end) = if a.is_empty() {
        let n: u64 = b.parse().ok()?;
        (len.saturating_sub(n), len)
    } else {
        let start: u64 = a.parse().ok()?;
        let end = if b.is_empty() {
            len
        } else {
            b.parse::<u64>().ok()?.saturating_add(1).min(len)
        };
        (start, end)
    };
    Some(if start < end && start < len {
        Ok((start, end))
    } else {
        Err(())
    })
}

fn passphrase_page(
    share: &Share,
    token: &str,
    error: Option<&str>,
    status: StatusCode,
) -> Response {
    let error = error
        .map(|e| format!(r#"<p class="err" role="alert">{e}</p>"#))
        .unwrap_or_default();
    // Sealed, the page names nothing, and its script keeps the key (after #) across the form's round trip.
    let (name, script) = match share.sealed {
        Some(_) => (
            "A shared file".to_owned(),
            format!(r#"<script src="/{token}/sealed.js"></script>"#),
        ),
        None => (share.source.name.clone(), String::new()),
    };
    let res = page(
        status,
        &name,
        &format!(
            r#"<h1>{escaped}</h1><p>Type the passphrase you were given.</p>{error}
<form method="post" action="/{token}/unlock"><label for="p">Passphrase</label>
<input id="p" name="passphrase" type="password" autocomplete="off" autofocus required>
<button class="btn" type="submit">Open</button></form>{script}"#,
            escaped = html_escape(&name)
        ),
    );
    if share.sealed.is_some() {
        with_csp(res)
    } else {
        res
    }
}

fn changed() -> Response {
    page(
        StatusCode::CONFLICT,
        "File changed",
        "<h1>This file changed at the sender's end</h1><p>So it is not sent. Ask the sender to share it again.</p>",
    )
}

/// The answer of a link that closed while its share is still ending: the ended page, with the reason.
fn gone(share: &Share) -> Response {
    ended_page(share.closed_reason())
}

fn page(status: StatusCode, title: &str, body: &str) -> Response {
    let html = format!(
        r#"<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width">
<meta name="robots" content="noindex"><meta name="referrer" content="no-referrer"><title>{title}</title>
<style>body{{font:16px/1.5 system-ui,sans-serif;max-width:34rem;margin:12vh auto;padding:0 1rem;color:#111}}
h1{{font-size:1.6rem;margin:0 0 .3rem;overflow-wrap:anywhere}}p{{color:#444}}
.btn{{display:inline-block;padding:.7rem 1.3rem;border:0;border-radius:.5rem;background:#2563eb;color:#fff;font:600 1rem system-ui;text-decoration:none;cursor:pointer}}
input{{display:block;width:100%;box-sizing:border-box;font-size:1rem;padding:.6rem;margin:.3rem 0 .8rem;border:1.5px solid #999;border-radius:.4rem}}
.sum{{font-size:.85rem;margin-top:2rem}}code{{overflow-wrap:anywhere}}.err{{color:#b00020;font-weight:600}}
.btn2{{padding:.7rem 1.3rem;border:0;border-radius:.5rem;background:#e5e7eb;color:#111;font:600 1rem system-ui;cursor:pointer}}
progress{{width:100%;height:1rem}}.note{{font-size:.85rem;color:#555;margin-top:2rem}}[hidden]{{display:none!important}}
.btn:disabled{{background:#e5e7eb;color:#6b7280;cursor:not-allowed}}
.icon{{display:block;width:3rem;height:3rem;margin-bottom:.8rem;fill:none;stroke:#6b7280;stroke-width:1.6;stroke-linecap:round;stroke-linejoin:round}}
.ended{{display:flex;gap:.75rem;align-items:flex-start;margin:1rem 0;padding:.9rem 1rem;border-radius:.75rem;background:#f3f4f6;color:#374151}}
.ended .icon{{width:1.6rem;height:1.6rem;margin:0;flex:none}}.ended span{{display:block}}</style>
</head><body>{body}</body></html>"#,
        title = html_escape(title)
    );
    (status, Html(html)).into_response()
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Source;
    use std::{future::IntoFuture, time::Duration};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// The download goes at the pace of whoever downloads: the file is read only as fast as the connection
    /// takes it, so a slow recipient never makes this side read ahead or hold the file in memory. A server
    /// that read ahead would show progress, and count a download as done, before it had arrived.
    #[tokio::test]
    async fn the_download_goes_at_the_recipients_pace() {
        const LEN: usize = 64 << 20;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("big.bin");
        std::fs::write(&path, vec![7u8; LEN]).unwrap();
        let source = Source::prepare(&path, dir.path(), &[]).unwrap();
        let (events, _) = broadcast::channel(64);
        let share = Arc::new(Share::new(
            "t".into(),
            source,
            "0".repeat(64),
            "tok".into(),
            1,
            u64::MAX,
            None,
            "s".into(),
            false,
            events,
            None,
        ));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(axum::serve(listener, router(share.clone())).into_future());

        let mut conn = tokio::net::TcpStream::connect(addr).await.unwrap();
        conn.write_all(b"GET /tok/download HTTP/1.1\r\nHost: x\r\n\r\n")
            .await
            .unwrap();
        // A slow recipient: a little, then a pause, for a while.
        let mut buf = vec![0u8; 256 << 10];
        let mut received = 0;
        while received < 8 << 20 {
            received += conn.read(&mut buf).await.unwrap();
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        let read_ahead =
            share.progress.furthest() as usize - received.min(share.progress.furthest() as usize);
        // What the kernel's socket buffers hold, at most; never the file.
        assert!(
            read_ahead < 16 << 20,
            "read {read_ahead} bytes ahead of a recipient that had {received}"
        );
        assert_eq!(share.completed.load(Ordering::SeqCst), 0);
    }

    /// A one-download link is one person's once they have started: someone else gets nothing while that
    /// download is under way, though it has not been counted yet. The one who started may go on with it.
    #[tokio::test]
    async fn only_as_many_people_download_as_the_link_allows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("big.bin");
        std::fs::write(&path, vec![7u8; 64 << 20]).unwrap();
        for sealed in [false, true] {
            let (events, _) = broadcast::channel(256);
            let source = Source::prepare(&path, dir.path(), &[]).unwrap();
            let seal = Sealed::new(Seal::new().unwrap(), &source, &"0".repeat(64)).unwrap();
            let share = Arc::new(Share::new(
                "t".into(),
                source,
                "0".repeat(64),
                "tok".into(),
                1,
                u64::MAX,
                None,
                "s".into(),
                false,
                events,
                sealed.then_some(seal),
            ));
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            tokio::spawn(axum::serve(listener, router(share.clone())).into_future());
            let what = if sealed {
                "/tok/chunk/0"
            } else {
                "/tok/download"
            };

            // The first one starts, and reads only the beginning.
            let mut first = tokio::net::TcpStream::connect(addr).await.unwrap();
            first
                .write_all(
                    format!(
                        "GET {what} HTTP/1.1\r\nHost: x\r\ncf-connecting-ip: 198.51.100.1\r\n\r\n"
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
            first.read_exact(&mut [0u8; 1024]).await.unwrap();

            let other = "cf-connecting-ip: 198.51.100.2\r\n";
            assert_eq!(get_with(addr, what, other).await.0, 423, "{what}");
            // The first one's connection drops: it is still theirs to go on with, and they can.
            drop(first);
            tokio::time::sleep(Duration::from_millis(200)).await;
            assert_eq!(get_with(addr, what, other).await.0, 423, "{what}");
            let (status, ..) = get_with(addr, what, "cf-connecting-ip: 198.51.100.1\r\n").await;
            assert_eq!(status, 200, "{what}");
        }
    }

    /// A request that ends with nothing sent, here because the file changed, gives its claim back.
    #[tokio::test]
    async fn a_piece_that_cannot_be_sent_holds_no_download() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin");
        std::fs::write(&path, vec![1u8; 1000]).unwrap();
        let (events, _) = broadcast::channel(16);
        let source = Source::prepare(&path, dir.path(), &[]).unwrap();
        let seal = Sealed::new(Seal::new().unwrap(), &source, &"0".repeat(64)).unwrap();
        let share = Arc::new(Share::new(
            "t".into(),
            source,
            "0".repeat(64),
            "tok".into(),
            1,
            u64::MAX,
            None,
            "s".into(),
            false,
            events,
            Some(seal),
        ));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(axum::serve(listener, router(share.clone())).into_future());
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, vec![2u8; 1000]).unwrap();

        for who in ["198.51.100.1", "198.51.100.2"] {
            let header = format!("cf-connecting-ip: {who}\r\n");
            assert_eq!(
                get_with(addr, "/tok/chunk/0", &header).await.0,
                409,
                "{who}"
            );
        }
    }

    /// Two browsers behind one address are two people: the page gives each its own mark.
    #[tokio::test]
    async fn browsers_behind_one_address_are_told_apart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("big.bin");
        std::fs::write(&path, vec![7u8; 64 << 20]).unwrap();
        let (events, _) = broadcast::channel(64);
        let share = Arc::new(Share::new(
            "t".into(),
            Source::prepare(&path, dir.path(), &[]).unwrap(),
            "0".repeat(64),
            "tok".into(),
            1,
            u64::MAX,
            None,
            "s".into(),
            false,
            events,
            None,
        ));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(axum::serve(listener, router(share.clone())).into_future());

        let mut marks = Vec::new();
        for _ in 0..2 {
            let (_, head, _) = get_with(addr, "/tok", "").await;
            let mark = head
                .lines()
                .find_map(|l| l.strip_prefix("set-cookie: "))
                .and_then(|c| c.split(';').next())
                .expect("the page marks the browser")
                .to_owned();
            marks.push(format!("cookie: {mark}\r\n"));
        }
        let mut first = tokio::net::TcpStream::connect(addr).await.unwrap();
        first
            .write_all(
                format!("GET /tok/download HTTP/1.1\r\nHost: x\r\n{}\r\n", marks[0]).as_bytes(),
            )
            .await
            .unwrap();
        first.read_exact(&mut [0u8; 1024]).await.unwrap();
        assert_eq!(get_with(addr, "/tok/download", &marks[1]).await.0, 423);
    }

    /// A GET over a fresh connection: the status, the headers as text, and the body.
    async fn get(addr: std::net::SocketAddr, path: &str) -> (u16, String, Vec<u8>) {
        get_with(addr, path, "").await
    }

    /// The same, with header lines of its own, each ending in CRLF.
    async fn get_with(
        addr: std::net::SocketAddr,
        path: &str,
        headers: &str,
    ) -> (u16, String, Vec<u8>) {
        let mut conn = tokio::net::TcpStream::connect(addr).await.unwrap();
        conn.write_all(
            format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n{headers}\r\n")
                .as_bytes(),
        )
        .await
        .unwrap();
        let mut raw = Vec::new();
        conn.read_to_end(&mut raw).await.unwrap();
        let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&raw[..split]).to_string();
        let status = head[9..12].parse().unwrap();
        (status, head, raw[split + 4..].to_vec())
    }

    /// A link past its expiry answers "gone" on every route, even when the engine's timer has not fired,
    /// as after the machine slept.
    #[tokio::test]
    async fn an_expired_link_answers_gone_without_its_timer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin");
        std::fs::write(&path, vec![1u8; 3 * sealed::CHUNK as usize]).unwrap();
        let expired = crate::util::now_secs() - 1;
        let (events, _) = broadcast::channel(64);
        let plain = Arc::new(Share::new(
            "t".into(),
            Source::prepare(&path, dir.path(), &[]).unwrap(),
            "0".repeat(64),
            "tok".into(),
            1,
            expired,
            None,
            "s".into(),
            false,
            events.clone(),
            None,
        ));
        let source = Source::prepare(&path, dir.path(), &[]).unwrap();
        let sealed_share = Sealed::new(Seal::new().unwrap(), &source, &"ab".repeat(32)).unwrap();
        let sealed = Arc::new(Share::new(
            "u".into(),
            source,
            "ab".repeat(32),
            "tok".into(),
            1,
            expired,
            None,
            "s".into(),
            false,
            events,
            Some(sealed_share),
        ));
        for (share, path) in [(plain, "/tok/download"), (sealed, "/tok/chunk/0")] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            tokio::spawn(axum::serve(listener, router(share)).into_future());
            assert_eq!(get(addr, path).await.0, 410, "{path}");
        }
    }

    /// What the recipient's browser does with a sealed piece.
    fn open(key: &[u8], aad: &[u8], sealed: &[u8]) -> Vec<u8> {
        use aes_gcm::{
            Aes256Gcm, Nonce,
            aead::{Aead, KeyInit, Payload},
        };
        let (nonce, msg) = sealed.split_at(sealed::NONCE_LEN);
        let nonce = Nonce::try_from(nonce).expect("12-byte nonce");
        Aes256Gcm::new_from_slice(key)
            .unwrap()
            .decrypt(&nonce, Payload { msg, aad })
            .expect("opens with the link's key")
    }

    /// A sealed share sends nothing in the clear: not the file, its name nor its size. The recipient opens
    /// the description and every piece with the key from the link, and the download counts once the last
    /// piece is out.
    #[tokio::test]
    async fn a_sealed_share_sends_only_sealed_pieces() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Secret plans.pdf");
        let content: Vec<u8> = (0..2 * sealed::CHUNK as usize + 5)
            .map(|i| (i % 251) as u8)
            .collect();
        std::fs::write(&path, &content).unwrap();
        let source = Source::prepare(&path, dir.path(), &[]).unwrap();
        let seal = Seal::new().unwrap();
        let key = data_encoding::BASE64URL_NOPAD
            .decode(seal.key_text().as_bytes())
            .unwrap();
        let sealed_share = Sealed::new(seal, &source, &"ab".repeat(32)).unwrap();
        let (events, _) = broadcast::channel(64);
        let share = Arc::new(Share::new(
            "t".into(),
            source,
            "ab".repeat(32),
            "tok".into(),
            1,
            u64::MAX,
            None,
            "s".into(),
            false,
            events,
            Some(sealed_share),
        ));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(axum::serve(listener, router(share.clone())).into_future());

        let (status, head, page) = get(addr, "/tok").await;
        assert_eq!(status, 200);
        assert!(!String::from_utf8_lossy(&page).contains("Secret"));
        assert!(
            head.to_lowercase()
                .contains("content-security-policy: default-src 'none'")
        );
        assert_eq!(get(addr, "/tok/download").await.0, 404);
        assert_eq!(get(addr, "/tok/sealed-worker.js").await.0, 200);

        let (status, _, meta) = get(addr, "/tok/meta").await;
        assert_eq!(status, 200);
        assert!(!String::from_utf8_lossy(&meta).contains("Secret"));
        let meta: Meta = serde_json::from_slice(&open(&key, sealed::AAD_META, &meta)).unwrap();
        assert_eq!(
            (meta.name.as_str(), meta.size, meta.chunks),
            ("Secret plans.pdf", content.len() as u64, 3)
        );

        let mut got = Vec::new();
        for i in 0..meta.chunks {
            let (status, _, piece) = get(addr, &format!("/tok/chunk/{i}")).await;
            assert_eq!(status, 200);
            assert_eq!(
                piece.len(),
                sealed::NONCE_LEN
                    + sealed::TAG_LEN
                    + sealed::chunk_span(i, meta.size).unwrap().1 as usize
            );
            got.extend(open(
                &key,
                &sealed::chunk_aad(i, i + 1 == meta.chunks),
                &piece,
            ));
            assert_eq!(
                share.completed.load(Ordering::SeqCst),
                u32::from(i + 1 == meta.chunks)
            );
        }
        assert_eq!(got, content);
        // One download allowed, and it is done: the link is closed.
        assert_eq!(get(addr, "/tok/chunk/0").await.0, 410);
        assert_eq!(get(addr, "/tok/chunk/9").await.0, 410);
    }

    /// Serves `router` on a port of its own on loopback.
    async fn serve(router: Router) -> std::net::SocketAddr {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(axum::serve(listener, router).into_future());
        addr
    }

    /// A share of `content` behind `passphrase`, sealed or not, whose browser session is "sess".
    fn guarded(
        dir: &std::path::Path,
        content: &[u8],
        sealed: bool,
    ) -> (Arc<Share>, broadcast::Receiver<Event>) {
        let path = dir.join("Quarterly report.pdf");
        std::fs::write(&path, content).unwrap();
        let source = Source::prepare(&path, dir, &[]).unwrap();
        let seal =
            sealed.then(|| Sealed::new(Seal::new().unwrap(), &source, &"0".repeat(64)).unwrap());
        let (events, rx) = broadcast::channel(64);
        let share = Arc::new(Share::new(
            "t".into(),
            source,
            "0".repeat(64),
            "tok".into(),
            1,
            u64::MAX,
            Some("correct horse".into()),
            "sess".into(),
            false,
            events,
            seal,
        ));
        (share, rx)
    }

    /// A POST of a form over a fresh connection, as `get_with` does a GET.
    async fn post_form(
        addr: std::net::SocketAddr,
        path: &str,
        form: &str,
    ) -> (u16, String, Vec<u8>) {
        let mut conn = tokio::net::TcpStream::connect(addr).await.unwrap();
        conn.write_all(
            format!(
                "POST {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\
                 Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{form}",
                form.len()
            )
            .as_bytes(),
        )
        .await
        .unwrap();
        let mut raw = Vec::new();
        conn.read_to_end(&mut raw).await.unwrap();
        let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&raw[..split]).to_string();
        (
            head[9..12].parse().unwrap(),
            head,
            raw[split + 4..].to_vec(),
        )
    }

    /// The passphrase stands between the link and the file: without the session it sets, the download
    /// sends the browser back to the form, and a forged or stale session does too. The right passphrase
    /// gives a session cookie only this link's paths carry, and the file. Each wrong one is counted and
    /// reported; the fifth closes the link for good, the right passphrase included.
    #[tokio::test]
    async fn a_passphrase_guards_the_file_and_five_wrong_ones_close_the_link() {
        let dir = tempfile::tempdir().unwrap();
        let content = b"the numbers".repeat(100);
        let (share, mut events) = guarded(dir.path(), &content, false);
        // Downloads to spare: the one below must not end the share by its limit.
        share.max_downloads.store(10, Ordering::SeqCst);
        let addr = serve(router(share.clone())).await;

        let (status, _, page) = get(addr, "/tok").await;
        assert_eq!(status, 200);
        assert!(String::from_utf8_lossy(&page).contains("Type the passphrase"));
        for cookie in [
            "",
            "cookie: quicfiles_session=guess\r\n",
            "cookie: quicfiles_session=sesss\r\n",
        ] {
            let (status, head, body) = get_with(addr, "/tok/download", cookie).await;
            assert_eq!(status, 303, "{cookie:?}");
            assert!(head.contains("location: /tok"), "{head}");
            assert!(body.is_empty());
        }
        // Another link's token is not found, and the guess is not counted against this one.
        assert_eq!(
            post_form(addr, "/tik/unlock", "passphrase=nope").await.0,
            404
        );
        assert_eq!(share.wrong_passphrases.load(Ordering::SeqCst), 0);

        let (status, head, _) = post_form(addr, "/tok/unlock", "passphrase=correct+horse").await;
        assert_eq!(status, 303);
        let cookie = head
            .lines()
            .find_map(|l| l.strip_prefix("set-cookie: "))
            .expect("the right passphrase sets the session");
        assert_eq!(
            cookie,
            "quicfiles_session=sess; Path=/tok; HttpOnly; SameSite=Lax"
        );
        let session = "cookie: quicfiles_session=sess\r\n";
        let (status, _, body) = get_with(addr, "/tok/download", session).await;
        assert_eq!((status, body), (200, content.clone()));

        for n in 1..=4u32 {
            let (status, _, page) =
                post_form(addr, "/tok/unlock", "passphrase=Correct+horse").await;
            assert_eq!(status, 401);
            let left = 5 - n;
            let tries = if left == 1 { "try" } else { "tries" };
            assert!(String::from_utf8_lossy(&page).contains(&format!("{left} {tries} left")));
            let reported = loop {
                if let Event::WrongPassphrase { count, max, .. } = events.recv().await.unwrap() {
                    break (count, max);
                }
            };
            assert_eq!(reported, (n, 5));
        }
        assert_eq!(
            post_form(addr, "/tok/unlock", "passphrase=correct+hors")
                .await
                .0,
            410
        );
        assert_eq!(share.end_reason(), EndReason::Locked);
        assert_eq!(
            post_form(addr, "/tok/unlock", "passphrase=correct+horse")
                .await
                .0,
            410
        );
        assert_eq!(get_with(addr, "/tok/download", session).await.0, 410);
        assert_eq!(get(addr, "/tok").await.0, 410);
    }

    /// Guesses sent all at once are counted all the same: exactly five get an answer before the link closes,
    /// so firing many in parallel buys no extra tries.
    #[tokio::test]
    async fn guesses_sent_at_once_get_no_more_than_five_tries() {
        let dir = tempfile::tempdir().unwrap();
        let (share, _events) = guarded(dir.path(), b"x", false);
        let addr = serve(router(share.clone())).await;
        let guesses: Vec<_> = (0..40)
            .map(|i| {
                tokio::spawn(async move {
                    post_form(addr, "/tok/unlock", &format!("passphrase=guess{i}"))
                        .await
                        .0
                })
            })
            .collect();
        let mut statuses = Vec::new();
        for g in guesses {
            statuses.push(g.await.unwrap());
        }
        assert_eq!(
            statuses.iter().filter(|&&s| s == 401).count(),
            4,
            "{statuses:?}"
        );
        assert_eq!(
            statuses.iter().filter(|&&s| s == 410).count(),
            36,
            "{statuses:?}"
        );
        assert_eq!(share.wrong_passphrases.load(Ordering::SeqCst), 5);
        assert_eq!(
            post_form(addr, "/tok/unlock", "passphrase=correct+horse")
                .await
                .0,
            410
        );
    }

    /// Sealed and behind a passphrase, the page names nothing before the passphrase, and the description and
    /// the pieces answer only to the session.
    #[tokio::test]
    async fn a_sealed_share_behind_a_passphrase_gives_out_nothing_before_it() {
        let dir = tempfile::tempdir().unwrap();
        let (share, _events) = guarded(dir.path(), &[5u8; 1000], true);
        let addr = serve(router(share)).await;
        let (status, _, page) = get(addr, "/tok").await;
        let page = String::from_utf8_lossy(&page);
        assert_eq!(status, 200);
        assert!(
            page.contains("A shared file") && !page.contains("Quarterly"),
            "{page}"
        );
        for path in ["/tok/meta", "/tok/chunk/0"] {
            assert_eq!(get(addr, path).await.0, 401, "{path}");
            assert_eq!(
                get_with(addr, path, "cookie: quicfiles_session=nope\r\n")
                    .await
                    .0,
                401,
                "{path}"
            );
            assert_eq!(
                get_with(addr, path, "cookie: quicfiles_session=sess\r\n")
                    .await
                    .0,
                200,
                "{path}"
            );
        }
    }

    /// After sharing ends, the link itself answers with why, on any of its paths; a path that is not this
    /// link's is "not found", so the page tells nothing to someone guessing.
    #[tokio::test]
    async fn an_ended_link_says_why_and_nothing_to_a_guess() {
        let dir = tempfile::tempdir().unwrap();
        for (reason, says) in [
            (EndReason::LimitReached, "has been used"),
            (EndReason::Expired, "has expired"),
            (EndReason::Stopped, "was stopped"),
            (
                EndReason::Locked,
                "wrong passphrase was typed too many times",
            ),
            (EndReason::Failed, "no longer works"),
        ] {
            let (share, _events) = guarded(dir.path(), b"x", false);
            share.set_end_reason(reason);
            let addr = serve(ended_router(share)).await;
            for path in ["/tok", "/tok/download", "/tok/chunk/0"] {
                let (status, _, page) = get(addr, path).await;
                assert_eq!(status, 410, "{reason:?} {path}");
                assert!(
                    String::from_utf8_lossy(&page).contains(says),
                    "{reason:?} {path}"
                );
            }
            assert_eq!(
                post_form(addr, "/tok/unlock", "passphrase=correct+horse")
                    .await
                    .0,
                410
            );
            for path in ["/", "/tik", "/tik/download", "/tok0"] {
                assert_eq!(get(addr, path).await.0, 404, "{reason:?} {path}");
            }
        }
    }

    /// A HEAD request, as the open page's script sends to learn whether the link still works.
    async fn status_of(addr: std::net::SocketAddr, path: &str) -> u16 {
        let mut conn = tokio::net::TcpStream::connect(addr).await.unwrap();
        conn.write_all(
            format!("HEAD {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").as_bytes(),
        )
        .await
        .unwrap();
        let mut raw = Vec::new();
        conn.read_to_end(&mut raw).await.unwrap();
        assert!(raw.len() >= 12, "no status line: {raw:?}");
        String::from_utf8_lossy(&raw[9..12]).parse().unwrap()
    }

    /// A recipient whose page is open when the link closes (used up by this browser or another, or stopped)
    /// is told so in place: the page loads the script that watches, the link answers its check with 410, and
    /// the link's own pages say why, with the Download button disabled, before the share has even ended.
    #[tokio::test]
    async fn an_open_page_learns_why_the_link_closed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Quarterly report.pdf");
        std::fs::write(&path, vec![5u8; 100_000]).unwrap();
        for sealed in [false, true] {
            let (events, _) = broadcast::channel(64);
            let source = Source::prepare(&path, dir.path(), &[]).unwrap();
            let seal = Sealed::new(Seal::new().unwrap(), &source, &"0".repeat(64)).unwrap();
            let share = Arc::new(Share::new(
                "t".into(),
                source,
                "0".repeat(64),
                "tok".into(),
                1,
                u64::MAX,
                None,
                "s".into(),
                false,
                events,
                sealed.then_some(seal),
            ));
            let addr = serve(router(share.clone())).await;

            let (status, head, page) = get(addr, "/tok").await;
            assert_eq!(status, 200);
            assert!(
                head.to_lowercase().contains("content-security-policy"),
                "{sealed}"
            );
            let page = String::from_utf8_lossy(&page).to_string();
            assert!(
                page.contains(r#"<script src="/tok/link.js">"#),
                "{sealed}: {page}"
            );
            assert!(
                page.contains(r#"id="gone""#) && page.contains(r#"id="ended""#),
                "{sealed}"
            );
            let (status, head, _) = get(addr, "/tok/link.js").await;
            assert_eq!(status, 200, "{sealed}");
            assert!(head.contains("text/javascript"), "{sealed}");
            assert_eq!(status_of(addr, "/tok").await, 200, "{sealed}");

            // A plain link is used up by its one download; a sealed one here is stopped by the sender.
            let says = if sealed {
                share.stopped.store(true, Ordering::SeqCst);
                "This link was stopped"
            } else {
                let (status, _, body) = get(addr, "/tok/download").await;
                assert_eq!((status, body.len()), (200, 100_000));
                "This link has been used"
            };
            let mut closed = 0;
            for _ in 0..40 {
                closed = status_of(addr, "/tok").await;
                if closed == 410 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            assert_eq!(closed, 410, "{sealed}");
            for path in ["/tok", "/tok/download", "/tok/meta"] {
                let (status, _, page) = get(addr, path).await;
                if status == 404 {
                    continue; // a sealed link has no /download, a plain one no /meta
                }
                let page = String::from_utf8_lossy(&page).to_string();
                assert_eq!(status, 410, "{sealed} {path}");
                assert!(
                    page.contains(&format!(r#"<h1 id="reason">{says}</h1>"#)),
                    "{sealed} {path}: {page}"
                );
                assert!(page.contains(r#"<p id="why">"#), "{sealed} {path}");
                assert!(
                    page.contains("disabled>No longer available</button>"),
                    "{sealed} {path}"
                );
            }
        }
    }

    /// Downloads started and not yet ended or interrupted: what the apps show as "downloading now".
    fn under_way(seen: &mut broadcast::Receiver<Event>, count: &mut (u32, u32, u32)) -> i64 {
        while let Ok(event) = seen.try_recv() {
            match event {
                Event::DownloadStarted { .. } => count.0 += 1,
                Event::DownloadInterrupted { .. } => count.1 += 1,
                Event::DownloadCompleted { .. } => count.2 += 1,
                _ => {}
            }
        }
        i64::from(count.0) - i64::from(count.1) - i64::from(count.2)
    }

    /// Every download that starts ends once, interrupted or completed, so the apps' "downloading now" goes
    /// back to none: a part of the file fetched by a download tool, a sealed download left between pieces
    /// and taken up later, and one whose piece is cut off and fetched again.
    #[tokio::test]
    async fn every_download_that_starts_ends_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin");
        std::fs::write(&path, vec![3u8; 3 * sealed::CHUNK as usize]).unwrap();
        let settle = || tokio::time::sleep(Duration::from_millis(200));
        for sealed in [false, true] {
            let (events, mut seen) = broadcast::channel(256);
            let source = Source::prepare(&path, dir.path(), &[]).unwrap();
            let seal = Sealed::new(Seal::new().unwrap(), &source, &"0".repeat(64)).unwrap();
            let share = Arc::new(Share::new(
                "t".into(),
                source,
                "0".repeat(64),
                "tok".into(),
                10,
                u64::MAX,
                None,
                "s".into(),
                false,
                events,
                sealed.then_some(seal),
            ));
            let addr = serve(router(share.clone())).await;
            let mut count = (0, 0, 0);
            let a = "cf-connecting-ip: 198.51.100.1\r\n";
            if !sealed {
                let (status, ..) = get_with(addr, "/tok/download", "range: bytes=0-99\r\n").await;
                assert_eq!(status, 206);
                settle().await;
                assert_eq!(under_way(&mut seen, &mut count), 0, "after a part");
                let (status, ..) = get_with(addr, "/tok/download", "range: bytes=100-\r\n").await;
                assert_eq!(status, 206);
                settle().await;
                assert_eq!(under_way(&mut seen, &mut count), 0, "after the rest");
                assert_eq!(share.progress.furthest(), 0, "the next starts from zero");
                assert_eq!(count, (2, 1, 1));
                continue;
            }

            // The first piece, then the recipient closes the page.
            assert_eq!(get_with(addr, "/tok/chunk/0", a).await.0, 200);
            settle().await;
            assert_eq!(under_way(&mut seen, &mut count), 1, "while it may go on");
            share.end_idle_downloads(crate::util::now_secs() + NEW_DOWNLOAD_AFTER_SECS + 1);
            assert_eq!(under_way(&mut seen, &mut count), 0, "left between pieces");
            assert_eq!(share.progress.furthest(), 0, "the next starts from zero");

            // Back later: it goes on from the second piece. The second is cut off part way and fetched again.
            let mut cut = tokio::net::TcpStream::connect(addr).await.unwrap();
            cut.write_all(format!("GET /tok/chunk/1 HTTP/1.1\r\nHost: x\r\n{a}\r\n").as_bytes())
                .await
                .unwrap();
            cut.read_exact(&mut [0u8; 1024]).await.unwrap();
            drop(cut);
            settle().await;
            for i in 1..3 {
                assert_eq!(get_with(addr, &format!("/tok/chunk/{i}"), a).await.0, 200);
            }
            settle().await;
            assert_eq!(under_way(&mut seen, &mut count), 0, "after the last piece");
            assert_eq!(share.progress.furthest(), 0, "the next starts from zero");
            assert_eq!(count.2, 1, "{count:?}");
        }
    }

    #[test]
    fn ranges() {
        assert_eq!(parse_range("bytes=0-99", 1000), Some(Ok((0, 100))));
        assert_eq!(parse_range("bytes=500-", 1000), Some(Ok((500, 1000))));
        assert_eq!(parse_range("bytes=-100", 1000), Some(Ok((900, 1000))));
        assert_eq!(parse_range("bytes=900-5000", 1000), Some(Ok((900, 1000))));
        assert_eq!(parse_range("bytes=1000-", 1000), Some(Err(())));
        assert_eq!(parse_range("bytes=-0", 1000), Some(Err(())));
        assert_eq!(parse_range("bytes=0-1,5-6", 1000), None);
        assert_eq!(parse_range("items=0-1", 1000), None);
    }
}
