//! The messages on a connection: each a JSON value after its length as four big-endian bytes. File data
//! follows a `Get` answer as raw bytes on the same stream.

use anyhow::{Context, Result, bail};
use serde::{Serialize, de::DeserializeOwned};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::manifest::Manifest;

/// A message is never this long; a peer that says so is refused rather than believed.
const MAX_MESSAGE: u32 = 16 << 20;

/// The first message of a connection, from anyone on the internet before its secret is checked: a secret,
/// a name and some addresses, far shorter than this.
const MAX_FIRST: u32 = 64 << 10;

/// How long anyone who connects has to say what it comes for.
const FIRST_WITHIN: std::time::Duration = std::time::Duration::from_secs(10);

#[derive(Debug, Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    /// The first message of a connection: the transfer key's secret.
    Hello { token: String },
    /// One file, from a byte offset (to resume).
    Get { index: usize, offset: u64 },
    /// Everything arrived and checked out.
    Done,
    /// The recipient's owner declined what a contact pushed.
    Decline,
}

/// The first message when a contact pushes files: who it is, where it can be reached, and what it sends.
#[derive(Debug, Serialize, serde::Deserialize)]
pub struct Push {
    pub name: String,
    pub addrs: Vec<std::net::SocketAddr>,
    pub manifest: Manifest,
}

/// Pairing two machines as contacts.
#[derive(Debug, Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Pair {
    /// From the inviter, after the joiner's hello: the challenge the code is made with.
    Challenge {
        challenge: String,
    },
    /// From the one who joins: the invite's secret, its owner's name and where it can be reached.
    Hello {
        token: String,
        name: String,
        addrs: Vec<std::net::SocketAddr>,
    },
    /// From the inviter, once its owner confirmed the code.
    Welcome {
        name: String,
        addrs: Vec<std::net::SocketAddr>,
    },
    Refused {
        reason: String,
    },
    /// From the one who joins: saved.
    Done,
}

#[derive(Debug, Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    /// The sender asks its owner to confirm the code, made with this challenge; the recipient shows it.
    /// Only for someone the sender does not trust yet: a contact or a confirmed recipient goes straight on.
    Challenge {
        challenge: String,
    },
    /// The sender has confirmed the code; here is what it offers.
    Offer {
        manifest: Manifest,
    },
    /// What follows is `len` bytes of the file, from the offset asked for.
    Data {
        len: u64,
    },
    Refused {
        reason: String,
    },
}

/// A challenge as it came over the wire: 16 bytes in hex.
pub fn challenge(hex: &str) -> Result<[u8; 16]> {
    data_encoding::HEXLOWER
        .decode(hex.as_bytes())
        .ok()
        .and_then(|bytes| <[u8; 16]>::try_from(bytes).ok())
        .context("the other side sent a malformed challenge")
}

pub async fn write<T: Serialize>(w: &mut (impl AsyncWrite + Unpin), msg: &T) -> Result<()> {
    let json = serde_json::to_vec(msg)?;
    w.write_all(&u32::try_from(json.len())?.to_be_bytes())
        .await?;
    w.write_all(&json).await?;
    Ok(())
}

pub async fn read<T: DeserializeOwned>(r: &mut (impl AsyncRead + Unpin)) -> Result<T> {
    read_at_most(r, MAX_MESSAGE).await
}

/// The first message from someone not known yet: short, and soon, so that strangers cannot make this
/// machine hold much memory or many waiting connections for them.
pub async fn read_first<T: DeserializeOwned>(r: &mut (impl AsyncRead + Unpin)) -> Result<T> {
    tokio::time::timeout(FIRST_WITHIN, read_at_most(r, MAX_FIRST))
        .await
        .context("the other side said nothing")?
}

async fn read_at_most<T: DeserializeOwned>(
    r: &mut (impl AsyncRead + Unpin),
    max: u32,
) -> Result<T> {
    let len = r
        .read_u32()
        .await
        .context("the other side closed the connection")?;
    if len > max {
        bail!("the other side sent a message too long to be real");
    }
    let mut buf = vec![0u8; len as usize];
    r.read_exact(&mut buf).await?;
    Ok(serde_json::from_slice(&buf)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_stranger_cannot_make_this_side_hold_much() {
        // A first message that claims to be long is refused before anything else is read.
        let mut long: &[u8] = &(MAX_FIRST + 1).to_be_bytes();
        assert!(read_first::<Request>(&mut long).await.is_err());
        // A real one is read.
        let mut buf = Vec::new();
        write(&mut buf, &Request::Hello { token: "ab".into() })
            .await
            .unwrap();
        let hello: Request = read_first(&mut buf.as_slice()).await.unwrap();
        assert!(matches!(hello, Request::Hello { token } if token == "ab"));
    }
}
