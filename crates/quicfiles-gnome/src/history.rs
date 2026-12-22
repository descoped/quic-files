//! The links that ended and the transfers that finished, kept between launches, as the Mac app keeps them:
//! the last 100 of each, with what happened to them. No GTK here, as in `state.rs`.
//!
//! Nothing here opens anything: of a link only what it was is kept, not the link, its curl command or who
//! could open it, and of a transfer neither the transfer key nor the code. The file is in QuicFiles' own data
//! folder, readable by its owner only.

use std::{
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
};

use quicfiles_core::api::{EndReason, ShareInfo, TransferInfo};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::activity::Entry;

/// How many ended links are kept, and how many finished transfers.
pub const LIMIT: usize = 100;

/// Why a link ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    LimitReached,
    Expired,
    Stopped,
    Locked,
    Failed,
    /// The service went away with it: it says nothing itself then.
    ServiceStopped,
}

impl From<EndReason> for Reason {
    fn from(reason: EndReason) -> Reason {
        match reason {
            EndReason::LimitReached => Reason::LimitReached,
            EndReason::Expired => Reason::Expired,
            EndReason::Stopped => Reason::Stopped,
            EndReason::Locked => Reason::Locked,
            EndReason::Failed => Reason::Failed,
        }
    }
}

impl Reason {
    pub fn sentence(self) -> &'static str {
        match self {
            Reason::LimitReached => "The download limit was reached.",
            Reason::Expired => "The link expired.",
            Reason::Stopped => "You stopped it.",
            Reason::Locked => "Someone typed a wrong passphrase five times.",
            Reason::Failed => "Something went wrong.",
            Reason::ServiceStopped => "The sharing service stopped.",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Reason::LimitReached => "Downloaded",
            Reason::Expired => "Expired",
            Reason::Stopped => "Stopped",
            Reason::Locked => "Locked",
            Reason::Failed => "Failed",
            Reason::ServiceStopped => "Service stopped",
        }
    }
}

/// A link that ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndedShare {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub len: u64,
    pub completed: u32,
    pub max_downloads: u32,
    /// Unix seconds, as `at`.
    pub created_at: u64,
    pub reason: Reason,
    pub at: u64,
    pub activity: Vec<Entry>,
}

impl EndedShare {
    pub fn new(share: &ShareInfo, reason: Reason, at: u64, activity: Vec<Entry>) -> EndedShare {
        EndedShare {
            id: share.id.clone(),
            name: share.name.clone(),
            path: share.path.clone(),
            len: share.len,
            completed: share.completed,
            max_downloads: share.max_downloads,
            created_at: share.created_at,
            reason,
            at,
            activity,
        }
    }
}

/// A finished direct transfer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EndedTransfer {
    pub transfer: TransferInfo,
    pub activity: Vec<Entry>,
}

impl EndedTransfer {
    /// Without its transfer key and code: they are secrets, and a finished transfer has no use for them.
    pub fn new(transfer: &TransferInfo, activity: &[Entry]) -> EndedTransfer {
        EndedTransfer {
            transfer: TransferInfo {
                // Field by field: a new one has to be looked at here before it is kept.
                id: transfer.id.clone(),
                direction: transfer.direction,
                name: transfer.name.clone(),
                path: transfer.path.clone(),
                transfer_key: None,
                reachable_from_internet: transfer.reachable_from_internet,
                state: transfer.state,
                code: None,
                files: transfer.files.clone(),
                total: transfer.total,
                done: transfer.done,
                message: transfer.message.clone(),
                saved: transfer.saved.clone(),
                contact: transfer.contact.clone(),
                show_transfer_key: transfer.show_transfer_key,
                created_at: transfer.created_at,
            },
            activity: activity.to_vec(),
        }
    }

    fn holds_secrets(&self) -> bool {
        self.transfer.transfer_key.is_some() || self.transfer.code.is_some()
    }
}

/// Everything kept, newest first.
#[derive(Debug, Default, Serialize)]
pub struct Kept {
    pub shares: Vec<EndedShare>,
    pub transfers: Vec<EndedTransfer>,
}

/// The lists as they are read: each entry on its own.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Raw {
    shares: Vec<serde_json::Value>,
    transfers: Vec<serde_json::Value>,
}

/// Where the history is kept; in memory only without a file, for tests.
#[derive(Debug, Default)]
pub struct History {
    file: Option<PathBuf>,
}

impl History {
    pub fn at(file: PathBuf) -> History {
        History { file: Some(file) }
    }

