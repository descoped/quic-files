//! What was chosen is what goes out. A shared file is read when it is chosen and again, by its path, each
//! time it is sent: a transfer key may wait for hours and a link may live for weeks. Meanwhile something could put
//! another thing at that path, such as a link to a private file elsewhere: another program, another user who
//! can write in the folder, or someone else's change that a synced folder brings in. Following the path then
//! would send that file instead.
//!
//! So a file is pinned when it is chosen: not only its path, but which file on disk it is, how long it is
//! and when it was last written. Opening it again checks that it is still that very file, with that length,
//! unwritten since, and refuses anything else. A file written in place while it is sent (a disk image, a
//! database, tags rewritten) would otherwise reach the recipient as old pieces and new spliced together.

use std::{
    fs::{File, Metadata},
    io,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pinned {
    pub path: PathBuf,
    pub len: u64,
    id: FileId,
    /// When it was last written; None where the file system keeps no such time.
    modified: Option<SystemTime>,
}

impl Pinned {
    /// Opens the regular file at `path` and pins it. The open file is returned too, so that what is read
    /// from it now (a checksum) is of the file pinned.
    pub fn open(path: &Path) -> io::Result<(Pinned, File)> {
        Pinned::pin(path, File::open(path)?)
    }

    /// [`Pinned::open`] for a file a folder's listing found, by what the listing saw of it (`seen`: the
    /// entry itself, not where a link leads). On Unix a symbolic link put at the path since is refused, not
    /// followed; a FIFO is not waited on; and it has to be the very file listed. (On Windows a link needs
    /// privilege or Developer Mode, and this is not checked.)
    pub fn open_seen(path: &Path, seen: &Metadata) -> io::Result<(Pinned, File)> {
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::custom_flags(
            &mut options,
            libc::O_NOFOLLOW | libc::O_NONBLOCK,
        );
        let (pinned, file) = Pinned::pin(path, options.open(path)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            if pinned.id != FileId(seen.dev(), seen.ino()) {
                return Err(io::Error::other(format!(
                    "{} changed while the folder was read",
                    path.display()
                )));
            }
        }
        #[cfg(not(unix))]
        let _ = seen;
        Ok((pinned, file))
    }

    fn pin(path: &Path, file: File) -> io::Result<(Pinned, File)> {
        let meta = file.metadata()?;
        if !meta.is_file() {
            return Err(io::Error::other(format!(
                "{} is not a regular file",
                path.display()
            )));
        }
        let pinned = Pinned {
            path: path.to_owned(),
            len: meta.len(),
            id: FileId::of(&file, &meta)?,
            modified: meta.modified().ok(),
        };
        Ok((pinned, file))
    }

    /// Opens the file again, if it is still the file pinned and as long as it was; else an error, and
    /// nothing is read. Anything else at the path is an error of kind `Other`; nothing there, `NotFound`.
    pub fn reopen(&self) -> io::Result<File> {
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        // A FIFO put at the path is not waited on: it is refused below, as anything but the file pinned is.
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NONBLOCK);
        let file = options.open(&self.path)?;
        let meta = file.metadata()?;
        if !meta.is_file()
            || FileId::of(&file, &meta)? != self.id
            || meta.len() != self.len
            || meta.modified().ok() != self.modified
        {
            return Err(io::Error::other(format!(
                "{} changed since it was chosen, so it is not sent",
                self.path.display()
            )));
        }
        Ok(file)
    }

    /// [`Pinned::reopen`], off the async runtime's threads.
    pub async fn reopen_async(&self) -> io::Result<tokio::fs::File> {
        let pinned = self.clone();
        tokio::task::spawn_blocking(move || pinned.reopen())
            .await
            .map_err(io::Error::other)?
            .map(tokio::fs::File::from_std)
    }
}

/// Which file on disk an open file is: its device and inode on Unix, its volume and file number on Windows.
/// (Not the time it was created: Windows gives a file made where one was just deleted the old one's time.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileId(u64, u64);

impl FileId {
    #[cfg(unix)]
    fn of(_: &File, meta: &Metadata) -> io::Result<FileId> {
        use std::os::unix::fs::MetadataExt;
        Ok(FileId(meta.dev(), meta.ino()))
    }

