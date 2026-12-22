//! Talks to `quicfilesd`, the service that does the sharing, starting it first if it is not running. The
//! command line and the Windows and Linux app both use it; the Mac app has its own, in Swift.

use std::{
    fs::File,
    path::PathBuf,
    process::{Command, Stdio},
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail};
use quicfiles_core::{
    api::{
        Answer, ApiError, ChangeShare, ContactInfo, CreateShare, Event, Health, JoinPairing,
        MeInfo, PairingInfo, ReceiveDirect, RenameContact, SendDirect, ShareInfo, TransferInfo,
    },
    control::{self, ControlInfo},
};
use reqwest::{Method, RequestBuilder, Response, header};
use serde::{Serialize, de::DeserializeOwned};

/// Why a network link could not be made: the service running predates them.
const OLDER_SERVICE: &str = "the sharing service running is older and cannot make a network link; quit it \
     (quicfiles quit, once nothing is shared) and try again";

/// Why the service did not understand a request: it is of another version than this client.
const OTHER_VERSION: &str = "the sharing service running is of another version and did not understand \
     this; quit it (quicfiles quit, once nothing is shared) and try again";

/// Why an answer or an event of the service could not be read.
const UNREADABLE: &str = "the sharing service sent something this version cannot read";

/// How long a request waits for the service's answer, as the Mac app waits: it answers health at once, and
/// most requests in a moment. A port that takes the connection and never answers (an old `control.json` whose
/// port another program has now) is given up on rather than waited for forever.
const HEALTH: Duration = Duration::from_secs(2);
const SHUTDOWN: Duration = Duration::from_secs(3);
const CALL: Duration = Duration::from_secs(10);
/// An invite or a join answers once the node is up.
const PAIRING: Duration = Duration::from_secs(30);
/// A share or a direct transfer answers once every file is listed and checksummed (and a folder zipped),
/// which takes a while for a large one.
const PREPARE: Duration = Duration::from_secs(600);

#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    control: ControlInfo,
}

