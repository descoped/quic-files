//! `quicfilesd`: runs shares in the background and serves the control API the `quicfiles` command and
//! the Mac app use.
//!
//! The API listens on 127.0.0.1 at a random port. Every request must carry the access key from
//! `control.json`, a file only this user can read, and requests from web pages (with an `Origin` header) are
//! refused, so neither other users nor websites can drive it.
//!
//! - `GET    /v1/health`       version and pid
//! - `GET    /v1/shares`       the shares running now
//! - `POST   /v1/shares`       start a share (`CreateShare`); answers once the link works, or is `pending`
//! - `GET    /v1/shares/{id}`  one share
//! - `DELETE /v1/shares/{id}`  stop a share at once
//! - `GET    /v1/transfers`               the direct transfers under way
//! - `POST   /v1/transfers/send`          send straight to another QuicFiles (`SendDirect`); answers with the transfer key
//! - `POST   /v1/transfers/receive`       receive with a transfer key (`ReceiveDirect`)
//! - `GET    /v1/transfers/{id}`          one transfer
//! - `POST   /v1/transfers/{id}/answer`   the owner's answer: the code matches, or take the files (`Answer`)
//! - `DELETE /v1/transfers/{id}`          cancel a transfer
//! - `GET    /v1/me`                      this machine as contacts know it (`MeInfo`); `PUT` changes it
//! - `GET    /v1/contacts`                the contacts
//! - `PATCH  /v1/contacts/{id}`           rename a contact (`RenameContact`)
//! - `DELETE /v1/contacts/{id}`           remove a contact
//! - `GET    /v1/pairings`                pairings under way
//! - `POST   /v1/pairings/invite`         make an invite (`PairingInfo` with the invite)
//! - `POST   /v1/pairings/join`           join with an invite (`JoinPairing`)
//! - `POST   /v1/pairings/{id}/answer`    the owner's answer: the code matches (`Answer`)
//! - `DELETE /v1/pairings/{id}`           cancel a pairing
//! - `GET    /v1/events`       Server-Sent Events, one JSON `Event` each
//! - `POST   /v1/shutdown`     stop every share and exit

use std::{
    collections::HashMap,
    convert::Infallible,
    fs::File,
    future::IntoFuture,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, Request, State},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{
        IntoResponse, Response,
        sse::{Event as SseEvent, KeepAlive, Sse},
    },
    routing::{get, post},
};
use quicfiles_core::{
    api::{
        Answer, ApiError, ChangeShare, ContactInfo, CreateShare, Event, Health, JoinPairing,
        MeInfo, PairingInfo, ReceiveDirect, RenameContact, SendDirect, ShareInfo, TransferInfo,
        TransferState,
    },
    control::{self, ControlInfo},
    engine::{self, RunningShare},
    util::{human_size, random_hex, secret_matches},
};
use tokio::{
    net::TcpListener,
    sync::{Notify, broadcast},
};
use tokio_stream::{Stream, StreamExt, wrappers::BroadcastStream};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

mod direct;

use direct::Direct;

struct App {
    token: String,
    direct: Arc<Direct>,
    shares: Mutex<HashMap<String, Arc<RunningShare>>>,
    events: broadcast::Sender<Event>,
    /// The tasks that wait for each share to end.
    tasks: TaskTracker,
    /// Signalled by `POST /v1/shutdown`.
    shutdown: Notify,
    /// Parent of every share's own token: cancelled when the daemon stops.
    stop_all: CancellationToken,
}

