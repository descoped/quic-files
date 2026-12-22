//! The sending side. Two ways to reach the recipient:
//!
//! - **A transfer key.** The recipient connects with the transfer key's secret. Anyone with the transfer key could, so the
//!   owner confirms a code the two read to each other first, unless the one who connects is the contact the
//!   files are for: its key proves who it is. Any other contact is asked for the code like anyone else.
//! - **A push to a contact.** The sender connects to the contact's machine where it was last seen and
//!   offers the files; the contact's owner takes them or not. If the contact cannot be reached, it falls
//!   back to the transfer key, which the owner gives the contact another way.
//!
//! Either way the files are then served one by one, from an offset when the recipient resumes.

use std::{
    collections::HashSet,
    io::{ErrorKind, SeekFrom},
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use iroh::{
    EndpointAddr, EndpointId,
    endpoint::{Connection, ConnectionError},
};
use quicfiles_core::pinned::Pinned;
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt},
    sync::mpsc::UnboundedSender,
};

use crate::{
    ALPN_PUSH,
    manifest::Manifest,
    node::{DECLINED, Node, Route, Stream, Visitor, deliver},
    transfer_key::TransferKey,
    verification_code,
    wire::{self, Push, Request, Response},
};

/// How long to try to reach a contact before falling back to a transfer key.
const PUSH_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone)]
pub enum SendEvent {
    /// Someone with the transfer key connected; the owner should check this code with the recipient.
    Confirm { code: String },
    /// The contact's machine has the list of files; its owner decides.
    Pushed,
    /// The contact could not be reached directly; the transfer key is the way now.
    Unreachable { reason: String },
    /// The recipient is taking the files: `peer`, after the owner confirmed its code, or the contact they
    /// are for (no code).
    Offered {
        peer: EndpointId,
        code_checked: bool,
    },
    /// Bytes of file `index` have gone out, up to `offset`.
    Progress { index: usize, offset: u64 },
    /// The connection dropped; the recipient can come back and resume.
    Interrupted { reason: String },
    /// Someone was not confirmed.
    Refused { reason: String },
}

/// A contact to push to: its key and where it was last seen.
#[derive(Debug, Clone)]
pub struct PushTo {
    pub id: EndpointId,
    pub addrs: Vec<SocketAddr>,
    /// The name this machine gives itself.
    pub from_name: String,
}

pub struct Sender {
    node: Arc<Node>,
    route: Route<Visitor>,
    transfer_key: TransferKey,
    manifest: Manifest,
    /// Each file as it was listed: only that very file is sent.
    sources: Vec<Pinned>,
    /// Who is let in with the transfer key without a code, its key proving who it is: the contact the files are
    /// for, and nobody else.
    trusted: HashSet<EndpointId>,
}

enum Outcome {
    Finished,
    Declined,
    NotConfirmed,
}

/// A file no longer as it was chosen: it is never sent as it is now, and trying again cannot send it as it
/// was, so the transfer ends rather than wait for the recipient to come back.
#[derive(Debug)]
struct Changed(String);

impl std::fmt::Display for Changed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "not sent: {} changed or was removed since it was chosen; send it again to send it as it is now",
            self.0
        )
    }
}

impl std::error::Error for Changed {}

/// Whether the recipient closed the connection to say no, as [`DECLINED`] tells.
fn closed_as_declined(conn: &Connection) -> bool {
    matches!(
        conn.close_reason(),
        Some(ConnectionError::ApplicationClosed(close)) if close.reason == DECLINED
    )
}

impl Sender {
    /// Lists and checksums what is shared and makes the transfer key for it on `node`.
    pub async fn prepare(node: &Arc<Node>, path: &Path, include: &[PathBuf]) -> Result<Sender> {
        let (path, include) = (path.to_owned(), include.to_vec());
        let (manifest, sources) =
            tokio::task::spawn_blocking(move || Manifest::read(&path, &include)).await??;
        // A name some system cannot hold (such as "a?.jpg" on Windows) is caught here, not at the recipient's.
        manifest
            .check()
            .context("rename it first, as the recipient's system may not allow the name")?;
        let route = node.offer()?;
        let transfer_key = TransferKey {
            sender: node.id(),
            addrs: node.addrs(),
            token: route.token,
        };
        Ok(Sender {
            node: node.clone(),
            route,
            transfer_key,
            manifest,
            sources,
            trusted: HashSet::new(),
        })
    }

