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
};

use anyhow::Result;
use iroh::{
    Endpoint, EndpointId, SecretKey,
    endpoint::{Connection, RecvStream, SendStream},
};
use tokio::{
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    task::JoinHandle,
};

use crate::{
    ALPN, ALPN_PAIR, ALPN_PUSH,
    manifest::Manifest,
    net,
    wire::{self, Pair, Push, Request, Response},
};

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

    pub fn is_contact(&self, id: &EndpointId) -> bool {
        self.shared
            .contacts
            .lock()
            .expect("contacts lock")
            .contains(id)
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
    while let Some(incoming) = ep.accept().await {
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
            let Ok(conn) = incoming.await else {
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
        let (tx, mut rx) = conn.accept_bi().await?;
        let push: Push = wire::read(&mut rx).await?;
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
        tokio::time::timeout(std::time::Duration::from_secs(10), conn.accept_bi())
            .await
            .map_err(|_| anyhow::anyhow!("the other side opened no stream"))??,
    )
}

/// Ends the stream and waits, briefly, until the other side has everything on it: closing the connection
/// before that would throw away a refusal's reason.
pub(crate) async fn deliver(tx: &mut SendStream) {
    if tx.finish().is_ok() {
        let _ = tokio::time::timeout(std::time::Duration::from_secs(5), tx.stopped()).await;
    }
}
