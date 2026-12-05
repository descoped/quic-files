//! Pairing: two machines become contacts. One makes an invite and gives it to the other privately; the
//! other connects with it, and the inviter's owner checks a code with the friend, once. From then on each
//! knows the other's key, so files go between them without tickets or codes.

use std::{net::SocketAddr, str::FromStr, sync::Arc, time::Duration};

use anyhow::{Result, bail};
use iroh::{EndpointAddr, EndpointId};
use serde::{Deserialize, Serialize};

use crate::{
    ALPN_PAIR,
    node::{Joiner, Node, Route, deliver},
    ticket::{decode, encode},
    verification_code,
    wire::{self, Pair},
};

const PREFIX: &str = "qf1p-";

/// What the inviter gives its friend: its key, where it can be reached, a one-time secret, and its name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invite {
    pub inviter: EndpointId,
    pub addrs: Vec<SocketAddr>,
    pub token: [u8; 16],
    pub name: String,
}

impl std::fmt::Display for Invite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&encode(PREFIX, self).map_err(|_| std::fmt::Error)?)
    }
}

impl FromStr for Invite {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Invite> {
        let invite: Invite = decode(PREFIX, "invite", s)?;
        if invite.addrs.is_empty() {
            bail!("the invite has no address to reach your friend at");
        }
        Ok(invite)
    }
}

/// The other machine, once paired.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paired {
    pub id: EndpointId,
    pub name: String,
    pub addrs: Vec<SocketAddr>,
}

/// An invite waiting for the friend.
pub struct Inviting {
    node: Arc<Node>,
    route: Route<Joiner>,
    invite: Invite,
}

impl Inviting {
    pub fn new(node: &Arc<Node>, my_name: &str) -> Result<Inviting> {
        let route = node.invite()?;
        let invite = Invite {
            inviter: node.id(),
            addrs: node.addrs(),
            token: route.token,
            name: my_name.to_owned(),
        };
        Ok(Inviting {
            node: node.clone(),
            route,
            invite,
        })
    }

    pub fn invite(&self) -> &Invite {
        &self.invite
    }

    /// Waits for the friend. `confirm` gets the code and the name the friend gives itself, and says whether
    /// the friend read the same code; until then nothing is told. Someone not confirmed is turned away, and
    /// the invite waits on.
    pub async fn run<F: Future<Output = bool>>(
        mut self,
        mut confirm: impl FnMut(String, String) -> F,
    ) -> Result<Paired> {
        loop {
            let Some(joiner) = self.route.incoming.recv().await else {
                bail!("the node closed");
            };
            let Joiner {
                peer,
                name,
                addrs,
                mut stream,
            } = joiner;
            let code = verification_code(&self.invite.token, &self.node.id(), &peer);
            if !confirm(code, name.clone()).await {
                wire::write(
                    &mut stream.tx,
                    &Pair::Refused {
                        reason: "your friend did not confirm the code".into(),
                    },
                )
                .await?;
                deliver(&mut stream.tx).await;
                continue;
            }
            wire::write(
                &mut stream.tx,
                &Pair::Welcome {
                    name: self.invite.name.clone(),
                    addrs: self.node.addrs(),
                },
            )
            .await?;
            match tokio::time::timeout(Duration::from_secs(30), wire::read(&mut stream.rx)).await {
                Ok(Ok(Pair::Done)) => {}
                _ => bail!("your friend's machine did not finish pairing"),
            }
            let _ = tokio::time::timeout(Duration::from_secs(5), stream.conn.closed()).await;
            return Ok(Paired {
                id: peer,
                name,
                addrs,
            });
        }
    }
}

/// Joins with a friend's invite: connects, shows the code (through `on_code`) for the friend to check, and
/// once the friend confirmed it, returns the friend as a contact.
pub async fn join(
    node: &Node,
    invite: &Invite,
    my_name: &str,
    on_code: impl FnOnce(String),
) -> Result<Paired> {
    let addr = invite
        .addrs
        .iter()
        .fold(EndpointAddr::new(invite.inviter), |a, ip| {
            a.with_ip_addr(*ip)
        });
    let conn = match tokio::time::timeout(
        Duration::from_secs(20),
        node.endpoint().connect(addr, ALPN_PAIR),
    )
    .await
    {
        Ok(Ok(conn)) => conn,
        Ok(Err(e)) => bail!("could not reach your friend directly: {e}"),
        Err(_) => bail!("could not reach your friend directly within 20 seconds"),
    };
    let (mut tx, mut rx) = conn.open_bi().await?;
    wire::write(
        &mut tx,
        &Pair::Hello {
            token: data_encoding::HEXLOWER.encode(&invite.token),
            name: my_name.to_owned(),
            addrs: node.addrs(),
        },
    )
    .await?;
    on_code(verification_code(
        &invite.token,
        &invite.inviter,
        &node.id(),
    ));
    match wire::read(&mut rx).await? {
        Pair::Welcome { name, addrs } => {
            wire::write(&mut tx, &Pair::Done).await?;
            deliver(&mut tx).await;
            conn.close(0u32.into(), b"paired");
            Ok(Paired {
                id: invite.inviter,
                name,
                addrs: if addrs.is_empty() {
                    invite.addrs.clone()
                } else {
                    addrs
                },
            })
        }
        Pair::Refused { reason } => bail!("your friend refused: {reason}"),
        _ => bail!("your friend's machine answered out of turn"),
    }
}
