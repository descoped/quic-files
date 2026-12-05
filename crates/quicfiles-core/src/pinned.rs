//! What was chosen is what goes out. A shared file is read when it is chosen and again, by its path, each
//! time it is sent: a transfer key may wait for hours and a link may live for weeks. Meanwhile something could put
//! another thing at that path, such as a link to a private file elsewhere: another program, another user who
//! can write in the folder, or someone else's change that a synced folder brings in. Following the path then
//! would send that file instead.
//!
//! So a file is pinned when it is chosen: not only its path, but which file on disk it is and how long it
//! is. Opening it again checks that it is still that very file, with that length, and refuses anything else.

use std::{
    fs::{File, Metadata},
    io,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pinned {
    pub path: PathBuf,
    pub len: u64,
    id: FileId,
}

impl Pinned {
    /// Opens the regular file at `path` and pins it. The open file is returned too, so that what is read
    /// from it now (a checksum) is of the file pinned.
    pub fn open(path: &Path) -> io::Result<(Pinned, File)> {
        let file = File::open(path)?;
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
        };
        Ok((pinned, file))
    }

    /// Opens the file again, if it is still the file pinned and as long as it was; else an error, and
    /// nothing is read.
    pub fn reopen(&self) -> io::Result<File> {
        let file = File::open(&self.path)?;
        let meta = file.metadata()?;
        if !meta.is_file() || FileId::of(&file, &meta)? != self.id || meta.len() != self.len {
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

    #[test]
    fn opens_only_the_file_that_was_chosen() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let photo = dir.path().join("photo.jpg");
        std::fs::write(&photo, "photo")?;
        let (pinned, _) = Pinned::open(&photo)?;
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
