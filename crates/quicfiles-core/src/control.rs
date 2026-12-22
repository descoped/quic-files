//! Where the daemon says how to reach it. On start it writes `control.json` (port and access key) into a
//! folder only this user can open, with the file itself readable only by this user. A client that can read
//! the file may control the daemon; nobody else can.
//!
//! `QUICFILES_HOME` moves the folder, for tests and for running a second daemon.

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::{ffi::OsString, fs, io::Write, path::PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ControlInfo {
    /// The daemon listens on 127.0.0.1 at this port.
    pub port: u16,
    /// Sent as `Authorization: Bearer <token>` on every request.
    pub token: String,
    pub pid: u32,
}

impl ControlInfo {
    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

/// `$QUICFILES_HOME`, else the user's own application data folder:
///
/// - macOS: `~/Library/Application Support/quicfiles`
/// - Windows: `%APPDATA%\quicfiles`
/// - Linux and others: `$XDG_DATA_HOME/quicfiles`, or `~/.local/share/quicfiles`
pub fn home_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("QUICFILES_HOME") {
        return Ok(PathBuf::from(dir));
    }
    if cfg!(windows) {
        let appdata = std::env::var_os("APPDATA").context("APPDATA is not set")?;
        return Ok(PathBuf::from(appdata).join("quicfiles"));
    }
    let home = std::env::var_os("HOME");
    if cfg!(target_os = "macos") {
        let home = home.context("HOME is not set")?;
        return Ok(PathBuf::from(home).join("Library/Application Support/quicfiles"));
    }
    Ok(xdg_data_dir(std::env::var_os("XDG_DATA_HOME"), home)?.join("quicfiles"))
}

/// The user's data folder on Linux: `$XDG_DATA_HOME` when it is a full path, which needs no `HOME`.
fn xdg_data_dir(data: Option<OsString>, home: Option<OsString>) -> Result<PathBuf> {
    if let Some(data) = data.map(PathBuf::from).filter(|p| p.is_absolute()) {
        return Ok(data);
    }
    Ok(PathBuf::from(home.context("HOME is not set")?).join(".local/share"))
}

pub fn control_file() -> Result<PathBuf> {
    Ok(home_dir()?.join("control.json"))
}

/// Where folders are zipped while shared. The daemon empties it when it starts.
pub fn zips_dir() -> Result<PathBuf> {
    Ok(home_dir()?.join("zips"))
}

pub fn log_file() -> Result<PathBuf> {
    Ok(home_dir()?.join("daemon.log"))
}

/// The log is cut back to its last part when it grows past this, before the daemon starts.
pub const LOG_LIMIT: u64 = 5 << 20;
/// How much of the log is kept when it is cut back.
pub const LOG_KEEP: u64 = 1 << 20;

/// Cuts the log back to its last [`LOG_KEEP`] bytes, from the start of a line, when it is past
/// [`LOG_LIMIT`]. Call it only while no daemon writes to it: before starting one.
pub fn trim_log() -> Result<()> {
    trim(&log_file()?)
}

fn trim(path: &std::path::Path) -> Result<()> {
    let Ok(meta) = fs::metadata(path) else {
        return Ok(());
    };
    if meta.len() <= LOG_LIMIT {
        return Ok(());
    }
    let mut file = fs::File::open(path)?;
    std::io::Seek::seek(&mut file, std::io::SeekFrom::Start(meta.len() - LOG_KEEP))?;
    let mut tail = Vec::with_capacity(LOG_KEEP as usize);
    std::io::Read::read_to_end(&mut file, &mut tail)?;
    let start = tail.iter().position(|&b| b == b'\n').map_or(0, |i| i + 1);
    let tmp = path.with_extension("log.trim");
    fs::write(&tmp, &tail[start..])?;
    #[cfg(windows)]
    let _ = fs::remove_file(path);
    fs::rename(&tmp, path)?;
    Ok(())
}

pub fn ensure_home() -> Result<PathBuf> {
    let dir = home_dir()?;
    if std::env::var_os("QUICFILES_HOME").is_none() {
        adopt_old_home(&dir);
    }
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    // On Windows, a folder in the user's profile is the user's own already.
    #[cfg(unix)]
    builder.mode(0o700);
    builder
        .create(&dir)
        .with_context(|| format!("cannot create {}", dir.display()))?;
    Ok(dir)
}

/// The folder's name while the app was called Share Files.
const OLD_HOME: &str = "share-files";

/// Moves the folder from the app's old name to `dir`, once: contacts, settings and the log carry over.
fn adopt_old_home(dir: &std::path::Path) {
    let old = dir.with_file_name(OLD_HOME);
    if !dir.exists() && old.is_dir() {
        let _ = fs::rename(&old, dir);
    }
}

/// Writes the file whole or not at all: to a temporary name first, then renamed into place.
pub fn write(info: &ControlInfo) -> Result<()> {
    let dir = ensure_home()?;
    let tmp = dir.join(format!(".control.json.{}", std::process::id()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(&tmp)?;
    file.write_all(serde_json::to_string_pretty(info)?.as_bytes())?;
    file.sync_all()?;
    // Windows does not replace a file on rename; the old one goes first.
    #[cfg(windows)]
    let _ = fs::remove_file(control_file()?);
    fs::rename(&tmp, control_file()?)?;
    Ok(())
}

pub fn read() -> Result<Option<ControlInfo>> {
    let path = control_file()?;
    match fs::read_to_string(&path) {
        Ok(text) => {
            Ok(Some(serde_json::from_str(&text).with_context(|| {
                format!("{} is not valid", path.display())
            })?))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
    }
}

/// Removes the file if it still belongs to the process `pid`, so a daemon that is shutting down does not
/// remove the file of one that has since started.
pub fn remove_if_owned(pid: u32) {
    if let (Ok(Some(info)), Ok(path)) = (read(), control_file())
        && info.pid == pid
    {
        let _ = fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_xdg_data_home_needs_no_home() {
        let full = std::env::temp_dir();
        let given = |s: &std::path::Path| Some(s.as_os_str().to_owned());
        assert_eq!(xdg_data_dir(given(&full), None).unwrap(), full);
        // A path that is not full is passed over, as the XDG specification says.
        let home = xdg_data_dir(Some("data".into()), given(&full)).unwrap();
        assert_eq!(home, full.join(".local/share"));
        assert!(xdg_data_dir(None, None).is_err());
    }

    #[test]
    fn takes_over_the_folder_of_the_old_name() -> Result<()> {
        let parent = tempfile::tempdir()?;
        let old = parent.path().join(OLD_HOME);
        fs::create_dir(&old)?;
        fs::write(old.join("contacts.json"), "{}")?;
        let new = parent.path().join("quicfiles");
        adopt_old_home(&new);
        assert_eq!(fs::read_to_string(new.join("contacts.json"))?, "{}");
        assert!(!old.exists());
        // Once there, a folder of the old name made later is left alone.
        fs::create_dir(&old)?;
        adopt_old_home(&new);
        assert!(old.exists());
        Ok(())
    }

    #[test]
    fn trims_a_long_log_from_a_line_start() -> Result<()> {
        // A path of its own, not QUICFILES_HOME: setting the environment while other tests run is a race.
        let dir = tempfile::tempdir()?;
        let log = dir.path().join("daemon.log");
        let line = "2026-12-04T10:00:00Z something happened\n";
        let whole = line.repeat((LOG_LIMIT as usize / line.len()) + 10);
        fs::write(&log, &whole)?;
        trim(&log)?;
        let kept = fs::read_to_string(&log)?;
        assert!(kept.len() as u64 <= LOG_KEEP && kept.len() as u64 > LOG_KEEP - line.len() as u64);
        assert!(kept.starts_with("2026-") && kept.ends_with('\n'));
        // Under the limit, nothing happens.
        trim(&log)?;
        assert_eq!(fs::read_to_string(&log)?, kept);
        Ok(())
    }
}
