//! What happened to each link and direct transfer, oldest first, as the Mac app lists it. No GTK here, as in `state.rs`.

use std::collections::HashMap;

use quicfiles_core::api::{Direction, Event, ShareInfo, TransferInfo, TransferState};
use serde::{Deserialize, Serialize};

use crate::format;

/// One thing that happened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Unix seconds.
    pub at: u64,
    /// The name of an icon in the system's theme.
    pub icon: String,
    pub text: String,
}

impl Entry {
    pub fn new(at: u64, icon: &str, text: impl Into<String>) -> Entry {
        Entry {
            at,
            icon: icon.into(),
            text: text.into(),
        }
    }
}

/// The activity of each link and transfer, by its id.
#[derive(Debug, Default)]
pub struct Log(HashMap<String, Vec<Entry>>);

impl Log {
    pub fn of(&self, id: &str) -> &[Entry] {
        self.0.get(id).map_or(&[], Vec::as_slice)
    }

    /// Notes what happens now.
    pub fn note(&mut self, id: &str, icon: &str, text: impl Into<String>) {
        self.0
            .entry(id.to_owned())
            .or_default()
            .push(Entry::new(format::now(), icon, text));
    }

    /// Puts back what was kept of `id`.
    pub fn put(&mut self, id: &str, entries: Vec<Entry>) {
        self.0.insert(id.to_owned(), entries);
    }

    /// Takes out the activity of `id`: it is over.
    pub fn take(&mut self, id: &str) -> Vec<Entry> {
        self.0.remove(id).unwrap_or_default()
    }

    /// A link first seen now; it may have started earlier, by the command line for one.
    pub fn started(&mut self, share: &ShareInfo) {
        self.0.entry(share.id.clone()).or_insert_with(|| {
            vec![Entry::new(
                share.created_at,
                "insert-link-symbolic",
                "Sharing started.",
            )]
        });
    }

    /// Notes what an event says about a link; `before` is the link as it was, when it is known.
    pub fn link_event(&mut self, event: &Event, before: Option<&ShareInfo>) {
        if let Event::ShareStarted { share } = event {
            self.started(share);
        }
        let Some(before) = before else { return };
        let id = &before.id;
        match event {
            Event::ShareChanged { share } => {
                if share.max_downloads != before.max_downloads {
                    let text = format!("Now allows {} downloads.", share.max_downloads);
                    self.note(id, "list-add-symbolic", text);
                }
                if share.expires_at != before.expires_at {
                    let text = format!("Now works until {}.", format::date(share.expires_at));
                    self.note(id, "document-open-recent-symbolic", text);
                }
            }
            Event::LinkReady { .. } => {
                self.note(id, "insert-link-symbolic", "The link opens now.");
            }
            Event::DownloadStarted {
                from,
                resumed_at_percent: None,
                ..
            } => self.note(
                id,
                "folder-download-symbolic",
                format!("Download started from {from}."),
            ),
            Event::DownloadStarted {
                from,
                resumed_at_percent: Some(percent),
                ..
            } => self.note(
                id,
                "view-refresh-symbolic",
                format!("Download resumed at {percent}% from {from}."),
            ),
            Event::DownloadCompleted {
                completed,
                max_downloads,
                ..
            } => self.note(
                id,
                "object-select-symbolic",
                format!("Download {completed} of {max_downloads} complete."),
            ),
            Event::DownloadInterrupted { percent, .. } => self.note(
                id,
                "media-playback-pause-symbolic",
                format!("Download interrupted at {percent}%; it can resume."),
            ),
            Event::WrongPassphrase { count, max, .. } => self.note(
                id,
                "dialog-password-symbolic",
                format!("Wrong passphrase typed ({count} of {max})."),
            ),
            _ => {}
        }
    }

    /// Notes the state a transfer reached; the same thing twice in a row is noted once.
    pub fn transfer(&mut self, t: &TransferInfo) {
        let (icon, text) = describe(t);
        if self.of(&t.id).last().is_none_or(|last| last.text != text) {
            self.note(&t.id, icon, text);
        }
    }
}

