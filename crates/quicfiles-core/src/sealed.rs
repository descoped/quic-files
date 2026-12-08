//! The sealed link: the file is encrypted end to end, so Cloudflare carries it but cannot read it.
//!
//! The key is made for each share and travels only in the link, after `#`: browsers never send that part
//! to a server, so neither Cloudflare nor this machine's web side sees it. The recipient's browser fetches
//! the file in pieces of [`CHUNK`] bytes and opens each one itself (AES-256-GCM), so a download that drops
//! goes on from the last piece it has.
//!
//! What travels, each as a fresh 12-byte nonce followed by the AES-256-GCM ciphertext and its tag:
//! - the description ([`Meta`]: name, size, checksum), sealed with [`AAD_META`];
//! - piece `i`, sealed with [`AAD_CHUNK`], `i` as 8 bytes big-endian, and 1 for the last piece (else 0).
//!   A piece moved, swapped, left out or cut short does not open: the place and the end are sealed in.
//!
//! The nonce is drawn at random for every piece sent, never counted, so sending a piece again (a resumed
//! download) never seals two different contents under one nonce, even if the file changed in between.

use aes_gcm::{
    Aes256Gcm, Nonce,
    aead::{Aead, KeyInit, Payload},
};
use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};

/// The plain size of every piece but the last.
pub const CHUNK: u64 = 1 << 20;
pub const NONCE_LEN: usize = 12;
pub const TAG_LEN: usize = 16;
pub const AAD_META: &[u8] = b"quicfiles sealed 1 meta";
pub const AAD_CHUNK: &[u8] = b"quicfiles sealed 1 chunk";

/// What the recipient's page shows before the download: sealed too, so Cloudflare learns not even the name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Meta {
    pub name: String,
    pub size: u64,
    pub chunk_size: u64,
    pub chunks: u64,
    pub sha256: String,
    /// Number of files, when a folder was zipped.
    pub zipped_files: Option<usize>,
}

/// One share's key. Not `Debug`: it must never reach a log.
pub struct Seal {
    key: [u8; 32],
    cipher: Aes256Gcm,
}

impl Seal {
    /// A new random key.
    pub fn new() -> Result<Seal> {
        let mut key = [0u8; 32];
        getrandom::fill(&mut key).map_err(|e| anyhow!("no system randomness: {e}"))?;
        Ok(Seal::from_key(key))
    }

    fn from_key(key: [u8; 32]) -> Seal {
        Seal {
            cipher: Aes256Gcm::new_from_slice(&key).expect("a 32-byte key"),
            key,
        }
    }

    /// The key as it goes in the link after `#`: base64url, no padding.
    pub fn key_text(&self) -> String {
        data_encoding::BASE64URL_NOPAD.encode(&self.key)
    }

    pub fn seal_meta(&self, meta: &Meta) -> Result<Vec<u8>> {
        self.seal(AAD_META, &serde_json::to_vec(meta)?)
    }

    /// Piece `index` of a file of `chunks` pieces.
    pub fn seal_chunk(&self, index: u64, chunks: u64, plain: &[u8]) -> Result<Vec<u8>> {
        self.seal(&chunk_aad(index, index + 1 == chunks), plain)
    }

    fn seal(&self, aad: &[u8], msg: &[u8]) -> Result<Vec<u8>> {
        let mut nonce = [0u8; NONCE_LEN];
        getrandom::fill(&mut nonce).map_err(|e| anyhow!("no system randomness: {e}"))?;
        let sealed = self
            .cipher
            .encrypt(&Nonce::from(nonce), Payload { msg, aad })
            .map_err(|_| anyhow!("cannot seal"))?;
        let mut out = Vec::with_capacity(NONCE_LEN + sealed.len());
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&sealed);
        Ok(out)
    }

    /// What the recipient's browser does, for tests.
    #[cfg(test)]
    fn open(&self, aad: &[u8], sealed: &[u8]) -> Result<Vec<u8>> {
        let (nonce, msg) = sealed.split_at(NONCE_LEN);
        let nonce = Nonce::try_from(nonce).map_err(|_| anyhow!("bad nonce length"))?;
        self.cipher
            .decrypt(&nonce, Payload { msg, aad })
            .map_err(|_| anyhow!("does not open"))
    }
}

/// The number of pieces of a file of `size` bytes: at least one, so even an empty file has a last piece.
pub fn chunks(size: u64) -> u64 {
    size.div_ceil(CHUNK).max(1)
}

/// Where piece `index` starts and how long it is, in the plain file.
pub fn chunk_span(index: u64, size: u64) -> Option<(u64, u64)> {
    (index < chunks(size)).then(|| {
        let start = index * CHUNK;
        (start, (size - start).min(CHUNK))
    })
}

pub fn chunk_aad(index: u64, last: bool) -> Vec<u8> {
    let mut aad = AAD_CHUNK.to_vec();
    aad.extend_from_slice(&index.to_be_bytes());
    aad.push(u8::from(last));
    aad
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_open_only_in_their_place() {
        let seal = Seal::new().unwrap();
        let a = seal.seal_chunk(0, 2, b"first").unwrap();
        let b = seal.seal_chunk(1, 2, b"last").unwrap();
        assert_eq!(seal.open(&chunk_aad(0, false), &a).unwrap(), b"first");
        assert_eq!(seal.open(&chunk_aad(1, true), &b).unwrap(), b"last");
        // Moved, or passed off as the end: it does not open.
        assert!(seal.open(&chunk_aad(1, true), &a).is_err());
        assert!(seal.open(&chunk_aad(0, true), &a).is_err());
        // Another key does not open it, nor does a changed byte.
        assert!(Seal::new().unwrap().open(&chunk_aad(0, false), &a).is_err());
        let mut bent = a.clone();
        bent[NONCE_LEN] ^= 1;
        assert!(seal.open(&chunk_aad(0, false), &bent).is_err());
        // Sent again, the same piece looks different: a fresh nonce each time.
        assert_ne!(seal.seal_chunk(0, 2, b"first").unwrap(), a);
    }

    #[test]
    fn the_description_opens_with_the_key_only() {
        let seal = Seal::new().unwrap();
        let meta = Meta {
            name: "Trip photos.zip".into(),
            size: 5,
            chunk_size: CHUNK,
            chunks: 1,
            sha256: "ab".into(),
            zipped_files: Some(3),
        };
        let sealed = seal.seal_meta(&meta).unwrap();
        assert!(!String::from_utf8_lossy(&sealed).contains("Trip"));
        let opened: Meta = serde_json::from_slice(&seal.open(AAD_META, &sealed).unwrap()).unwrap();
        assert_eq!(opened, meta);
        assert_eq!(seal.key_text().len(), 43);
    }

    #[test]
    fn spans() {
        assert_eq!(chunks(0), 1);
        assert_eq!(chunks(CHUNK), 1);
        assert_eq!(chunks(CHUNK + 1), 2);
        assert_eq!(chunk_span(0, 0), Some((0, 0)));
        assert_eq!(chunk_span(1, CHUNK + 1), Some((CHUNK, 1)));
        assert_eq!(chunk_span(2, CHUNK + 1), None);
    }
}
