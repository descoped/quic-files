//! QuicFiles for Windows and Linux. The window talks to `quicfilesd`, the service beside it that does
//! the sharing, the same one the Mac app and the command line use: it starts it when it is not running,
//! follows its events and puts the owner's answers to it.
//!
//! The Slint event loop runs on the main thread; the service is talked to from a Tokio runtime, and what
//! it says is drawn by handing plain rows to the event loop.

#![cfg_attr(windows, windows_subsystem = "windows")]

mod access;
mod activity;
mod contacts;
mod dropped;
mod folder;
mod format;
mod history;
mod qr;
#[cfg(any(windows, test))]
mod signed;
#[cfg(test)]
mod testing;
mod updates;

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result};
use quicfiles_client::Client;
use quicfiles_core::api::{
    ChangeShare, ContactInfo, CreateShare, Direction, Event, MeInfo, PairingInfo, PairingRole,
    PairingState, ReceiveDirect, SendDirect, ShareInfo, TransferInfo, TransferState,
};
use quicfiles_core::follow::{Download, Links, PENDING_LINK, Questions};
use rfd::{AsyncFileDialog, FileHandle};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

slint::include_modules!();

const PAGE_SEND: i32 = 0;
const PAGE_TRANSFERS: i32 = 2;
const PAGE_CONTACTS: i32 = 3;
const PAGE_LINKS: i32 = 4;

/// What the service has said, as the window shows it.
#[derive(Default)]
struct Data {
    transfers: BTreeMap<String, TransferInfo>,
    speeds: HashMap<String, u64>,
    contacts: Vec<ContactInfo>,
    pairings: BTreeMap<String, PairingInfo>,
    links: Links,
    activity: activity::Activity,
    /// The links that ended, the newest first.
    ended: Vec<history::EndedShare>,
    questions: Questions,
}

/// What an event asks of the window, besides drawing it again.
#[derive(Debug, PartialEq)]
enum Effect {
    /// A line across the top, for a while.
    Notice(String),
    /// Something waits for the owner on this page.
    Show(i32),
    /// Ask the service again whether it can be reached from the internet.
    RefreshReach,
    /// Something is over: keep it for the next launch.
    Save,
}

impl Data {
    /// Takes in what the service said, and tells what it asks of the window.
    fn apply(&mut self, event: Event) -> Vec<Effect> {
        let mut effects = Vec::new();
        match event {
            Event::TransferUpdated { transfer } => {
                // The first transfer opens the service's node: whether it can be reached is known now.
                if !self.transfers.contains_key(&transfer.id) {
                    effects.push(Effect::RefreshReach);
                }
                let asking = matches!(
                    transfer.state,
                    TransferState::ConfirmCode | TransferState::Offered
                );
                let code = transfer.code.as_deref();
                if self
                    .questions
                    .ask(&transfer.id, asking, transfer.state, code)
                {
                    effects.push(Effect::Show(PAGE_TRANSFERS));
                }
                if transfer.state.is_finished() {
                    self.speeds.remove(&transfer.id);
                    effects.push(Effect::Save);
                }
                self.transfers.insert(transfer.id.clone(), transfer);
            }
            Event::TransferProgress {
                id,
                done,
                total,
                bytes_per_sec,
            } => {
                if let Some(t) = self.transfers.get_mut(&id) {
                    t.done = done;
                    t.total = total;
                }
                self.speeds.insert(id, bytes_per_sec);
            }
            Event::PairingUpdated { pairing } => {
                let asking = pairing.state == PairingState::ConfirmCode;
                let code = pairing.code.as_deref();
                if self.questions.ask(&pairing.id, asking, pairing.state, code) {
                    effects.push(Effect::Show(PAGE_CONTACTS));
                }
                if !pairing.state.is_finished() {
                    self.pairings.insert(pairing.id.clone(), pairing);
                } else {
                    self.pairings.remove(&pairing.id);
                    if pairing.state != PairingState::Cancelled
                        && let Some(message) = pairing.message
                    {
                        effects.push(Effect::Notice(message));
                    }
                }
            }
            Event::ContactsChanged { contacts } => {
                self.contacts = contacts;
                effects.push(Effect::RefreshReach);
            }
            // The rest is about links.
            event => {
                self.activity.follow(&event, &self.links);
                if let Event::ShareEnded { id, reason } = &event
                    && self.end_link(id, (*reason).into())
                {
                    effects.push(Effect::Save);
                }
                effects.extend(
                    self.links
                        .apply(event)
                        .and_then(|news| news.notice())
                        .map(Effect::Notice),
                );
            }
        }
        effects
    }

    /// The links, the newest first, as the transfers are.
    fn link_rows(&self) -> Vec<LinkRow> {
        let mut shares: Vec<&ShareInfo> = self.links.shares.values().collect();
        shares.sort_by_key(|s| std::cmp::Reverse(s.created_at));
        shares
            .into_iter()
            .map(|s| LinkRow {
                activity: self.activity.of(&s.id).into(),
                ..link_row(s, self.links.download(&s.id))
            })
            .collect()
    }

    /// The invites, given and joined, the oldest first, as in the Mac app.
    fn pairing_rows(&self) -> Vec<PairingRow> {
        let mut pairings: Vec<&PairingInfo> = self.pairings.values().collect();
        pairings.sort_by_key(|p| p.created_at);
        pairings.into_iter().map(pairing_row).collect()
    }
}

struct App {
    rt: tokio::runtime::Handle,
    ui: slint::Weak<AppWindow>,
    client: RwLock<Option<Client>>,
    data: Mutex<Data>,
    history: history::Store,
    notice_seq: Mutex<u64>,
    #[cfg(windows)]
    updates: updates::Updates,
    /// An update is being installed: the service was stopped for it and is not started again.
    updating: AtomicBool,
}

fn main() -> Result<()> {
    // First: the installer and the updater start this program to tell it of an install, an update or an
    // uninstall, and it exits here when they do.
    updates::startup();
    let rt = tokio::runtime::Runtime::new()?;
    let ui = AppWindow::new()?;
    let app = App::new(&ui, rt.handle(), history::Store::open());
    wire(&ui, &app);
    app.render();
    rt.spawn(follow(app.clone()));
    app.start_updates();
    ui.run()?;
    closed(&app, &rt);
    // Once more, here: a write still waiting for its turn does not run after this.
    app.history.save(&app.data);
    // Work still under way (a download of an update, say) is not waited for: the updater waits for this
    // program to exit before it installs.
    rt.shutdown_timeout(Duration::from_secs(1));
    Ok(())
}