impl App {
    fn shares(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<RunningShare>>> {
        self.shares.lock().expect("shares lock")
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let home = control::ensure_home()?;

    // One daemon at a time: the lock is held for as long as this process lives.
    let lock: File = tokio::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(home.join("daemon.lock"))
        .await?
        .into_std()
        .await;
    if lock.try_lock().is_err() {
        bail!("quicfilesd is already running");
    }

    // Zips left by a daemon that did not stop cleanly are of no use to anyone: remove them.
    let zips = control::zips_dir()?;
    let _ = tokio::fs::remove_dir_all(&zips).await;
    tokio::fs::create_dir_all(&zips).await?;

    let (events, _) = broadcast::channel(1024);
    let stop_all = CancellationToken::new();
    let tasks = TaskTracker::new();
    // A test daemon (with a home of its own) keeps its key in a file, never in the owner's keystore.
    let keystore = std::env::var_os("QUICFILES_HOME").is_none();
    let direct = Direct::new(
        home.clone(),
        keystore,
        events.clone(),
        stop_all.clone(),
        tasks.clone(),
    )?;
    let app = Arc::new(App {
        token: random_hex(32)?,
        direct,
        shares: Mutex::default(),
        events,
        tasks,
        shutdown: Notify::new(),
        stop_all,
    });

    let port: u16 = match std::env::var("QUICFILES_PORT") {
        Ok(p) => p.parse().context("QUICFILES_PORT is not a port number")?,
        Err(_) => 0,
    };
    let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], port))).await?;
    let port = listener.local_addr()?.port();
    let pid = std::process::id();
    control::write(&ControlInfo {
        port,
        token: app.token.clone(),
        pid,
    })?;
    log(format!(
        "quicfilesd {} listening on 127.0.0.1:{port} (pid {pid})",
        env!("CARGO_PKG_VERSION")
    ));
    tokio::spawn(log_events(app.events.subscribe()));
    app.direct.start();

    // Event streams stay open, so the server is dropped rather than drained when asked to stop.
    tokio::select! {
        result = axum::serve(listener, router(&app)).into_future() => result?,
        _ = stop_signal() => {}
        _ = app.shutdown.notified() => {}
    }

    log("stopping all shares");
    for share in app.shares().values() {
        share.stop();
    }
    // Shares that ended on their own may still hold a lingering tunnel; stop those too.
    app.stop_all.cancel();
    app.tasks.close();
    let _ = tokio::time::timeout(Duration::from_secs(5), app.tasks.wait()).await;
    control::remove_if_owned(pid);
    log("stopped");
    drop(lock);
    Ok(())
}

/// The largest request body, in bytes. The apps name every file they send of a folder, and axum's own limit, 2 MB,
/// refused a folder of some 25,000 files. The guard runs first: without the access key no body is read.
const MAX_BODY: usize = 64 << 20;

/// Every path of the control API, each behind the guard.
fn router(app: &Arc<App>) -> Router {
    Router::new()
        .route("/v1/health", get(health))
        .route("/v1/shares", get(list).post(create))
        .route("/v1/shares/{id}", get(get_one).patch(change).delete(stop))
        .route("/v1/transfers", get(list_transfers))
        .route("/v1/transfers/send", post(send_direct))
        .route("/v1/transfers/receive", post(receive_direct))
        .route(
            "/v1/transfers/{id}",
            get(get_transfer).delete(cancel_transfer),
        )
        .route("/v1/transfers/{id}/answer", post(answer_transfer))
        .route("/v1/me", get(get_me).put(put_me))
        .route("/v1/contacts", get(list_contacts))
        .route(
            "/v1/contacts/{id}",
            axum::routing::patch(rename_contact).delete(remove_contact),
        )
        .route("/v1/pairings", get(list_pairings))
        .route("/v1/pairings/invite", post(invite))
        .route("/v1/pairings/join", post(join))
        .route("/v1/pairings/{id}", axum::routing::delete(cancel_pairing))
        .route("/v1/pairings/{id}/answer", post(answer_pairing))
        .route("/v1/events", get(event_stream))
        .route("/v1/shutdown", post(shutdown))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .with_state(app.clone())
}

/// Lets through only requests that carry the access key and do not come from a web page.
async fn guard(State(app): State<Arc<App>>, req: Request, next: Next) -> Response {
    if req.headers().contains_key(header::ORIGIN) {
        return error(
            StatusCode::FORBIDDEN,
            "requests from web pages are not allowed",
        );
    }
    let key_ok = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|key| secret_matches(key, &app.token));
    if !key_ok {
        return error(StatusCode::UNAUTHORIZED, "missing or wrong access key");
    }
    next.run(req).await
}

async fn shutdown(State(app): State<Arc<App>>) -> StatusCode {
    app.shutdown.notify_one();
    StatusCode::ACCEPTED
}

