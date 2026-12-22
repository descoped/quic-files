//! What an app keeps of the service's events as it follows them, the same in the Windows and Linux app
//! (`quicfiles-app`) and the GNOME app: the links and how far their downloads have come, and which question
//! each transfer and pairing has already brought to the owner. Each app draws them and tells the news its own
//! way.

use std::collections::{BTreeMap, HashMap};

use crate::api::{EndReason, Event, ShareInfo};

/// What an app says of a link that is `pending`, in the place of the link: one that is shown gets sent.
pub const PENDING_LINK: &str = "Do not send this link yet: it does not open until Cloudflare has published its \
     address. That can take from a few minutes to half an hour, and QuicFiles tells you when it opens. To send \
     the file now, use Direct.";

/// Its Copy button: some networks hide from the service that the address is there.
pub const COPY_PENDING: &str = "Copy Link Anyway";

/// The links that run, by id, and the downloads under way.
#[derive(Default)]
pub struct Links {
    pub shares: BTreeMap<String, ShareInfo>,
    downloads: HashMap<String, Download>,
}

/// How far a link's download has come, while one runs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Download {
    pub sent: u64,
    pub len: u64,
    pub bytes_per_sec: u64,
}

impl Download {
    /// From 0 to 1; a file of no length is whole at once.
    pub fn fraction(&self) -> f64 {
        if self.len == 0 {
            1.0
        } else {
            (self.sent as f64 / self.len as f64).min(1.0)
        }
    }
}

/// What happened to a link that the owner may be told.
#[derive(Debug, Clone, PartialEq)]
pub enum LinkNews {
    /// It was `pending`, and opens now.
    Ready {
        name: String,
    },
    DownloadStarted {
        id: String,
        name: String,
        from: String,
    },
    DownloadCompleted {
        id: String,
        name: String,
        completed: u32,
        max_downloads: u32,
    },
    WrongPassphrase {
        name: String,
        count: u32,
        max: u32,
    },
    Ended {
        id: String,
        name: String,
        reason: EndReason,
    },
}

impl LinkNews {
    /// The line the app shows for a while, when this is worth one.
    pub fn notice(&self) -> Option<String> {
        match self {
            LinkNews::Ready { name } => Some(format!("The link for {name} opens now.")),
            LinkNews::WrongPassphrase { name, count, max } => Some(format!(
                "Someone typed a wrong passphrase for {name} ({count} of {max})."
            )),
            LinkNews::Ended { name, reason, .. } => Some(format!(
                "The link for {name} ended because {}.",
                reason.describe()
            )),
            LinkNews::DownloadStarted { .. } | LinkNews::DownloadCompleted { .. } => None,
        }
    }
}

impl Links {
    /// Takes the links the service has, when it is (again) connected.
    pub fn load(&mut self, shares: Vec<ShareInfo>) {
        self.shares = shares.into_iter().map(|s| (s.id.clone(), s)).collect();
        self.downloads.clear();
    }

    /// How far the link's download has come, while one runs.
    pub fn download(&self, id: &str) -> Option<&Download> {
        self.downloads.get(id)
    }

    /// Takes in an event about a link, and tells what the owner may be told. Other events change nothing.
    pub fn apply(&mut self, event: Event) -> Option<LinkNews> {
        match event {
            Event::ShareStarted { share } | Event::ShareChanged { share } => {
                self.shares.insert(share.id.clone(), share);
                None
            }
            Event::LinkReady { id } => {
                let s = self.shares.get_mut(&id)?;
                s.pending = false;
                let name = s.name.clone();
                Some(LinkNews::Ready { name })
            }
            Event::DownloadStarted { id, from, .. } => {
                let s = self.shares.get_mut(&id)?;
                s.active_downloads += 1;
                let name = s.name.clone();
                Some(LinkNews::DownloadStarted { id, name, from })
            }
            Event::Progress {
                id,
                sent,
                len,
                bytes_per_sec,
            } => {
                if self.shares.contains_key(&id) {
                    let download = Download {
                        sent,
                        len,
                        bytes_per_sec,
                    };
                    self.downloads.insert(id, download);
                }
                None
            }
            Event::DownloadInterrupted { id, .. } => {
                self.download_ended(&id);
                None
            }
            Event::DownloadCompleted {
                id,
                completed,
                max_downloads,
            } => {
                let name = self.download_ended(&id)?;
                if let Some(s) = self.shares.get_mut(&id) {
                    s.completed = completed;
                }
                Some(LinkNews::DownloadCompleted {
                    id,
                    name,
                    completed,
                    max_downloads,
                })
            }
            Event::WrongPassphrase { id, count, max } => {
                let name = self.shares.get(&id)?.name.clone();
                Some(LinkNews::WrongPassphrase { name, count, max })
            }
            Event::ShareEnded { id, reason } => {
                self.downloads.remove(&id);
                let name = self.shares.remove(&id)?.name;
                Some(LinkNews::Ended { id, name, reason })
            }
            _ => None,
        }
    }

    /// One download of the link stopped; with none left, its progress goes. Gives the link's name.
    fn download_ended(&mut self, id: &str) -> Option<String> {
        let s = self.shares.get_mut(id)?;
        s.active_downloads = s.active_downloads.saturating_sub(1);
        if s.active_downloads == 0 {
            self.downloads.remove(id);
        }
        Some(s.name.clone())
    }
}

/// The question each transfer and pairing (by id) has brought to the owner's attention, so each one is brought
/// only once. The next one to connect after a dropped connection or a refused code brings a new code: a new
/// question.
#[derive(Default)]
pub struct Questions(HashMap<String, String>);

impl Questions {
    /// Keeps what transfer or pairing `id` asks now, in this state with this code, or forgets it when it no
    /// longer asks. True when it is a question not brought before.
    pub fn ask(
        &mut self,
        id: &str,
        asking: bool,
        state: impl std::fmt::Debug,
        code: Option<&str>,
    ) -> bool {
        if !asking {
            self.0.remove(id);
            return false;
        }
        let question = format!("{state:?}/{}", code.unwrap_or_default());
        self.0.insert(id.to_owned(), question.clone()) != Some(question)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_is_brought_once_and_again_with_a_new_code() {
        let mut q = Questions::default();
        assert!(q.ask("t1", true, "ConfirmCode", Some("12-34")));
        assert!(!q.ask("t1", true, "ConfirmCode", Some("12-34")));
        assert!(q.ask("t1", true, "ConfirmCode", Some("56-78")));
        assert!(!q.ask("t1", false, "Connecting", None));
        assert!(q.ask("t1", true, "ConfirmCode", Some("56-78")));
    }

    #[test]
    fn the_notice_of_an_ended_link_reads_as_a_sentence() {
        for (reason, why) in [
            (EndReason::LimitReached, "the download limit was reached"),
            (EndReason::Expired, "the link expired"),
            (EndReason::Stopped, "it was stopped"),
            (EndReason::Locked, "of too many wrong passphrases"),
            (EndReason::Failed, "of an error"),
        ] {
            let news = LinkNews::Ended {
                id: "s1".into(),
                name: "report.pdf".into(),
                reason,
            };
            assert_eq!(
                news.notice().unwrap(),
                format!("The link for report.pdf ended because {why}.")
            );
        }
    }

    #[test]
    fn a_download_of_no_length_is_whole() {
        let d = Download {
            sent: 0,
            len: 0,
            bytes_per_sec: 0,
        };
        assert_eq!(d.fraction(), 1.0);
    }
}
