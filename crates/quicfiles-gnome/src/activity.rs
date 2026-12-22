//! What happened to each link, oldest first, as the Mac app lists it. No GTK here, as in `state.rs`.

use std::collections::HashMap;

use quicfiles_core::api::{Event, ShareInfo};

use crate::format;

/// One thing that happened.
#[derive(Debug, Clone, PartialEq, Eq)]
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

/// The activity of each link, by its id.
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::tests::share;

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
        assert_eq!(log.take("a1").len(), 8);
        assert!(log.of("a1").is_empty());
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
