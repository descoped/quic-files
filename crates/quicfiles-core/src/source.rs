//! What is shared: a file as it is, or a folder zipped into a temporary file first.
//!
//! A folder is zipped before the link is shown, not while it downloads, so the download has a known size,
//! can resume after a dropped connection and has a checksum.

use std::{
    fs::File,
    io::{BufWriter, Read},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use tempfile::TempPath;
use walkdir::WalkDir;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use crate::{
    chosen::Chosen,
    pinned::{Folder, Pinned},
    util::hex,
};

pub struct Source {
    /// The file that goes out: the one shared, or the zip of a folder. Only that very file is ever sent,
    /// even if something else is put at its path later.
    pub file: Pinned,
    /// The name the recipient's browser saves the file as.
    pub name: String,
    pub len: u64,
    /// Number of files, when a folder was zipped.
    pub zipped_files: Option<usize>,
    /// The zip of a folder, deleted when this is dropped. Only its path is kept: an open file would hold
    /// the zip's disk space after `delete_zip`, for as long as the share is.
    _temp: Option<TempPath>,
}

impl Source {
    /// Shares `path` as it is, or, for a folder, zips it into a temporary file in `scratch`: all of it, or
    /// only the paths in `include`, which are relative to the folder.
    pub fn prepare(path: &Path, scratch: &Path, include: &[PathBuf]) -> Result<Source> {
        let meta =
            std::fs::metadata(path).with_context(|| format!("cannot read {}", path.display()))?;
        let base = path
            .file_name()
            .context("the path has no file name")?
            .to_string_lossy()
            .into_owned();

        if meta.is_file() {
            if !include.is_empty() {
                anyhow::bail!("a part can be chosen only from a folder");
            }
            let (file, _) =
                Pinned::open(path).with_context(|| format!("cannot read {}", path.display()))?;
            return Ok(Source {
                name: base,
                len: file.len,
                file,
                zipped_files: None,
                _temp: None,
            });
        }
        if !meta.is_dir() {
            anyhow::bail!("{} is neither a file nor a folder", path.display());
        }

        let chosen = Chosen::new(include)?;
        chosen.check_in(path)?;
        // The zip is at most about as large as the files (most of them, photos and video, do not shrink):
        // refuse at once, rather than fill the disk and fail half way.
        let needed = chosen_bytes(path, &chosen)?;
        if let Ok(free) = fs4::available_space(scratch) {
            let margin = (needed / 50).max(MARGIN);
            if free < needed.saturating_add(margin) {
                anyhow::bail!(
                    "not enough free space for the zip: it needs about {} and {} has {} free",
                    crate::util::human_size(needed + margin),
                    scratch.display(),
                    crate::util::human_size(free)
                );
            }
        }
        let temp = tempfile::Builder::new()
            .prefix("share-")
            .suffix(".zip")
            .tempfile_in(scratch)
            .with_context(|| format!("cannot create a zip in {}", scratch.display()))?;
        let files = zip_folder(path, &base, &chosen, temp.as_file())?;
        let temp = temp.into_temp_path();
        if files == 0 {
            anyhow::bail!("there is no file to share in what was chosen");
        }
        let (file, _) = Pinned::open(&temp)?;
        Ok(Source {
            name: format!("{base}.zip"),
            len: file.len,
            file,
            zipped_files: Some(files),
            _temp: Some(temp),
        })
    }
}

impl Source {
    /// Deletes the zip of a folder now, rather than when the last download lets go of it. A download still
    /// reading it keeps its open file; nothing new can open it.
    pub fn delete_zip(&self) {
        if self._temp.is_some() {
            let _ = std::fs::remove_file(&self.file.path);
        }
    }
}

/// Space left free on the disk beyond the zip, at the least.
const MARGIN: u64 = 512 << 20;

/// The bytes of the files that go into the zip.
fn chosen_bytes(dir: &Path, chosen: &Chosen) -> Result<u64> {
    let mut total = 0u64;
    for entry in walk(dir, chosen) {
        let entry = entry.with_context(|| format!("cannot read inside {}", dir.display()))?;
        if entry.file_type().is_file() && entry.file_name() != ".DS_Store" {
            total = total.saturating_add(entry.metadata()?.len());
        }
    }
    Ok(total)
}

/// The entries under `dir` that go into the zip, symbolic links as they are (not followed): what was
/// chosen, and the folders on the way to it.
fn walk<'a>(
    dir: &'a Path,
    chosen: &'a Chosen,
) -> impl Iterator<Item = std::result::Result<walkdir::DirEntry, walkdir::Error>> + 'a {
    WalkDir::new(dir)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(move |e| {
            e.path().strip_prefix(dir).is_ok_and(|rel| {
                rel.as_os_str().is_empty()
                    || if e.file_type().is_dir() {
                        chosen.enters(rel)
                    } else {
                        chosen.holds(rel)
                    }
            })
        })
}