async fn health() -> Json<Health> {
    Json(Health {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        pid: std::process::id(),
    })
}

async fn list(State(app): State<Arc<App>>) -> Json<Vec<ShareInfo>> {
    let mut shares: Vec<ShareInfo> = app.shares().values().map(|s| s.info()).collect();
    shares.sort_by_key(|s| s.created_at);
    Json(shares)
}

async fn get_one(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    match app.shares().get(&id) {
        Some(share) => Json(share.info()).into_response(),
        None => error(StatusCode::NOT_FOUND, "no such share"),
    }
}

async fn create(State(app): State<Arc<App>>, Json(req): Json<CreateShare>) -> Response {
    let id = loop {
        let Ok(id) = random_hex(4) else {
            return error(StatusCode::INTERNAL_SERVER_ERROR, "no system randomness");
        };
        if !app.shares().contains_key(&id) {
            break id;
        }
    };
    let scratch = match control::zips_dir() {
        Ok(dir) => dir,
        Err(e) => return error(StatusCode::INTERNAL_SERVER_ERROR, &format!("{e:#}")),
    };
    match engine::start(
        req,
        id.clone(),
        scratch,
        app.events.clone(),
        &app.stop_all,
        &app.tasks,
    )
    .await
    {
        Ok((running, task)) => {
            app.shares().insert(id.clone(), running.clone());
            let app2 = app.clone();
            app.tasks.spawn(async move {
                let _ = task.await;
                app2.shares().remove(&id);
            });
            (StatusCode::CREATED, Json(running.info())).into_response()
        }
        Err(e) => error(StatusCode::BAD_REQUEST, &format!("{e:#}")),
    }
}

async fn change(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Json(req): Json<ChangeShare>,
) -> Response {
    let Some(share) = app.shares().get(&id).cloned() else {
        return error(StatusCode::NOT_FOUND, "no such share");
    };
    match share.change(&req) {
        Ok(info) => Json(info).into_response(),
        // 409 when the share has ended; 400 for a change it cannot take (nothing, or past the limits).
        Err(e) if share.has_ended() => error(StatusCode::CONFLICT, &format!("{e:#}")),
        Err(e) => error(StatusCode::BAD_REQUEST, &format!("{e:#}")),
    }
}

async fn stop(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    match app.shares().get(&id) {
        Some(share) => {
            share.stop();
            StatusCode::NO_CONTENT.into_response()
        }
        None => error(StatusCode::NOT_FOUND, "no such share"),
    }
}

async fn list_transfers(State(app): State<Arc<App>>) -> Json<Vec<TransferInfo>> {
    Json(app.direct.transfers())
}

async fn get_transfer(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    match app.direct.transfer(&id) {
        Some(t) => Json(t).into_response(),
        None => error(StatusCode::NOT_FOUND, "no such transfer"),
    }
}

/// Answers once the files are listed and checksummed and the node listens, with the transfer key.
async fn send_direct(State(app): State<Arc<App>>, Json(req): Json<SendDirect>) -> Response {
    created(app.direct.send(req).await)
}

async fn receive_direct(State(app): State<Arc<App>>, Json(req): Json<ReceiveDirect>) -> Response {
    created(app.direct.receive(req).await)
}

async fn answer_transfer(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Json(req): Json<Answer>,
) -> Response {
    if app.direct.transfer(&id).is_none() {
        return error(StatusCode::NOT_FOUND, "no such transfer");
    }
    done(
        app.direct.answer_transfer(&id, req.accept),
        StatusCode::CONFLICT,
    )
}

async fn cancel_transfer(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    done(app.direct.cancel_transfer(&id), StatusCode::NOT_FOUND)
}

async fn get_me(State(app): State<Arc<App>>) -> Json<MeInfo> {
    Json(app.direct.me_info())
}

async fn put_me(State(app): State<Arc<App>>, Json(req): Json<MeInfo>) -> Response {
    match app.direct.set_me(req).await {
        Ok(me) => Json(me).into_response(),
        Err(e) => error(StatusCode::BAD_REQUEST, &format!("{e:#}")),
    }
}

