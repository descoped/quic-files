//! A node: one endpoint, with a key and a port, that every direct transfer of a machine goes through. It
//! accepts each connection and hands it to what it is for:
//!
//! - a recipient with a transfer key ([`ALPN`]) goes to the offer whose secret it shows;
//! - a machine joining with an invite ([`ALPN_PAIR`]) goes to the invite whose secret it shows;
//! - a contact pushing files ([`ALPN_PUSH`]) goes to the inbox, and only a contact: anyone else is closed
//!   on before a byte is read.
//!
//! The command line makes a node with a key for one transfer; the daemon keeps one with the machine's own
//! key, so contacts know it.

use std::{
    collections::HashSet,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context, Result};
use iroh::{
    Endpoint, EndpointId, SecretKey,
    endpoint::{Connection, RecvStream, SendStream},
};
use tokio::{
    sync::{
        Semaphore,
        mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    },
    task::JoinHandle,
};

use crate::{
    ALPN, ALPN_PAIR, ALPN_PUSH,
    manifest::Manifest,
    net,
    wire::{self, Pair, Push, Request, Response},
};

/// Connections being taken in at once, from the handshake until each is handed to what it is for: someone
/// who opens many and then says nothing holds no more than these, and the rest wait their turn.
const CONNECTIONS: usize = 32;

/// The longest a connection may take to finish its handshake.
const HANDSHAKE: Duration = Duration::from_secs(10);

/// The longest a contact may take to send what it offers, once connected.
const PUSH_WITHIN: Duration = Duration::from_secs(30);

/// Where a node listens. The defaults reach this network only: any free port, nothing opened in the router.
/// For machines elsewhere, forward a UDP port in the router to this machine by hand, and give that port and
/// the router's public address.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listen {
    pub port: Option<u16>,
    pub public: Option<SocketAddr>,
    /// On this machine's loopback address only, out of the network's reach: for tests.
    pub loopback: bool,
}

/// Why a recipient that declined closes the connection. Up to version 0.3.8 this alone told a sender whose
/// transfer key it came with; now [`Request::Decline`] does, as it always did for a push.
pub(crate) const DECLINED: &[u8] = b"declined";

/// One side of a connection, past its first message.
pub(crate) struct Stream {
    pub conn: Connection,
    pub tx: SendStream,
    pub rx: RecvStream,
}

/// Someone who showed an offer's secret.
pub(crate) struct Visitor {
    pub peer: EndpointId,
    pub stream: Stream,
}

/// Someone who showed an invite's secret.
pub(crate) struct Joiner {
    pub peer: EndpointId,
    pub name: String,
    pub addrs: Vec<SocketAddr>,
    pub stream: Stream,
}

/// Files a contact pushes: shown to the owner, then taken ([`IncomingPush::accept`]) or declined.
pub struct IncomingPush {
    /// The contact's key; the node let it in because it is a contact.
    pub from: EndpointId,
    /// The name the contact gives itself.
    pub name: String,
    /// Where the contact can be reached now.
    pub addrs: Vec<SocketAddr>,
    pub manifest: Manifest,
    pub(crate) stream: Stream,
}

type Routes<T> = Mutex<Vec<([u8; 16], UnboundedSender<T>)>>;

struct Shared {
    offers: Routes<Visitor>,
    invites: Routes<Joiner>,
    contacts: Mutex<HashSet<EndpointId>>,
    pushes: UnboundedSender<IncomingPush>,
}

pub struct Node {
    ep: Endpoint,
    /// As found when the node opened: its scope holds for the node's life, its addresses until the next
    /// look.
    reach: net::Reach,
    /// The address the owner forwarded by hand, if any.
    public: Option<SocketAddr>,
    shared: Arc<Shared>,
    accepting: JoinHandle<()>,
}

impl Drop for Node {
    fn drop(&mut self) {
        self.accepting.abort();
    }
}

impl Node {
    /// Opens the endpoint and starts accepting, from this network only unless a forwarded port was given.
    /// Files contacts push arrive on the receiver.
    pub async fn bind(
        secret: SecretKey,
        listen: &Listen,
    ) -> Result<(Arc<Node>, UnboundedReceiver<IncomingPush>)> {
        let ep = net::endpoint(secret, listen.port, listen.loopback).await?;
        let reach = net::reach(&ep, listen.public)?;
        let (pushes, inbox) = unbounded_channel();
        let shared = Arc::new(Shared {
            offers: Mutex::default(),
            invites: Mutex::default(),
            contacts: Mutex::default(),
            pushes,
        });
        let accepting = tokio::spawn(accept_loop(ep.clone(), shared.clone(), reach.scope));
        Ok((
            Arc::new(Node {
                ep,
                reach,
                public: listen.public,
                shared,
                accepting,
            }),
            inbox,
        ))
    }