impl Client {
    /// Connects to the running daemon. With `start`, launches it first when none answers, and replaces one
    /// older than this program (it kept running while QuicFiles was updated) when nothing would be cut off
    /// and this program has its own beside it to start instead; a busy one is kept until it is idle at a
    /// later start.
    pub async fn connect(start: bool) -> Result<Option<Client>> {
        if let Some(client) = Self::try_running().await {
            let replace = start && own_daemon().is_some();
            if !replace || !client.replace_if_older(env!("CARGO_PKG_VERSION")).await? {
                return Ok(Some(client));
            }
        }
        if !start {
            return Ok(None);
        }
        spawn_daemon()?;
        for _ in 0..50 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            if let Some(client) = Self::try_running().await {
                return Ok(Some(client));
            }
        }
        bail!(
            "quicfilesd did not start; see {}",
            control::log_file()?.display()
        )
    }

    async fn try_running() -> Option<Client> {
        let client = Client::new(control::read().ok()??)?;
        client.health().await.ok()?;
        Some(client)
    }

    fn new(control: ControlInfo) -> Option<Client> {
        // The service is plain HTTP on 127.0.0.1, but a program that also links iroh gets reqwest with
        // rustls and no crypto provider, and reqwest then panics building a client. Any provider will do.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let http = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(2))
            .build()
            .ok()?;
        Some(Client { http, control })
    }

    /// Stops this daemon if it is older than `current` and has nothing under way (no share, direct transfer
    /// or pairing), and waits for it to exit. Returns whether it was stopped, so that this version's own is
    /// started; an error when it was told to stop but has not exited, as it can no longer be used. As the
    /// Mac app's `DaemonLauncher.replaceIfOlder`.
    async fn replace_if_older(&self, current: &str) -> Result<bool> {
        let Ok(health) = self.health().await else {
            return Ok(false);
        };
        if !is_older(&health.version, current) {
            return Ok(false);
        }
        let idle = match (
            self.list().await,
            self.transfers().await,
            self.pairings().await,
        ) {
            (Ok(shares), Ok(transfers), Ok(pairings)) => {
                shares.is_empty() && transfers.is_empty() && pairings.is_empty()
            }
            _ => false,
        };
        if !idle || self.shutdown().await.is_err() {
            return Ok(false);
        }
        // The new one can start only once the old one has let go of its lock: wait for it to exit. Its own
        // stop takes 5 seconds at most.
        let lock = control::home_dir()?.join("daemon.lock");
        for _ in 0..150 {
            let lock = lock.clone();
            if tokio::task::spawn_blocking(move || lock_is_free(&lock)).await? {
                return Ok(true);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        bail!(
            "the older sharing service ({}) is still stopping; try again in a moment",
            health.version
        )
    }

    /// A request that waits [`CALL`] for its answer at most; `.timeout` again sets another.
    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        self.untimed(method, path).timeout(CALL)
    }

    /// A request that waits for as long as it takes: the event stream, which stays open.
    fn untimed(&self, method: Method, path: &str) -> RequestBuilder {
        self.http
            .request(method, format!("{}{path}", self.control.base_url()))
            .header(
                header::AUTHORIZATION,
                format!("Bearer {}", self.control.token),
            )
    }

    pub async fn health(&self) -> Result<Health> {
        read(
            self.request(Method::GET, "/v1/health")
                .timeout(HEALTH)
                .send()
                .await?,
        )
        .await
    }

    pub async fn list(&self) -> Result<Vec<ShareInfo>> {
        read(self.request(Method::GET, "/v1/shares").send().await?).await
    }

    pub async fn create(&self, req: &CreateShare) -> Result<ShareInfo> {
        let res = self
            .request(Method::POST, "/v1/shares")
            .timeout(PREPARE)
            .json(req)
            .send()
            .await?;
        let share: ShareInfo = read(res).await?;
        // A service from before network links ignores `network` and makes a Cloudflare link instead.
        if req.network && share.curl.is_none() {
            if let Err(e) = self.stop(&share.id).await {
                bail!(
                    "{OLDER_SERVICE}. The Cloudflare link it made instead could not be stopped ({e:#}); \
                     stop {} yourself",
                    share.id
                );
            }
            bail!(OLDER_SERVICE);
        }
        Ok(share)
    }

    pub async fn change(&self, id: &str, change: &ChangeShare) -> Result<ShareInfo> {
        let res = self
            .request(Method::PATCH, &path_of("shares", id)?)
            .json(change)
            .send()
            .await?;
        read(res).await
    }

    pub async fn stop(&self, id: &str) -> Result<()> {
        checked(
            self.request(Method::DELETE, &path_of("shares", id)?)
                .send()
                .await?,
        )
        .await?;
        Ok(())
    }

    pub async fn shutdown(&self) -> Result<()> {
        checked(
            self.request(Method::POST, "/v1/shutdown")
                .timeout(SHUTDOWN)
                .send()
                .await?,
        )
        .await?;
        Ok(())
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        read(self.request(Method::GET, path).send().await?).await
    }

    async fn send<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: &impl Serialize,
    ) -> Result<T> {
        self.send_within(method, path, body, CALL).await
    }

    async fn send_within<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: &impl Serialize,
        timeout: Duration,
    ) -> Result<T> {
        let req = self.request(method, path).timeout(timeout).json(body);
        read(req.send().await?).await
    }

    /// For answers with no body.
    async fn act(&self, method: Method, path: &str, body: Option<&impl Serialize>) -> Result<()> {
        let mut req = self.request(method, path);
        if let Some(body) = body {
            req = req.json(body);
        }
        checked(req.send().await?).await?;
        Ok(())
    }

    // Direct transfers, contacts and pairing.

    pub async fn transfers(&self) -> Result<Vec<TransferInfo>> {
        self.get("/v1/transfers").await
    }

    /// Answers once every file is listed and checksummed, which takes a while for a large folder.
    pub async fn send_direct(&self, req: &SendDirect) -> Result<TransferInfo> {
        let res = self
            .request(Method::POST, "/v1/transfers/send")
            .timeout(PREPARE)
            .json(req)
            .send()
            .await?;
        read(res).await
    }

    pub async fn receive_direct(&self, req: &ReceiveDirect) -> Result<TransferInfo> {
        self.send(Method::POST, "/v1/transfers/receive", req).await
    }

    pub async fn answer_transfer(&self, id: &str, accept: bool) -> Result<()> {
        let path = path_of("transfers", id)? + "/answer";
        self.act(Method::POST, &path, Some(&Answer { accept }))
            .await
    }

    pub async fn cancel_transfer(&self, id: &str) -> Result<()> {
        let path = path_of("transfers", id)?;
        self.act(Method::DELETE, &path, None::<&()>).await
    }

    pub async fn me(&self) -> Result<MeInfo> {
        self.get("/v1/me").await
    }

    pub async fn set_me(&self, me: &MeInfo) -> Result<MeInfo> {
        self.send(Method::PUT, "/v1/me", me).await
    }

    pub async fn contacts(&self) -> Result<Vec<ContactInfo>> {
        self.get("/v1/contacts").await
    }

    pub async fn rename_contact(&self, id: &str, name: &str) -> Result<ContactInfo> {
        let body = RenameContact { name: name.into() };
        self.send(Method::PATCH, &path_of("contacts", id)?, &body)
            .await
    }

    pub async fn remove_contact(&self, id: &str) -> Result<()> {
        let path = path_of("contacts", id)?;
        self.act(Method::DELETE, &path, None::<&()>).await
    }

    pub async fn pairings(&self) -> Result<Vec<PairingInfo>> {
        self.get("/v1/pairings").await
    }

    pub async fn invite(&self) -> Result<PairingInfo> {
        let body = serde_json::json!({});
        self.send_within(Method::POST, "/v1/pairings/invite", &body, PAIRING)
            .await
    }

    pub async fn join(&self, invite: &str) -> Result<PairingInfo> {
        let body = JoinPairing {
            invite: invite.into(),
        };
        self.send_within(Method::POST, "/v1/pairings/join", &body, PAIRING)
            .await
    }

    pub async fn answer_pairing(&self, id: &str, accept: bool) -> Result<()> {
        let path = path_of("pairings", id)? + "/answer";
        self.act(Method::POST, &path, Some(&Answer { accept }))
            .await
    }

    pub async fn cancel_pairing(&self, id: &str) -> Result<()> {
        let path = path_of("pairings", id)?;
        self.act(Method::DELETE, &path, None::<&()>).await
    }

    pub async fn events(&self) -> Result<Events> {
        let res = checked(self.untimed(Method::GET, "/v1/events").send().await?).await?;
        Ok(Events {
            res,
            buf: Vec::new(),
        })
    }
}