/// A line for the state a transfer is in, in the Mac app's words. Never its transfer key or code.
fn describe(t: &TransferInfo) -> (&'static str, String) {
    let sending = t.direction == Direction::Send;
    let peer = t.contact.as_deref().unwrap_or(if sending {
        "The recipient"
    } else {
        "The sender"
    });
    let said = |or: &str| t.message.clone().unwrap_or_else(|| or.into());
    match t.state {
        TransferState::Waiting if t.message.is_some() => ("dialog-information-symbolic", said("")),
        TransferState::Waiting if sending => (
            "network-transmit-receive-symbolic",
            "Ready. Waiting for the recipient to connect with the transfer key.".into(),
        ),
        TransferState::Waiting => (
            "network-transmit-receive-symbolic",
            "Connecting directly to the sender…".into(),
        ),
        TransferState::ConfirmCode => (
            "dialog-password-symbolic",
            "Someone connected with the transfer key. Check the code with the recipient.".into(),
        ),
        TransferState::ShowCode => (
            "dialog-password-symbolic",
            "Connected. Read the code to the sender.".into(),
        ),
        TransferState::Offered => (
            "folder-download-symbolic",
            format!("{peer} offers {}.", t.name),
        ),
        TransferState::Transferring if sending => {
            ("document-send-symbolic", said("Sending directly."))
        }
        TransferState::Transferring => ("folder-download-symbolic", "Receiving directly.".into()),
        TransferState::Done if sending => (
            "object-select-symbolic",
            format!("Sent. {peer} has every file, and each matched its checksum."),
        ),
        TransferState::Done => (
            "object-select-symbolic",
            "Received. Every file matched its checksum.".into(),
        ),
        TransferState::Failed => ("dialog-warning-symbolic", said("It failed.")),
        TransferState::Cancelled => ("process-stop-symbolic", said("Cancelled.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::tests::{share, transfer};

    fn texts(log: &Log, id: &str) -> Vec<String> {
        log.of(id).iter().map(|e| e.text.clone()).collect()
    }

    #[test]
    fn a_links_activity_is_told_oldest_first() {
        let mut log = Log::default();
        let s = ShareInfo {
            created_at: 100,
            ..share("a1")
        };
        let id = || "a1".to_owned();
        log.link_event(&Event::ShareStarted { share: s.clone() }, None);
        assert_eq!(
            log.of("a1"),
            [Entry::new(100, "insert-link-symbolic", "Sharing started.")]
        );
        for event in [
            // Seen again: it started once.
            Event::ShareStarted { share: s.clone() },
            Event::LinkReady { id: id() },
            Event::DownloadStarted {
                id: id(),
                from: "203.0.113.7".into(),
                resumed_at_percent: None,
            },
            Event::Progress {
                id: id(),
                sent: 1,
                len: 2,
                bytes_per_sec: 1,
            },
            Event::DownloadInterrupted {
                id: id(),
                percent: 40,
            },
            Event::DownloadStarted {
                id: id(),
                from: "203.0.113.7".into(),
                resumed_at_percent: Some(40),
            },
            Event::DownloadCompleted {
                id: id(),
                completed: 2,
                max_downloads: 3,
            },
            Event::WrongPassphrase {
                id: id(),
                count: 1,
                max: 5,
            },
            Event::ShareChanged {
                share: ShareInfo {
                    max_downloads: 4,
                    ..s.clone()
                },
            },
        ] {
            log.link_event(&event, Some(&s));
        }
        assert_eq!(
            texts(&log, "a1"),
            [
                "Sharing started.",
                "The link opens now.",
                "Download started from 203.0.113.7.",
                "Download interrupted at 40%; it can resume.",
                "Download resumed at 40% from 203.0.113.7.",
                "Download 2 of 3 complete.",
                "Wrong passphrase typed (1 of 5).",
                "Now allows 4 downloads.",
            ]
        );
        assert!(log.of("a1")[1].at > 100);

        let longer = ShareInfo {
            expires_at: 1_800_000_000,
            ..s.clone()
        };
        log.link_event(&Event::ShareChanged { share: longer }, Some(&s));
        let last = log.of("a1").last().unwrap().text.clone();
        assert!(last.starts_with("Now works until "), "{last}");
        assert!(last.contains("2027"), "{last}");
        assert_eq!(log.take("a1").len(), 9);
        assert!(log.of("a1").is_empty());
    }

    #[test]
    fn a_transfers_activity_tells_each_state_once() {
        let mut log = Log::default();
        for (state, message) in [
            (TransferState::Waiting, None),
            (TransferState::ConfirmCode, None),
            (TransferState::ConfirmCode, Some("Not told twice.")),
            (TransferState::Waiting, Some("The connection dropped.")),
            (TransferState::Transferring, None),
            (TransferState::Done, None),
        ] {
            let mut t = transfer("d1", Direction::Send, state);
            t.message = message.map(Into::into);
            log.transfer(&t);
        }
        assert_eq!(
            texts(&log, "d1"),
            [
                "Ready. Waiting for the recipient to connect with the transfer key.",
                "Someone connected with the transfer key. Check the code with the recipient.",
                "The connection dropped.",
                "Sending directly.",
                "Sent. The recipient has every file, and each matched its checksum.",
            ]
        );
        for state in [
            TransferState::Waiting,
            TransferState::ShowCode,
            TransferState::Offered,
            TransferState::Transferring,
            TransferState::Done,
            TransferState::Failed,
            TransferState::Cancelled,
        ] {
            let mut t = transfer("d2", Direction::Receive, state);
            t.contact = Some("Laptop".into());
            log.transfer(&t);
        }
        assert_eq!(
            texts(&log, "d2"),
            [
                "Connecting directly to the sender…",
                "Connected. Read the code to the sender.",
                "Laptop offers holiday.zip.",
                "Receiving directly.",
                "Received. Every file matched its checksum.",
                "It failed.",
                "Cancelled.",
            ]
        );
    }

    #[test]
    fn nothing_is_noted_for_a_link_that_is_not_known() {
        let mut log = Log::default();
        let event = Event::DownloadInterrupted {
            id: "a1".into(),
            percent: 4,
        };
        log.link_event(&event, None);
        assert!(log.of("a1").is_empty());
    }
}