    /// A node with a key made for this one transfer, so that two transfers cannot be linked.
    pub async fn ephemeral(
        listen: &Listen,
    ) -> Result<(Arc<Node>, UnboundedReceiver<IncomingPush>)> {
        Node::bind(SecretKey::generate(), listen).await
    }

    pub fn id(&self) -> EndpointId {
        self.ep.id()
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.ep
    }

    /// Where this node can be reached now, best first. Looked up again each time: the machine may have
    /// moved to another network since the node opened, and a transfer key or invite with the old address
    /// would lead nowhere. Should none be found, the addresses found when it opened.
    pub fn addrs(&self) -> Vec<SocketAddr> {
        net::reach(&self.ep, self.public)
            .map(|now| now.addrs)
            .unwrap_or_else(|_| self.reach.addrs.clone())
    }

    /// Whether someone on another network can reach this node: only when the owner forwarded a port by
    /// hand.
    pub fn reachable_from_internet(&self) -> bool {
        self.reach.from_internet()
    }

    /// Who may push files here.
    pub fn set_contacts(&self, ids: impl IntoIterator<Item = EndpointId>) {
        *self.shared.contacts.lock().expect("contacts lock") = ids.into_iter().collect();
    }

    pub(crate) fn offer(&self) -> Result<Route<Visitor>> {
        Route::new(self.shared.clone(), |s| &s.offers)
    }

    pub(crate) fn invite(&self) -> Result<Route<Joiner>> {
        Route::new(self.shared.clone(), |s| &s.invites)
    }

    pub async fn close(&self) {
        self.accepting.abort();
        self.ep.close().await;
    }
}

/// A secret the node routes to its owner, for as long as this lives.
pub(crate) struct Route<T> {
    pub token: [u8; 16],
    pub incoming: UnboundedReceiver<T>,
    shared: Arc<Shared>,
    table: fn(&Shared) -> &Routes<T>,
}

impl<T> Route<T> {
    fn new(shared: Arc<Shared>, table: fn(&Shared) -> &Routes<T>) -> Result<Route<T>> {
        let mut token = [0u8; 16];
        getrandom::fill(&mut token).map_err(|e| anyhow::anyhow!("no system randomness: {e}"))?;
        let (tx, incoming) = unbounded_channel();
        table(&shared)
            .lock()
            .expect("routes lock")
            .push((token, tx));
        Ok(Route {
            token,
            incoming,
            shared,
            table,
        })
    }
}

impl<T> Drop for Route<T> {
    fn drop(&mut self) {
        (self.table)(&self.shared)
            .lock()
            .expect("routes lock")
            .retain(|(t, _)| *t != self.token);
    }
}

/// The route whose secret is `shown`, compared in constant time with every one.
fn find<T>(routes: &Routes<T>, shown: &str) -> Option<UnboundedSender<T>> {
    let routes = routes.lock().expect("routes lock");
    let mut found = None;
    for (token, tx) in routes.iter() {
        let expected = data_encoding::HEXLOWER.encode(token);
        if constant_time_eq(shown.as_bytes(), expected.as_bytes()) {
            found = Some(tx.clone());
        }
    }
    found
}

pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

async fn accept_loop(ep: Endpoint, shared: Arc<Shared>, scope: net::Scope) {
    let places = Arc::new(Semaphore::new(CONNECTIONS));
    loop {
        let Ok(place) = places.clone().acquire_owned().await else {
            return;
        };
        let Some(incoming) = ep.accept().await else {
            return;
        };
        // From outside the allowed network: dropped unanswered, so the port does not even say it is there.
        let admitted = match incoming.remote_addr() {
            iroh::endpoint::IncomingAddr::Ip(addr) => scope.admits(addr.ip()),
            _ => false,
        };
        if !admitted {
            incoming.ignore();
            continue;
        }
        let shared = shared.clone();
        tokio::spawn(async move {
            let _place = place;
            let Ok(Ok(conn)) = tokio::time::timeout(HANDSHAKE, incoming).await else {
                return;
            };
            let _ = route(conn, &shared).await;
        });
    }
}

