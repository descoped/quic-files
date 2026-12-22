//! What is offered: the files, with their sizes and BLAKE3 hashes, by path relative to what was shared.

use std::{
    fs::{File, Metadata},
    io::Read,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use quicfiles_core::{
    chosen::Chosen,
    pinned::{Folder, Pinned},
};
use serde::{Deserialize, Serialize};

use crate::wire;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    /// Relative, with `/` between parts; for a single file, just its name.
    pub path: String,
    pub size: u64,
    /// BLAKE3, as hex.
    pub hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// The name of what was shared: the file's name, or the folder's.
    pub name: String,
    /// True when a folder was shared: the files go into a folder of this name.
    pub folder: bool,
    pub files: Vec<FileEntry>,
}

impl Manifest {
    pub fn total(&self) -> u64 {
        self.files
            .iter()
            .fold(0, |sum, f| sum.saturating_add(f.size))
    }

    /// Lists `path` (a file, or every regular file in a folder; symbolic links and `.DS_Store` are left
    /// out) and hashes each file. `include`, for a folder, limits it to those relative paths. Returns the
    /// manifest and each file pinned: only that very file is sent later, never what is at its path then.
    pub fn read(path: &Path, include: &[PathBuf]) -> Result<(Manifest, Vec<Pinned>)> {
        let meta =
            std::fs::metadata(path).with_context(|| format!("cannot read {}", path.display()))?;
        let name = path
            .file_name()
            .context("the path has no name")?
            .to_string_lossy()
            .into_owned();
        let mut files = Vec::new();
        let mut sources = Vec::new();
        if meta.is_file() {
            if !include.is_empty() {
                bail!("a part can be chosen only from a folder");
            }
            let (pinned, hash) = pin_and_hash(path)?;
            files.push(FileEntry {
                path: name.clone(),
                size: pinned.len,
                hash,
            });
            sources.push(pinned);
        } else {
            let chosen = Chosen::new(include)?;
            chosen.check_in(path)?;
            // Opened before the listing, and every file from it down, through the folders inside it only.
            let folder =
                Folder::open(path).with_context(|| format!("cannot read {}", path.display()))?;
            let mut walk = Vec::new();
            collect(path, Path::new(""), &chosen, &mut walk)?;
            check_length(walk.iter().map(|(rel, seen)| (rel.as_path(), seen.len())))?;
            for (rel, seen) in walk {
                let (pinned, hash) = pin_and_hash_seen(&folder, &rel, &seen)?;
                files.push(FileEntry {
                    path: offered_path(&rel),
                    size: pinned.len,
                    hash,
                });
                sources.push(pinned);
            }
            if files.is_empty() {
                bail!("there is no file to send in {}", path.display());
            }
        }
        Ok((
            Manifest {
                name,
                folder: meta.is_dir(),
                files,
            },
            sources,
        ))
    }

    /// Checks what a sender offered before anything is written: every path must stay inside the folder it
    /// is saved to, and appear once. A sender is trusted with files, never with where they go.
    pub fn check(&self) -> Result<()> {
        if !is_plain_name(&self.name) {
            bail!("the offer has an unsafe name: {:?}", self.name);
        }
        // Sizes that add up past what a number holds would wrap round to a few bytes: a tiny offer to the
        // eye, and one that passes the check for free space.
        if self
            .files
            .iter()
            .try_fold(0u64, |sum, f| sum.checked_add(f.size))
            .is_none()
        {
            bail!("the offer is larger than any disk");
        }
        let mut seen = std::collections::HashSet::new();
        for f in &self.files {
            let parts: Vec<&str> = f.path.split('/').collect();
            if parts.iter().any(|p| !is_plain_name(p)) || (!self.folder && parts.len() != 1) {
                bail!("the offer has an unsafe path: {:?}", f.path);
            }
            if !seen.insert(f.path.to_lowercase()) {
                bail!("the offer names {:?} twice", f.path);
            }
            if f.hash.len() != 64 || !f.hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                bail!("the offer has a bad checksum for {:?}", f.path);
            }
        }
        Ok(())
    }
}

