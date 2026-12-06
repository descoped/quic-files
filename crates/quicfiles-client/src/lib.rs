//! Talks to `quicfilesd`, the service that does the sharing, starting it first if it is not running. The
//! command line and the Windows and Linux app both use it; the Mac app has its own, in Swift.

use std::{
    fs::File,
    path::PathBuf,
    process::{Command, Stdio},
    time::Duration,
};

use anyhow::{Context, Result, bail};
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

#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    control: ControlInfo,
}

impl Client {
    /// Connects to the running daemon. With `start`, launches it first when none answers.
    pub async fn connect(start: bool) -> Result<Option<Client>> {
        if let Some(client) = Self::try_running().await {
            return Ok(Some(client));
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
        let control = control::read().ok()??;
        // The service is plain HTTP on 127.0.0.1, but a program that also links iroh gets reqwest with
        // rustls and no crypto provider, and reqwest then panics building a client. Any provider will do.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let http = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(2))
            .build()
            .ok()?;
        let client = Client { http, control };
        client.health().await.ok()?;
        Some(client)
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        self.http
            .request(method, format!("{}{path}", self.control.base_url()))
            .header(
                header::AUTHORIZATION,
                format!("Bearer {}", self.control.token),
            )
    }

    pub async fn health(&self) -> Result<Health> {
        Ok(
            checked(self.request(Method::GET, "/v1/health").send().await?)
                .await?
                .json()
                .await?,
        )
    }

    pub async fn list(&self) -> Result<Vec<ShareInfo>> {
        Ok(
            checked(self.request(Method::GET, "/v1/shares").send().await?)
                .await?
                .json()
                .await?,
        )
    }

    pub async fn create(&self, req: &CreateShare) -> Result<ShareInfo> {
        let res = self
            .request(Method::POST, "/v1/shares")
            .json(req)
            .send()
            .await?;
        let share: ShareInfo = checked(res).await?.json().await?;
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
            .request(Method::PATCH, &format!("/v1/shares/{id}"))
            .json(change)
            .send()
            .await?;
        Ok(checked(res).await?.json().await?)
    }

    pub async fn stop(&self, id: &str) -> Result<()> {
        checked(
            self.request(Method::DELETE, &format!("/v1/shares/{id}"))
                .send()
                .await?,
        )
        .await?;
        Ok(())
    }

    pub async fn shutdown(&self) -> Result<()> {
        checked(self.request(Method::POST, "/v1/shutdown").send().await?).await?;
        Ok(())
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        Ok(checked(self.request(Method::GET, path).send().await?)
            .await?
            .json()
            .await?)
    }

    async fn send<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: &impl Serialize,
    ) -> Result<T> {
        Ok(checked(self.request(method, path).json(body).send().await?)
            .await?
            .json()
            .await?)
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
            .timeout(Duration::from_secs(600))
            .json(req)
            .send()
            .await?;
        Ok(checked(res).await?.json().await?)
    }

    pub async fn receive_direct(&self, req: &ReceiveDirect) -> Result<TransferInfo> {
        self.send(Method::POST, "/v1/transfers/receive", req).await
    }

    pub async fn answer_transfer(&self, id: &str, accept: bool) -> Result<()> {
        let path = format!("/v1/transfers/{id}/answer");
        self.act(Method::POST, &path, Some(&Answer { accept }))
            .await
    }

    pub async fn cancel_transfer(&self, id: &str) -> Result<()> {
        let path = format!("/v1/transfers/{id}");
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
        self.send(Method::PATCH, &format!("/v1/contacts/{id}"), &body)
            .await
    }

    pub async fn remove_contact(&self, id: &str) -> Result<()> {
        let path = format!("/v1/contacts/{id}");
        self.act(Method::DELETE, &path, None::<&()>).await
    }

    pub async fn pairings(&self) -> Result<Vec<PairingInfo>> {
        self.get("/v1/pairings").await
    }

    pub async fn invite(&self) -> Result<PairingInfo> {
        self.send(Method::POST, "/v1/pairings/invite", &serde_json::json!({}))
            .await
    }

    pub async fn join(&self, invite: &str) -> Result<PairingInfo> {
        let body = JoinPairing {
            invite: invite.into(),
        };
        self.send(Method::POST, "/v1/pairings/join", &body).await
    }

    pub async fn answer_pairing(&self, id: &str, accept: bool) -> Result<()> {
        let path = format!("/v1/pairings/{id}/answer");
        self.act(Method::POST, &path, Some(&Answer { accept }))
            .await
    }

    pub async fn cancel_pairing(&self, id: &str) -> Result<()> {
        let path = format!("/v1/pairings/{id}");
        self.act(Method::DELETE, &path, None::<&()>).await
    }

    pub async fn events(&self) -> Result<Events> {
        let res = checked(self.request(Method::GET, "/v1/events").send().await?).await?;
        Ok(Events {
            res,
            buf: Vec::new(),
        })
    }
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
                if data.is_empty() {
                    continue;
                }
                if let Some(event) = decode(&data.join("\n"))? {
                    return Ok(Some(event));
                }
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
        Err(e) => Err(e.into()),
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
    let beside = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join(DAEMON)));
    let in_app = cfg!(target_os = "macos")
        .then(|| PathBuf::from("/Applications/QuicFiles.app/Contents/Helpers/quicfilesd"));
    beside
        .into_iter()
        .chain(in_app)
        .find(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from(DAEMON))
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