async fn list_contacts(State(app): State<Arc<App>>) -> Json<Vec<ContactInfo>> {
    Json(app.direct.contacts())
}

async fn rename_contact(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Json(req): Json<RenameContact>,
) -> Response {
    if !app.direct.contacts().iter().any(|c| c.id == id) {
        return error(StatusCode::NOT_FOUND, "no such contact");
    }
    match app.direct.rename_contact(&id, &req.name) {
        Ok(c) => Json(c).into_response(),
        Err(e) => error(StatusCode::BAD_REQUEST, &format!("{e:#}")),
    }
}

async fn remove_contact(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    done(app.direct.remove_contact(&id).await, StatusCode::NOT_FOUND)
}

async fn list_pairings(State(app): State<Arc<App>>) -> Json<Vec<PairingInfo>> {
    Json(app.direct.pairings())
}

async fn invite(State(app): State<Arc<App>>) -> Response {
    created(app.direct.invite().await)
}

async fn join(State(app): State<Arc<App>>, Json(req): Json<JoinPairing>) -> Response {
    created(app.direct.join(req).await)
}

async fn answer_pairing(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Json(req): Json<Answer>,
) -> Response {
    if !app.direct.pairings().iter().any(|p| p.id == id) {
        return error(StatusCode::NOT_FOUND, "no such pairing");
    }
    done(
        app.direct.answer_pairing(&id, req.accept),
        StatusCode::CONFLICT,
    )
}

async fn cancel_pairing(State(app): State<Arc<App>>, Path(id): Path<String>) -> Response {
    done(app.direct.cancel_pairing(&id), StatusCode::NOT_FOUND)
}

/// `201` with what was made, or `400` with why not.
fn created<T: quicfiles_core::api::Serializable>(result: anyhow::Result<T>) -> Response {
    match result {
        Ok(value) => (StatusCode::CREATED, Json(value)).into_response(),
        Err(e) => error(StatusCode::BAD_REQUEST, &format!("{e:#}")),
    }
}

/// `204`, or `failure` with why not.
fn done(result: anyhow::Result<()>, failure: StatusCode) -> Response {
    match result {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => error(failure, &format!("{e:#}")),
    }
}

async fn event_stream(
    State(app): State<Arc<App>>,
) -> Sse<impl Stream<Item = Result<SseEvent, Infallible>>> {
    // A client too slow to keep up misses events (progress, mostly) rather than holding others back.
    let stream = BroadcastStream::new(app.events.subscribe())
        .filter_map(|e| e.ok())
        .filter_map(|e| SseEvent::default().json_data(e).ok())
        .map(Ok);
    Sse::new(stream).keep_alive(KeepAlive::default())
}

fn error(status: StatusCode, msg: &str) -> Response {
    (
        status,
        Json(ApiError {
            error: msg.to_owned(),
        }),
    )
        .into_response()
}