/// The window closed. It stops the service too, unless links are running, files are on their way or an
/// invite waits: those go on, and the window finds them again when it opens.
fn closed(app: &Arc<App>, rt: &tokio::runtime::Runtime) {
    // An update being installed has stopped the service already; a busy one goes on.
    if app.updating.load(Ordering::Acquire) || app.busy() {
        return;
    }
    // An update the owner chose to install once nothing was busy is installed now, and stops the service.
    #[cfg(windows)]
    if app.install_on_quit(rt) {
        return;
    }
    if let Some(client) = app.client() {
        let _ = rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(3), client.shutdown()).await
        });
    }
}

/// Connects to the service (starting it), loads what it has and follows its events; again when it stops.
async fn follow(app: Arc<App>) {
    loop {
        app.status("Starting the sharing service…");
        let client = match Client::connect(true).await {
            Ok(Some(client)) => client,
            Ok(None) => continue,
            Err(e) => {
                app.status(&format!("{e:#}"));
                tokio::time::sleep(Duration::from_secs(3)).await;
                continue;
            }
        };
        // Events first, so nothing that happens while the lists load is missed.
        let loaded = async {
            let events = client.events().await?;
            app.load(&client).await?;
            anyhow::Ok(events)
        };
        let mut events = match loaded.await {
            Ok(events) => events,
            Err(e) => {
                app.status(&format!("{e:#}"));
                tokio::time::sleep(Duration::from_secs(3)).await;
                continue;
            }
        };
        *app.client.write().expect("client lock") = Some(client);
        app.status("Connected to the sharing service.");
        // A service started again has lost what was under way: an update that waited for it goes ahead.
        #[cfg(windows)]
        app.install_when_idle();
        let lost = loop {
            match events.next().await {
                Ok(Some(event)) => app.apply(event),
                Ok(None) => break None,
                Err(e) => break Some(e),
            }
            // An update waiting for the service goes ahead once nothing is shared or on its way.
            #[cfg(windows)]
            app.install_when_idle();
        };
        *app.client.write().expect("client lock") = None;
        // An update stops the service on purpose; it is started again only if the update does not go ahead.
        while app.updating.load(Ordering::Acquire) {
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        // An error is no stop: the service may well run, and say something this app cannot read.
        let wait = match lost {
            None => {
                app.status("The sharing service stopped; starting it again…");
                1
            }
            Some(e) => {
                app.status(&format!(
                    "Lost the connection to the sharing service: {e:#}. Connecting again…"
                ));
                3
            }
        };
        tokio::time::sleep(Duration::from_secs(wait)).await;
    }
}

impl App {
    fn new(ui: &AppWindow, rt: &tokio::runtime::Handle, history: history::Store) -> Arc<Self> {
        Arc::new(App {
            rt: rt.clone(),
            ui: ui.as_weak(),
            client: RwLock::default(),
            data: Mutex::new(Data::kept(&history)),
            history,
            notice_seq: Mutex::default(),
            #[cfg(windows)]
            updates: updates::Updates::new(),
            updating: AtomicBool::new(false),
        })
    }

    fn client(&self) -> Option<Client> {
        self.client.read().expect("client lock").clone()
    }

    /// Links are running, files are on their way or an invite waits: the service must go on.
    fn busy(&self) -> bool {
        let d = self.data.lock().expect("data lock");
        !d.links.shares.is_empty()
            || d.transfers.values().any(|t| !t.state.is_finished())
            || d.pairings.values().any(|p| !p.state.is_finished())
    }

    fn status(&self, text: &str) {
        let text = SharedString::from(text);
        let _ = self.ui.upgrade_in_event_loop(move |ui| ui.set_status(text));
    }

    /// A line across the top, for a while.
    fn notice(self: &Arc<Self>, text: String) {
        let seq = {
            let mut seq = self.notice_seq.lock().expect("notice lock");
            *seq += 1;
            *seq
        };
        let _ = self
            .ui
            .upgrade_in_event_loop(move |ui| ui.set_notice(text.into()));
        let this = self.clone();
        self.rt.spawn(async move {
            tokio::time::sleep(Duration::from_secs(10)).await;
            if *this.notice_seq.lock().expect("notice lock") == seq {
                let _ = this
                    .ui
                    .upgrade_in_event_loop(|ui| ui.set_notice(SharedString::new()));
            }
        });
    }

    /// Runs `work` with the service; an error is shown as a notice.
    fn act<F>(self: &Arc<Self>, work: impl FnOnce(Client) -> F + Send + 'static)
    where
        F: Future<Output = Result<()>> + Send + 'static,
    {
        let this = self.clone();
        self.rt.spawn(async move {
            let result = match this.client() {
                Some(client) => work(client).await,
                None => Err(anyhow::anyhow!(
                    "the sharing service is not running yet; try again in a moment"
                )),
            };
            if let Err(e) = result {
                this.notice(format::sentence(&format!("{e:#}")));
            }
        });
    }

    /// Keeps the history as it is now, on a thread of its own: neither the window nor the service's events wait for
    /// the disk.
    fn keep_history(self: &Arc<Self>) {
        let this = self.clone();
        self.rt
            .spawn_blocking(move || this.history.save(&this.data));
    }

    async fn load(self: &Arc<Self>, client: &Client) -> Result<()> {
        let (shares, transfers, contacts, pairings, me) = tokio::try_join!(
            client.list(),
            client.transfers(),
            client.contacts(),
            client.pairings(),
            client.me(),
        )?;
        let over = {
            let mut d = self.data.lock().expect("data lock");
            let mut over = transfers.iter().any(|t| t.state.is_finished());
            // What was under way here and the service no longer has, it lost when it stopped.
            let running: HashSet<&str> = transfers.iter().map(|t| t.id.as_str()).collect();
            for t in d.transfers.values_mut() {
                if !t.state.is_finished() && !running.contains(t.id.as_str()) {
                    t.state = TransferState::Failed;
                    t.message = Some("The sharing service stopped before it finished.".into());
                    over = true;
                }
            }
            d.transfers
                .extend(transfers.into_iter().map(|t| (t.id.clone(), t)));
            over |= d.load_links(shares);
            d.contacts = contacts;
            d.pairings = pairings.into_iter().map(|p| (p.id.clone(), p)).collect();
            over
        };
        if over {
            self.keep_history();
        }
        self.show_me(me, true);
        self.render();
        Ok(())
    }

    /// Asks the service again whether it can be reached from the internet, for Settings.
    fn refresh_reach(self: &Arc<Self>) {
        let this = self.clone();
        self.act(move |c| async move {
            let reach = format::reach(c.me().await?.reachable_from_internet);
            let _ = this
                .ui
                .upgrade_in_event_loop(move |ui| ui.set_me_reach(reach.into()));
            Ok(())
        });
    }

    /// Fills Settings (and, the first time, where received files go) from what the service says.
    fn show_me(&self, me: MeInfo, first: bool) {
        let _ = self.ui.upgrade_in_event_loop(move |ui| {
            ui.set_me_name(me.name.into());
            ui.set_me_port(me.port.to_string().into());
            ui.set_me_public(
                me.public
                    .map(|ip| ip.to_string())
                    .unwrap_or_default()
                    .into(),
            );
            ui.set_me_dir(me.receive_dir.display().to_string().into());
            ui.set_me_reach(format::reach(me.reachable_from_internet).into());
            if first && ui.get_receive_dir().is_empty() {
                ui.set_receive_dir(me.receive_dir.display().to_string().into());
            }
        });
    }

    /// Takes an event in, and does what it asks of the window.
    fn apply(self: &Arc<Self>, event: Event) {
        let effects = self.data.lock().expect("data lock").apply(event);
        for effect in effects {
            match effect {
                Effect::Notice(text) => self.notice(text),
                Effect::Show(page) => {
                    let _ = self.ui.upgrade_in_event_loop(move |ui| ui.set_page(page));
                }
                Effect::RefreshReach => self.refresh_reach(),
                Effect::Save => self.keep_history(),
            }
        }
        self.render();
    }

    /// Draws everything from `data`.
    fn render(&self) {
        let d = self.data.lock().expect("data lock");
        let mut transfers: Vec<&TransferInfo> = d.transfers.values().collect();
        transfers.sort_by_key(|t| std::cmp::Reverse(t.created_at));
        let asking = transfers
            .iter()
            .filter(|t| matches!(t.state, TransferState::ConfirmCode | TransferState::Offered))
            .count();
        let transfers: Vec<TransferRow> = transfers
            .into_iter()
            .map(|t| transfer_row(t, d.speeds.get(&t.id).copied().unwrap_or(0)))
            .collect();
        let pairings = d.pairing_rows();
        let pairings_asking = d
            .pairings
            .values()
            .filter(|p| p.state == PairingState::ConfirmCode)
            .count();
        let contacts: Vec<ContactRow> = d
            .contacts
            .iter()
            .map(|c| ContactRow {
                id: c.id.clone().into(),
                name: c.name.clone().into(),
                seen: format::seen(c.last_seen).into(),
            })
            .collect();
        let recipients: Vec<SharedString> =
            std::iter::once("A one-off transfer key (with a code)".into())
                .chain(d.contacts.iter().map(|c| c.name.clone().into()))
                .collect();
        let links = d.link_rows();
        let ended = d.ended_rows();
        drop(d);
        let _ = self.ui.upgrade_in_event_loop(move |ui| {
            if let Some(m) = refresh(&ui.get_transfers(), transfers) {
                ui.set_transfers(m);
            }
            ui.set_transfers_asking(i32::try_from(asking).unwrap_or(i32::MAX));
            if let Some(m) = refresh(&ui.get_pairings(), pairings) {
                ui.set_pairings(m);
            }
            ui.set_pairings_asking(i32::try_from(pairings_asking).unwrap_or(i32::MAX));
            if let Some(m) = refresh(&ui.get_contacts(), contacts) {
                ui.set_contacts(m);
            }
            if ui.get_recipient_index() as usize >= recipients.len() {
                ui.set_recipient_index(0);
            }
            if let Some(m) = refresh(&ui.get_recipients(), recipients) {
                ui.set_recipients(m);
            }
            if let Some(m) = refresh(&ui.get_links(), links) {
                ui.set_links(m);
            }
            if let Some(m) = refresh(&ui.get_ended(), ended) {
                ui.set_ended(m);
            }
        });
    }

    fn contact_id(&self, index: i32) -> Option<String> {
        let d = self.data.lock().expect("data lock");
        usize::try_from(index - 1)
            .ok()
            .and_then(|i| d.contacts.get(i))
            .map(|c| c.id.clone())
    }
}

/// Puts `rows` into the model on screen in place, telling it only of the rows that changed. A new model
/// would make Slint build every card again, twice a second while a file moves, and a click whose press
/// and release fell on either side of that was lost (Cancel, Codes Match). Gives a new model only when
/// there is none yet.
fn refresh<T: Clone + PartialEq + 'static>(
    current: &ModelRc<T>,
    rows: Vec<T>,
) -> Option<ModelRc<T>> {
    let Some(model) = current.as_any().downcast_ref::<VecModel<T>>() else {
        return Some(ModelRc::new(VecModel::from(rows)));
    };
    let count = rows.len();
    for (i, row) in rows.into_iter().enumerate() {
        if i >= model.row_count() {
            model.push(row);
        } else if model.row_data(i).as_ref() != Some(&row) {
            model.set_row_data(i, row);
        }
    }
    while model.row_count() > count {
        model.remove(model.row_count() - 1);
    }
    None
}

fn state_name(state: TransferState) -> &'static str {
    match state {
        TransferState::Waiting => "waiting",
        TransferState::ConfirmCode => "confirm_code",
        TransferState::ShowCode => "show_code",
        TransferState::Offered => "offered",
        TransferState::Transferring => "transferring",
        TransferState::Done => "done",
        TransferState::Failed => "failed",
        TransferState::Cancelled => "cancelled",
    }
}

