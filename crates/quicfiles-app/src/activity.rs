//! What happened to each link: who downloaded it, wrong passphrases, more time given.

use std::collections::HashMap;

use quicfiles_core::{
    api::{Event, ShareInfo},
    follow::Links,
};
use serde::{Deserialize, Serialize};

use crate::format;

/// One thing that happened to a link.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// Unix seconds.
    pub at: u64,
    pub text: String,
}

impl Entry {
    pub fn now(text: String) -> Entry {
        let at = format::now();
        Entry { at, text }
    }
}

/// Everything that happened to each running link, by its id, the oldest first.
#[derive(Default)]
pub struct Activity(HashMap<String, Vec<Entry>>);

impl Activity {
    /// Begins a link's list, unless it has one.
    pub fn started(&mut self, share: &ShareInfo) {
        self.0.entry(share.id.clone()).or_insert_with(|| {
            vec![Entry {
                at: share.created_at,
                text: "Sharing started.".into(),
            }]
        });
    }

    /// Notes what `event` says of a link in `links`, which has not taken it in yet.
    pub fn follow(&mut self, event: &Event, links: &Links) {
        if let Event::ShareStarted { share } = event {
            self.started(share);
        }
        if let Some(log) = self.0.get_mut(event.share_id()) {
            log.extend(lines(event, links).into_iter().map(Entry::now));
        }
    }

    /// The list of a link that ended, which is kept here no longer.
    pub fn end(&mut self, id: &str) -> Vec<Entry> {
        self.0.remove(id).unwrap_or_default()
    }

    pub fn of(&self, id: &str) -> String {
        self.0.get(id).map(|log| text(log)).unwrap_or_default()
    }
}

/// The entries as the window shows them, a line each.
pub fn text(log: &[Entry]) -> String {
    let lines: Vec<String> = log
        .iter()
        .map(|e| format!("{}  {}", format::clock(e.at), e.text))
        .collect();
    lines.join("\n")
}

fn lines(event: &Event, links: &Links) -> Vec<String> {
    match event {
        Event::LinkReady { .. } => vec!["The link opens now.".into()],
        Event::DownloadStarted {
            from,
            resumed_at_percent: None,
            ..
        } => vec![format!("Download started from {from}.")],
        Event::DownloadStarted {
            from,
            resumed_at_percent: Some(percent),
            ..
        } => vec![format!("Download resumed at {percent}% from {from}.")],
        Event::DownloadCompleted {
            completed,
            max_downloads,
            ..
        } => vec![format!("Download {completed} of {max_downloads} complete.")],
        Event::DownloadInterrupted { percent, .. } => vec![format!(
            "Download interrupted at {percent}%; it can resume."
        )],
        Event::WrongPassphrase { count, max, .. } => {
            vec![format!("Wrong passphrase typed ({count} of {max}).")]
        }
        Event::ShareChanged { share: new } => {
            let mut lines = Vec::new();
            if let Some(old) = links.shares.get(&new.id) {
                if new.max_downloads != old.max_downloads {
                    lines.push(format!("Now allows {} downloads.", new.max_downloads));
                }
                if new.expires_at != old.expires_at {
                    lines.push(format!(
                        "Now works until {}.",
                        format::date_time(new.expires_at)
                    ));
                }
            }
            lines
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use slint::{ComponentHandle, ModelRc, VecModel};

    use super::*;
    use crate::{Data, PAGE_LINKS, testing::shown, tests::share, window_tests::window};

    #[test]
    fn what_happens_to_a_link_is_listed_oldest_first() {
        let mut d = Data::default();
        let id = || "a1".to_owned();
        d.apply(Event::ShareStarted { share: share() });
        d.apply(Event::DownloadStarted {
            id: id(),
            from: "203.0.113.7".into(),
            resumed_at_percent: None,
        });
        d.apply(Event::Progress {
            id: id(),
            sent: 1,
            len: 2,
            bytes_per_sec: 1,
        });
        d.apply(Event::DownloadInterrupted {
            id: id(),
            percent: 40,
        });
        d.apply(Event::DownloadStarted {
            id: id(),
            from: "203.0.113.7".into(),
            resumed_at_percent: Some(40),
        });
        d.apply(Event::DownloadCompleted {
            id: id(),
            completed: 1,
            max_downloads: 3,
        });
        d.apply(Event::WrongPassphrase {
            id: id(),
            count: 2,
            max: 5,
        });
        let changed = ShareInfo {
            max_downloads: 4,
            expires_at: 1_800_000_000,
            ..share()
        };
        d.apply(Event::ShareChanged {
            share: changed.clone(),
        });
        // Said again (the service answers a change, and tells of it), it is no news; nor is another link's.
        d.apply(Event::ShareChanged { share: changed });
        d.apply(Event::WrongPassphrase {
            id: "gone".into(),
            count: 1,
            max: 5,
        });

        let listed = d.link_rows().remove(0).activity;
        let texts: Vec<&str> = listed
            .lines()
            .map(|l| l.split_once("  ").unwrap().1)
            .collect();
        let until = format!("Now works until {}.", format::date_time(1_800_000_000));
        assert_eq!(
            texts,
            [
                "Sharing started.",
                "Download started from 203.0.113.7.",
                "Download interrupted at 40%; it can resume.",
                "Download resumed at 40% from 203.0.113.7.",
                "Download 1 of 3 complete.",
                "Wrong passphrase typed (2 of 5).",
                "Now allows 4 downloads.",
                &until,
            ]
        );
        assert!(listed.starts_with(&format::clock(share().created_at)));

        // The window shows it on the link's card.
        let ui = window();
        ui.set_page(PAGE_LINKS);
        ui.set_links(ModelRc::new(VecModel::from(d.link_rows())));
        assert_eq!(shown(&ui, &listed), 1);
        ui.hide().unwrap();
    }
}
