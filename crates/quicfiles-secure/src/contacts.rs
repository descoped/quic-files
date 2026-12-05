//! What a machine keeps about direct transfers: its own key, its name and port, and its contacts.
//!
//! The key is the machine's identity: whoever holds it is this machine to its contacts. It is kept in the
//! system's keystore (the Keychain on a Mac, the Credential Manager on Windows, the Secret Service on
//! Linux), or, where there is none, in a file only this user can read. The contact book holds nothing
//! secret: names, public keys and addresses.

use std::{
    fs,
    io::Write,
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use iroh::{EndpointId, SecretKey};
use serde::{Deserialize, Serialize};

const KEYSTORE_SERVICE: &str = "io.descoped.quicfiles";
/// Where the key was kept while the app was called Share Files; it moves to the new name once.
const OLD_KEYSTORE_SERVICE: &str = "io.descoped.share-files";
const KEYSTORE_ACCOUNT: &str = "identity";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contact {
    pub id: EndpointId,
    /// The name the owner knows the contact by; at first, the one it gives itself.
    pub name: String,
    /// Where it was last seen.
    pub addrs: Vec<SocketAddr>,
    /// Unix seconds.
    pub paired_at: u64,
    /// Unix seconds.
    pub last_seen: u64,
}

/// This machine, as its contacts know it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Me {
    /// The name contacts see.
    pub name: String,
    /// The UDP port the machine listens on: the same every time, so contacts find it again.
    pub port: u16,
    /// The router's public address, when a port is forwarded by hand.
    #[serde(default)]
    pub public: Option<IpAddr>,
    /// Where files from contacts are saved.
    #[serde(default)]
    pub receive_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Book {
    pub me: Option<Me>,
    #[serde(default)]
    pub contacts: Vec<Contact>,
}

impl Book {
    pub fn load(path: &Path) -> Result<Book> {
        match fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text)
                .with_context(|| format!("{} is not valid", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Book::default()),
            Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    /// Writes the book whole or not at all.
    pub fn save(&self, path: &Path) -> Result<()> {
        write_private(path, serde_json::to_string_pretty(self)?.as_bytes())
    }

    pub fn contact(&self, id: &EndpointId) -> Option<&Contact> {
        self.contacts.iter().find(|c| &c.id == id)
    }

    /// Adds a contact, or brings one paired before up to date.
    pub fn add(&mut self, contact: Contact) {
        match self.contacts.iter_mut().find(|c| c.id == contact.id) {
            Some(known) => {
                known.addrs = contact.addrs;
                known.last_seen = contact.last_seen;
            }
            None => self.contacts.push(contact),
        }
    }
}

/// A port for a machine that has none yet: one of the dynamic ports, drawn at random.
pub fn new_port() -> u16 {
    let mut b = [0u8; 2];
    let _ = getrandom::fill(&mut b);
    20000 + u16::from_le_bytes(b) % 40000
}

/// The machine's key: from the keystore (when `keystore` is true and there is one), else from `file`; made
/// and stored the first time.
pub fn identity(file: &Path, keystore: bool) -> Result<SecretKey> {
    if keystore && let Ok(entry) = keyring::Entry::new(KEYSTORE_SERVICE, KEYSTORE_ACCOUNT) {
        match entry.get_secret() {
            Ok(bytes) => {
                if let Ok(bytes) = <[u8; 32]>::try_from(bytes.as_slice()) {
                    return Ok(SecretKey::from_bytes(&bytes));
                }
            }
            Err(keyring::Error::NoEntry) => {
                // A key kept under the app's old name, or in the file before the keystore was there, moves
                // into it: contacts know this machine by that key.
                let key = match old_keystore_key() {
                    Some(key) => key,
                    None => read_key_file(file)?.unwrap_or_else(SecretKey::generate),
                };
                if entry.set_secret(&key.to_bytes()).is_ok() {
                    let _ = fs::remove_file(file);
                    return Ok(key);
                }
            }
            Err(_) => {}
        }
    }
    if let Some(key) = read_key_file(file)? {
        return Ok(key);
    }
    let key = SecretKey::generate();
    write_private(
        file,
        data_encoding::HEXLOWER.encode(&key.to_bytes()).as_bytes(),
    )?;
    Ok(key)
}

/// The key kept under the app's old name, taken out of it.
fn old_keystore_key() -> Option<SecretKey> {
    let old = keyring::Entry::new(OLD_KEYSTORE_SERVICE, KEYSTORE_ACCOUNT).ok()?;
    let bytes = <[u8; 32]>::try_from(old.get_secret().ok()?.as_slice()).ok()?;
    let _ = old.delete_credential();
    Some(SecretKey::from_bytes(&bytes))
}

fn read_key_file(file: &Path) -> Result<Option<SecretKey>> {
    match fs::read_to_string(file) {
        Ok(text) => {
            let bytes = data_encoding::HEXLOWER
                .decode(text.trim().as_bytes())
                .ok()
                .and_then(|b| <[u8; 32]>::try_from(b.as_slice()).ok())
                .with_context(|| format!("{} is damaged", file.display()))?;
            Ok(Some(SecretKey::from_bytes(&bytes)))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", file.display())),
    }
}

/// Writes `bytes` to `path` through a temporary file, readable by this user only.
fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&tmp)
        .with_context(|| format!("cannot write {}", tmp.display()))?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_key_and_the_book() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("identity.key");
        let key = identity(&file, false).unwrap();
        assert_eq!(identity(&file, false).unwrap().public(), key.public());

        let path = dir.path().join("contacts.json");
        let mut book = Book::load(&path).unwrap();
        let friend = SecretKey::generate().public();
        book.add(Contact {
            id: friend,
            name: "Kari".into(),
            addrs: vec!["192.168.1.20:40000".parse().unwrap()],
            paired_at: 1,
            last_seen: 1,
        });
        book.add(Contact {
            id: friend,
            name: "ignored".into(),
            addrs: vec!["192.168.1.21:40000".parse().unwrap()],
            paired_at: 2,
            last_seen: 2,
        });
        book.save(&path).unwrap();
        let again = Book::load(&path).unwrap();
        assert_eq!(again.contacts.len(), 1);
        assert_eq!(again.contacts[0].name, "Kari");
        assert_eq!(again.contacts[0].addrs[0].to_string(), "192.168.1.21:40000");
        assert!((20000..60000).contains(&new_port()));
    }
}