fn transfer_row(t: &TransferInfo, speed: u64) -> TransferRow {
    let sending = t.direction == Direction::Send;
    let who = t.contact.as_deref().unwrap_or(if sending {
        "the recipient"
    } else {
        "the sender"
    });
    let mut detail = if sending {
        format!("To {who}")
    } else {
        format!("From {who}")
    };
    if !t.files.is_empty() {
        let n = t.files.len();
        detail.push_str(&format!(
            " · {} · {}",
            if n == 1 {
                "1 file".into()
            } else {
                format!("{n} files")
            },
            format::bytes(t.total)
        ));
    }
    let title = if t.name.is_empty() {
        "Waiting for the list of files".to_owned()
    } else {
        t.name.clone()
    };
    let mut files: Vec<String> = t
        .files
        .iter()
        .take(8)
        .map(|f| format!("{}  ({})", f.path, format::bytes(f.size)))
        .collect();
    if t.files.len() > 8 {
        files.push(format!("… and {} more", t.files.len() - 8));
    }
    if !sending {
        files.push(format!("To be saved in {}", t.path.display()));
    }
    let mut progress = format!("{} of {}", format::bytes(t.done), format::bytes(t.total));
    if speed > 0 {
        progress.push_str(&format!(" · {}/s", format::bytes(speed)));
    }
    TransferRow {
        id: t.id.clone().into(),
        title: title.into(),
        detail: detail.into(),
        sending,
        state: state_name(t.state).into(),
        code: t.code.clone().unwrap_or_default().into(),
        transfer_key: t.transfer_key.clone().unwrap_or_default().into(),
        show_transfer_key: t.show_transfer_key,
        reachable: t.reachable_from_internet,
        message: t.message.clone().unwrap_or_default().into(),
        fraction: if t.total == 0 {
            0.0
        } else {
            (t.done as f64 / t.total as f64) as f32
        },
        progress: progress.into(),
        files: files.join("\n").into(),
        saved: t
            .saved
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default()
            .into(),
        finished: t.state.is_finished(),
    }
}

