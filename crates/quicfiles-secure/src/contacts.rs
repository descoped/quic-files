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
    let entry = |service| {
        keystore
            .then(|| keyring::Entry::new(service, KEYSTORE_ACCOUNT).ok())
            .flatten()
    };
    identity_from(file, entry(KEYSTORE_SERVICE), entry(OLD_KEYSTORE_SERVICE))
}

/// One secret in the system's keystore. The tests have their own, and never touch the real one.
trait Entry {
    fn get(&self) -> keyring::Result<Vec<u8>>;
    fn set(&self, secret: &[u8]) -> keyring::Result<()>;
    fn delete(&self) -> keyring::Result<()>;
}

impl Entry for keyring::Entry {
    fn get(&self) -> keyring::Result<Vec<u8>> {
        self.get_secret()
    }

    fn set(&self, secret: &[u8]) -> keyring::Result<()> {
        self.set_secret(secret)
    }

    fn delete(&self) -> keyring::Result<()> {
        self.delete_credential()
    }
}

/// [`identity`], with the keystore's entry and the one under the app's old name. Contacts know this machine by
/// its key, so a key is taken out of one place only once it is kept in another.
fn identity_from<E: Entry>(file: &Path, entry: Option<E>, old: Option<E>) -> Result<SecretKey> {
    let mut moving = None;
    if let Some(entry) = entry {
        match entry.get() {
            Ok(bytes) => {
                if let Some(key) = as_key(&bytes) {
                    return Ok(key);
                }
            }
            // A key kept under the app's old name, or in the file before the keystore was there, moves into it.
            Err(keyring::Error::NoEntry) => match old.as_ref().map(Entry::get) {
                // The old entry is there but cannot be read now (a locked keystore, say): another key stored
                // under the new name would take its place for good, so nothing is stored there yet.
                Some(Err(e)) if !matches!(e, keyring::Error::NoEntry) => {}
                found => {
                    let from_old = found.and_then(Result::ok).and_then(|bytes| as_key(&bytes));
                    let key = match &from_old {
                        Some(key) => key.clone(),
                        None => read_key_file(file)?.unwrap_or_else(SecretKey::generate),
                    };
                    if entry.set(&key.to_bytes()).is_ok() {
                        if let (Some(_), Some(old)) = (from_old, old) {
                            let _ = old.delete();
                        }
                        let _ = fs::remove_file(file);
                        return Ok(key);
                    }
                    moving = Some(key);
                }
            },
            Err(_) => {}
        }
    }
    if let Some(key) = read_key_file(file)? {
        return Ok(key);
    }
    let key = moving.unwrap_or_else(SecretKey::generate);
    write_private(
        file,
        data_encoding::HEXLOWER.encode(&key.to_bytes()).as_bytes(),
    )?;
    Ok(key)
}

fn as_key(bytes: &[u8]) -> Option<SecretKey> {
    <[u8; 32]>::try_from(bytes)
        .ok()
        .map(|bytes| SecretKey::from_bytes(&bytes))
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
    use std::cell::{Cell, RefCell};

    /// A keystore entry in memory, which can be made to refuse.
    #[derive(Default)]
    struct Kept {
        secret: RefCell<Option<Vec<u8>>>,
        unreadable: Cell<bool>,
        unwritable: Cell<bool>,
    }

    impl Kept {
        fn holding(key: &SecretKey) -> Kept {
            Kept {
                secret: RefCell::new(Some(key.to_bytes().to_vec())),
                ..Kept::default()
            }
        }

        fn key(&self) -> Option<iroh::PublicKey> {
            let secret = self.secret.borrow();
            Some(as_key(secret.as_deref()?).unwrap().public())
        }
    }

    impl Entry for &Kept {
        fn get(&self) -> keyring::Result<Vec<u8>> {
            if self.unreadable.get() {
                return Err(keyring::Error::NoStorageAccess("locked".into()));
            }
            self.secret.borrow().clone().ok_or(keyring::Error::NoEntry)
        }

        fn set(&self, secret: &[u8]) -> keyring::Result<()> {
            if self.unwritable.get() {
                return Err(keyring::Error::NoStorageAccess("locked".into()));
            }
            *self.secret.borrow_mut() = Some(secret.to_vec());
            Ok(())
        }

        fn delete(&self) -> keyring::Result<()> {
            self.secret.take().map(drop).ok_or(keyring::Error::NoEntry)
        }
    }

    /// The key kept under the app's old name moves to the new one, and stays this machine's key when the new
    /// entry cannot be written: contacts know the machine by it.
    #[test]
    fn the_key_under_the_old_name_is_never_lost() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("identity.key");
        let key = SecretKey::generate();
        let (new, old) = (Kept::default(), Kept::holding(&key));
        let identity = || {
            identity_from(&file, Some(&new), Some(&old))
                .unwrap()
                .public()
        };

        // The new entry refuses: the key is still this machine's, now and the next time.
        new.unwritable.set(true);
        assert_eq!(identity(), key.public());
        assert_eq!(identity(), key.public());
        assert_eq!(old.key(), Some(key.public()), "taken out too early");

        // Also when the old one cannot be read any more.
        old.unreadable.set(true);
        assert_eq!(identity(), key.public());

        // Once the new entry takes it, it is there and nowhere else.
        old.unreadable.set(false);
        new.unwritable.set(false);
        assert_eq!(identity(), key.public());
        assert_eq!(new.key(), Some(key.public()));
        assert_eq!(old.key(), None);
        assert!(!file.exists());
        assert_eq!(identity(), key.public());
    }

    /// An old entry that cannot be read this time is not taken for none: no other key takes its place in the
    /// keystore, and the machine has its own key again once the entry can be read.
    #[test]
    fn an_old_key_that_cannot_be_read_now_is_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("identity.key");
        let key = SecretKey::generate();
        let (new, old) = (Kept::default(), Kept::holding(&key));
        old.unreadable.set(true);
        identity_from(&file, Some(&new), Some(&old)).unwrap();
        assert_eq!(new.key(), None, "another key took its place");
        old.unreadable.set(false);
        let again = identity_from(&file, Some(&new), Some(&old)).unwrap();
        assert_eq!(again.public(), key.public());
        assert_eq!(new.key(), Some(key.public()));
    }

    #[test]
    fn keeps_the_key_and_the_book() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("identity.key");
        let key = identity(&file, false).unwrap();
        assert_eq!(identity(&file, false).unwrap().public(), key.public());

        let path = dir.path().join("contacts.json");
        let mut book = Book::load(&path).unwrap();
        let other = SecretKey::generate().public();
        book.add(Contact {
            id: other,
            name: "Kari".into(),
            addrs: vec!["192.168.1.20:40000".parse().unwrap()],
            paired_at: 1,
            last_seen: 1,
        });
        book.add(Contact {
            id: other,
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