/// Writes the regular files under `dir` (all, or those in `include`) into a zip, inside a top folder named
/// `top`. Symbolic links are skipped, so nothing outside the folder can end up in the archive, and so are
/// `.DS_Store` files.
fn zip_folder(dir: &Path, top: &str, chosen: &Chosen, out: &File) -> Result<usize> {
    let mut zip = ZipWriter::new(BufWriter::new(out));
    let mut files = 0;
    // Every file is opened from here down, through the folders inside it only.
    let folder = Folder::open(dir).with_context(|| format!("cannot read {}", dir.display()))?;
    for entry in walk(dir, chosen) {
        let entry = entry.with_context(|| format!("cannot read inside {}", dir.display()))?;
        let rel = entry.path().strip_prefix(dir)?;
        let name = std::iter::once(top.to_owned())
            .chain(
                rel.components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned()),
            )
            .collect::<Vec<_>>()
            .join("/");
        let kind = entry.file_type();
        if kind.is_dir() {
            zip.add_directory(name, SimpleFileOptions::default())?;
        } else if kind.is_file() && entry.file_name() != ".DS_Store" {
            // The entry itself, not what a link points at: the walk does not follow links.
            let seen = entry.metadata()?;
            let size = seen.len();
            let options = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Deflated)
                .large_file(size >= u32::MAX as u64);
            // A file, or a folder on the way to it, swapped for a link after the walk saw it, or while the
            // walk went into it, would lead to a file from outside the folder: it is reached only through
            // the folders inside it (`Folder`), and on Unix it has to be the very file the walk saw.
            let mut file = folder
                .open_file(rel)
                .with_context(|| format!("cannot read {}", entry.path().display()))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt as _;
                use walkdir::os::unix::MetadataExt as _;
                let opened = file.metadata()?;
                if (opened.dev(), opened.ino()) != (seen.dev(), seen.ino()) {
                    anyhow::bail!(
                        "{} changed while the folder was zipped, so nothing is shared",
                        entry.path().display()
                    );
                }
            }
            zip.start_file(name, options)?;
            std::io::copy(&mut file, &mut zip)?;
            files += 1;
        }
    }
    zip.finish()?;
    Ok(files)
}

