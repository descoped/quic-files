//! The transfer key: what the sender gives the recipient. It holds the sender's public key, the addresses where
//! it can be reached, and a one-time secret. Whoever has the transfer key can ask for the files, so it is sent
//! privately, and the verification code catches anyone who used it first.

use std::{net::SocketAddr, str::FromStr};

use anyhow::{Context, Result, bail};
use data_encoding::BASE32_NOPAD;
use iroh::{EndpointAddr, EndpointId};
use serde::{Deserialize, Serialize};

const PREFIX: &str = "qf1-";

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferKey {
    /// The sender's public key; the connection is refused unless the other end proves it holds the key.
    pub sender: EndpointId,
    /// Where the sender can be reached directly.
    pub addrs: Vec<SocketAddr>,
    /// The one-time secret the recipient shows to be let in.
    pub token: [u8; 16],
}

impl TransferKey {
    pub fn endpoint_addr(&self) -> EndpointAddr {
        self.addrs
            .iter()
            .fold(EndpointAddr::new(self.sender), |a, ip| a.with_ip_addr(*ip))
    }
}

/// Without the secret, so that it cannot end up in a log.
impl std::fmt::Debug for TransferKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TransferKey")
            .field("sender", &self.sender)
            .field("addrs", &self.addrs)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Display for TransferKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&encode(PREFIX, self).map_err(|_| std::fmt::Error)?)
    }
}

impl FromStr for TransferKey {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<TransferKey> {
        let transfer_key: TransferKey = decode(PREFIX, "transfer key", s)?;
        if transfer_key.addrs.is_empty() {
            bail!("the transfer key has no address to reach the sender at");
        }
        Ok(transfer_key)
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
    // Its first letter capitalised by a chat app or phone is still it.
    let Some(body) = clean
        .get(..prefix.len())
        .filter(|start| start.eq_ignore_ascii_case(prefix))
        .map(|_| &clean[prefix.len()..])
    else {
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

    /// Chat apps and phones capitalise the first letter of a message: the transfer key and the invite still
    /// work, as the app's own check already says they do.
    #[test]
    fn a_capitalised_prefix_is_still_read() {
        let transfer_key = TransferKey {
            sender: iroh::SecretKey::generate().public(),
            addrs: vec!["192.168.1.10:4433".parse().unwrap()],
            token: [7; 16],
        };
        let text = transfer_key.to_string();
        for prefix in ["Qf1-", "QF1-", "qF1-"] {
            let typed = format!("{prefix}{}", &text[4..]);
            assert_eq!(
                typed.parse::<TransferKey>().unwrap(),
                transfer_key,
                "{typed}"
            );
        }
        let invite = crate::Invite {
            inviter: transfer_key.sender,
            addrs: transfer_key.addrs.clone(),
            token: [9; 16],
            name: "Kari's PC".into(),
        };
        let text = invite.to_string();
        let typed = format!("Qf1P-{}", &text[5..]);
        assert_eq!(typed.parse::<crate::Invite>().unwrap(), invite);
        assert!(
            format!("qf2-{}", &text[5..])
                .parse::<crate::Invite>()
                .is_err()
        );
    }

    /// What `{:?}` prints, in a log or a panic, does not hold the secret that lets someone in.
    #[test]
    fn debug_leaves_out_the_secret() {
        let transfer_key = TransferKey {
            sender: iroh::SecretKey::generate().public(),
            addrs: vec!["192.168.1.10:4433".parse().unwrap()],
            token: [201; 16],
        };
        let invite = crate::Invite {
            inviter: transfer_key.sender,
            addrs: transfer_key.addrs.clone(),
            token: [201; 16],
            name: "Kari's PC".into(),
        };
        for text in [format!("{transfer_key:?}"), format!("{invite:?}")] {
            assert!(text.contains("192.168.1.10:4433"), "{text}");
            assert!(!text.contains("201, 201"), "{text}");
        }
    }

    #[test]
    fn round_trips_through_text_with_line_breaks() {
        let transfer_key = TransferKey {
            sender: iroh::SecretKey::generate().public(),
            addrs: vec![
                "192.168.1.10:4433".parse().unwrap(),
                "[2001:db8::1]:4433".parse().unwrap(),
            ],
            token: [7; 16],
        };
        let text = transfer_key.to_string();
        assert!(text.starts_with("qf1-"));
        let broken = format!("{}\n  {}", &text[..40], &text[40..]);
        assert_eq!(broken.parse::<TransferKey>().unwrap(), transfer_key);
        assert!("hello".parse::<TransferKey>().is_err());
        assert!(text[..text.len() - 5].parse::<TransferKey>().is_err());
    }
}
