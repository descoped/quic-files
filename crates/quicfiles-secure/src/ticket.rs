//! The ticket: what the sender gives the recipient. It holds the sender's public key, the addresses where
//! it can be reached, and a one-time secret. Whoever has the ticket can ask for the files, so it is sent
//! privately, and the verification code catches anyone who used it first.

use std::{net::SocketAddr, str::FromStr};

use anyhow::{Context, Result, bail};
use data_encoding::BASE32_NOPAD;
use iroh::{EndpointAddr, EndpointId};
use serde::{Deserialize, Serialize};

const PREFIX: &str = "qf1-";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ticket {
    /// The sender's public key; the connection is refused unless the other end proves it holds the key.
    pub sender: EndpointId,
    /// Where the sender can be reached directly.
    pub addrs: Vec<SocketAddr>,
    /// The one-time secret the recipient shows to be let in.
    pub token: [u8; 16],
}

impl Ticket {
    pub fn endpoint_addr(&self) -> EndpointAddr {
        self.addrs
            .iter()
            .fold(EndpointAddr::new(self.sender), |a, ip| a.with_ip_addr(*ip))
    }
}

impl std::fmt::Display for Ticket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&encode(PREFIX, self).map_err(|_| std::fmt::Error)?)
    }
}

impl FromStr for Ticket {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Ticket> {
        let ticket: Ticket = decode(PREFIX, "ticket", s)?;
        if ticket.addrs.is_empty() {
            bail!("the ticket has no address to reach the sender at");
        }
        Ok(ticket)
    }
}

/// `prefix`, then the value as JSON in lowercase base32: letters and digits only, so it survives chat apps.
pub(crate) fn encode(prefix: &str, value: &impl Serialize) -> Result<String> {
    let json = serde_json::to_vec(value)?;
    Ok(format!(
        "{prefix}{}",
        BASE32_NOPAD.encode(&json).to_lowercase()
    ))
}

pub(crate) fn decode<T: serde::de::DeserializeOwned>(
    prefix: &str,
    what: &str,
    s: &str,
) -> Result<T> {
    // Chat apps break long lines and add spaces; those are not part of it.
    let clean: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    let Some(body) = clean.strip_prefix(prefix) else {
        bail!("this is not a QuicFiles {what} (it should start with {prefix})");
    };
    let json = BASE32_NOPAD
        .decode(body.to_uppercase().as_bytes())
        .with_context(|| format!("the {what} is damaged: copy all of it"))?;
    serde_json::from_slice(&json).with_context(|| format!("the {what} is damaged: copy all of it"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_text_with_line_breaks() {
        let ticket = Ticket {
            sender: iroh::SecretKey::generate().public(),
            addrs: vec![
                "192.168.1.10:4433".parse().unwrap(),
                "[2001:db8::1]:4433".parse().unwrap(),
            ],
            token: [7; 16],
        };
        let text = ticket.to_string();
        assert!(text.starts_with("qf1-"));
        let broken = format!("{}\n  {}", &text[..40], &text[40..]);
        assert_eq!(broken.parse::<Ticket>().unwrap(), ticket);
        assert!("hello".parse::<Ticket>().is_err());
        assert!(text[..text.len() - 5].parse::<Ticket>().is_err());
    }
}