/// The path of one share, transfer, contact or pairing. Every id is letters and digits; anything else, as
/// `../contacts/…` typed on the command line, could lead to another path.
fn path_of(kind: &str, id: &str) -> Result<String> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        bail!("{id:?} is not an id");
    }
    Ok(format!("/v1/{kind}/{id}"))
}

/// Whether no daemon holds its lock: none runs.
fn lock_is_free(lock: &std::path::Path) -> bool {
    match File::options().write(true).open(lock) {
        Ok(file) => file.try_lock().is_ok(),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

/// Whether `version` comes before `other`, number by number: 0.3.5 before 0.3.10. As the Mac app's
/// `AppVersion.isOlder`.
fn is_older(version: &str, other: &str) -> bool {
    let numbers = |v: &str| -> Vec<u64> { v.split('.').map(|n| n.parse().unwrap_or(0)).collect() };
    let (mine, theirs) = (numbers(version), numbers(other));
    for i in 0..mine.len().max(theirs.len()) {
        let (left, right) = (
            mine.get(i).copied().unwrap_or(0),
            theirs.get(i).copied().unwrap_or(0),
        );
        if left != right {
            return left < right;
        }
    }
    false
}

/// Reads the service's answer, or its error. What cannot be read is told without serde's own words: they
/// quote the value, which may be a transfer key, an invite or a code.
async fn read<T: DeserializeOwned>(res: Response) -> Result<T> {
    let body = checked(res).await?.bytes().await?;
    serde_json::from_slice(&body).map_err(|_| anyhow!(UNREADABLE))
}

/// Turns an error answer into an error, with the daemon's own message.
async fn checked(res: Response) -> Result<Response> {
    if res.status().is_success() {
        return Ok(res);
    }
    let status = res.status();
    match res.json::<ApiError>().await {
        Ok(e) => bail!("{}", e.error),
        // The service's own refusals carry a message; a request it could not read at all comes from a
        // client of another version than the service running.
        Err(_) if status == reqwest::StatusCode::UNPROCESSABLE_ENTITY => bail!(OTHER_VERSION),
        Err(_) => bail!("the daemon answered {status}"),
    }
}

/// Reads the daemon's Server-Sent Events, one `Event` at a time.
pub struct Events {
    res: Response,
    buf: Vec<u8>,
}

impl Events {
    /// The next event, or `None` when the daemon closes the stream.
    pub async fn next(&mut self) -> Result<Option<Event>> {
        loop {
            if let Some(pos) = self.buf.windows(2).position(|w| w == b"\n\n") {
                let block: Vec<u8> = self.buf.drain(..pos + 2).collect();
                let text = String::from_utf8_lossy(&block);
                let data: Vec<&str> = text
                    .lines()
                    .filter_map(|l| l.strip_prefix("data:"))
                    .map(|d| d.strip_prefix(' ').unwrap_or(d))
                    .collect();
                // Blocks with no data are keep-alive comments.
                if !data.is_empty()
                    && let Some(event) = decode(&data.join("\n"))?
                {
                    return Ok(Some(event));
                }
                // The next event may be here already.
                continue;
            }
            match self.res.chunk().await? {
                Some(chunk) => self.buf.extend_from_slice(&chunk),
                None => return Ok(None),
            }
        }
    }
}

/// One event, or `None` for an event of a kind this client does not know: it comes from a newer service,
/// and is skipped, as the Mac app does, rather than ending the stream. A known kind that does not read
/// (its fields changed) is an error, so a real mismatch shows.
fn decode(json: &str) -> Result<Option<Event>> {
    match serde_json::from_str(json) {
        Ok(event) => Ok(Some(event)),
        Err(e) if e.is_data() && e.to_string().starts_with("unknown variant") => Ok(None),
        // As in `read`, without the value it could not read.
        Err(_) => bail!(UNREADABLE),
    }
}

/// `quicfilesd` beside this program, else inside the installed Mac app, else on the PATH.
const DAEMON: &str = if cfg!(windows) {
    "quicfilesd.exe"
} else {
    "quicfilesd"
};
#[cfg(windows)]
const DETACHED_PROCESS: u32 = 0x0000_0008;
#[cfg(windows)]
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

fn daemon_path() -> PathBuf {
    let beside = own_daemon();
    let in_app = cfg!(target_os = "macos")
        .then(|| PathBuf::from("/Applications/QuicFiles.app/Contents/Helpers/quicfilesd"));
    beside
        .into_iter()
        .chain(in_app)
        .find(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from(DAEMON))
}

/// The `quicfilesd` beside this program: of its own version, as the apps and packages ship them.
fn own_daemon() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.join(DAEMON)).filter(|p| p.is_file())
}