    pub fn load(&self) -> Kept {
        let Some(file) = &self.file else {
            return Kept::default();
        };
        let raw: Raw = match fs::read(file).map(|text| serde_json::from_slice(&text)) {
            Ok(Ok(raw)) => raw,
            Ok(Err(e)) => {
                eprintln!("The history cannot be read: {e}");
                Raw::default()
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Raw::default(),
            Err(e) => {
                eprintln!("The history cannot be read: {e}");
                Raw::default()
            }
        };
        let mut transfers: Vec<EndedTransfer> = readable(raw.transfers);
        transfers.retain(|t| t.transfer.state.is_finished());
        let held_secrets = transfers.iter().any(EndedTransfer::holds_secrets);
        let kept = Kept {
            shares: readable(raw.shares),
            transfers: transfers
                .iter()
                .map(|t| EndedTransfer::new(&t.transfer, &t.activity))
                .collect(),
        };
        if held_secrets {
            self.save(&kept);
        }
        kept
    }

    pub fn save(&self, kept: &Kept) {
        let Some(file) = &self.file else { return };
        let saved = serde_json::to_vec(kept)
            .map_err(io::Error::from)
            .and_then(|text| replace(file, &text));
        if let Err(e) = saved {
            eprintln!("The history was not saved: {e}");
        }
    }
}

/// The entries that read well: one that does not (written by another version, say) costs that entry only.
fn readable<T: DeserializeOwned>(entries: Vec<serde_json::Value>) -> Vec<T> {
    entries
        .into_iter()
        .filter_map(|entry| serde_json::from_value(entry).ok())
        .collect()
}

/// Puts `text` in `file`, whole or not at all: it is written beside it and then takes its place. Only the
/// owner can read it.
fn replace(file: &Path, text: &[u8]) -> io::Result<()> {
    let new = file.with_extension("json.new");
    // One a crash left; made again, so that it gets the mode below.
    match fs::remove_file(&new) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut out = options.open(&new)?;
    out.write_all(text)?;
    out.sync_all()?;
    fs::rename(&new, file)
}

#[cfg(test)]
mod tests {
    use quicfiles_core::api::{Direction, TransferState};

    use super::*;
    use crate::state::tests::{share, transfer};

    fn ended(id: &str) -> EndedShare {
        let activity = vec![Entry::new(1, "insert-link-symbolic", "Sharing started.")];
        EndedShare::new(&share(id), Reason::Expired, 200, activity)
    }

    fn history() -> (tempfile::TempDir, History, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("history.json");
        (dir, History::at(file.clone()), file)
    }

    #[test]
    fn what_ended_comes_back_without_secrets() {
        let (_dir, history, file) = history();
        assert!(history.load().shares.is_empty(), "nothing kept yet");
        let mut opened = share("a1");
        opened.allow = vec!["name@example.com".into()];
        opened.curl = Some("curl --pinnedpubkey sha256//x https://203.0.113.5:4433/a1".into());
        let t = transfer("d1", Direction::Send, TransferState::Done);
        let kept = Kept {
            shares: vec![EndedShare::new(&opened, Reason::Stopped, 5, Vec::new())],
            transfers: vec![EndedTransfer::new(&t, &[Entry::new(2, "x", "Sent.")])],
        };
        history.save(&kept);
        let text = fs::read_to_string(&file).unwrap();
        for secret in [
            "#key",
            "word-word",
            "name@example.com",
            "curl",
            "qf1-example",
            "123456",
        ] {
            assert!(!text.contains(secret), "{secret} is kept: {text}");
        }
        let back = history.load();
        assert_eq!(back.shares, kept.shares);
        assert_eq!(back.transfers[0].transfer.name, "holiday.zip");
        assert_eq!(back.transfers[0].activity, kept.transfers[0].activity);
    }

    #[cfg(unix)]
    #[test]
    fn only_the_owner_can_read_it_and_nothing_is_left_beside_it() {
        use std::os::unix::fs::PermissionsExt as _;
        let (dir, history, file) = history();
        // Left by a crash, open to others.
        fs::write(dir.path().join("history.json.new"), "half").unwrap();
        history.save(&Kept::default());
        history.save(&Kept::default());
        let mode = fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn an_entry_that_does_not_read_costs_only_itself() {
        let (_dir, history, file) = history();
        let good = |id: &str| serde_json::to_value(ended(id)).unwrap();
        let mut odd = good("b2");
        odd["reason"] = "abducted".into();
        let running = transfer("d1", Direction::Send, TransferState::Transferring);
        let text = serde_json::json!({
            "shares": [good("a1"), odd, 7, good("c3")],
            "transfers": [{ "transfer": running, "activity": [] }, "nonsense"],
        });
        fs::write(&file, text.to_string()).unwrap();
        let kept = history.load();
        let ids: Vec<_> = kept.shares.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["a1", "c3"]);
        assert!(kept.transfers.is_empty(), "one that runs is not history");

        fs::write(&file, "{ half").unwrap();
        assert!(history.load().shares.is_empty());
    }

    #[test]
    fn a_secret_found_in_the_file_is_removed_from_it() {
        let (_dir, history, file) = history();
        let t = transfer("d1", Direction::Send, TransferState::Done);
        let text = serde_json::json!({ "transfers": [{ "transfer": t, "activity": [] }] });
        fs::write(&file, text.to_string()).unwrap();
        let kept = history.load();
        assert!(!kept.transfers[0].holds_secrets());
        let text = fs::read_to_string(&file).unwrap();
        assert!(!text.contains("qf1-example") && !text.contains("123456"));
        assert!(text.contains("holiday.zip"));
    }

    #[test]
    fn a_folder_that_cannot_be_written_loses_only_the_history() {
        let history = History::at("/nonexistent/quicfiles/history.json".into());
        history.save(&Kept::default());
        assert!(history.load().shares.is_empty());
    }

    #[test]
    fn why_it_ended_is_said_shortly_and_in_a_sentence() {
        for (reason, short) in [
            (EndReason::LimitReached, "Downloaded"),
            (EndReason::Expired, "Expired"),
            (EndReason::Stopped, "Stopped"),
            (EndReason::Locked, "Locked"),
            (EndReason::Failed, "Failed"),
        ] {
            let reason = Reason::from(reason);
            assert_eq!(reason.short(), short);
            assert!(reason.sentence().ends_with('.'));
        }
        assert_eq!(
            Reason::ServiceStopped.sentence(),
            "The sharing service stopped."
        );
        assert_eq!(Reason::ServiceStopped.short(), "Service stopped");
    }
}