    #[cfg(windows)]
    fn of(file: &File, _: &Metadata) -> io::Result<FileId> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
        };
        // SAFETY: the handle is the open file's, and lives as long as `file`; the struct is plain data
        // that the call fills in.
        let info = unsafe {
            let mut info: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
            if GetFileInformationByHandle(file.as_raw_handle(), &mut info) == 0 {
                return Err(io::Error::last_os_error());
            }
            info
        };
        Ok(FileId(
            u64::from(info.dwVolumeSerialNumber),
            (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn opens_only_the_file_that_was_chosen() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let photo = dir.path().join("photo.jpg");
        std::fs::write(&photo, "photo")?;
        // Kept open, so the file system cannot give its number to the files below.
        let (pinned, _kept) = Pinned::open(&photo)?;
        assert_eq!(pinned.len, 5);
        pinned.reopen()?;

        // A private file elsewhere, linked in where the photo was.
        let secret = dir.path().join("secret.key");
        std::fs::write(&secret, "key!!")?;
        std::fs::remove_file(&photo)?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(&secret, &photo)?;
        #[cfg(not(unix))]
        std::fs::copy(&secret, &photo)?;
        assert!(
            pinned.reopen().is_err(),
            "a file put in its place was opened"
        );

        // Another file of the same length moved in over it.
        let other = dir.path().join("other.jpg");
        std::fs::write(&other, "other")?;
        std::fs::remove_file(&photo)?;
        std::fs::rename(&other, &photo)?;
        assert!(pinned.reopen().is_err());

        // A folder is not a file to share.
        assert!(Pinned::open(dir.path()).is_err());
        Ok(())
    }

    /// A file of a folder is opened only as the listing saw it: not through a link put in its place, not
    /// another file moved in over it, and a FIFO is not waited on, then or when it is sent.
    #[cfg(unix)]
    #[test]
    fn a_file_of_a_folder_is_opened_only_as_it_was_listed() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let photo = dir.path().join("photo.jpg");
        std::fs::write(&photo, "photo")?;
        let seen = std::fs::symlink_metadata(&photo)?;
        let (pinned, _kept) = Pinned::open_seen(&photo, &seen)?;

        let other = dir.path().join("other.jpg");
        std::fs::write(&other, "other")?;
        std::fs::rename(&other, &photo)?;
        assert!(Pinned::open_seen(&photo, &seen).is_err(), "another file");

        std::fs::remove_file(&photo)?;
        std::os::unix::fs::symlink("/etc/hosts", &photo)?;
        let seen_link = std::fs::symlink_metadata(&photo)?;
        assert!(Pinned::open_seen(&photo, &seen_link).is_err(), "a link");

        std::fs::remove_file(&photo)?;
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&photo)
                .status()?
                .success()
        );
        let fifo = std::fs::symlink_metadata(&photo)?;
        let (tx, rx) = std::sync::mpsc::channel();
        let at = photo.clone();
        std::thread::spawn(move || {
            let _ = tx.send((
                Pinned::open_seen(&at, &fifo).is_err(),
                pinned.reopen().is_err(),
            ));
        });
        let refused = rx.recv_timeout(std::time::Duration::from_secs(5));
        assert_eq!(refused, Ok((true, true)), "a FIFO was waited on");
        Ok(())
    }

    #[test]
    fn a_file_written_in_place_is_refused() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let disk = dir.path().join("disk.img");
        std::fs::write(&disk, "aaaa")?;
        let (pinned, _) = Pinned::open(&disk)?;
        // Some file systems keep the time in steps of a few milliseconds.
        std::thread::sleep(std::time::Duration::from_millis(50));
        // The same file and the same length, written over in place.
        std::fs::OpenOptions::new()
            .write(true)
            .open(&disk)?
            .write_all(b"bbbb")?;
        assert_eq!(std::fs::metadata(&disk)?.len(), 4);
        assert!(pinned.reopen().is_err(), "a file written since was sent");
        Ok(())
    }

    #[test]
    fn a_file_that_grew_or_shrank_is_refused() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let notes = dir.path().join("notes.txt");
        std::fs::write(&notes, "hello")?;
        let (pinned, _) = Pinned::open(&notes)?;
        std::fs::OpenOptions::new()
            .append(true)
            .open(&notes)
            .and_then(|mut f| io::Write::write_all(&mut f, b" world"))?;
        assert!(pinned.reopen().is_err());
        Ok(())
    }
}
