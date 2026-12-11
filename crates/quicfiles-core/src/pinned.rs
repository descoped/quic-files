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
    ffi::OsStr,
    fs::{File, Metadata},
    io,
    path::{Component, Path, PathBuf},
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

    /// [`Pinned::open`] for a file of a shared folder, at `rel` inside it, by what the listing saw of it
    /// (`seen`: the entry itself, not where a link leads). It is reached only through the folders inside
    /// `folder` ([`Folder::open_file`]): a link anywhere on the way is refused, not followed, and a FIFO is
    /// not waited on. On Unix it also has to be the very file listed.
    pub fn open_seen(folder: &Folder, rel: &Path, seen: &Metadata) -> io::Result<(Pinned, File)> {
        let path = folder.path.join(rel);
        let (pinned, file) = Pinned::pin(&path, folder.open_file(rel)?)?;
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

/// A shared folder, held open while its files are listed and opened, so that each file is reached through
/// the folders inside it and through nothing else. Someone who can write in the folder could otherwise swap
/// a folder inside it for a link to a folder elsewhere (on Windows a directory junction, which needs no
/// privilege) after the listing, or while the listing goes into it, and a file from elsewhere would be sent
/// in its place.
///
/// On Unix each step down is opened from the one above without following a link (`openat` with
/// `O_NOFOLLOW`), so a link anywhere on the way is refused. On Windows the opened file's real place, every
/// junction and link on the way resolved, has to be inside the folder's real place as it was when the
/// folder was opened.
#[derive(Debug)]
pub struct Folder {
    path: PathBuf,
    #[cfg(unix)]
    dir: File,
    #[cfg(windows)]
    real: PathBuf,
}

impl Folder {
    /// Opens the folder the user chose at `path` (following a link there: that is the user's own choice).
    pub fn open(path: &Path) -> io::Result<Folder> {
        #[cfg(unix)]
        {
            let mut options = std::fs::OpenOptions::new();
            options.read(true);
            std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_DIRECTORY);
            Ok(Folder {
                path: path.to_owned(),
                dir: options.open(path)?,
            })
        }
        #[cfg(windows)]
        {
            Ok(Folder {
                path: path.to_owned(),
                real: std::fs::canonicalize(path)?,
            })
        }
    }

    /// The folder's path, as it was chosen.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Opens the file at `rel`, a relative path of plain names inside the folder, for reading. A FIFO is
    /// opened without waiting; whether it is a regular file is for the caller to check.
    pub fn open_file(&self, rel: &Path) -> io::Result<File> {
        let names = rel
            .components()
            .map(|c| match c {
                Component::Normal(name) => Ok(name),
                _ => Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{} is not a path inside the folder", rel.display()),
                )),
            })
            .collect::<io::Result<Vec<&OsStr>>>()?;
        if names.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "no file named inside the folder",
            ));
        }
        #[cfg(unix)]
        {
            use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
            use std::os::unix::ffi::OsStrExt;
            let mut here: Option<OwnedFd> = None;
            for (i, name) in names.iter().enumerate() {
                let name = std::ffi::CString::new(name.as_bytes()).map_err(io::Error::other)?;
                let step = if i + 1 == names.len() {
                    libc::O_NONBLOCK
                } else {
                    libc::O_DIRECTORY
                };
                let at = here
                    .as_ref()
                    .map_or(self.dir.as_raw_fd(), AsRawFd::as_raw_fd);
                // SAFETY: `at` is an open folder, held by `self` or by `here`, for the whole call; `name` is
                // a NUL-terminated string that outlives it.
                let fd = unsafe {
                    libc::openat(
                        at,
                        name.as_ptr(),
                        libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | step,
                    )
                };
                if fd < 0 {
                    return Err(io::Error::last_os_error());
                }
                // SAFETY: `fd` was just opened here and nothing else owns it.
                here = Some(unsafe { OwnedFd::from_raw_fd(fd) });
            }
            here.map(File::from)
                .ok_or_else(|| io::Error::other("no file opened"))
        }
        #[cfg(windows)]
        {
            let path = self.path.join(rel);
            let file = File::open(&path)?;
            if !final_path(&file)?.starts_with(&self.real) {
                return Err(io::Error::other(format!(
                    "{} leads out of the shared folder, so it is not sent",
                    path.display()
                )));
            }
            Ok(file)
        }
    }
}