/// A path as it is offered: with `/` between its parts on every system.
fn offered_path(rel: &Path) -> String {
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Refuses a list of files (path and size) that the recipient would refuse as too long a message: here, before
/// anything is hashed, and with the reason.
fn check_length<'a>(files: impl Iterator<Item = (&'a Path, u64)>) -> Result<()> {
    // Beside the files, the message has the names and addresses.
    const BESIDE: usize = 64 << 10;
    let mut left = wire::MAX_MESSAGE as usize - BESIDE;
    for (rel, size) in files {
        let entry = serde_json::to_vec(&FileEntry {
            path: offered_path(rel),
            size,
            hash: "0".repeat(64),
        })?;
        // And the comma after it.
        left = left.checked_sub(entry.len() + 1).context(
            "there are too many files in the folder for one direct transfer; send it in parts, or as a zip",
        )?;
    }
    Ok(())
}

/// A single path part that cannot climb out of, or around, the folder it is put in, on any of the three
/// systems: on Windows a device name such as `CON` or `NUL` opens a device, not a file, and a trailing dot
/// or space is dropped, so two offered names could land on one file.
fn is_plain_name(s: &str) -> bool {
    const DEVICES: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    let stem = s.split('.').next().unwrap_or_default().trim_end();
    !s.is_empty()
        && s != "."
        && s != ".."
        && !s.ends_with(['.', ' '])
        && !s.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|', '\0'])
        && !s.chars().any(char::is_control)
        && !DEVICES.iter().any(|d| d.eq_ignore_ascii_case(stem))
}

/// Every chosen regular file under `rel`, by path relative to the shared folder, in name order, with what
/// the listing saw of it.
fn collect(
    root: &Path,
    rel: &Path,
    chosen: &Chosen,
    out: &mut Vec<(PathBuf, Metadata)>,
) -> Result<()> {
    let dir = root.join(rel);
    let mut entries: Vec<_> = std::fs::read_dir(&dir)
        .with_context(|| format!("cannot read {}", dir.display()))?
        .collect::<std::io::Result<_>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let kind = entry.file_type()?;
        let child = rel.join(entry.file_name());
        if kind.is_dir() && chosen.enters(&child) {
            collect(root, &child, chosen, out)?;
        } else if kind.is_file() && entry.file_name() != ".DS_Store" && chosen.holds(&child) {
            // The entry itself, not what a link points at.
            out.push((child, entry.metadata()?));
        }
    }
    Ok(())
}

/// Pins the file at `path` and hashes it, from the same open file: the hash is of the file pinned.
fn pin_and_hash(path: &Path) -> Result<(Pinned, String)> {
    let (pinned, file) =
        Pinned::open(path).with_context(|| format!("cannot read {}", path.display()))?;
    let hash = hash_reader(file)?;
    Ok((pinned, hash))
}

/// [`pin_and_hash`] for the file at `rel` in a shared folder, as the listing saw it (`seen`): something
/// put at its path since, or on the way to it (a link to a file or folder elsewhere, a FIFO), is refused,
/// not followed or waited on.
fn pin_and_hash_seen(folder: &Folder, rel: &Path, seen: &Metadata) -> Result<(Pinned, String)> {
    let (pinned, file) = Pinned::open_seen(folder, rel, seen)
        .with_context(|| format!("cannot read {}", folder.path().join(rel).display()))?;
    let hash = hash_reader(file)?;
    Ok((pinned, hash))
}

pub fn hash_file(path: &Path) -> Result<String> {
    hash_reader(File::open(path).with_context(|| format!("cannot read {}", path.display()))?)
}