fn pairing_row(p: &PairingInfo) -> PairingRow {
    PairingRow {
        id: p.id.clone().into(),
        inviting: p.role == PairingRole::Invite,
        state: match p.state {
            PairingState::Waiting => "waiting",
            PairingState::ConfirmCode => "confirm_code",
            PairingState::ShowCode => "show_code",
            PairingState::Done => "done",
            PairingState::Failed => "failed",
            PairingState::Cancelled => "cancelled",
        }
        .into(),
        code: p.code.clone().unwrap_or_default().into(),
        invite: p.invite.clone().unwrap_or_default().into(),
        peer: p
            .peer
            .clone()
            .unwrap_or_else(|| "the other person".into())
            .into(),
        message: p.message.clone().unwrap_or_default().into(),
    }
}

/// A link served on this computer only (`quicfiles send --local`): its host is a loopback address.
fn is_loopback_link(link: &str) -> bool {
    let host = link
        .split_once("://")
        .map_or(link, |(_, rest)| rest)
        .split(['/', '#'])
        .next()
        .unwrap_or_default();
    // "[::1]:8080" or "[::1]", else "127.0.0.1:8080" or "localhost".
    let host = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or_default(),
        None => host.split(':').next().unwrap_or_default(),
    };
    host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn link_row(s: &ShareInfo, download: Option<&Download>) -> LinkRow {
    let mut detail = format!(
        "{} · {} of {} download{} · ends {}",
        format::bytes(s.len),
        s.completed,
        s.max_downloads,
        if s.max_downloads == 1 { "" } else { "s" },
        format::until(s.expires_at)
    );
    if s.active_downloads > 0 {
        detail.push_str(&format!(" · {} downloading now", s.active_downloads));
    }
    let (fraction, progress) = match download {
        Some(d) => {
            let fraction = d.fraction();
            let progress = format!(
                "{}% · {} of {} · {}/s",
                (fraction * 100.0) as u32,
                format::bytes(d.sent),
                format::bytes(d.len),
                format::bytes(d.bytes_per_sec)
            );
            (fraction as f32, progress)
        }
        None => (0.0, String::new()),
    };
    LinkRow {
        id: s.id.clone().into(),
        name: s.name.clone().into(),
        link: s.link.clone().into(),
        local: s.curl.is_none() && is_loopback_link(&s.link),
        curl: s.curl.clone().unwrap_or_default().into(),
        curl_windows: s.curl_windows.clone().unwrap_or_default().into(),
        sealed: s.sealed,
        sha256: s.sha256.clone().into(),
        detail: detail.into(),
        access: access::line(&s.allow, s.passphrase).into(),
        pending: if s.pending { PENDING_LINK } else { "" }.into(),
        fraction,
        progress: progress.into(),
        activity: SharedString::new(),
    }
}

/// How many downloads a link allows, as typed. What is no such number (nothing, or one too large) is 0, which
/// the service refuses, saying what it allows.
fn download_count(typed: &str) -> u32 {
    typed.trim().parse().unwrap_or(0)
}

/// Work under way that the window shows in one of its properties, and does not start again meanwhile. The
/// property is cleared when this is dropped: however the work ends, and when it never runs (no service yet).
struct Busy {
    ui: slint::Weak<AppWindow>,
    set: fn(&AppWindow, bool),
}

impl Busy {
    fn new(ui: &AppWindow, set: fn(&AppWindow, bool)) -> Self {
        set(ui, true);
        let ui = ui.as_weak();
        Busy { ui, set }
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        let set = self.set;
        let _ = self.ui.upgrade_in_event_loop(move |ui| set(&ui, false));
    }
}

/// Asks for a file or folder in the system's dialog, and puts its path in the window. The event loop goes on
/// meanwhile, so the window is still drawn and shows what the service says.
fn choose<F>(
    ui: &slint::Weak<AppWindow>,
    pick: fn(AsyncFileDialog) -> F,
    set: fn(&AppWindow, SharedString),
) where
    F: Future<Output = Option<FileHandle>> + 'static,
{
    let Some(ui) = ui.upgrade() else { return };
    ui.set_choosing(true);
    // In front of the window, never behind it.
    let dialog = AsyncFileDialog::new().set_parent(&ui.window().window_handle());
    let weak = ui.as_weak();
    let _ = slint::spawn_local(async move {
        let picked = pick(dialog).await;
        let Some(ui) = weak.upgrade() else { return };
        ui.set_choosing(false);
        if let Some(file) = picked {
            set(&ui, file.path().display().to_string().into());
        }
    });
}

/// Opens, in the system's file manager, the folder that was saved, or the one a saved file is in.
fn open_folder(saved: &str) {
    let folder = folder_of(Path::new(saved));
    let opener = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut command = std::process::Command::new(opener);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Always quoted: Explorer reads a comma outside quotes as the end of the path. No path has a quote.
        command.raw_arg(format!("\"{}\"", folder.display()));
    }
    #[cfg(not(windows))]
    command.arg(&folder);
    let _ = command.spawn();
}

/// `path` when it is a folder; otherwise the folder it is in. A file is never handed to the file manager.
fn folder_of(path: &Path) -> PathBuf {
    if path.is_dir() {
        path.to_owned()
    } else {
        path.parent().unwrap_or(path).to_owned()
    }
}

/// Does `work` with the clipboard, opened with `open` the first time and kept; one that could not be opened is
/// tried again the next time.
fn with_clipboard<C, T, E>(
    board: &RefCell<Option<C>>,
    open: fn() -> Result<C, E>,
    work: impl FnOnce(&mut C) -> Result<T, E>,
) -> Result<T, E> {
    let mut board = board.borrow_mut();
    let opened = match board.take() {
        Some(opened) => opened,
        None => open()?,
    };
    work(board.insert(opened))
}

