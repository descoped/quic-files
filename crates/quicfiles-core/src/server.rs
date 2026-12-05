//! The web side of one share: the page the link opens, the passphrase check and the download itself.
//!
//! A download counts when its last byte has been sent, not when it starts, so a download that drops can be
//! resumed (an HTTP Range request) or tried again without using up the limit.

use std::{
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
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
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
    progress::Progress,
    source::Source,
    util::{content_disposition, html_escape, human_size, secret_matches},
};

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
    pub passphrase: Option<String>,
    pub wrong_passphrases: AtomicU32,
    /// The cookie value a browser gets once it has typed the right passphrase.
    pub session: String,
    /// Mark the cookie Secure; off only for plain-http local testing.
    pub https: bool,
    pub progress: Progress,
    pub events: broadcast::Sender<Event>,
    /// Signalled when sharing should end on its own: download limit reached, or too many wrong passphrases.
    pub done: Notify,
    /// Set when sharing is stopped by hand: downloads under way are cut off.
    pub stopped: AtomicBool,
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
            passphrase,
            wrong_passphrases: AtomicU32::new(0),
            session,
            https,
            progress,
            events,
            done: Notify::new(),
            stopped: AtomicBool::new(false),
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

    pub fn end_reason(&self) -> EndReason {
        self.end_reason
            .lock()
            .expect("end reason lock")
            .unwrap_or(EndReason::Failed)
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

    fn closed(&self) -> bool {
        self.used_up() || self.locked() || self.stopped.load(Ordering::SeqCst)
    }

    fn unlocked(&self, headers: &HeaderMap) -> bool {
        if self.passphrase.is_none() {
            return true;
        }
        headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .any(|(k, v)| k == COOKIE && secret_matches(v, &self.session))
    }
}

pub fn router(share: Arc<Share>) -> Router {
    Router::new()
        .route("/{token}", get(landing))
        .route("/{token}/unlock", post(unlock))
        .route("/{token}/download", get(download))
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

/// The page of a link that has stopped working, saying why.
pub fn ended_page(reason: EndReason) -> Response {
    let (title, text) = match reason {
        EndReason::LimitReached => (
            "This link has been used",
            "The file has been downloaded as many times as the sender allowed.",
        ),
        EndReason::Expired => (
            "This link has expired",
            "The time the sender set has run out.",
        ),
        EndReason::Stopped => (
            "This link was stopped",
            "The sender stopped sharing the file.",
        ),
        EndReason::Locked => (
            "This link was closed",
            "The wrong passphrase was typed too many times.",
        ),
        EndReason::Failed => (
            "This link no longer works",
            "Something went wrong at the sender's end.",
        ),
    };
    page(
        StatusCode::GONE,
        title,
        &format!(
            "<h1>{title}</h1><p>{text} Ask the sender for a new link if you still need it.</p>"
        ),
    )
}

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
        return gone();
    }
    if !share.unlocked(&headers) {
        return passphrase_page(&share, &token, None, StatusCode::OK);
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
    page(
        StatusCode::OK,
        &share.source.name,
        &format!(
            r#"<h1>{name}</h1><p>{what}</p><p><a class="btn" href="/{token}/download">Download</a></p>
<p class="sum">SHA-256 to check the file arrived intact:<br><code>{sha}</code></p>"#,
            sha = share.sha256
        ),
    )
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
    if share.closed() {
        return gone();
    }
    if secret_matches(&form.passphrase, expected) {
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
    share.emit(Event::WrongPassphrase {
        id: share.id.clone(),
        count: wrong,
        max: MAX_WRONG_PASSPHRASES,
    });
    if wrong >= MAX_WRONG_PASSPHRASES {
        share.finish_with(EndReason::Locked);
        return gone();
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
) -> Response {
    if !secret_matches(&token, &share.token) {
        return StatusCode::NOT_FOUND.into_response();
    }
    if !share.unlocked(&headers) {
        return Redirect::to(&format!("/{token}")).into_response();
    }
    if share.closed() {
        return gone();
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

    let from = headers
        .get("cf-connecting-ip")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("this Mac")
        .to_owned();
    share.emit(Event::DownloadStarted {
        id: share.id.clone(),
        from,
        resumed_at_percent: (start > 0).then(|| share.progress.percent(start)),
    });

    share.progress.begin();
    let stream = Tracked {
        inner: ReaderStream::with_capacity(file.take(end - start), 64 * 1024),
        share: share.clone(),
        offset: start,
        end,
        finished: false,
    };
    (status, res_headers, Body::from_stream(stream)).into_response()
}

/// Streams part of the file and keeps count: progress as bytes go out, and a completed download when the
/// last byte of the file has been sent.
struct Tracked {
    inner: ReaderStream<tokio::io::Take<tokio::fs::File>>,
    share: Arc<Share>,
    offset: u64,
    end: u64,
    finished: bool,
}

impl Stream for Tracked {
    type Item = std::io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.share.stopped.load(Ordering::SeqCst) {
            return Poll::Ready(Some(Err(std::io::Error::other("sharing was stopped"))));
        }
        let polled = Pin::new(&mut self.inner).poll_next(cx);
        match &polled {
            Poll::Ready(Some(Ok(chunk))) => {
                self.offset += chunk.len() as u64;
                self.share.progress.sent(self.offset, chunk.len() as u64);
                // The server may stop polling once Content-Length bytes are out, so finish on the last byte.
                if self.offset == self.end {
                    self.finish();
                }
            }
            Poll::Ready(None) => self.finish(),
            _ => {}
        }
        polled
    }
}

impl Tracked {
    fn finish(&mut self) {
        if !self.finished {
            self.finished = true;
            if self.offset == self.end && self.end == self.share.source.len {
                completed(&self.share);
            }
        }
    }
}

impl Drop for Tracked {
    fn drop(&mut self) {
        self.share.progress.end();
        if !self.finished {
            self.share.emit(Event::DownloadInterrupted {
                id: self.share.id.clone(),
                percent: self.share.progress.percent(self.offset),
            });
        }
    }
}

fn completed(share: &Share) {
    let n = share.completed.fetch_add(1, Ordering::SeqCst) + 1;
    let max = share.max_downloads.load(Ordering::SeqCst);
    share.emit(Event::DownloadCompleted {
        id: share.id.clone(),
        completed: n,
        max_downloads: max,
    });
    if n >= max {
        share.finish_with(EndReason::LimitReached);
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
    page(
        status,
        &share.source.name,
        &format!(
            r#"<h1>{name}</h1><p>Type the passphrase you were given.</p>{error}
<form method="post" action="/{token}/unlock"><label for="p">Passphrase</label>
<input id="p" name="passphrase" type="password" autocomplete="off" autofocus required>
<button class="btn" type="submit">Open</button></form>"#,
            name = html_escape(&share.source.name)
        ),
    )
}

fn changed() -> Response {
    page(
        StatusCode::CONFLICT,
        "File changed",
        "<h1>This file changed at the sender's end</h1><p>So it is not sent. Ask the sender to share it again.</p>",
    )
}

fn gone() -> Response {
    page(
        StatusCode::GONE,
        "Link closed",
        "<h1>This link no longer works</h1><p>Ask the sender for a new one.</p>",
    )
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
.sum{{font-size:.85rem;margin-top:2rem}}code{{overflow-wrap:anywhere}}.err{{color:#b00020;font-weight:600}}</style>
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
    use tokio::io::AsyncWriteExt;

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