/// Writes what happens to the log, leaving out progress.
async fn log_events(mut rx: broadcast::Receiver<Event>) {
    loop {
        let event = match rx.recv().await {
            Ok(e) => e,
            Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(broadcast::error::RecvError::Closed) => return,
        };
        let line = match &event {
            Event::ShareStarted { share } => format!(
                "{} started: {} ({}), {} download(s), access: {}",
                share.id,
                share.name,
                human_size(share.len),
                share.max_downloads,
                share_access_summary(share.allow.len(), share.passphrase)
            ),
            Event::DownloadStarted {
                id,
                from,
                resumed_at_percent: None,
            } => format!("{id} download started from {from}"),
            Event::DownloadStarted {
                id,
                from,
                resumed_at_percent: Some(p),
            } => format!("{id} download resumed at {p}% from {from}"),
            Event::DownloadCompleted {
                id,
                completed,
                max_downloads,
            } => format!("{id} download complete ({completed} of {max_downloads})"),
            Event::DownloadInterrupted { id, percent } => {
                format!("{id} download interrupted at {percent}%")
            }
            Event::WrongPassphrase { id, count, max } => {
                format!("{id} wrong passphrase ({count} of {max})")
            }
            Event::ShareEnded { id, reason } => format!("{id} ended because {}", reason.describe()),
            Event::LinkReady { id } => format!("{id} opens now: Cloudflare has published its name"),
            Event::ShareChanged { share } => format!(
                "{} now allows {} download(s), until {}",
                share.id,
                share.max_downloads,
                utc(share.expires_at)
            ),
            // The log says what happened, never the code or the transfer key.
            Event::TransferUpdated { transfer: t } => format!(
                "{} {} {}: {}{}",
                t.id,
                match t.direction {
                    quicfiles_core::api::Direction::Send => "send",
                    quicfiles_core::api::Direction::Receive => "receive",
                },
                if t.name.is_empty() {
                    "(not offered yet)"
                } else {
                    &t.name
                },
                match t.state {
                    TransferState::Waiting => "waiting",
                    TransferState::ConfirmCode => "the owner checks the code",
                    TransferState::ShowCode => "the sender checks the code",
                    TransferState::Offered => "offered; the owner decides",
                    TransferState::Transferring => "transferring",
                    TransferState::Done => "done, every file checked",
                    TransferState::Failed => "failed",
                    TransferState::Cancelled => "cancelled",
                },
                t.message
                    .as_deref()
                    .map(|m| format!(" ({m})"))
                    .unwrap_or_default()
            ),
            Event::PairingUpdated { pairing: p } => format!(
                "{} pairing ({:?}): {:?}{}",
                p.id,
                p.role,
                p.state,
                p.message
                    .as_deref()
                    .map(|m| format!(" ({m})"))
                    .unwrap_or_default()
            ),
            Event::ContactsChanged { contacts } => format!("{} contact(s)", contacts.len()),
            Event::Progress { .. } | Event::TransferProgress { .. } => continue,
        };
        log(line);
    }
}

/// Describes how a share is restricted for the log, without logging recipient email addresses or secrets.
fn share_access_summary(allowed_count: usize, protected: bool) -> String {
    let mut summary = match allowed_count {
        0 => "link".to_owned(),
        1 => "1 allowed email".to_owned(),
        n => format!("{n} allowed emails"),
    };
    if protected {
        summary.push_str(" + passphrase");
    }
    summary
}

/// A time in the log, such as 2026-12-19T20:27:10Z, from the seconds since 1970.
fn utc(secs: u64) -> String {
    i64::try_from(secs)
        .ok()
        .and_then(|s| time::OffsetDateTime::from_unix_timestamp(s).ok())
        .and_then(|t| {
            t.format(&time::format_description::well_known::Rfc3339)
                .ok()
        })
        .unwrap_or_else(|| format!("{secs} s after 1970"))
}

fn log(msg: impl std::fmt::Display) {
    eprintln!("{} {msg}", utc(quicfiles_core::util::now_secs()));
}

#[cfg(windows)]
async fn stop_signal() {
    use tokio::signal::windows::{ctrl_break, ctrl_c, ctrl_close, ctrl_shutdown};
    let (Ok(mut c), Ok(mut brk), Ok(mut close), Ok(mut shutdown)) =
        (ctrl_c(), ctrl_break(), ctrl_close(), ctrl_shutdown())
    else {
        return std::future::pending().await;
    };
    tokio::select! {
        _ = c.recv() => {}
        _ = brk.recv() => {}
        _ = close.recv() => {}
        _ = shutdown.recv() => {}
    }
}