/// Connects the window's buttons to the service.
fn wire(ui: &AppWindow, app: &Arc<App>) {
    // The clipboard lives as long as the window: on Linux, what was copied goes when it is dropped.
    let clipboard = Rc::new(RefCell::new(None));

    let weak = ui.as_weak();
    ui.on_choose_file(move || choose(&weak, AsyncFileDialog::pick_file, AppWindow::invoke_take));
    let weak = ui.as_weak();
    ui.on_choose_folder(move || {
        choose(&weak, AsyncFileDialog::pick_folder, AppWindow::invoke_take)
    });
    let weak = ui.as_weak();
    ui.on_choose_receive_dir(move || {
        choose(
            &weak,
            AsyncFileDialog::pick_folder,
            AppWindow::set_receive_dir,
        )
    });
    let weak = ui.as_weak();
    ui.on_choose_me_dir(move || choose(&weak, AsyncFileDialog::pick_folder, AppWindow::set_me_dir));

    ui.on_email_problem(|typed| access::problem(&typed).into());
    let chooser = folder::Chooser::wire(ui, &app.rt);
    let (weak, this) = (ui.as_weak(), app.clone());
    ui.on_send(move || {
        let Some(ui) = weak.upgrade() else { return };
        // The button is off then too. A link for people named wrongly, or for nobody, is never made for anyone.
        if !ui.get_send_problem().is_empty() {
            return;
        }
        let Some(include) = chooser.include() else {
            return;
        };
        let taken = ui.get_send_path();
        let path = PathBuf::from(taken.as_str());
        let busy = Busy::new(&ui, AppWindow::set_busy);
        let weak = weak.clone();
        let done = move |page: Option<i32>| {
            drop(busy);
            let _ = weak.upgrade_in_event_loop(move |ui| {
                // Another file or folder taken meanwhile stays.
                if let Some(page) = page
                    && ui.get_send_path() == taken
                {
                    ui.invoke_take(SharedString::new());
                    ui.set_link_passphrase(SharedString::new());
                    ui.set_page(page);
                }
            });
        };
        if ui.get_send_kind() == SendKind::Direct {
            let to = this.contact_id(ui.get_recipient_index());
            this.act(move |client| async move {
                let sent = client.send_direct(&SendDirect { path, include, to }).await;
                done(sent.is_ok().then_some(PAGE_TRANSFERS));
                sent.map(drop)
            });
        } else {
            let expires_secs = [3600, 86_400, 7 * 86_400]
                .get(ui.get_link_expiry_index() as usize)
                .copied()
                .unwrap_or(86_400);
            let max_downloads = download_count(&ui.get_link_downloads());
            let network = ui.get_send_kind() == SendKind::Network;
            let allow = if ui.get_only_people() && !network {
                access::emails(&ui.get_link_emails())
            } else {
                Vec::new()
            };
            let passphrase =
                Some(ui.get_link_passphrase().to_string()).filter(|p| !p.is_empty() && !network);
            this.act(move |client| async move {
                let made = client
                    .create(&CreateShare {
                        path,
                        expires_secs,
                        max_downloads,
                        allow,
                        passphrase,
                        local: false,
                        include,
                        open: false,
                        network,
                    })
                    .await;
                done(made.is_ok().then_some(PAGE_LINKS));
                made.map(drop)
            });
        }
    });

    let (weak, this) = (ui.as_weak(), app.clone());
    ui.on_receive(move || {
        let Some(ui) = weak.upgrade() else { return };
        let transfer_key: String = ui.get_receive_transfer_key().split_whitespace().collect();
        if transfer_key.is_empty() {
            return;
        }
        let dest = PathBuf::from(ui.get_receive_dir().as_str());
        let receiving = Busy::new(&ui, AppWindow::set_receiving);
        let weak = weak.clone();
        this.act(move |client| async move {
            let _receiving = receiving;
            client
                .receive_direct(&ReceiveDirect { transfer_key, dest })
                .await?;
            let _ = weak.upgrade_in_event_loop(|ui| {
                ui.set_receive_transfer_key(SharedString::new());
                ui.set_page(PAGE_TRANSFERS);
            });
            Ok(())
        });
    });

    let (weak, this, board) = (ui.as_weak(), app.clone(), clipboard.clone());
    ui.on_paste_transfer_key(move || {
        let Some(ui) = weak.upgrade() else { return };
        match with_clipboard(&board, arboard::Clipboard::new, |b| b.get_text()) {
            Ok(text) if !text.trim().is_empty() => ui.set_receive_transfer_key(text.trim().into()),
            // An empty clipboard, or one holding a picture or files, has no text to give.
            Ok(_) | Err(arboard::Error::ContentNotAvailable) => {
                this.notice("There is no text to paste.".into());
            }
            Err(_) => this.notice("Could not paste. Try again.".into()),
        }
    });

    let this = app.clone();
    ui.on_copy(move |text| {
        let copied = with_clipboard(&clipboard, arboard::Clipboard::new, |b| {
            b.set_text(text.to_string())
        });
        this.notice(if copied.is_ok() {
            "Copied.".into()
        } else {
            "Could not copy. Try again.".into()
        });
    });
    ui.on_open(|path| open_folder(&path));

    let this = app.clone();
    ui.on_answer_transfer(move |id, accept| {
        let id = id.to_string();
        this.act(move |c| async move { c.answer_transfer(&id, accept).await });
    });
    let this = app.clone();
    ui.on_cancel_transfer(move |id| {
        let id = id.to_string();
        this.act(move |c| async move { c.cancel_transfer(&id).await });
    });
    let this = app.clone();
    ui.on_forget_transfer(move |id| {
        this.data
            .lock()
            .expect("data lock")
            .transfers
            .remove(id.as_str());
        this.keep_history();
        this.render();
    });
    let this = app.clone();
    ui.on_clear_finished(move || {
        this.data
            .lock()
            .expect("data lock")
            .transfers
            .retain(|_, t| !t.state.is_finished());
        this.keep_history();
        this.render();
    });

    let this = app.clone();
    ui.on_invite(move || this.act(|c| async move { c.invite().await.map(drop) }));
    let (weak, this) = (ui.as_weak(), app.clone());
    ui.on_join(move || {
        let Some(ui) = weak.upgrade() else { return };
        let invite: String = ui.get_join_invite().split_whitespace().collect();
        if invite.is_empty() {
            return;
        }
        let joining = Busy::new(&ui, AppWindow::set_joining);
        let weak = weak.clone();
        this.act(move |c| async move {
            let _joining = joining;
            c.join(&invite).await?;
            let _ = weak.upgrade_in_event_loop(|ui| ui.set_join_invite(SharedString::new()));
            Ok(())
        });
    });
    let this = app.clone();
    ui.on_answer_pairing(move |id, accept| {
        let id = id.to_string();
        this.act(move |c| async move { c.answer_pairing(&id, accept).await });
    });
    let this = app.clone();
    ui.on_cancel_pairing(move |id| {
        let id = id.to_string();
        this.act(move |c| async move { c.cancel_pairing(&id).await });
    });
    let this = app.clone();
    ui.on_remove_contact(move |id| {
        let id = id.to_string();
        this.act(move |c| async move { c.remove_contact(&id).await });
    });
    contacts::wire(ui, app);
    history::wire(ui, app);
    dropped::wire(ui);
    ui.on_qr(|link| qr::image(&link));
    let this = app.clone();
    ui.on_stop_link(move |id| {
        let id = id.to_string();
        this.act(move |c| async move { c.stop(&id).await });
    });
    let this = app.clone();
    ui.on_more_downloads(move |id| {
        let id = id.to_string();
        let more = ChangeShare {
            add_downloads: 1,
            extend_secs: 0,
        };
        this.act(move |c| async move { c.change(&id, &more).await.map(drop) });
    });
    let this = app.clone();
    ui.on_more_time(move |id| {
        let id = id.to_string();
        let more = ChangeShare {
            add_downloads: 0,
            extend_secs: 86_400,
        };
        this.act(move |c| async move { c.change(&id, &more).await.map(drop) });
    });

    let (weak, this) = (ui.as_weak(), app.clone());
    ui.on_save_me(move || {
        let Some(ui) = weak.upgrade() else { return };
        let me = (|| -> Result<MeInfo> {
            let public = ui.get_me_public();
            Ok(MeInfo {
                name: ui.get_me_name().trim().to_owned(),
                port: ui
                    .get_me_port()
                    .trim()
                    .parse()
                    .context("the port is a number from 1024 to 65535")?,
                public: match public.trim() {
                    "" => None,
                    ip => Some(
                        ip.parse()
                            .context("the public address is not an IP address")?,
                    ),
                },
                receive_dir: PathBuf::from(ui.get_me_dir().as_str()),
                reachable_from_internet: None,
            })
        })();
        let me = match me {
            Ok(me) => me,
            Err(e) => return this.notice(format::sentence(&format!("{e:#}"))),
        };
        let app = this.clone();
        this.act(move |c| async move {
            let saved = c.set_me(&me).await?;
            app.show_me(saved, false);
            app.notice("Saved.".into());
            Ok(())
        });
    });

    #[cfg(windows)]
    {
        let this = app.clone();
        ui.on_check_for_updates(move || this.check_for_updates(true));
        let this = app.clone();
        ui.on_install_update(move || this.install_update());
        let this = app.clone();
        ui.on_dont_wait_for_update(move || this.dont_wait_for_update());
    }

    ui.set_page(PAGE_SEND);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A received file's name is the sender's choice, and Explorer runs a program it is handed.
    #[test]
    fn open_folder_opens_a_folder_never_a_received_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("invoice.exe");
        std::fs::write(&file, "MZ").unwrap();
        assert_eq!(folder_of(&file), dir.path());
        assert_eq!(folder_of(dir.path()), dir.path());
        // Moved or deleted since: still not a path that could be run.
        assert_eq!(folder_of(&dir.path().join("gone.bat")), dir.path());
    }

    #[test]
    fn a_local_test_link_is_told_apart() {
        assert!(is_loopback_link("http://127.0.0.1:40371/abc#key"));
        assert!(is_loopback_link("http://localhost:8080/abc"));
        assert!(is_loopback_link("http://[::1]/abc"));
        assert!(is_loopback_link("http://[::1]:8080/abc#key"));
        assert!(!is_loopback_link(
            "https://word-word.trycloudflare.com/abc#key"
        ));
        assert!(!is_loopback_link("https://192.168.1.20:5000/abc"));
    }

    /// A clipboard that could not be opened (another program held it) is opened the next time, and then kept.
    #[test]
    fn a_clipboard_that_failed_is_opened_again() {
        thread_local!(static OPENED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) });
        let open = || {
            OPENED.set(OPENED.get() + 1);
            if OPENED.get() == 1 {
                Err("held by another program")
            } else {
                Ok(String::new())
            }
        };
        let board = RefCell::new(None);
        let copy = |text: &str| {
            with_clipboard(&board, open, |b| {
                b.push_str(text);
                Ok(b.clone())
            })
        };
        assert!(copy("a").is_err());
        assert_eq!(copy("b").unwrap(), "b");
        assert_eq!(copy("c").unwrap(), "bc", "the open one is kept");
        assert_eq!(OPENED.get(), 2);
    }

    /// A link is never made with another number of downloads than the owner typed.
    #[test]
    fn a_wrong_download_count_is_refused() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let allowed = |typed: &str| {
            quicfiles_core::engine::validate(&CreateShare {
                path: file.path().to_owned(),
                expires_secs: 3600,
                max_downloads: download_count(typed),
                allow: Vec::new(),
                passphrase: None,
                local: false,
                include: Vec::new(),
                open: false,
                network: false,
            })
            .is_ok()
        };
        assert!(allowed("3") && allowed(" 1 "));
        for typed in ["", "0", "1001", "99999999999"] {
            assert!(!allowed(typed), "{typed:?}");
        }
    }

    pub(crate) fn transfer(state: TransferState, code: &str) -> TransferInfo {
        TransferInfo {
            id: "d1".into(),
            direction: Direction::Send,
            name: "holiday.zip".into(),
            path: PathBuf::from("/home/example/holiday.zip"),
            transfer_key: Some("qf1-example".into()),
            reachable_from_internet: false,
            state,
            code: Some(code.into()),
            files: Vec::new(),
            total: 0,
            done: 0,
            message: None,
            saved: None,
            contact: None,
            show_transfer_key: true,
            created_at: 100,
        }
    }

    pub(crate) fn share() -> ShareInfo {
        ShareInfo {
            id: "a1".into(),
            name: "report.pdf".into(),
            path: PathBuf::from("/home/example/report.pdf"),
            len: 2_400_000,
            zipped_files: None,
            sha256: "ab".repeat(32),
            link: "https://word-word.example.com/a1#key".into(),
            created_at: 0,
            expires_at: u64::MAX / 2,
            max_downloads: 3,
            completed: 0,
            allow: Vec::new(),
            passphrase: true,
            active_downloads: 0,
            sealed: true,
            curl: None,
            curl_windows: None,
            pending: false,
        }
    }

    /// The recipient's connection dropped, or the sender said the codes were not the same: the transfer waits
    /// again, and the next one to connect brings a new code, which is a new question.
    #[test]
    fn a_new_code_is_a_new_question() {
        let mut d = Data::default();
        let first = d.apply(Event::TransferUpdated {
            transfer: transfer(TransferState::ConfirmCode, "111111"),
        });
        assert!(first.contains(&Effect::Show(PAGE_TRANSFERS)));
        // The same question again is not asked twice.
        assert!(
            d.apply(Event::TransferUpdated {
                transfer: transfer(TransferState::ConfirmCode, "111111"),
            })
            .is_empty()
        );
        d.apply(Event::TransferUpdated {
            transfer: transfer(TransferState::Waiting, "111111"),
        });
        assert_eq!(
            d.apply(Event::TransferUpdated {
                transfer: transfer(TransferState::ConfirmCode, "222222"),
            }),
            [Effect::Show(PAGE_TRANSFERS)]
        );

        // An invite stays open after a code is declined; the next to join brings a new code.
        let pairing = |code: &str| PairingInfo {
            id: "p1".into(),
            role: PairingRole::Invite,
            state: PairingState::ConfirmCode,
            code: Some(code.into()),
            invite: Some("qf1p-example".into()),
            peer: Some("Laptop".into()),
            message: None,
            created_at: 0,
        };
        d.apply(Event::PairingUpdated {
            pairing: pairing("111111"),
        });
        assert_eq!(
            d.apply(Event::PairingUpdated {
                pairing: pairing("222222"),
            }),
            [Effect::Show(PAGE_CONTACTS)]
        );
    }

    #[test]
    fn a_link_shows_how_far_its_download_has_come() {
        let mut d = Data::default();
        d.apply(Event::ShareStarted { share: share() });
        d.apply(Event::DownloadStarted {
            id: "a1".into(),
            from: "203.0.113.7".into(),
            resumed_at_percent: None,
        });
        d.apply(Event::Progress {
            id: "a1".into(),
            sent: 1_200_000,
            len: 2_400_000,
            bytes_per_sec: 300_000,
        });
        let row = d.link_rows().remove(0);
        assert!((row.fraction - 0.5).abs() < 1e-6);
        assert_eq!(row.progress, "50% · 1.2 MB of 2.4 MB · 300.0 KB/s");
        // Done, the bar goes.
        d.apply(Event::DownloadCompleted {
            id: "a1".into(),
            completed: 1,
            max_downloads: 3,
        });
        assert_eq!(d.link_rows()[0].progress, "");
        // Someone guesses the passphrase: the owner is told.
        assert_eq!(
            d.apply(Event::WrongPassphrase {
                id: "a1".into(),
                count: 2,
                max: 5,
            }),
            [Effect::Notice(
                "Someone typed a wrong passphrase for report.pdf (2 of 5).".into()
            )]
        );
    }

    /// Ids are random: the order they sort in says nothing to the owner.
    #[test]
    fn links_are_newest_first_and_invites_oldest_first() {
        let mut d = Data::default();
        for (id, created_at) in [("a", 20), ("b", 30), ("c", 10)] {
            let share = ShareInfo {
                id: id.into(),
                created_at,
                ..share()
            };
            d.apply(Event::ShareStarted { share });
            let pairing = PairingInfo {
                id: id.into(),
                role: PairingRole::Invite,
                state: PairingState::Waiting,
                code: None,
                invite: Some("qf1p-example".into()),
                peer: None,
                message: None,
                created_at,
            };
            d.apply(Event::PairingUpdated { pairing });
        }
        let links: Vec<_> = d.link_rows().into_iter().map(|l| l.id).collect();
        assert_eq!(links, ["b", "a", "c"]);
        let invites: Vec<_> = d.pairing_rows().into_iter().map(|p| p.id).collect();
        assert_eq!(invites, ["c", "a", "b"]);
    }

    #[test]
    fn a_refresh_changes_the_rows_in_place() {
        let first = refresh(&ModelRc::default(), vec![1, 2, 3]).expect("a model the first time");
        let model = first.as_any().downcast_ref::<VecModel<i32>>().unwrap();
        // Same model after: fewer rows, more rows, changed rows.
        assert!(refresh(&first, vec![1, 5]).is_none());
        assert_eq!(model.iter().collect::<Vec<_>>(), [1, 5]);
        assert!(refresh(&first, vec![4, 5, 6, 7]).is_none());
        assert_eq!(model.iter().collect::<Vec<_>>(), [4, 5, 6, 7]);
    }
}