async fn route(conn: Connection, shared: &Shared) -> Result<()> {
    let peer = conn.remote_id();
    let alpn = conn.alpn().to_vec();
    if alpn == ALPN_PUSH {
        // Only contacts may push; anyone else is turned away before anything is read.
        if !shared
            .contacts
            .lock()
            .expect("contacts lock")
            .contains(&peer)
        {
            conn.close(1u32.into(), b"not a contact");
            return Ok(());
        }
        let (tx, mut rx) = first_stream(&conn).await?;
        let push: Push = tokio::time::timeout(PUSH_WITHIN, wire::read(&mut rx))
            .await
            .context("the contact sent no offer")??;
        // Checked before its owner is shown it: a contact is trusted with files, not with what is
        // shown or where they go.
        if let Err(e) = push.manifest.check() {
            conn.close(2u32.into(), b"the offer cannot be right");
            return Err(e);
        }
        let _ = shared.pushes.send(IncomingPush {
            from: peer,
            name: push.name,
            addrs: push.addrs,
            manifest: push.manifest,
            stream: Stream { conn, tx, rx },
        });
    } else if alpn == ALPN_PAIR {
        let (mut tx, mut rx) = first_stream(&conn).await?;
        let Pair::Hello { token, name, addrs } = wire::read_first(&mut rx).await? else {
            return Ok(());
        };
        match find(&shared.invites, &token) {
            Some(route) => {
                let _ = route.send(Joiner {
                    peer,
                    name,
                    addrs,
                    stream: Stream { conn, tx, rx },
                });
            }
            None => {
                wire::write(
                    &mut tx,
                    &Pair::Refused {
                        reason: "this invite is not valid any more".into(),
                    },
                )
                .await?;
                deliver(&mut tx).await;
            }
        }
    } else if alpn == ALPN {
        let (mut tx, mut rx) = first_stream(&conn).await?;
        let Request::Hello { token } = wire::read_first(&mut rx).await? else {
            return Ok(());
        };
        match find(&shared.offers, &token) {
            Some(route) => {
                let _ = route.send(Visitor {
                    peer,
                    stream: Stream { conn, tx, rx },
                });
            }
            None => {
                wire::write(
                    &mut tx,
                    &Response::Refused {
                        reason: "this transfer key is not valid".into(),
                    },
                )
                .await?;
                deliver(&mut tx).await;
            }
        }
    }
    Ok(())
}

/// The stream someone not known yet opens: soon, or the connection is dropped.
async fn first_stream(conn: &Connection) -> Result<(SendStream, RecvStream)> {
    Ok(
        tokio::time::timeout(Duration::from_secs(10), conn.accept_bi())
            .await
            .map_err(|_| anyhow::anyhow!("the other side opened no stream"))??,
    )
}

/// Ends the stream and waits, briefly, until the other side has everything on it: closing the connection
/// before that would throw away a refusal's reason.
pub(crate) async fn deliver(tx: &mut SendStream) {
    if tx.finish().is_ok() {
        let _ = tokio::time::timeout(Duration::from_secs(5), tx.stopped()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::FileEntry;

    async fn loopback() -> (Arc<Node>, UnboundedReceiver<IncomingPush>) {
        let listen = Listen {
            loopback: true,
            ..Listen::default()
        };
        Node::bind(SecretKey::generate(), &listen).await.unwrap()
    }

    fn addr(node: &Node) -> iroh::EndpointAddr {
        node.addrs()
            .iter()
            .fold(iroh::EndpointAddr::new(node.id()), |a, ip| {
                a.with_ip_addr(*ip)
            })
    }

    /// An offer from a contact that cannot be true, with sizes that add up past what any disk holds, is
    /// closed on: its owner is never shown it.
    #[tokio::test]
    async fn an_impossible_offer_from_a_contact_never_reaches_the_owner() {
        let (kari, mut inbox) = loopback().await;
        let (alex, _) = loopback().await;
        kari.set_contacts([alex.id()]);
        let conn = alex
            .endpoint()
            .connect(addr(&kari), ALPN_PUSH)
            .await
            .unwrap();
        let (mut tx, _rx) = conn.open_bi().await.unwrap();
        let file = |path: &str, size| FileEntry {
            path: path.into(),
            size,
            hash: "0".repeat(64),
        };
        let push = Push {
            name: "Alex's Mac".into(),
            addrs: alex.addrs(),
            manifest: Manifest {
                name: "Trip".into(),
                folder: true,
                files: vec![file("a.bin", u64::MAX), file("b.bin", 1 << 30)],
            },
        };
        wire::write(&mut tx, &push).await.unwrap();
        let closed = tokio::time::timeout(Duration::from_secs(5), conn.closed()).await;
        assert!(closed.is_ok(), "the connection was kept open");
        assert!(inbox.try_recv().is_err(), "the owner was shown it");
    }

    /// Someone on the network who opens connection after connection and then says nothing takes only so
    /// many of the node's places; once they go, others get in again.
    #[tokio::test]
    async fn connections_that_say_nothing_take_only_so_many_places() {
        let (node, _) = loopback().await;
        let (stranger, _) = loopback().await;
        let mut silent = Vec::new();
        for _ in 0..CONNECTIONS {
            silent.push(
                stranger
                    .endpoint()
                    .connect(addr(&node), ALPN)
                    .await
                    .unwrap(),
            );
        }
        let one_more = tokio::time::timeout(
            Duration::from_secs(1),
            stranger.endpoint().connect(addr(&node), ALPN),
        )
        .await;
        assert!(one_more.is_err(), "let in past the limit");
        for conn in silent {
            conn.close(0u32.into(), b"gone");
        }
        let again = tokio::time::timeout(
            Duration::from_secs(5),
            stranger.endpoint().connect(addr(&node), ALPN),
        )
        .await;
        assert!(matches!(again, Ok(Ok(_))), "nobody got in after they went");
    }
}