#[cfg(unix)]
async fn stop_signal() {
    use tokio::signal::unix::{SignalKind, signal};
    let (Ok(mut term), Ok(mut int), Ok(mut hup)) = (
        signal(SignalKind::terminate()),
        signal(SignalKind::interrupt()),
        signal(SignalKind::hangup()),
    ) else {
        return std::future::pending().await;
    };
    tokio::select! {
        _ = term.recv() => {}
        _ = int.recv() => {}
        _ = hup.recv() => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// The status the control API answers `request` with, given the lines of its header beside the usual ones.
    async fn status(port: u16, request: &str, headers: &[&str]) -> u16 {
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        let mut head = format!("{request} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n");
        for line in headers {
            head.push_str(&format!("{line}\r\n"));
        }
        head.push_str("\r\n");
        stream.write_all(head.as_bytes()).await.unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        answer.split(' ').nth(1).unwrap().parse().unwrap()
    }

    /// The control API over a service of its own in `home`, with the access key 5ec3e7, and its port.
    async fn serve(home: &std::path::Path) -> (Arc<App>, u16) {
        let (events, _) = broadcast::channel(16);
        let (stop_all, tasks) = (CancellationToken::new(), TaskTracker::new());
        let direct = Direct::new(
            home.to_owned(),
            false,
            events.clone(),
            stop_all.clone(),
            tasks.clone(),
        )
        .unwrap();
        let app = Arc::new(App {
            token: "5ec3e7".into(),
            direct,
            shares: Mutex::default(),
            events,
            tasks,
            shutdown: Notify::new(),
            stop_all,
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(axum::serve(listener, router(&app)).into_future());
        (app, port)
    }

    /// Neither a web page nor another user of this machine can drive the service: a request with an `Origin`
    /// is refused even with the right access key, and one without the key, or with another, always.
    #[tokio::test]
    async fn only_requests_with_the_key_and_not_from_a_web_page_get_in() {
        let home = tempfile::tempdir().unwrap();
        let (app, port) = serve(home.path()).await;

        let key = "Authorization: Bearer 5ec3e7";
        for request in ["GET /v1/health", "GET /v1/shares", "POST /v1/shutdown"] {
            for origin in ["Origin: https://example.com", "Origin: null"] {
                assert_eq!(
                    status(port, request, &[key, origin]).await,
                    403,
                    "{request}"
                );
            }
            for wrong in [
                &[][..],
                &["Authorization: Bearer 5ec3e8"],
                &["Authorization: Bearer "],
                &["Authorization: 5ec3e7"],
            ] {
                assert_eq!(
                    status(port, request, wrong).await,
                    401,
                    "{request} {wrong:?}"
                );
            }
        }
        let asked = tokio::time::timeout(Duration::from_millis(50), app.shutdown.notified()).await;
        assert!(asked.is_err(), "a refused request stopped the service");
        assert_eq!(status(port, "GET /v1/health", &[key]).await, 200);
    }

    /// The apps name every file they send of a folder, so the request for a folder of 100,000 files is large. It
    /// is read whole: what is refused here is its path, which is no text, and that shows only once it is read.
    #[tokio::test]
    async fn a_request_that_names_very_many_files_is_read() {
        let home = tempfile::tempdir().unwrap();
        let (_app, port) = serve(home.path()).await;
        let include: Vec<String> = (0..100_000)
            .map(|n| format!("2026/december/a folder in the folder/photo {n:06}.jpeg"))
            .collect();
        let body = serde_json::json!({ "path": 0, "include": include }).to_string();
        assert!(body.len() > 5 << 20);

        for route in ["/v1/shares", "/v1/transfers/send"] {
            let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .unwrap();
            let head = format!(
                "POST {route} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\
                 Authorization: Bearer 5ec3e7\r\nContent-Type: application/json\r\n\
                 Content-Length: {}\r\n\r\n",
                body.len()
            );
            stream.write_all(head.as_bytes()).await.unwrap();
            // Refused half way, the connection closes while this is still writing: the answer says why.
            let _ = stream.write_all(body.as_bytes()).await;
            let mut answer = String::new();
            let _ = stream.read_to_string(&mut answer).await;
            assert_eq!(answer.split(' ').nth(1), Some("422"), "{route}");
        }
    }

    #[test]
    fn times_in_the_log_are_utc_to_the_second() {
        assert_eq!(utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc(1_797_712_030), "2026-12-19T20:27:10Z");
        // Past what can be written as a date: said, never a panic.
        assert_eq!(utc(u64::MAX), format!("{} s after 1970", u64::MAX));
    }

    #[test]
    fn share_access_log_omits_emails_and_secrets() {
        assert_eq!(share_access_summary(0, false), "link");
        assert_eq!(share_access_summary(0, true), "link + passphrase");
        assert_eq!(share_access_summary(1, false), "1 allowed email");
        assert_eq!(
            share_access_summary(2, true),
            "2 allowed emails + passphrase"
        );
    }
}
