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
pub const ALPN: &[u8] = b"quicfiles/secure/1";
/// Pairing two machines as contacts.
pub const ALPN_PAIR: &[u8] = b"quicfiles/pair/1";
/// A contact pushing files.
pub const ALPN_PUSH: &[u8] = b"quicfiles/push/1";

/// The six-digit code both sides show, to be read to each other over the phone or in person. It depends on
/// the transfer key's secret and on both machines' keys, so a stranger who got hold of the transfer key and connected
/// first would show the sender a different code.
pub fn verification_code(
    token: &[u8; 16],
    sender: &iroh::EndpointId,
    receiver: &iroh::EndpointId,
) -> String {
    let mut hasher = blake3::Hasher::new_derive_key("quicfiles secure 1 verification code");
    hasher.update(token);
    hasher.update(sender.as_bytes());
    hasher.update(receiver.as_bytes());
    let bytes = hasher.finalize();
    let n = u32::from_le_bytes(bytes.as_bytes()[..4].try_into().expect("4 bytes")) % 1_000_000;
    format!("{:03} {:03}", n / 1000, n % 1000)
}