    pub fn transfer_key(&self) -> &TransferKey {
        &self.transfer_key
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn reachable_from_internet(&self) -> bool {
        self.node.reachable_from_internet()
    }

    /// Lets these in with the transfer key without asking for the code.
    pub fn trust(&mut self, ids: impl IntoIterator<Item = EndpointId>) {
        self.trusted.extend(ids);
    }

    /// Pushes to the contact; if it cannot be reached, waits for it to come with the transfer key instead.
    /// Returns true once the contact has every file and has checked it, false if it declined.
    pub async fn push<F: Future<Output = bool>>(
        mut self,
        to: PushTo,
        confirm: impl FnMut(String) -> F,
        events: UnboundedSender<SendEvent>,
    ) -> Result<bool> {
        self.trusted.insert(to.id);
        let addr = to
            .addrs
            .iter()
            .fold(EndpointAddr::new(to.id), |a, ip| a.with_ip_addr(*ip));
        let connected =
            tokio::time::timeout(PUSH_TIMEOUT, self.node.endpoint().connect(addr, ALPN_PUSH)).await;
        let reason = match connected {
            Ok(Ok(conn)) => match self.push_on(conn, &to, &events).await {
                Ok(Outcome::Finished) => return Ok(true),
                Ok(Outcome::Declined) => return Ok(false),
                Ok(Outcome::NotConfirmed) => "the contact did not answer".to_owned(),
                // The transfer key could not bring it either.
                Err(e) if e.is::<Changed>() => return Err(e),
                Err(e) => format!("{e:#}"),
            },
            Ok(Err(e)) => format!("{e:#}"),
            Err(_) => format!("no answer within {} seconds", PUSH_TIMEOUT.as_secs()),
        };
        let _ = events.send(SendEvent::Unreachable { reason });
        self.run(confirm, events).await.map(|()| true)
    }

    async fn push_on(
        &self,
        conn: Connection,
        to: &PushTo,
        events: &UnboundedSender<SendEvent>,
    ) -> Result<Outcome> {
        let (mut tx, rx) = conn.open_bi().await?;
        wire::write(
            &mut tx,
            &Push {
                name: to.from_name.clone(),
                addrs: self.node.addrs(),
                manifest: self.manifest.clone(),
            },
        )
        .await?;
        let _ = events.send(SendEvent::Pushed);
        let mut stream = Stream { conn, tx, rx };
        let outcome = self.serve_files(&mut stream, events, Some(to.id)).await?;
        if matches!(outcome, Outcome::Finished) {
            let _ = tokio::time::timeout(Duration::from_secs(5), stream.conn.closed()).await;
        }
        Ok(outcome)
    }

    /// Waits for the recipient to come with the transfer key and sends everything. `confirm` is asked, with the
    /// verification code, before anyone but a contact gets the list of files; only a confirmed recipient
    /// may come back to resume. Returns once the recipient has every file and has checked it.
    pub async fn run<F: Future<Output = bool>>(
        mut self,
        mut confirm: impl FnMut(String) -> F,
        events: UnboundedSender<SendEvent>,
    ) -> Result<()> {
        let mut confirmed: Option<EndpointId> = None;
        loop {
            let mut visitor = self
                .route
                .incoming
                .recv()
                .await
                .context("the node closed")?;
            match self
                .serve(&mut visitor, &mut confirmed, &mut confirm, &events)
                .await
            {
                Ok(Outcome::Finished) => {
                    // Let the recipient close first, so its last message is not cut off.
                    let _ =
                        tokio::time::timeout(Duration::from_secs(5), visitor.stream.conn.closed())
                            .await;
                    return Ok(());
                }
                Ok(Outcome::Declined) => bail!("the recipient declined"),
                Ok(Outcome::NotConfirmed) => {
                    let _ = events.send(SendEvent::Refused {
                        reason: "you did not confirm the code, so nothing was sent".into(),
                    });
                }
                Err(e) if e.is::<Changed>() => return Err(e),
                Err(e) => {
                    let _ = events.send(SendEvent::Interrupted {
                        reason: format!("{e:#}"),
                    });
                }
            }
        }
    }

    async fn serve<F: Future<Output = bool>>(
        &self,
        visitor: &mut Visitor,
        confirmed: &mut Option<EndpointId>,
        confirm: &mut impl FnMut(String) -> F,
        events: &UnboundedSender<SendEvent>,
    ) -> Result<Outcome> {
        let peer = visitor.peer;
        let stream = &mut visitor.stream;
        // A contact, or a recipient already confirmed coming back to resume, goes straight on; anyone else,
        // even with the right secret, has to be confirmed by the owner.
        let code_checked = !self.trusted.contains(&peer);
        if code_checked && *confirmed != Some(peer) {
            let challenge = crate::challenge()?;
            wire::write(
                &mut stream.tx,
                &Response::Challenge {
                    challenge: data_encoding::HEXLOWER.encode(&challenge),
                },
            )
            .await?;
            let code =
                verification_code(&self.transfer_key.token, &self.node.id(), &peer, &challenge);
            let _ = events.send(SendEvent::Confirm { code: code.clone() });
            if !confirm(code).await {
                wire::write(
                    &mut stream.tx,
                    &Response::Refused {
                        reason: "the sender did not confirm the code".into(),
                    },
                )
                .await?;
                deliver(&mut stream.tx).await;
                return Ok(Outcome::NotConfirmed);
            }
            *confirmed = Some(peer);
        }
        wire::write(
            &mut stream.tx,
            &Response::Offer {
                manifest: self.manifest.clone(),
            },
        )
        .await?;
        let _ = events.send(SendEvent::Offered { peer, code_checked });
        self.serve_files(stream, events, None).await
    }

    /// Answers the recipient's requests for files until it is done. `pushed_to` names the contact when the
    /// files were offered by a push: its first request says it took them.
    async fn serve_files(
        &self,
        stream: &mut Stream,
        events: &UnboundedSender<SendEvent>,
        pushed_to: Option<EndpointId>,
    ) -> Result<Outcome> {
        let mut first = true;
        loop {
            let request = match wire::read(&mut stream.rx).await {
                Err(_) if closed_as_declined(&stream.conn) => Request::Decline,
                request => request?,
            };
            if let Some(peer) = pushed_to
                && first
                && matches!(request, Request::Get { .. } | Request::Done)
            {
                let _ = events.send(SendEvent::Offered {
                    peer,
                    code_checked: false,
                });
            }
            first = false;
            match request {
                Request::Get { index, offset } => {
                    self.send_file(stream, index, offset, events).await?;
                }
                Request::Done => {
                    let _ = stream.tx.finish();
                    return Ok(Outcome::Finished);
                }
                Request::Decline => return Ok(Outcome::Declined),
                Request::Hello { .. } => {
                    bail!("the recipient sent something out of turn")
                }
            }
        }
    }

    async fn send_file(
        &self,
        stream: &mut Stream,
        index: usize,
        offset: u64,
        events: &UnboundedSender<SendEvent>,
    ) -> Result<()> {
        let (entry, source) = self
            .manifest
            .files
            .get(index)
            .zip(self.sources.get(index))
            .context("the recipient asked for a file that was not offered")?;
        if offset > entry.size {
            bail!(
                "the recipient asked to resume past the end of {}",
                entry.path
            );
        }
        // If something else is at the path now, or nothing (a folder on the way may be a file now), nothing of
        // it is sent, and the recipient is told why rather than see the connection drop and try again in vain.
        // Any other failure to open it (too many open files, say) may pass, so the recipient can try again.
        let mut file = match source.reopen_async().await {
            Ok(file) => file,
            Err(e)
                if !matches!(
                    e.kind(),
                    ErrorKind::NotFound | ErrorKind::NotADirectory | ErrorKind::Other
                ) =>
            {
                return Err(e).with_context(|| format!("cannot read {}", entry.path));
            }
            Err(_) => {
                let refused = Response::Refused {
                    reason: format!(
                        "{} changed on the sender's side since it was chosen; ask them to send it again",
                        entry.path
                    ),
                };
                if wire::write(&mut stream.tx, &refused).await.is_ok() {
                    deliver(&mut stream.tx).await;
                }
                return Err(Changed(entry.path.clone()).into());
            }
        };
        file.seek(SeekFrom::Start(offset)).await?;
        let len = entry.size - offset;
        wire::write(&mut stream.tx, &Response::Data { len }).await?;
        // QUIC's flow control holds `write_all` until the recipient has room, so this goes at the
        // recipient's pace and holds one buffer, never the file.
        let mut buf = vec![0u8; 256 << 10];
        let mut sent = 0;
        while sent < len {
            let want = usize::try_from((len - sent).min(buf.len() as u64))?;
            let n = file.read(&mut buf[..want]).await?;
            if n == 0 {
                return Err(Changed(entry.path.clone()).into());
            }
            stream.tx.write_all(&buf[..n]).await?;
            sent += n as u64;
            let _ = events.send(SendEvent::Progress {
                index,
                offset: offset + sent,
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ALPN, node::Listen};

    /// A recipient of version 0.3.8 or older declines what came with a transfer key by closing the connection
    /// with a reason, and no message: the sender ends then too, rather than wait for it to come back.
    #[tokio::test]
    async fn an_older_recipient_that_declines_ends_the_transfer() {
        let dir = tempfile::tempdir().unwrap();
        let notes = dir.path().join("notes.txt");
        std::fs::write(&notes, "hello").unwrap();
        let listen = Listen {
            loopback: true,
            ..Listen::default()
        };
        let (node, _) = Node::ephemeral(&listen).await.unwrap();
        let (recipient, _) = Node::ephemeral(&listen).await.unwrap();
        let sender = Sender::prepare(&node, &notes, &[]).await.unwrap();
        let key = sender.transfer_key().clone();
        let (events, _) = tokio::sync::mpsc::unbounded_channel();
        let sending = tokio::spawn(sender.run(|_| async { true }, events));

        let conn = recipient
            .endpoint()
            .connect(key.endpoint_addr(), ALPN)
            .await
            .unwrap();
        let (mut tx, mut rx) = conn.open_bi().await.unwrap();
        let token = data_encoding::HEXLOWER.encode(&key.token);
        wire::write(&mut tx, &Request::Hello { token })
            .await
            .unwrap();
        while !matches!(wire::read(&mut rx).await.unwrap(), Response::Offer { .. }) {}
        conn.close(0u32.into(), b"declined");

        let sent = tokio::time::timeout(Duration::from_secs(10), sending)
            .await
            .expect("the sender went on waiting")
            .unwrap();
        assert!(sent.unwrap_err().to_string().contains("declined"));
    }
}
