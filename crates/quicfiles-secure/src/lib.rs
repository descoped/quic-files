//! Confidential transfer from one QuicFiles client straight to another, with nobody in between.
//!
//! - **No middleman.** The two machines talk to each other directly over QUIC (iroh), with relay servers
//!   and address lookup switched off, and nothing opened in the router. The sender's addresses travel
//!   inside the [`TransferKey`] the owner gives the recipient. So direct transfers work within one network (home,
//!   office, a company VPN): connections from outside it are dropped unanswered, unless the owner forwarded
//!   a port by hand. Between networks, use the sealed link.
//! - **End-to-end encrypted and authenticated.** Every connection is TLS 1.3 under keys that live only on
//!   the two machines. The transfer key names the sender's public key, so the recipient knows it reached the
//!   sender and nobody else; the sender confirms the recipient with a code the two read to each other.
//! - **Verified.** Each file is checked against its BLAKE3 hash before it is put in place; a file that does
//!   not match is thrown away.
//! - **At the recipient's pace, and resumable.** QUIC's flow control sets the pace; an interrupted file
//!   resumes from where it stopped.
//! - **No copies.** Files are read where they are; a folder is sent as its files, not as a zip.

pub mod contacts;
pub mod manifest;
pub mod net;
pub mod node;
pub mod pair;
pub mod receive;
pub mod send;
pub mod transfer_key;
mod wire;

pub use contacts::{Book, Contact, Me};
pub use iroh::{Endpoint, EndpointId, SecretKey};
pub use manifest::{FileEntry, Manifest};
pub use node::{IncomingPush, Listen, Node};
pub use pair::{Invite, Inviting, Paired, join};
pub use receive::{ReceiveEvent, receive};
pub use send::{PushTo, SendEvent, Sender};
pub use transfer_key::TransferKey;

/// Identifies the protocol of a transfer with a transfer key; a different version is refused.
pub const ALPN: &[u8] = b"quicfiles/secure/2";
/// Pairing two machines as contacts.
pub const ALPN_PAIR: &[u8] = b"quicfiles/pair/2";
/// A contact pushing files.
pub const ALPN_PUSH: &[u8] = b"quicfiles/push/1";

/// The six-digit code both sides show, to be read to each other over the phone or in person. It depends on
/// the transfer key's secret, on both machines' keys, and on a challenge the sender draws once the other
/// side has connected. So a stranger who got hold of the transfer key and connected first shows the sender
/// a different code, and cannot pick a key in advance that would show the same one: its key is fixed by
/// the connection before the challenge exists.
pub fn verification_code(
    token: &[u8; 16],
    sender: &iroh::EndpointId,
    receiver: &iroh::EndpointId,
    challenge: &[u8; 16],
) -> String {
    let mut hasher = blake3::Hasher::new_derive_key("quicfiles secure 2 verification code");
    hasher.update(token);
    hasher.update(sender.as_bytes());
    hasher.update(receiver.as_bytes());
    hasher.update(challenge);
    let bytes = hasher.finalize();
    let n = u32::from_le_bytes(bytes.as_bytes()[..4].try_into().expect("4 bytes")) % 1_000_000;
    format!("{:03} {:03}", n / 1000, n % 1000)
}

/// A fresh challenge for [`verification_code`], drawn by the side that confirms the code.
pub(crate) fn challenge() -> anyhow::Result<[u8; 16]> {
    let mut challenge = [0u8; 16];
    getrandom::fill(&mut challenge).map_err(|e| anyhow::anyhow!("no system randomness: {e}"))?;
    Ok(challenge)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_code_depends_on_the_challenge() {
        let (a, b) = (
            SecretKey::generate().public(),
            SecretKey::generate().public(),
        );
        let token = [7u8; 16];
        assert_eq!(
            verification_code(&token, &a, &b, &[1; 16]),
            verification_code(&token, &a, &b, &[1; 16])
        );
        assert_ne!(
            verification_code(&token, &a, &b, &[1; 16]),
            verification_code(&token, &a, &b, &[2; 16])
        );
    }
}