/// Starts the daemon in its own process group, so closing this terminal or pressing Ctrl-C here does not
/// stop it. Its output goes to the log file.
fn spawn_daemon() -> Result<()> {
    control::ensure_home()?;
    let _ = control::trim_log();
    let log = File::options()
        .create(true)
        .append(true)
        .open(control::log_file()?)?;
    let mut command = Command::new(daemon_path());
    command
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    // No console window, and Ctrl-C in this one does not reach it.
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(
        &mut command,
        DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP,
    );
    // It works in its own folder, not in the one it was started from: Windows keeps a folder that is a
    // running program's working folder from being moved or removed, and the installer replaces the app's
    // folder on an update (cloudflared, started by the service, would hold it as well).
    #[cfg(windows)]
    command.current_dir(control::home_dir()?);
    command.spawn().context("cannot start quicfilesd")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    fn client(port: u16) -> Client {
        Client::new(ControlInfo {
            port,
            token: "key".into(),
            pid: 0,
        })
        .unwrap()
    }

    /// A port that takes connections and never answers, as one left in an old `control.json` may now be
    /// another program's: the command line and the apps say so in seconds rather than wait forever.
    #[tokio::test]
    async fn a_service_that_never_answers_is_given_up_on() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((conn, _)) = listener.accept().await {
                held.push(conn);
            }
        });
        let asked = tokio::time::timeout(Duration::from_secs(5), client(port).health()).await;
        assert!(
            matches!(asked, Ok(Err(_))),
            "health still waits after 5 seconds"
        );
    }

    /// A stand-in for an older or newer service: it answers health with `version`, lists `pairings` as
    /// under way, and notes every path it is asked for.
    async fn service(
        version: &'static str,
        pairings: &'static str,
    ) -> (u16, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = asked.clone();
        tokio::spawn(async move {
            while let Ok((mut conn, _)) = listener.accept().await {
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") && conn.read(&mut byte).await.unwrap_or(0) == 1 {
                    head.push(byte[0]);
                }
                let head = String::from_utf8_lossy(&head);
                let path = head.split(' ').nth(1).unwrap_or_default().to_owned();
                seen.lock().unwrap().push(path.clone());
                let body = match path.as_str() {
                    "/v1/health" => format!(r#"{{"version":"{version}","pid":1}}"#),
                    "/v1/pairings" => pairings.to_owned(),
                    "/v1/shutdown" => String::new(),
                    _ => "[]".to_owned(),
                };
                let _ = conn
                    .write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
                             Connection: close\r\n\r\n{body}",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .await;
            }
        });
        (port, asked)
    }

    /// After an update, a service of the version before that has nothing under way is stopped, so that this
    /// version's own starts in its place; one with something under way is never cut off, and one of this
    /// version or newer is kept.
    #[tokio::test]
    async fn an_older_idle_service_is_replaced_and_a_busy_one_kept() {
        let home = tempfile::tempdir().unwrap();
        // SAFETY: no other test of this crate reads the environment.
        unsafe { std::env::set_var("QUICFILES_HOME", home.path()) };
        let pairing = r#"[{"id":"p1","role":"invite","state":"waiting","code":null,"invite":"x",
            "peer":null,"message":null,"created_at":1}]"#;
        for (version, pairings, replaced) in [
            ("0.3.5", "[]", true),
            ("0.3.5", pairing, false),
            ("0.4.0", "[]", false),
            ("0.4", "[]", false),
        ] {
            let (port, asked) = service(version, pairings).await;
            let stopped = client(port).replace_if_older("0.4.0").await.unwrap();
            let shut = asked.lock().unwrap().iter().any(|p| p == "/v1/shutdown");
            assert_eq!(
                (stopped, shut),
                (replaced, replaced),
                "{version} {pairings}"
            );
        }
    }

    /// An id leads only to what it names: none that could lead to another path is sent.
    #[tokio::test]
    async fn an_id_cannot_lead_to_another_path() {
        let (port, asked) = service("0.4.0", "[]").await;
        let client = client(port);
        for id in ["../contacts/ab12", "ab12/answer", "..", "a?b", "a%2fb", ""] {
            assert!(client.stop(id).await.is_err(), "{id}");
            assert!(client.answer_transfer(id, true).await.is_err(), "{id}");
        }
        assert!(asked.lock().unwrap().is_empty());
        client.stop("ab12").await.unwrap();
        assert_eq!(*asked.lock().unwrap(), ["/v1/shares/ab12"]);
    }

    /// An event right behind one that is skipped is read at once, not when the service next sends something.
    #[tokio::test]
    async fn an_event_behind_a_skipped_one_does_not_wait() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut conn, _) = listener.accept().await.unwrap();
            let _ = conn.read(&mut [0u8; 4096]).await;
            conn.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n\
                  data: {\"type\":\"something_new\"}\n\n\
                  data: {\"type\":\"share_ended\",\"id\":\"x\",\"reason\":\"stopped\"}\n\n",
            )
            .await
            .unwrap();
            // The stream stays open, with nothing more to say.
            std::future::pending::<()>().await;
        });
        let mut events = client(port).events().await.unwrap();
        let event = tokio::time::timeout(Duration::from_secs(5), events.next())
            .await
            .expect("the event is here already")
            .unwrap();
        assert!(matches!(event, Some(Event::ShareEnded { .. })));
    }

    /// An answer or an event that cannot be read may hold a transfer key or a code: the error, which the apps
    /// show, does not quote it.
    #[tokio::test]
    async fn what_cannot_be_read_is_not_quoted() {
        let (port, _) = service("0.4.0", r#""qf1-example""#).await;
        let client = client(port);
        for err in [
            decode(r#"{"type":"transfer_updated","transfer":"qf1-example"}"#).unwrap_err(),
            client.pairings().await.unwrap_err(),
        ] {
            for text in [format!("{err:#}"), format!("{err:?}")] {
                assert!(text.contains("cannot read"), "{text}");
                assert!(!text.contains("qf1-example"), "{text}");
            }
        }
    }

    #[test]
    fn an_event_of_a_newer_service_is_skipped() {
        assert!(
            decode(r#"{"type":"something_new","id":"x"}"#)
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            decode(r#"{"type":"share_ended","id":"x","reason":"stopped"}"#).unwrap(),
            Some(Event::ShareEnded { .. })
        ));
        assert!(decode("not json").is_err());
        // A known kind with a field of the wrong shape is not skipped.
        assert!(decode(r#"{"type":"share_ended","id":7}"#).is_err());
    }
}
