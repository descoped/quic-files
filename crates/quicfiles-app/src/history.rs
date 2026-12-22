//! The links that have ended and the transfers that have finished, kept between launches in the app's own data
//! folder. Never a secret: no link, transfer key, code, invite or passphrase, only what became of each.

use std::{
    collections::HashSet,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use anyhow::Result;
use quicfiles_core::{
    api::{Direction, EndReason, ShareInfo, TransferFile, TransferInfo, TransferState},
    control,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::{
    App, AppWindow, Data, EndedRow, PAGE_SEND,
    activity::{self, Entry},
    format,
};

/// How many ended links, and how many finished transfers, are kept: the newest.
const LIMIT: usize = 100;

/// Why a link ended: what the service said, or that the service itself stopped.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    LimitReached,
    Expired,
    Stopped,
    Locked,
    Failed,
    /// Not from the service: the link was gone when the app connected again.
    ServiceStopped,
}

impl From<EndReason> for Reason {
    fn from(reason: EndReason) -> Self {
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
    fn sentence(self) -> &'static str {
        match self {
            Reason::LimitReached => "The download limit was reached.",
            Reason::Expired => "The link expired.",
            Reason::Stopped => "You stopped it.",
            Reason::Locked => "Someone typed a wrong passphrase five times.",
            Reason::Failed => "Something went wrong.",
            Reason::ServiceStopped => "The sharing service stopped.",
        }
    }

    /// A few words, for the list.
    fn short(self) -> &'static str {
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

/// A link that has ended. Not the link itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EndedShare {
    id: String,
    name: String,
    path: String,
    len: u64,
    completed: u32,
    max_downloads: u32,
    created_at: u64,
    reason: Reason,
    at: u64,
    activity: Vec<Entry>,
}

impl EndedShare {
    fn row(&self) -> EndedRow {
        EndedRow {
            id: self.id.as_str().into(),
            name: self.name.as_str().into(),
            path: self.path.as_str().into(),
            summary: format!("{} · {}", self.reason.short(), format::date_time(self.at)).into(),
            detail: format!(
                "{}\nEnded {}. {}\nDownloads: {} of {}\nShared {}",
                format::bytes(self.len),
                format::date_time(self.at),
                self.reason.sentence(),
                self.completed,
                self.max_downloads,
                format::date_time(self.created_at)
            )
            .into(),
            activity: activity::text(&self.activity).into(),
        }
    }
}

/// A finished transfer as it is kept: field by field, so that nothing secret comes along by itself.
#[derive(Serialize, Deserialize)]
struct EndedTransfer {
    id: String,
    direction: Direction,
    name: String,
    path: String,
    state: TransferState,
    files: Vec<TransferFile>,
    total: u64,
    done: u64,
    message: Option<String>,
    saved: Option<String>,
    contact: Option<String>,
    created_at: u64,
}

impl From<&TransferInfo> for EndedTransfer {
    fn from(t: &TransferInfo) -> Self {
        EndedTransfer {
            id: t.id.clone(),
            direction: t.direction,
            name: t.name.clone(),
            path: t.path.display().to_string(),
            state: t.state,
            files: t.files.clone(),
            total: t.total,
            done: t.done,
            message: t.message.clone(),
            saved: t.saved.as_ref().map(|p| p.display().to_string()),
            contact: t.contact.clone(),
            created_at: t.created_at,
        }
    }
}

impl From<EndedTransfer> for TransferInfo {
    fn from(t: EndedTransfer) -> Self {
        TransferInfo {
            id: t.id,
            direction: t.direction,
            name: t.name,
            path: t.path.into(),
            transfer_key: None,
            reachable_from_internet: false,
            state: t.state,
            code: None,
            files: t.files,
            total: t.total,
            done: t.done,
            message: t.message,
            saved: t.saved.map(PathBuf::from),
            contact: t.contact,
            show_transfer_key: false,
            created_at: t.created_at,
        }
    }
}

impl Data {
    /// What was kept, before the service has said anything.
    pub fn kept(store: &Store) -> Data {
        let (ended, transfers) = store.load();
        Data {
            ended,
            transfers: transfers
                .into_iter()
                .map(TransferInfo::from)
                .filter(|t| t.state.is_finished())
                .map(|t| (t.id.clone(), t))
                .collect(),
            ..Data::default()
        }
    }

    /// Moves a link to the ended ones; call it before `links` lets go of it.
    pub fn end_link(&mut self, id: &str, reason: Reason) -> bool {
        let mut activity = self.activity.end(id);
        let Some(s) = self.links.shares.get(id) else {
            return false;
        };
        let sentence = reason.sentence();
        activity.push(Entry::now(format!("Sharing ended. {sentence}")));
        let ended = EndedShare {
            id: s.id.clone(),
            name: s.name.clone(),
            path: s.path.display().to_string(),
            len: s.len,
            completed: s.completed,
            max_downloads: s.max_downloads,
            created_at: s.created_at,
            reason,
            at: format::now(),
            activity,
        };
        self.ended.retain(|e| e.id != id);
        self.ended.insert(0, ended);
        self.ended.truncate(LIMIT);
        true
    }

    /// Takes the links the service has, when it is (again) connected: the ones it no longer has ended while the
    /// app was not listening.
    pub fn load_links(&mut self, shares: Vec<ShareInfo>) -> bool {
        let now: HashSet<&str> = shares.iter().map(|s| s.id.as_str()).collect();
        let gone: Vec<String> = self
            .links
            .shares
            .keys()
            .filter(|id| !now.contains(id.as_str()))
            .cloned()
            .collect();
        for id in &gone {
            self.end_link(id, Reason::ServiceStopped);
        }
        for share in &shares {
            self.activity.started(share);
        }
        self.links.load(shares);
        !gone.is_empty()
    }

    pub fn ended_rows(&self) -> Vec<EndedRow> {
        self.ended.iter().map(EndedShare::row).collect()
    }
}

/// The file the history is kept in; without one, it is kept in memory only (tests).
#[derive(Default)]
pub struct Store {
    file: Option<PathBuf>,
    writing: Mutex<()>,
}

#[derive(Serialize)]
struct Kept {
    shares: Vec<EndedShare>,
    transfers: Vec<EndedTransfer>,
}

impl Store {
    /// In the folder QuicFiles keeps its data in.
    pub fn open() -> Store {
        // The folder as it is now, with what an older version left.
        let file = control::ensure_home()
            .ok()
            .map(|d| d.join("app-history.json"));
        Store {
            file,
            writing: Mutex::default(),
        }
    }

    /// One entry that does not read (written by another version, say) costs that entry, not the whole list.
    fn load(&self) -> (Vec<EndedShare>, Vec<EndedTransfer>) {
        fn list<T: DeserializeOwned>(kept: &mut Value, name: &str) -> Vec<T> {
            match kept.get_mut(name).map(Value::take) {
                Some(Value::Array(all)) => all
                    .into_iter()
                    .filter_map(|e| serde_json::from_value(e).ok())
                    .collect(),
                _ => Vec::new(),
            }
        }
        let mut kept = self
            .file
            .as_ref()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or(Value::Null);
        (list(&mut kept, "shares"), list(&mut kept, "transfers"))
    }

    /// Keeps the history as `data` has it now.
    pub fn save(&self, data: &Mutex<Data>) {
        let Some(file) = &self.file else { return };
        // Held from reading the data to the end: an older list never replaces a newer one.
        let _writing = self.writing.lock().expect("history lock");
        let kept = {
            let d = data.lock().expect("data lock");
            let mut transfers: Vec<&TransferInfo> = d
                .transfers
                .values()
                .filter(|t| t.state.is_finished())
                .collect();
            transfers.sort_by_key(|t| std::cmp::Reverse(t.created_at));
            transfers.truncate(LIMIT);
            Kept {
                shares: d.ended.clone(),
                transfers: transfers.into_iter().map(EndedTransfer::from).collect(),
            }
        };
        // As on a Mac, one that cannot be written is not worth a message: the next one tries again.
        let _ = write(file, &kept);
    }
}

/// Writes the file whole or not at all: to a temporary name first, then renamed into its place. Only its owner
/// can read it; on Windows, the folder is in the user's own profile.
fn write(file: &Path, kept: &Kept) -> Result<()> {
    let tmp = file.with_extension(format!("json.{}", std::process::id()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = (|| -> Result<()> {
        let mut out = options.open(&tmp)?;
        out.write_all(&serde_json::to_vec(kept)?)?;
        out.sync_all()?;
        drop(out);
        Ok(std::fs::rename(&tmp, file)?)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// Connects the buttons of the ended links.
pub fn wire(ui: &AppWindow, app: &Arc<App>) {
    let change = |change: fn(&mut Vec<EndedShare>, &str)| {
        let this = app.clone();
        move |id: slint::SharedString| {
            change(&mut this.data.lock().expect("data lock").ended, &id);
            this.history.save(&this.data);
            this.render();
        }
    };
    ui.on_forget_ended(change(|ended, id| ended.retain(|e| e.id != id)));
    let clear = change(|ended, _| ended.clear());
    ui.on_clear_ended(move || clear(slint::SharedString::new()));
    ui.on_still_there(|path| Path::new(path.as_str()).exists());
    let weak = slint::ComponentHandle::as_weak(ui);
    ui.on_share_again(move |path| {
        let Some(ui) = weak.upgrade() else { return };
        ui.invoke_take(path);
        ui.set_page(PAGE_SEND);
    });
}

#[cfg(test)]
mod tests {
    use quicfiles_core::api::Event;
    use slint::Model;

    use super::*;
    use crate::{
        PAGE_LINKS,
        testing::{button, enabled, on_event_loop, run_until, shown, window_with_service},
        tests::{share, transfer},
        transfer_row,
    };

    fn store(dir: &Path) -> Store {
        Store {
            file: Some(dir.join("app-history.json")),
            writing: Mutex::default(),
        }
    }

    fn ended(id: &str) -> Event {
        Event::ShareEnded {
            id: id.into(),
            reason: EndReason::Locked,
        }
    }

    #[test]
    fn what_ended_is_kept_without_its_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(dir.path());
        let data = Mutex::new(Data::kept(&store));
        {
            let mut d = data.lock().unwrap();
            assert!(d.ended.is_empty() && d.transfers.is_empty(), "no file yet");
            d.apply(Event::ShareStarted { share: share() });
            d.apply(Event::DownloadStarted {
                id: "a1".into(),
                from: "203.0.113.7".into(),
                resumed_at_percent: None,
            });
            assert!(d.apply(ended("a1")).contains(&crate::Effect::Save));
            // It ended already, or was never known: nothing to keep.
            assert!(d.apply(ended("a1")).is_empty());
            let running = TransferInfo {
                id: "d2".into(),
                ..transfer(TransferState::Waiting, "222222")
            };
            assert!(
                !d.apply(Event::TransferUpdated { transfer: running })
                    .contains(&crate::Effect::Save)
            );
            let done = TransferInfo {
                saved: Some("/home/example/holiday.zip".into()),
                message: Some("As before.".into()),
                contact: Some("Laptop".into()),
                ..transfer(TransferState::Done, "111111")
            };
            assert!(
                d.apply(Event::TransferUpdated { transfer: done })
                    .contains(&crate::Effect::Save)
            );
        }
        store.save(&data);

        let text = std::fs::read_to_string(dir.path().join("app-history.json")).unwrap();
        for secret in ["#key", "https://", "qf1-", "111111", "222222", "sha256"] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let file = std::fs::metadata(dir.path().join("app-history.json")).unwrap();
            assert_eq!(file.permissions().mode() & 0o777, 0o600);
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);

        // The next launch finds it, and only what is over.
        let before = data.into_inner().unwrap();
        let after = Data::kept(&store);
        assert_eq!(after.ended, before.ended);
        let row = &after.ended_rows()[0];
        assert!(row.summary.starts_with("Locked · "), "{}", row.summary);
        assert!(
            row.detail
                .contains("Someone typed a wrong passphrase five times.")
        );
        assert!(row.activity.contains("Download started from 203.0.113.7."));
        assert!(row.activity.ends_with("five times."), "{}", row.activity);
        assert_eq!(after.transfers.len(), 1);
        let (mut was, is) = (before.transfers["d1"].clone(), &after.transfers["d1"]);
        assert_eq!((&is.transfer_key, &is.code), (&None, &None));
        (was.transfer_key, was.code, was.show_transfer_key) = (None, None, false);
        assert_eq!(transfer_row(is, 0), transfer_row(&was, 0));
    }

    #[test]
    fn an_entry_that_does_not_read_costs_that_entry_only() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(dir.path());
        let data = Mutex::new(Data::default());
        {
            let mut d = data.lock().unwrap();
            for id in ["a", "b"] {
                let share = ShareInfo {
                    id: id.into(),
                    ..share()
                };
                d.apply(Event::ShareStarted { share });
                d.apply(ended(id));
            }
            let transfer = transfer(TransferState::Cancelled, "111111");
            d.apply(Event::TransferUpdated { transfer });
        }
        store.save(&data);
        let file = dir.path().join("app-history.json");
        let mut kept: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        kept["shares"][0]["reason"] = "not_known_yet".into();
        std::fs::write(&file, kept.to_string()).unwrap();
        let read = Data::kept(&store);
        let ids: Vec<&str> = read.ended.iter().map(|e| e.id.as_str()).collect();
        assert_eq!((ids, read.transfers.len()), (vec!["a"], 1));

        kept["shares"] = "nothing like a list".into();
        std::fs::write(&file, kept.to_string()).unwrap();
        assert_eq!(Data::kept(&store).transfers.len(), 1);
        std::fs::write(&file, "{\"shares\": [").unwrap();
        assert!(Data::kept(&store).ended.is_empty());
        // And it is written again.
        store.save(&data);
        assert_eq!(Data::kept(&store).ended.len(), 2);
    }

    #[test]
    fn the_newest_hundred_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(dir.path());
        let data = Mutex::new(Data::default());
        for n in 0..=100 {
            let mut d = data.lock().unwrap();
            let share = ShareInfo {
                id: format!("a{n}"),
                ..share()
            };
            d.apply(Event::ShareStarted { share });
            d.apply(ended(&format!("a{n}")));
            let transfer = TransferInfo {
                id: format!("d{n}"),
                created_at: n,
                ..transfer(TransferState::Done, "111111")
            };
            d.apply(Event::TransferUpdated { transfer });
        }
        store.save(&data);
        let read = Data::kept(&store);
        assert_eq!((read.ended.len(), read.transfers.len()), (100, 100));
        assert_eq!(read.ended[0].id, "a100");
        assert!(read.ended.iter().all(|e| e.id != "a0"));
        assert!(!read.transfers.contains_key("d0"));
    }

    /// The service was gone, and so are its links; one it still has goes on as it was.
    #[test]
    fn a_link_the_service_no_longer_has_has_ended() {
        let mut d = Data::default();
        let kept = ShareInfo {
            id: "b2".into(),
            ..share()
        };
        assert!(!d.load_links(vec![share(), kept.clone()]));
        assert!(!d.load_links(vec![share(), kept.clone()]));
        assert!(d.load_links(vec![kept]));
        assert_eq!(d.ended.len(), 1);
        assert_eq!(
            (d.ended[0].id.as_str(), d.ended[0].reason),
            ("a1", Reason::ServiceStopped)
        );
        let row = d.link_rows().remove(0);
        assert!(row.activity.ends_with("Sharing started."));
    }

    #[test]
    fn what_a_stopped_service_lost_is_over() {
        on_event_loop(|| {
            let rt = tokio::runtime::Runtime::new().unwrap();
            let (ui, app, _asked) = window_with_service(&rt, |request| {
                Some(match request {
                    "GET /v1/me" => {
                        r#"{"name":"Laptop","port":40000,"receive_dir":"/home/example"}"#.into()
                    }
                    _ => "[]".into(),
                })
            });
            app.apply(Event::ShareStarted { share: share() });
            let transfer = transfer(TransferState::Transferring, "111111");
            app.apply(Event::TransferUpdated { transfer });
            let client = app.client().unwrap();
            rt.block_on(app.load(&client)).unwrap();
            run_until(|| ui.get_ended().row_count() == 1 && ui.get_links().row_count() == 0);
            let d = app.data.lock().unwrap();
            assert_eq!(d.transfers["d1"].state, TransferState::Failed);
            assert_eq!(d.ended[0].reason, Reason::ServiceStopped);
        });
    }

    /// The ended links in the window: opened, shared again, taken off the list.
    #[test]
    fn an_ended_link_is_seen_shared_again_and_forgotten() {
        on_event_loop(|| {
            let dir = tempfile::tempdir().unwrap();
            let there = dir.path().join("report.pdf");
            std::fs::write(&there, "x").unwrap();
            let rt = tokio::runtime::Runtime::new().unwrap();
            let (ui, app, _asked) = window_with_service(&rt, |_| None);
            for (id, path) in [("a1", there.clone()), ("b2", dir.path().join("gone.pdf"))] {
                let share = ShareInfo {
                    id: id.into(),
                    name: path.file_name().unwrap().to_string_lossy().into(),
                    path,
                    ..share()
                };
                app.apply(Event::ShareStarted { share });
                app.apply(ended(id));
            }
            ui.set_page(PAGE_LINKS);
            run_until(|| ui.get_ended().row_count() == 2);
            assert_eq!(shown(&ui, "gone.pdf"), 1);

            // The newest first; its file is gone, so it cannot be shared again.
            button(&ui, "Details")
                .unwrap()
                .invoke_accessible_default_action();
            assert_eq!(enabled(&ui, "Share Again…"), Some(false));
            assert_eq!(shown(&ui, "It is no longer where it was."), 1);
            button(&ui, "Remove from History")
                .unwrap()
                .invoke_accessible_default_action();
            run_until(|| ui.get_ended().row_count() == 1);

            button(&ui, "Details")
                .unwrap()
                .invoke_accessible_default_action();
            button(&ui, "Share Again…")
                .unwrap()
                .invoke_accessible_default_action();
            assert_eq!(ui.get_page(), PAGE_SEND);
            assert_eq!(ui.get_send_path(), there.display().to_string());

            ui.set_page(PAGE_LINKS);
            button(&ui, "Clear History")
                .unwrap()
                .invoke_accessible_default_action();
            run_until(|| ui.get_ended().row_count() == 0);
            assert!(button(&ui, "Clear History").is_none());
            assert!(app.data.lock().unwrap().ended.is_empty());

            // A finished transfer is taken off the list, and one under way is not.
            for (id, state) in [
                ("d1", TransferState::Done),
                ("d2", TransferState::Failed),
                ("d3", TransferState::Waiting),
            ] {
                let transfer = TransferInfo {
                    id: id.into(),
                    ..transfer(state, "111111")
                };
                app.apply(Event::TransferUpdated { transfer });
            }
            ui.invoke_forget_transfer("d1".into());
            assert_eq!(app.data.lock().unwrap().transfers.len(), 2);
            ui.invoke_clear_finished();
            assert_eq!(app.data.lock().unwrap().transfers.len(), 1);
        });
    }
}