/// Where an open file really is, every junction and link on the way resolved: the same form
/// (`\\?\C:\...`) as `std::fs::canonicalize` gives, which asks Windows the same way.
#[cfg(windows)]
fn final_path(file: &File) -> io::Result<PathBuf> {
    use std::os::windows::{ffi::OsStringExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_NAME_NORMALIZED, GetFinalPathNameByHandleW, VOLUME_NAME_DOS,
    };
    let mut buf = vec![0u16; 512];
    loop {
        let room = u32::try_from(buf.len()).map_err(io::Error::other)?;
        // SAFETY: the handle is the open file's and lives as long as `file`; `buf` has room for `room`
        // wide characters.
        let n = unsafe {
            GetFinalPathNameByHandleW(
                file.as_raw_handle(),
                buf.as_mut_ptr(),
                room,
                FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
            )
        } as usize;
        if n == 0 {
            return Err(io::Error::last_os_error());
        }
        if n < buf.len() {
            buf.truncate(n);
            return Ok(PathBuf::from(std::ffi::OsString::from_wide(&buf)));
        }
        // Too small: `n` is the room needed, its NUL included.
        buf.resize(n, 0);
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
        let folder = Folder::open(dir.path())?;
        let photo = dir.path().join("photo.jpg");
        let rel = Path::new("photo.jpg");
        std::fs::write(&photo, "photo")?;
        let seen = std::fs::symlink_metadata(&photo)?;
        let (pinned, _kept) = Pinned::open_seen(&folder, rel, &seen)?;

        let other = dir.path().join("other.jpg");
        std::fs::write(&other, "other")?;
        std::fs::rename(&other, &photo)?;
        assert!(
            Pinned::open_seen(&folder, rel, &seen).is_err(),
            "another file"
        );

        std::fs::remove_file(&photo)?;
        std::os::unix::fs::symlink("/etc/hosts", &photo)?;
        let seen_link = std::fs::symlink_metadata(&photo)?;
        assert!(
            Pinned::open_seen(&folder, rel, &seen_link).is_err(),
            "a link"
        );

        std::fs::remove_file(&photo)?;
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&photo)
                .status()?
                .success()
        );
        let fifo = std::fs::symlink_metadata(&photo)?;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send((
                Pinned::open_seen(&folder, Path::new("photo.jpg"), &fifo).is_err(),
                pinned.reopen().is_err(),
            ));
        });
        let refused = rx.recv_timeout(std::time::Duration::from_secs(5));
        assert_eq!(refused, Ok((true, true)), "a FIFO was waited on");
        Ok(())
    }

    /// A folder inside the shared one swapped for a link to a folder elsewhere, after the listing or while
    /// the listing went into it, gives nothing from elsewhere: here the listing itself went through the
    /// link, so even "the very file listed" is the private one. Not a path that climbs out either.
    #[cfg(unix)]
    #[test]
    fn a_link_anywhere_on_the_way_leads_nowhere() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let shared = dir.path().join("Trip");
        let private = dir.path().join("private");
        std::fs::create_dir_all(shared.join("day 1"))?;
        std::fs::create_dir_all(&private)?;
        std::fs::write(shared.join("day 1/photo.jpg"), "photo")?;
        std::fs::write(private.join("photo.jpg"), "SECRET")?;
        let folder = Folder::open(&shared)?;
        let rel = Path::new("day 1/photo.jpg");
        let seen = std::fs::symlink_metadata(shared.join(rel))?;
        Pinned::open_seen(&folder, rel, &seen)?;

        std::fs::rename(shared.join("day 1"), shared.join("old"))?;
        std::os::unix::fs::symlink(&private, shared.join("day 1"))?;
        assert_eq!(std::fs::read_to_string(shared.join(rel))?, "SECRET");
        let seen_through = std::fs::read_dir(shared.join("day 1"))?
            .next()
            .expect("the private file")?
            .metadata()?;
        assert!(
            Pinned::open_seen(&folder, rel, &seen_through).is_err(),
            "opened through the link"
        );
        assert!(folder.open_file(rel).is_err());

        for climbing in ["../private/photo.jpg", "/etc/hosts", ""] {
            assert!(folder.open_file(Path::new(climbing)).is_err(), "{climbing}");
        }
        Ok(())
    }

    /// The same on Windows, where a directory junction needs no privilege: anyone who can write in the
    /// shared folder can make one. A hard link inside the folder is still the folder's file.
    #[cfg(windows)]
    #[test]
    fn a_junction_put_in_the_folder_leads_nowhere() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let shared = dir.path().join("Trip");
        let private = dir.path().join("private");
        std::fs::create_dir_all(shared.join("day 1"))?;
        std::fs::create_dir_all(&private)?;
        std::fs::write(shared.join("day 1").join("photo.jpg"), "photo")?;
        std::fs::write(private.join("photo.jpg"), "SECRET")?;
        let folder = Folder::open(&shared)?;
        let rel = Path::new("day 1/photo.jpg");
        let seen = std::fs::symlink_metadata(shared.join(rel))?;
        let (_, mut file) = Pinned::open_seen(&folder, rel, &seen)?;
        let mut text = String::new();
        io::Read::read_to_string(&mut file, &mut text)?;
        assert_eq!(text, "photo");
        drop(file);

        std::fs::rename(shared.join("day 1"), shared.join("old"))?;
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(shared.join("day 1"))
            .arg(&private)
            .status()?;
        assert!(made.success(), "mklink /J");
        assert_eq!(std::fs::read_to_string(shared.join(rel))?, "SECRET");
        let seen_through = std::fs::symlink_metadata(shared.join(rel))?;
        assert!(
            Pinned::open_seen(&folder, rel, &seen_through).is_err(),
            "opened through the junction"
        );

        std::fs::write(private.join("both.txt"), "both")?;
        std::fs::hard_link(private.join("both.txt"), shared.join("both.txt"))?;
        folder.open_file(Path::new("both.txt"))?;

        for climbing in ["../private/photo.jpg", "C:\\Windows\\win.ini", ""] {
            assert!(folder.open_file(Path::new(climbing)).is_err(), "{climbing}");
        }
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
