//! What is offered: the files, with their sizes and BLAKE3 hashes, by path relative to what was shared.

use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use quicfiles_core::{chosen::Chosen, pinned::Pinned};
use serde::{Deserialize, Serialize};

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
        self.files.iter().map(|f| f.size).sum()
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
            let mut walk = Vec::new();
            collect(path, Path::new(""), &chosen, &mut walk)?;
            for rel in walk {
                let (pinned, hash) = pin_and_hash(&path.join(&rel))?;
                files.push(FileEntry {
                    path: rel
                        .components()
                        .map(|c| c.as_os_str().to_string_lossy())
                        .collect::<Vec<_>>()
                        .join("/"),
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

/// Every chosen regular file under `rel`, by path relative to the shared folder, in name order.
fn collect(root: &Path, rel: &Path, chosen: &Chosen, out: &mut Vec<PathBuf>) -> Result<()> {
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
            out.push(child);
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