/// The SHA-256 of the file that goes out, read from that very file.
pub fn sha256(source: &Pinned) -> Result<String> {
    let mut file = source.reopen()?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder swapped for a link to a folder elsewhere after the walk saw it: the zip is refused, and
    /// nothing from elsewhere goes into it.
    #[cfg(unix)]
    #[test]
    fn a_folder_swapped_for_a_link_puts_nothing_from_elsewhere_in_the_zip() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("Trip");
        let private = dir.path().join("private");
        std::fs::create_dir_all(root.join("day 1"))?;
        std::fs::create_dir_all(&private)?;
        std::fs::write(root.join("day 1/a.txt"), "hello")?;
        std::fs::write(private.join("a.txt"), "SECRET")?;
        // As if swapped between the listing and the opening: the walk below sees a link, not a folder,
        // and leaves it out; the folder itself refuses to open a file through it.
        std::fs::rename(root.join("day 1"), root.join("old"))?;
        std::os::unix::fs::symlink(&private, root.join("day 1"))?;
        let folder = Folder::open(&root)?;
        assert!(folder.open_file(Path::new("day 1/a.txt")).is_err());
        let source = Source::prepare(&root, dir.path(), &[])?;
        let mut archive = zip::ZipArchive::new(File::open(&source.file.path)?)?;
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i)?;
            let mut text = String::new();
            std::io::Read::read_to_string(&mut entry, &mut text)?;
            assert_ne!(text, "SECRET", "{:?}", entry.name());
        }
        Ok(())
    }

    #[test]
    fn zips_a_folder_without_symlinks() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("Trip");
        std::fs::create_dir_all(root.join("day 1"))?;
        std::fs::write(root.join("day 1/a.txt"), "hello")?;
        std::fs::write(root.join("b.txt"), "world")?;
        std::fs::write(root.join(".DS_Store"), "junk")?;
        #[cfg(unix)]
        std::os::unix::fs::symlink("/etc/hosts", root.join("link"))?;

        let source = Source::prepare(&root, dir.path(), &[])?;
        assert_eq!(source.name, "Trip.zip");
        assert_eq!(source.zipped_files, Some(2));

        let mut archive = zip::ZipArchive::new(File::open(&source.file.path)?)?;
        let mut names = archive
            .file_names()
            .map(|n| n.map(|n| n.into_owned()))
            .collect::<Result<Vec<_>, _>>()?;
        names.sort();
        assert_eq!(
            names,
            ["Trip/", "Trip/b.txt", "Trip/day 1/", "Trip/day 1/a.txt"]
        );
        let mut text = String::new();
        archive
            .by_name("Trip/day 1/a.txt")?
            .read_to_string(&mut text)?;
        assert_eq!(text, "hello");
        Ok(())
    }

    #[test]
    fn zips_only_what_was_chosen() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("Trip");
        std::fs::create_dir_all(root.join("day 1/raw"))?;
        std::fs::create_dir_all(root.join("day 2"))?;
        std::fs::write(root.join("day 1/a.jpg"), "a")?;
        std::fs::write(root.join("day 1/raw/a.dng"), "raw")?;
        std::fs::write(root.join("day 2/b.jpg"), "b")?;
        std::fs::write(root.join("notes.txt"), "n")?;

        let include = [PathBuf::from("day 1/raw"), PathBuf::from("notes.txt")];
        let source = Source::prepare(&root, dir.path(), &include)?;
        assert_eq!(source.zipped_files, Some(2));
        let archive = zip::ZipArchive::new(File::open(&source.file.path)?)?;
        let mut names = archive
            .file_names()
            .map(|n| n.map(|n| n.into_owned()))
            .collect::<Result<Vec<_>, _>>()?;
        names.sort();
        assert_eq!(
            names,
            [
                "Trip/",
                "Trip/day 1/",
                "Trip/day 1/raw/",
                "Trip/day 1/raw/a.dng",
                "Trip/notes.txt"
            ]
        );

        for bad in ["../secret", "/etc/hosts", "missing.txt"] {
            assert!(
                Source::prepare(&root, dir.path(), &[PathBuf::from(bad)]).is_err(),
                "{bad}"
            );
        }
        Ok(())
    }

    /// Once a folder's share has ended, its zip gives its disk space back at once, though the share is still
    /// held while the tunnel lingers (up to an hour): nothing keeps the deleted zip open.
    #[cfg(unix)]
    #[test]
    fn a_deleted_zip_is_not_held_open() -> Result<()> {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("Trip");
        std::fs::create_dir_all(&root)?;
        std::fs::write(root.join("a.txt"), "hello")?;
        let source = Source::prepare(&root, dir.path(), &[])?;
        let zip = std::fs::metadata(&source.file.path)?;

        source.delete_zip();
        assert!(!source.file.path.exists());
        // An open file of this process that is the zip: same disk and inode, and no name left. Opened again
        // through /dev/fd, as macOS reports its own device for the path itself.
        let open = std::fs::read_dir("/dev/fd")?
            .flatten()
            .filter_map(|fd| File::open(fd.path()).and_then(|f| f.metadata()).ok())
            .filter(|m| m.dev() == zip.dev() && m.ino() == zip.ino() && m.nlink() == 0)
            .count();
        assert_eq!(open, 0, "the deleted zip is still open");
        Ok(())
    }

    #[test]
    fn known_checksum() -> Result<()> {
        let file = tempfile::NamedTempFile::new()?;
        std::fs::write(file.path(), "abc")?;
        assert_eq!(
            sha256(&Pinned::open(file.path())?.0)?,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        Ok(())
    }
}