/// The window itself, drawn by Slint's testing backend: what a keyboard reaches and a screen reader reads.
#[cfg(test)]
mod window_tests {
    use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementQuery};
    use slint::platform::{Key, PointerEventButton};

    use super::*;
    use crate::testing::{press, shown};
    use quicfiles_core::follow::COPY_PENDING;

    pub(crate) fn window() -> AppWindow {
        i_slint_backend_testing::init_no_event_loop();
        let ui = AppWindow::new().unwrap();
        ui.show().unwrap();
        ui
    }

    #[test]
    fn the_sidebar_is_reached_by_keyboard_and_read_by_a_screen_reader() {
        let ui = window();
        ui.set_transfers_asking(2);
        // The query meets each element once for every element the window's root is made of: one tab per place.
        let mut tabs = ElementQuery::from_root(&ui)
            .match_descendants()
            .match_type_name("NavItem")
            .match_accessible_role(AccessibleRole::Tab)
            .find_all();
        let mut places = HashSet::new();
        tabs.retain(|t| {
            let at = t.absolute_position();
            places.insert((at.x.to_bits(), at.y.to_bits()))
        });
        let names: Vec<String> = tabs
            .iter()
            .map(|t| t.accessible_label().unwrap_or_default().to_string())
            .collect();
        assert_eq!(
            names,
            [
                "Send",
                "Receive",
                "Transfers, 2 waiting for your answer",
                "Contacts",
                "Links",
                "Settings"
            ]
        );
        assert_eq!(tabs[0].accessible_item_selected(), Some(true));
        // A screen reader's action opens the page.
        tabs[4].invoke_accessible_default_action();
        assert_eq!(ui.get_page(), 4);
        assert_eq!(tabs[4].accessible_item_selected(), Some(true));
        assert_eq!(tabs[0].accessible_item_selected(), Some(false));

        // Tab goes down the sidebar first; Return or Space opens the page.
        ui.set_page(PAGE_SEND);
        press(&ui, Key::Tab);
        press(&ui, Key::Tab);
        press(&ui, Key::Return);
        assert_eq!(ui.get_page(), 1, "Return on Receive");
        press(&ui, Key::Tab);
        press(&ui, Key::Space);
        assert_eq!(ui.get_page(), PAGE_TRANSFERS, "Space on Transfers");
    }

    #[test]
    fn a_link_card_shows_its_download() {
        let ui = window();
        ui.set_page(PAGE_LINKS);
        let row = LinkRow {
            id: "a1".into(),
            name: "report.pdf".into(),
            link: "https://word-word.example.com/a1#key".into(),
            sealed: true,
            fraction: 0.5,
            progress: "50% · 1.2 MB of 2.4 MB · 300.0 KB/s".into(),
            ..Default::default()
        };
        ui.set_links(ModelRc::new(VecModel::from(vec![row.clone()])));
        assert_eq!(shown(&ui, "50% · 1.2 MB of 2.4 MB · 300.0 KB/s"), 1);
        let bars = ElementQuery::from_root(&ui)
            .match_descendants()
            .match_accessible_role(AccessibleRole::ProgressIndicator)
            .find_all();
        assert!(!bars.is_empty());
        // No download, no bar.
        let idle = LinkRow {
            fraction: 0.0,
            progress: "".into(),
            ..row
        };
        ui.set_links(ModelRc::new(VecModel::from(vec![idle])));
        let bars = ElementQuery::from_root(&ui)
            .match_descendants()
            .match_accessible_role(AccessibleRole::ProgressIndicator)
            .find_all();
        assert!(bars.is_empty());
    }

    /// A link whose name Cloudflare has not published says so, until it opens; then a notice tells.
    #[test]
    fn a_link_that_does_not_open_yet_says_so() {
        let ui = window();
        ui.set_page(PAGE_LINKS);
        let mut d = Data::default();
        ui.on_qr(|link| qr::image(&link));
        let waiting = ShareInfo {
            pending: true,
            ..tests::share()
        };
        d.apply(Event::ShareStarted { share: waiting });
        ui.set_links(ModelRc::new(VecModel::from(d.link_rows())));
        assert_eq!(shown(&ui, PENDING_LINK), 1);
        // Nor is it shown, or copied as if it opened.
        let link = "https://word-word.example.com/a1#key";
        assert_eq!(shown(&ui, link), 0);
        assert_eq!(shown(&ui, "Copy Link"), 0);
        assert_eq!(shown(&ui, COPY_PENDING), 1);
        assert_eq!(shown(&ui, "QR code of the link"), 0);
        let effects = d.apply(Event::LinkReady { id: "a1".into() });
        assert!(effects.contains(&Effect::Notice("The link for report.pdf opens now.".into())));
        ui.set_links(ModelRc::new(VecModel::from(d.link_rows())));
        assert_eq!(shown(&ui, PENDING_LINK), 0);
        assert_eq!(shown(&ui, link), 1);
        assert_eq!(shown(&ui, "Copy Link"), 1);
        assert_eq!(shown(&ui, "QR code of the link"), 1);
        assert!(d.activity.of("a1").ends_with("The link opens now."));
    }

    /// A transfer key and an invite work once: a second Return, or a click after it, does not use them again.
    #[test]
    fn a_transfer_key_and_an_invite_are_used_once_at_a_time() {
        let ui = window();
        let used = Rc::new(RefCell::new(Vec::new()));
        // The service has not answered yet when the second Return comes.
        let (weak, log) = (ui.as_weak(), used.clone());
        ui.on_receive(move || {
            log.borrow_mut().push("receive");
            weak.unwrap().set_receiving(true);
        });
        let (weak, log) = (ui.as_weak(), used.clone());
        ui.on_join(move || {
            log.borrow_mut().push("join");
            weak.unwrap().set_joining(true);
        });
        ui.set_receive_dir("/home/example/Downloads".into());

        for (page, placeholder, button, used_once) in [
            (1, "qf1-…", "Connect", vec!["receive"]),
            (
                PAGE_CONTACTS,
                "Or paste an invite you were given (qf1p-…)",
                "Join",
                vec!["receive", "join"],
            ),
        ] {
            let before = used.borrow().clone();
            ui.set_page(page);
            ElementQuery::from_root(&ui)
                .match_descendants()
                .match_accessible_role(AccessibleRole::TextInput)
                .match_predicate(move |e| {
                    e.accessible_placeholder_text().as_deref() == Some(placeholder)
                })
                .find_first()
                .expect("the field")
                .mock_single_click(PointerEventButton::Left);
            press(&ui, Key::Return);
            assert_eq!(*used.borrow(), before, "Return with nothing typed");
            press(&ui, "x");
            press(&ui, Key::Return);
            press(&ui, Key::Return);
            assert_eq!(*used.borrow(), used_once);
            let button = ElementHandle::find_by_accessible_label(&ui, button)
                .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
                .expect("the button");
            assert_eq!(button.accessible_enabled(), Some(false));
        }
    }

    /// The window's own buttons, before the service runs: each says so, and can be used again.
    #[test]
    fn a_button_is_free_again_when_the_service_is_not_running() {
        testing::on_event_loop(buttons_without_a_service);
    }

    fn buttons_without_a_service() {
        let ui = AppWindow::new().unwrap();
        ui.show().unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        wire(&ui, &App::new(&ui, rt.handle(), history::Store::default()));
        ui.set_receive_transfer_key("qf1-example".into());
        ui.set_receive_dir("/home/example/Downloads".into());
        ui.set_join_invite("qf1p-example".into());
        ui.set_send_path("/home/example/report.pdf".into());

        type Use = (&'static str, fn(&AppWindow), fn(&AppWindow) -> bool);
        let buttons: [Use; 3] = [
            ("Connect", |ui| ui.invoke_receive(), |ui| ui.get_receiving()),
            ("Join", |ui| ui.invoke_join(), |ui| ui.get_joining()),
            ("Send", |ui| ui.invoke_send(), |ui| ui.get_busy()),
        ];
        for (name, click, under_way) in buttons {
            ui.set_notice(SharedString::new());
            click(&ui);
            assert!(under_way(&ui), "{name}");
            testing::run_until(|| !under_way(&ui) && ui.get_notice() != "");
            assert!(ui.get_notice().contains("not running yet"), "{name}");
        }

        // Nothing but spaces is no transfer key and no invite: nothing is asked.
        ui.set_receive_transfer_key("  ".into());
        ui.set_join_invite("  ".into());
        ui.invoke_receive();
        ui.invoke_join();
        assert!(!ui.get_receiving() && !ui.get_joining());
    }

    /// An error from the service can be longer than the window is wide.
    #[test]
    fn a_long_notice_is_shown_whole() {
        let ui = window();
        let height = |notice: &str| {
            ui.set_notice(notice.into());
            ElementHandle::find_by_accessible_label(&ui, notice)
                .next()
                .expect("the notice is shown")
                .size()
                .height
        };
        let one_line = height("Copied.");
        let long = "The folder could not be read, so nothing was sent. ".repeat(6);
        assert!(height(long.trim()) > one_line);
    }

    /// The service gives the transfer key when a contact cannot be reached, a connection dropped or a code was
    /// refused, and says so in the message: the card shows both.
    #[test]
    fn a_card_with_the_transfer_key_still_says_why() {
        let ui = window();
        ui.set_page(PAGE_TRANSFERS);
        let why = "The connection dropped. Give the recipient the transfer key again to resume.";
        let row = TransferRow {
            id: "d1".into(),
            title: "holiday.zip".into(),
            sending: true,
            state: "waiting".into(),
            transfer_key: "qf1-example".into(),
            show_transfer_key: true,
            message: why.into(),
            ..Default::default()
        };
        ui.set_transfers(ModelRc::new(VecModel::from(vec![row.clone()])));
        assert_eq!(shown(&ui, "qf1-example"), 1);
        assert_eq!(shown(&ui, why), 1);

        // Pushed to a contact, the waiting line is the message, said once.
        let to_contact = TransferRow {
            show_transfer_key: false,
            message: "Offering it to Laptop…".into(),
            ..row
        };
        ui.set_transfers(ModelRc::new(VecModel::from(vec![to_contact])));
        assert_eq!(shown(&ui, "Offering it to Laptop…"), 1);
        assert_eq!(shown(&ui, "qf1-example"), 0);
    }
}