fn hash_reader(mut file: File) -> Result<String> {
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str) -> FileEntry {
        FileEntry {
            path: path.into(),
            size: 1,
            hash: "0".repeat(64),
        }
    }

    /// Sizes a sender made up to add past what a number can hold would wrap round to a few bytes: the offer
    /// would look tiny and pass the free-space check. Such an offer is refused, and counting it never fails.
    /// What passes fits the message the recipient reads, and one file more than that is refused.
    #[test]
    fn a_list_too_long_for_the_recipient_is_refused_before_hashing() {
        let paths: Vec<PathBuf> = (0..200_000)
            .map(|n| {
                PathBuf::from(format!(
                    "2026/december/a \"quoted\" folder/photo {n:06}.jpeg"
                ))
            })
            .collect();
        let fits =
            |n: usize| check_length(paths[..n].iter().map(|p| (p.as_path(), u64::MAX))).is_ok();
        let most = (0..=paths.len())
            .collect::<Vec<_>>()
            .partition_point(|n| fits(*n))
            - 1;
        assert!((90_000..150_000).contains(&most), "{most}");

        let files = paths[..most]
            .iter()
            .map(|p| FileEntry {
                path: offered_path(p),
                size: u64::MAX,
                hash: "0".repeat(64),
            })
            .collect();
        let name = "x".repeat(255);
        let manifest = Manifest {
            name,
            folder: true,
            files,
        };
        let length = serde_json::to_vec(&manifest).unwrap().len();
        let max = wire::MAX_MESSAGE as usize;
        assert!(length < max && length > max - (128 << 10), "{length}");
    }

    #[test]
    fn refuses_sizes_that_add_up_past_any_disk() {
        let mut huge = entry("a.bin");
        huge.size = u64::MAX;
        let m = Manifest {
            name: "Trip".into(),
            folder: true,
            files: vec![huge, entry("b.bin")],
        };
        assert!(m.check().is_err(), "the sizes wrap round");
        assert_eq!(m.total(), u64::MAX);
    }

    /// A part can be chosen only from a folder, as for a link: a single file with a part chosen is refused,
    /// not sent whole.
    #[test]
    fn a_part_of_a_single_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("secret.pdf");
        std::fs::write(&file, "secret").unwrap();
        let err = Manifest::read(&file, &[PathBuf::from("readme.txt")]).unwrap_err();
        assert!(err.to_string().contains("only from a folder"), "{err}");
        Manifest::read(&file, &[]).unwrap();
    }

    /// A file of a shared folder swapped, after the folder was listed, for a link to a file elsewhere is not
    /// followed, and one swapped for a FIFO is not waited on for ever.
    #[cfg(unix)]
    #[test]
    fn a_file_swapped_after_the_listing_is_not_followed_nor_waited_on() {
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("private.key");
        std::fs::write(&outside, "secret").unwrap();
        let trip = dir.path().join("Trip");
        std::fs::create_dir(&trip).unwrap();
        let photo = trip.join("photo.jpg");
        std::fs::write(&photo, "photo").unwrap();
        let folder = Folder::open(&trip).unwrap();
        let rel = Path::new("photo.jpg");
        let seen = std::fs::symlink_metadata(&photo).unwrap();
        pin_and_hash_seen(&folder, rel, &seen).unwrap();

        std::fs::remove_file(&photo).unwrap();
        std::os::unix::fs::symlink(&outside, &photo).unwrap();
        assert!(
            pin_and_hash_seen(&folder, rel, &seen).is_err(),
            "the link was followed"
        );

        std::fs::remove_file(&photo).unwrap();
        let made = std::process::Command::new("mkfifo").arg(&photo).status();
        assert!(made.unwrap().success());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(pin_and_hash_seen(&folder, Path::new("photo.jpg"), &seen).is_err());
        });
        let refused = rx.recv_timeout(std::time::Duration::from_secs(5));
        assert_eq!(refused, Ok(true), "the FIFO was waited on");
    }

    #[test]
    fn refuses_offers_that_would_write_outside_the_folder() {
        for bad in [
            "../evil",
            "a/../../evil",
            "/etc/passwd",
            "a\\..\\evil",
            "C:evil",
            "a//b",
            "",
            "NUL",
            "con.txt",
            "a/LPT1",
            "trailing.",
            "trailing ",
            "what?",
            "a|b",
        ] {
            let m = Manifest {
                name: "Trip".into(),
                folder: true,
                files: vec![entry(bad)],
            };
            assert!(m.check().is_err(), "{bad:?} was let through");
        }
        let twice = Manifest {
            name: "Trip".into(),
            folder: true,
            files: vec![entry("a.jpg"), entry("A.jpg")],
        };
        assert!(twice.check().is_err());
        let fine = Manifest {
            name: "Trip".into(),
            folder: true,
            files: vec![entry("day 1/a.jpg"), entry("notes.txt")],
        };
        fine.check().unwrap();
        let bad_name = Manifest {
            name: "..".into(),
            folder: true,
            files: vec![entry("a")],
        };
        assert!(bad_name.check().is_err());
    }
}
