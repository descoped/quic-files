//! The GNOME app: the window, its actions, and the service behind it.

mod activity;
mod cards;
mod chooser;
mod ended;
mod prefs;
mod qr;
#[cfg(test)]
mod tests;
mod widgets;
mod window;

use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::{Arc, RwLock},
    time::Duration,
};

use adw::prelude::*;
use anyhow::Result;
use gtk::{gdk, gio, glib};
use quicfiles_client::Client;
use quicfiles_core::{
    api::{
        ChangeShare, ContactInfo, CreateShare, Event, MeInfo, PairingInfo, ReceiveDirect,
        SendDirect, ShareInfo, TransferInfo,
    },
    control,
};
use tokio::sync::mpsc;

use crate::{
    format,
    history::History,
    state::{self, Data, Effect, Page, SendKind},
};
use window::Ui;

pub const APP_ID: &str = "io.descoped.QuicFiles";

/// Libadwaita's own colours, by name: the count of questions waiting, in the sidebar. The list of a folder's
/// files is on a card, and has its colour.
const CSS: &str = ".badge { background-color: @accent_bg_color; color: @accent_fg_color; \
     border-radius: 999px; padding: 1px 7px; font-size: smaller; font-weight: bold; } \
     .folder-files { background: none; }";

/// How often the times on screen ("ends in 3 hours") are drawn again, in seconds.
const TIMES_EVERY: u32 = if cfg!(test) { 1 } else { 60 };

/// What the service's side says to the window.
enum Msg {
    /// A line about the service, and whether it is connected.
    Status(String, bool),
    /// Everything it has, on (re)connecting.
    Loaded(Box<Loaded>),
    Event(Box<Event>),
}

struct Loaded {
    shares: Vec<ShareInfo>,
    transfers: Vec<TransferInfo>,
    contacts: Vec<ContactInfo>,
    pairings: Vec<PairingInfo>,
    me: MeInfo,
}

pub fn run() -> std::process::ExitCode {
    let rt = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("QuicFiles cannot start: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let gapp = adw::Application::builder().application_id(APP_ID).build();
    // Only the first QuicFiles builds a window; a second one started hands over to it and ends.
    let shown: Rc<RefCell<Option<Rc<App>>>> = Rc::default();
    let handle = rt.handle().clone();
    gapp.connect_startup(|_| {
        let css = gtk::CssProvider::new();
        css.load_from_string(CSS);
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                &css,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
    });
    gapp.connect_activate(glib::clone!(
        #[strong]
        shown,
        move |gapp| {
            if let Some(app) = shown.borrow().as_ref() {
                app.background.set(false);
                app.ui.window.present();
                return;
            }
            let app = App::new(gapp, handle.clone());
            app.ui.window.present();
            *shown.borrow_mut() = Some(app);
        }
    ));
    // A notification's click. Added before the app runs: D-Bus starts QuicFiles for a click after it ended,
    // and then asks for this action without activating it, so the action opens the window first.
    let show_page = gio::SimpleAction::new("show-page", Some(glib::VariantTy::STRING));
    show_page.connect_activate(glib::clone!(
        #[strong]
        shown,
        #[weak]
        gapp,
        move |_, v| {
            let Some(page) = v.and_then(|v| v.str()).and_then(Page::from_id) else {
                return;
            };
            gapp.activate();
            if let Some(app) = shown.borrow().as_ref() {
                app.show_page(page, true);
            }
        }
    ));
    gapp.add_action(&show_page);
    let code = gapp.run();

    // Closing the window stops the service too, unless links are running, files are on their way or an
    // invite waits: those go on, and the window finds them again when it opens. The Flatpak's sandbox ends
    // with this program and takes the service with it, so there it is always stopped properly; a busy one
    // kept QuicFiles open in the background until it was done, unless QuicFiles was quit.
    if let Some(app) = shown.borrow_mut().take() {
        if let Some(task) = app.follow.borrow_mut().take() {
            task.abort();
        }
        if let Some(client) = app.client()
            && (in_flatpak() || !app.data.borrow().busy())
        {
            let stopped = rt.block_on(async {
                tokio::time::timeout(Duration::from_secs(3), client.shutdown()).await
            });
            match stopped {
                Ok(Ok(())) => {}
                Ok(Err(e)) => eprintln!("The sharing service did not stop: {e:#}"),
                Err(_) => eprintln!("The sharing service did not stop in time."),
            }
        }
    }
    if code == glib::ExitCode::SUCCESS {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}

/// Whether QuicFiles runs as a Flatpak, in its sandbox.
fn in_flatpak() -> bool {
    Path::new("/.flatpak-info").exists()
}

pub struct App {
    rt: tokio::runtime::Handle,
    gapp: adw::Application,
    ui: Ui,
    /// The window was closed while links, transfers or invites went on, in the Flatpak: it is hidden, and
    /// QuicFiles stays in the background until they are done.
    background: Cell<bool>,
    /// The Background portal's answer, awaited.
    background_request: RefCell<Option<gio::SignalSubscription>>,
    client: Arc<RwLock<Option<Client>>>,
    follow: RefCell<Option<tokio::task::JoinHandle<()>>>,
    data: RefCell<Data>,
    me: RefCell<Option<MeInfo>>,
    status: RefCell<(String, bool)>,
    send_path: RefCell<Option<PathBuf>>,
    send_kind: Cell<SendKind>,
    receive_dir: RefCell<Option<PathBuf>>,
    /// A transfer key is on its way to the service: it works once, so Connect waits for the answer.
    receiving: Cell<bool>,
    /// An invite is on its way to the service: it works once too.
    joining: Cell<bool>,
    /// Who "To" on the Send page lists: each name, and the id of a contact.
    recipients: RefCell<Vec<(String, Option<String>)>>,
    contacts_drawn: RefCell<Option<Vec<state::ContactRow>>>,
    prefs: RefCell<Option<Rc<prefs::Prefs>>>,
}

impl App {
    /// The window, which then starts the sharing service (if it is not running) and follows it.
    fn new(gapp: &adw::Application, rt: tokio::runtime::Handle) -> Rc<App> {
        let history = control::ensure_home()
            .map(|home| History::at(home.join("history.json")))
            .unwrap_or_else(|e| {
                eprintln!("The history is not kept: {e:#}");
                History::default()
            });
        let app = App::build(gapp, rt, Data::with_history(history));
        app.render();
        app.follow_service();
        app
    }

    /// The window and its actions, not yet talking to the service.
    fn build(gapp: &adw::Application, rt: tokio::runtime::Handle, data: Data) -> Rc<App> {
        let ui = window::build(gapp);
        let app = Rc::new(App {
            rt,
            gapp: gapp.clone(),
            ui,
            background: Cell::new(false),
            background_request: RefCell::default(),
            client: Arc::default(),
            follow: RefCell::default(),
            data: RefCell::new(data),
            me: RefCell::default(),
            status: RefCell::new(("Starting the sharing service…".into(), false)),
            send_path: RefCell::default(),
            send_kind: Cell::new(SendKind::Link),
            receive_dir: RefCell::default(),
            receiving: Cell::new(false),
            joining: Cell::new(false),
            recipients: RefCell::new(vec![(state::ONE_OFF.into(), None)]),
            contacts_drawn: RefCell::default(),
            prefs: RefCell::default(),
        });
        app.install_actions();
        app.connect_widgets();
        app.set_send_kind(SendKind::Link);
        app.set_send_path(None);
        app.show_page(Page::Send, false);
        app.keep_times();
        app
    }

    /// Draws the times again as they pass, also when the service says nothing.
    fn keep_times(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::timeout_add_seconds_local(TIMES_EVERY, move || match weak.upgrade() {
            Some(app) => {
                app.render();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
    }

    /// Connects to the service (starting it) on the Tokio runtime, and draws what it says here.
    fn follow_service(self: &Rc<Self>) {
        let (tx, mut rx) = mpsc::unbounded_channel();
        *self.follow.borrow_mut() = Some(self.rt.spawn(follow(self.client.clone(), tx)));
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Some(msg) = rx.recv().await {
                let Some(app) = weak.upgrade() else { break };
                app.handle(msg);
            }
        });
    }

    fn client(&self) -> Option<Client> {
        self.client.read().expect("client lock").clone()
    }

    // ------------------------------------------------------------------ the service

    fn handle(self: &Rc<Self>, msg: Msg) {
        match msg {
            Msg::Status(text, connected) => self.set_status(text, connected),
            Msg::Loaded(loaded) => {
                let Loaded {
                    shares,
                    transfers,
                    contacts,
                    pairings,
                    me,
                } = *loaded;
                self.data
                    .borrow_mut()
                    .load(shares, transfers, contacts, pairings);
                if self.receive_dir.borrow().is_none() {
                    self.set_receive_dir(me.receive_dir.clone());
                }
                self.set_me(me);
                self.render();
                self.end_background_when_done();
            }
            Msg::Event(event) => {
                let effects = self.data.borrow_mut().apply(*event);
                for effect in effects {
                    match effect {
                        Effect::Notice(text) => self.toast(&text),
                        Effect::Show(page) => self.show_page(page, true),
                        Effect::Notify { id, title, body } => self.notify(&id, &title, &body),
                        Effect::RefreshReach => self.refresh_reach(),
                    }
                }
                self.render();
                self.end_background_when_done();
            }
        }
    }

    /// Closing the window in the Flatpak while links run, files are on their way or an invite waits: the
    /// sandbox would end with this program and take the service and its cloudflared with it, so the window
    /// hides and QuicFiles stays in the background, asking the desktop to let it. True when it hid.
    fn go_to_background(self: &Rc<Self>) -> bool {
        if self.background.get() || !in_flatpak() || !self.data.borrow().busy() {
            return false;
        }
        self.background.set(true);
        self.ui.window.set_visible(false);
        self.request_background();
        true
    }

    /// In the background and nothing left to do: the window closes for good, and QuicFiles ends.
    fn end_background_when_done(&self) {
        if self.background.get() && !self.data.borrow().busy() {
            self.ui.window.close();
        }
    }

    /// Asks the desktop's Background portal to let QuicFiles run without a window. Allowed, nothing is shown
    /// (or once, the first time); refused in the system's settings, the window comes back and says why, as
    /// the desktop would end QuicFiles, and the shares with it.
    fn request_background(self: &Rc<Self>) {
        const PORTAL: &str = "org.freedesktop.portal.Desktop";
        let Some(bus) = self.gapp.dbus_connection() else {
            return;
        };
        let options = glib::VariantDict::new(None);
        options.insert(
            "reason",
            "QuicFiles keeps your links, transfers and invites going after its window closes.",
        );
        options.insert("autostart", false);
        // A request of its own each time, also while an earlier one still waits for the owner's answer.
        static REQUESTS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = REQUESTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let token = format!("quicfiles{}_{n}", std::process::id());
        options.insert("handle_token", token.as_str());
        // The portal answers on this request's object path, made of the bus name and the token.
        let sender = bus
            .unique_name()
            .map(|n| n.trim_start_matches(':').replace('.', "_"))
            .unwrap_or_default();
        let path = format!("/org/freedesktop/portal/desktop/request/{sender}/{token}");
        let weak = Rc::downgrade(self);
        let answer = bus.subscribe_to_signal(
            Some(PORTAL),
            Some("org.freedesktop.portal.Request"),
            Some("Response"),
            Some(&path),
            None,
            gio::DBusSignalFlags::NONE,
            move |signal| {
                let Some(app) = weak.upgrade() else { return };
                app.background_request.take();
                // Allowed when the portal says so, or answers success without saying; an answer that failed
                // or was refused counts as no, and the window comes back.
                let allowed = signal
                    .parameters
                    .get::<(u32, glib::VariantDict)>()
                    .is_some_and(|(response, results)| {
                        results
                            .lookup::<bool>("background")
                            .ok()
                            .flatten()
                            .unwrap_or(response == 0)
                    });
                if !allowed && app.background.replace(false) {
                    app.ui.window.present();
                    app.toast(
                        "The system's settings do not let QuicFiles run in the background, so its window stays \
                         open while links run, files are on their way or an invite waits.",
                    );
                }
            },
        );
        *self.background_request.borrow_mut() = Some(answer);
        let parameters = glib::Variant::tuple_from_iter(["".to_variant(), options.end()]);
        bus.call(
            Some(PORTAL),
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Background",
            "RequestBackground",
            Some(&parameters),
            None,
            gio::DBusCallFlags::NONE,
            -1,
            None::<&gio::Cancellable>,
            |result| {
                if let Err(e) = result {
                    eprintln!("QuicFiles could not ask to run in the background: {e}");
                }
            },
        );
    }

    fn set_status(&self, text: String, connected: bool) {
        self.ui.status.set_label(&text);
        self.ui.status_icon.set_icon_name(Some(if connected {
            "network-wired-symbolic"
        } else {
            "network-wired-acquiring-symbolic"
        }));
        self.ui.banner.set_title(&glib::markup_escape_text(&text));
        self.ui.banner.set_revealed(!connected);
        if let Some(prefs) = self.prefs.borrow().as_ref() {
            prefs.set_status(&text);
        }
        *self.status.borrow_mut() = (text, connected);
    }

    /// What the service says about this computer. Open Preferences show it too, but fields the owner is
    /// typing in stay as they are.
    fn set_me(&self, me: MeInfo) {
        if let Some(prefs) = self.prefs.borrow().as_ref() {
            prefs.show_unless_edited(&me);
        }
        *self.me.borrow_mut() = Some(me);
    }

    /// Asks the service again whether it can be reached from the internet, for Preferences.
    fn refresh_reach(self: &Rc<Self>) {
        self.act(
            |c| async move { c.me().await },
            |app, me| {
                let mut known = app.me.borrow_mut();
                if let Some(known) = known.as_mut() {
                    known.reachable_from_internet = me.reachable_from_internet;
                }
                if let Some(prefs) = app.prefs.borrow().as_ref() {
                    prefs.set_reach(me.reachable_from_internet);
                }
            },
        );
    }

    /// Runs `work` with the service on the Tokio runtime, then `then` with its answer here; an error is
    /// shown as a toast.
    fn act<T, F>(
        self: &Rc<Self>,
        work: impl FnOnce(Client) -> F + Send + 'static,
        then: impl FnOnce(&Rc<App>, T) + 'static,
    ) where
        T: Send + 'static,
        F: Future<Output = Result<T>> + Send + 'static,
    {
        self.act_then(work, move |app, result| match result {
            Ok(value) => then(app, value),
            Err(e) => app.toast(&format::sentence(&format!("{e:#}"))),
        });
    }

    /// Like `act`, with the error for `then` to show where it belongs.
    fn act_then<T, F>(
        self: &Rc<Self>,
        work: impl FnOnce(Client) -> F + Send + 'static,
        then: impl FnOnce(&Rc<App>, Result<T>) + 'static,
    ) where
        T: Send + 'static,
        F: Future<Output = Result<T>> + Send + 'static,
    {
        let client = self.client();
        let task = self.rt.spawn(async move {
            match client {
                Some(client) => work(client).await,
                None => Err(anyhow::anyhow!(
                    "the sharing service is not running yet; try again in a moment"
                )),
            }
        });
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = match task.await {
                Ok(result) => result,
                Err(e) => Err(anyhow::anyhow!(
                    "the request to the sharing service failed: {e}"
                )),
            };
            if let Some(app) = weak.upgrade() {
                then(&app, result);
            }
        });
    }

    // ------------------------------------------------------------------ drawing

    /// Draws everything from `data`.
    fn render(&self) {
        let d = self.data.borrow();
        let ui = &self.ui;

        let transfers = d.transfer_rows();
        ui.transfers.cards.set(&transfers);
        ui.transfers
            .stack
            .set_visible_child_name(if transfers.is_empty() {
                "empty"
            } else {
                "list"
            });
        self.set_badge(Page::Transfers, d.transfers_asking());

        ui.contacts.pairings.set(&d.pairing_rows());
        self.set_badge(Page::Contacts, d.pairings_asking());
        let contacts = d.contact_rows();
        let drawn = self.contacts_drawn.replace(Some(contacts.clone()));
        if drawn.as_ref() != Some(&contacts) {
            self.draw_contacts(&contacts, drawn.as_deref());
        }

        let recipients = d.recipients();
        if *self.recipients.borrow() != recipients {
            let chosen = self.chosen_recipient();
            let names: Vec<&str> = recipients.iter().map(|(name, _)| name.as_str()).collect();
            let list = &ui.send.recipients;
            list.splice(0, list.n_items(), &names);
            // The contact chosen stays chosen, wherever it is now.
            let index = recipients
                .iter()
                .position(|(_, id)| *id == chosen && chosen.is_some());
            ui.send
                .to
                .set_selected(index.and_then(|i| u32::try_from(i).ok()).unwrap_or(0));
            *self.recipients.borrow_mut() = recipients;
        }

        let links = d.link_rows();
        ui.links.running.cards.set(&links);
        let ended = d.ended_rows();
        ui.links.ended.set(&ended);
        ui.links.history.set_visible(!ended.is_empty());
        ui.links
            .running
            .stack
            .set_visible_child_name(if links.is_empty() && ended.is_empty() {
                "empty"
            } else {
                "list"
            });
    }

    /// The id of the contact chosen under "To" on the Send page; none for a one-off transfer key.
    fn chosen_recipient(&self) -> Option<String> {
        let chosen = self.ui.send.to.selected() as usize;
        self.recipients.borrow().get(chosen)?.1.clone()
    }

    fn set_badge(&self, page: Page, count: usize) {
        if let Some(badge) = self.ui.badges.get(&page) {
            badge.set_label(&count.to_string());
            badge.set_visible(count > 0);
            badge.set_tooltip_text(Some(&format!("{count} waiting for your answer")));
        }
    }

    /// Lists the contacts. When only the times they were seen differ from those `drawn`, the rows stay, with
    /// what has the focus or is being pressed in them.
    fn draw_contacts(&self, contacts: &[state::ContactRow], drawn: Option<&[state::ContactRow]>) {
        let list = &self.ui.contacts.contacts;
        let who = |c: &state::ContactRow| (c.id.clone(), c.name.clone());
        if drawn.is_some_and(|drawn| drawn.iter().map(who).eq(contacts.iter().map(who))) {
            for (i, c) in (0..).zip(contacts) {
                if let Some(row) = list.row_at_index(i).and_downcast::<adw::ActionRow>() {
                    row.set_subtitle(&c.seen);
                }
            }
            return;
        }
        list.remove_all();
        if contacts.is_empty() {
            let none = adw::ActionRow::builder().title("No contacts yet.").build();
            none.add_css_class("dim-label");
            list.append(&none);
        }
        for c in contacts {
            let row = adw::ActionRow::builder()
                .title(glib::markup_escape_text(&c.name))
                .subtitle(&c.seen)
                .build();
            row.add_prefix(&gtk::Image::from_icon_name("avatar-default-symbolic"));
            row.add_suffix(&widgets::icon_button(
                "document-edit-symbolic",
                "Rename",
                "win.contact-rename",
                (c.id.as_str(), c.name.as_str()).to_variant(),
            ));
            row.add_suffix(&widgets::icon_button(
                "user-trash-symbolic",
                "Remove",
                "win.contact-remove",
                (c.id.as_str(), c.name.as_str()).to_variant(),
            ));
            list.append(&row);
        }
    }

    // ------------------------------------------------------------------ pages

    fn show_page(&self, page: Page, reveal: bool) {
        let ui = &self.ui;
        ui.stack.set_visible_child_name(page.id());
        ui.content.set_title(page.title());
        ui.clear_finished.set_visible(page == Page::Transfers);
        if let Some((_, row)) = ui.sidebar_rows.iter().find(|(p, _)| *p == page) {
            ui.sidebar.select_row(Some(row));
        }
        if reveal {
            ui.split.set_show_content(true);
        }
    }

    fn set_send_path(&self, path: Option<PathBuf>) {
        let send = &self.ui.send;
        match &path {
            Some(path) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                send.path.set_title(&glib::markup_escape_text(&name));
                send.path.set_subtitle(&glib::markup_escape_text(
                    &path
                        .parent()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default(),
                ));
                send.path_icon.set_icon_name(Some(if path.is_dir() {
                    "folder-symbolic"
                } else {
                    "text-x-generic-symbolic"
                }));
            }
            None => {
                send.path.set_title("Nothing chosen yet");
                send.path.set_subtitle("");
            }
        }
        send.path.set_visible(path.is_some());
        send.folder.show(path.as_deref().filter(|p| p.is_dir()));
        *self.send_path.borrow_mut() = path;
        self.update_send_button();
    }

    fn set_send_kind(&self, kind: SendKind) {
        self.send_kind.set(kind);
        let send = &self.ui.send;
        let (icon, class) = widgets::privacy_icon(kind.private());
        send.privacy_icon.set_icon_name(Some(icon));
        send.privacy_icon.set_css_classes(&[class]);
        send.privacy.set_title(kind.badge());
        send.privacy.set_subtitle(kind.about());
        send.to.set_visible(kind == SendKind::Direct);
        send.expiry.set_visible(kind != SendKind::Direct);
        send.downloads.set_visible(kind != SendKind::Direct);
        send.only_people.set_visible(kind == SendKind::Link);
        send.passphrase.set_visible(kind == SendKind::Link);
        send.button.set_label(kind.button());
        self.update_send_button();
    }

    /// Why what is chosen cannot be sent as it is.
    fn send_problem(&self) -> Option<String> {
        let send = &self.ui.send;
        if let Some(problem) = send.folder.problem() {
            return Some(problem.into());
        }
        (self.send_kind.get() == SendKind::Link && send.only_people.is_active())
            .then(|| state::emails_problem(&send.emails.text()))
            .flatten()
    }

    /// The Send button, and what keeps it from being pressed, once there is something typed to be wrong.
    fn update_send_button(&self) {
        let send = &self.ui.send;
        send.emails
            .set_visible(self.send_kind.get() == SendKind::Link && send.only_people.is_active());
        let problem = self.send_problem();
        send.button.set_sensitive(
            self.send_path.borrow().is_some()
                && !send.busy.is_visible()
                && !send.folder.is_reading()
                && problem.is_none(),
        );
        let shown =
            problem.filter(|_| send.folder.problem().is_some() || !send.emails.text().is_empty());
        send.problem.set_visible(shown.is_some());
        send.problem.set_label(&shown.unwrap_or_default());
    }

    fn set_receive_dir(&self, dir: PathBuf) {
        self.ui
            .receive
            .dir
            .set_subtitle(&glib::markup_escape_text(&dir.display().to_string()));
        *self.receive_dir.borrow_mut() = Some(dir);
        self.update_receive_button();
    }

    fn update_receive_button(&self) {
        let receive = &self.ui.receive;
        receive.button.set_sensitive(
            !self.receiving.get()
                && !receive.transfer_key.text().trim().is_empty()
                && self.receive_dir.borrow().is_some(),
        );
    }

    // ------------------------------------------------------------------ what the owner does

    fn send(self: &Rc<Self>) {
        let Some(path) = self.send_path.borrow().clone() else {
            return;
        };
        let send = &self.ui.send;
        if send.folder.is_reading() || self.send_problem().is_some() {
            return;
        }
        let include = send.folder.include();
        widgets::set_waiting_text(&send.busy, "Listing and checksumming every file…");
        send.busy.set_visible(true);
        self.update_send_button();
        let done = |app: &Rc<App>, page: Option<Page>| {
            app.ui.send.busy.set_visible(false);
            if let Some(page) = page {
                app.set_send_path(None);
                app.ui.send.passphrase.set_text("");
                app.show_page(page, true);
            }
            app.update_send_button();
        };
        match self.send_kind.get() {
            SendKind::Direct => {
                let to = self.chosen_recipient();
                self.act_then(
                    move |client| async move {
                        client.send_direct(&SendDirect { path, include, to }).await
                    },
                    move |app, sent| match sent {
                        Ok(_) => done(app, Some(Page::Transfers)),
                        Err(e) => {
                            done(app, None);
                            app.toast(&format::sentence(&format!("{e:#}")));
                        }
                    },
                );
            }
            kind @ (SendKind::Link | SendKind::Network) => {
                let expires_secs = state::EXPIRIES
                    .get(send.expiry.selected() as usize)
                    .map_or(86_400, |(_, secs)| *secs);
                let max_downloads = u32::try_from(send.downloads.value().round() as i64)
                    .unwrap_or(1)
                    .max(1);
                let network = kind == SendKind::Network;
                let passphrase =
                    Some(send.passphrase.text().to_string()).filter(|p| !p.is_empty() && !network);
                let allow = if !network && send.only_people.is_active() {
                    state::emails(&send.emails.text())
                } else {
                    Vec::new()
                };
                self.act_then(
                    move |client| async move {
                        client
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
                            .await
                    },
                    move |app, made| match made {
                        Ok(share) => {
                            done(app, Some(Page::Links));
                            if share.curl.is_none() {
                                // DNS servers learn a new tunnel's name slowly; one asked too early says
                                // "no such site".
                                app.toast("A new link can take up to a minute before it opens.");
                            }
                        }
                        Err(e) => {
                            done(app, None);
                            app.toast(&format::sentence(&format!("{e:#}")));
                        }
                    },
                );
            }
        }
    }

    fn receive(self: &Rc<Self>) {
        let transfer_key = state::compact(&self.ui.receive.transfer_key.text());
        let Some(dest) = self.receive_dir.borrow().clone() else {
            return;
        };
        if transfer_key.is_empty() || self.receiving.replace(true) {
            return;
        }
        self.update_receive_button();
        self.act_then(
            move |client| async move {
                client
                    .receive_direct(&ReceiveDirect { transfer_key, dest })
                    .await
            },
            |app, result| {
                app.receiving.set(false);
                match result {
                    Ok(_) => {
                        app.ui.receive.transfer_key.set_text("");
                        app.show_page(Page::Transfers, true);
                    }
                    Err(e) => app.toast(&format::sentence(&format!("{e:#}"))),
                }
                app.update_receive_button();
            },
        );
    }

    fn join(self: &Rc<Self>) {
        let invite = state::compact(&self.ui.contacts.join.text());
        if invite.is_empty() || self.joining.replace(true) {
            return;
        }
        self.act_then(
            move |c| async move { c.join(&invite).await },
            |app, result| {
                app.joining.set(false);
                match result {
                    Ok(_) => app.ui.contacts.join.set_text(""),
                    Err(e) => app.toast(&format::sentence(&format!("{e:#}"))),
                }
            },
        );
    }

    /// Allows a link more downloads or more time, and says so with `done`. Why it could not is in the link's
    /// activity too.
    fn change_link(self: &Rc<Self>, id: String, more: ChangeShare, done: &'static str) {
        let of = id.clone();
        self.act_then(
            move |c| async move { c.change(&id, &more).await },
            move |app, changed| match changed {
                Ok(_) => app.toast(done),
                Err(e) => app.link_failed(&of, "Could not change it", &e),
            },
        );
    }

    fn stop_link(self: &Rc<Self>, id: String) {
        let of = id.clone();
        self.act_then(
            move |c| async move { c.stop(&id).await },
            move |app, stopped| {
                if let Err(e) = stopped {
                    app.link_failed(&of, "Could not stop it", &e);
                }
            },
        );
    }

    /// Chooses what an ended link shared, on the Send page.
    fn share_again(&self, id: &str) {
        let path = {
            let data = self.data.borrow();
            let ended = data.ended.iter().find(|e| e.id == id);
            ended.map(|e| e.path.clone())
        };
        match path {
            Some(path) if path.exists() => {
                self.set_send_path(Some(path));
                self.show_page(Page::Send, true);
            }
            Some(_) => self.toast("It is no longer where it was."),
            None => {}
        }
    }

    fn link_failed(&self, id: &str, what: &str, e: &anyhow::Error) {
        let why = format::sentence(&format!("{e:#}"));
        self.toast(&why);
        {
            let mut data = self.data.borrow_mut();
            // It may have ended meanwhile.
            if data.links.shares.contains_key(id) {
                data.activity
                    .note(id, "dialog-warning-symbolic", format!("{what}: {why}"));
            }
        }
        self.render();
    }

    /// Puts the clipboard's text in `entry`: only when the owner presses Paste, never on its own.
    fn paste_into(self: &Rc<Self>, entry: adw::EntryRow) {
        let clipboard = self.ui.window.clipboard();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let read = clipboard.read_text_future().await;
            let Some(app) = weak.upgrade() else { return };
            match read {
                Ok(Some(text)) => {
                    entry.set_text(text.trim());
                    entry.grab_focus();
                }
                // An empty clipboard, or one holding a picture or files, has no text to give.
                Ok(None) => app.toast("There is no text to paste."),
                Err(e)
                    if e.matches(gio::IOErrorEnum::NotFound)
                        || e.matches(gio::IOErrorEnum::NotSupported) =>
                {
                    app.toast("There is no text to paste.")
                }
                Err(e) => app.toast(&format!("Could not paste: {e}.")),
            }
        });
    }

    fn copy(&self, text: &str) {
        self.ui.window.clipboard().set_text(text);
        self.toast("Copied.");
    }

    /// Opens what a transfer saved: a folder in Files, else Files at the file.
    fn open_folder(self: &Rc<Self>, path: &Path) {
        let file = gio::File::for_path(path);
        let launcher = gtk::FileLauncher::new(Some(&file));
        let window = self.ui.window.clone();
        let is_dir = path.is_dir();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let opened = if is_dir {
                launcher.launch_future(Some(&window)).await
            } else {
                launcher.open_containing_folder_future(Some(&window)).await
            };
            if let (Err(e), Some(app)) = (opened, weak.upgrade()) {
                app.toast(&format!("Could not open the folder: {e}."));
            }
        });
    }

    /// Asks for a file or folder with the system's chooser (through the portal, in a sandbox too); an error
    /// is shown as a toast.
    fn choose(
        self: &Rc<Self>,
        folder: bool,
        title: &str,
        then: impl FnOnce(&Rc<App>, PathBuf) + 'static,
    ) {
        self.choose_then(folder, title, move |app, chosen| match chosen {
            Ok(path) => then(app, path),
            Err(text) => app.toast(&text),
        });
    }

    /// Like `choose`, with the error's text for `then` to show where it belongs.
    fn choose_then(
        self: &Rc<Self>,
        folder: bool,
        title: &str,
        then: impl FnOnce(&Rc<App>, Result<PathBuf, String>) + 'static,
    ) {
        let dialog = gtk::FileDialog::builder().title(title).modal(true).build();
        let window = self.ui.window.clone();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let chosen = if folder {
                dialog.select_folder_future(Some(&window)).await
            } else {
                dialog.open_future(Some(&window)).await
            };
            let Some(app) = weak.upgrade() else { return };
            let chosen = match chosen {
                Ok(file) => file
                    .path()
                    .ok_or_else(|| "QuicFiles can only use a file on this computer.".into()),
                Err(e) if e.matches(gtk::DialogError::Dismissed) => return,
                Err(e) => Err(format!("Could not choose: {e}.")),
            };
            then(&app, chosen);
        });
    }

    /// Asks before something that cannot be undone; `then` runs on yes.
    fn confirm(
        self: &Rc<Self>,
        heading: &str,
        body: &str,
        verb: &str,
        then: impl FnOnce(&Rc<App>) + 'static,
    ) {
        let dialog = adw::AlertDialog::new(Some(heading), Some(body));
        dialog.add_responses(&[("cancel", "_Cancel"), ("yes", verb)]);
        dialog.set_response_appearance("yes", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let weak = Rc::downgrade(self);
        let window = self.ui.window.clone();
        glib::spawn_future_local(async move {
            let response = dialog.choose_future(Some(&window)).await;
            if response == "yes"
                && let Some(app) = weak.upgrade()
            {
                then(&app);
            }
        });
    }

    /// Asks for another name for a contact. Only this computer knows them by it.
    fn rename_contact(self: &Rc<Self>, id: String, name: &str) {
        let dialog = adw::AlertDialog::new(
            Some("Rename Contact"),
            Some("The name you know them by, on this computer only."),
        );
        let entry = adw::EntryRow::builder()
            .title("Name")
            .text(name)
            .activates_default(true)
            .build();
        let list = widgets::card();
        list.append(&entry);
        dialog.set_extra_child(Some(&list));
        dialog.add_responses(&[("cancel", "_Cancel"), ("rename", "_Rename")]);
        dialog.set_response_appearance("rename", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("rename"));
        dialog.set_close_response("cancel");
        dialog.set_focus(Some(&entry));
        entry.connect_changed(glib::clone!(
            #[weak]
            dialog,
            move |entry| {
                dialog.set_response_enabled("rename", !entry.text().trim().is_empty());
            }
        ));
        let weak = Rc::downgrade(self);
        let window = self.ui.window.clone();
        glib::spawn_future_local(async move {
            let response = dialog.choose_future(Some(&window)).await;
            let name = entry.text().trim().to_owned();
            if response == "rename"
                && !name.is_empty()
                && let Some(app) = weak.upgrade()
            {
                // The new name comes back as an event, with all the contacts.
                app.act(
                    move |c| async move { c.rename_contact(&id, &name).await },
                    |_, _| {},
                );
            }
        });
    }

    /// A short line over the window for a while. A long one gives the start, and the whole on Details.
    fn toast(&self, text: &str) {
        const SHORT: usize = 90;
        let toast = if text.chars().count() <= SHORT {
            adw::Toast::new(&glib::markup_escape_text(text))
        } else {
            let start: String = text.chars().take(SHORT - 10).collect();
            let toast =
                adw::Toast::new(&glib::markup_escape_text(&format!("{}…", start.trim_end())));
            toast.set_button_label(Some("Details"));
            let window = self.ui.window.clone();
            let whole = text.to_owned();
            toast.connect_button_clicked(move |_| {
                let dialog = adw::AlertDialog::new(None, Some(&whole));
                dialog.add_response("close", "_Close");
                dialog.present(Some(&window));
            });
            toast
        };
        toast.set_timeout(if text.chars().count() <= SHORT { 4 } else { 8 });
        self.ui.toasts.add_toast(toast);
    }

    /// A desktop notification, only when the window is not in front.
    fn notify(&self, id: &str, title: &str, body: &str) {
        if self.ui.window.is_active() {
            return;
        }
        let notification = gio::Notification::new(title);
        notification.set_body(Some(body));
        let page = if id.starts_with("link-") {
            Page::Links
        } else if id.starts_with("pairing-") {
            Page::Contacts
        } else {
            Page::Transfers
        };
        notification
            .set_default_action_and_target_value("app.show-page", Some(&page.id().to_variant()));
        self.gapp.send_notification(Some(id), &notification);
    }

    fn open_preferences(self: &Rc<Self>) {
        // Ctrl+, works over the open dialog too.
        if self.prefs.borrow().is_some() {
            return;
        }
        let prefs = prefs::Prefs::new(self);
        if let Some(me) = self.me.borrow().as_ref() {
            prefs.show(me);
        }
        prefs.set_status(&self.status.borrow().0);
        // What the service has now: the command line may have changed it.
        self.act(|c| async move { c.me().await }, |app, me| app.set_me(me));
        let weak = Rc::downgrade(self);
        prefs.dialog.connect_closed(move |_| {
            if let Some(app) = weak.upgrade() {
                *app.prefs.borrow_mut() = None;
            }
        });
        prefs.dialog.present(Some(&self.ui.window));
        *self.prefs.borrow_mut() = Some(prefs);
    }

    fn about(&self) {
        // The app's own icon once it is installed; a generic one until then.
        let installed = gdk::Display::default()
            .is_some_and(|d| gtk::IconTheme::for_display(&d).has_icon(APP_ID));
        let about = adw::AboutDialog::builder()
            .application_name("QuicFiles")
            .application_icon(if installed {
                APP_ID
            } else {
                "document-send-symbolic"
            })
            .developer_name("Descoped")
            .version(env!("CARGO_PKG_VERSION"))
            .license_type(gtk::License::Apache20)
            .website("https://quicfiles.app")
            .issue_url("https://github.com/descoped/quic-files/issues")
            .copyright("© 2026 Descoped")
            .comments(
                "A safe, privacy-first file exchange: send a file or folder straight to another \
                 QuicFiles, or share a sealed link.",
            )
            .build();
        about.present(Some(&self.ui.window));
    }

    // ------------------------------------------------------------------ wiring

    fn install_actions(self: &Rc<Self>) {
        let window = &self.ui.window;
        let gapp = &self.gapp;
        let string = Some(glib::VariantTy::STRING);
        let answer = glib::VariantTy::new("(sb)").ok();
        let pair = glib::VariantTy::new("(ss)").ok();

        add(gapp, self, "preferences", None, |app, _| {
            app.open_preferences()
        });
        add(gapp, self, "about", None, |app, _| app.about());
        add(gapp, self, "quit", None, |app, _| app.ui.window.close());
        gapp.set_accels_for_action("app.preferences", &["<Control>comma"]);
        gapp.set_accels_for_action("app.quit", &["<Control>q"]);
        gapp.set_accels_for_action("window.close", &["<Control>w"]);
        gapp.set_accels_for_action("win.choose-file", &["<Control>o"]);
        // set_help_overlay adds the action only; GTK binds Ctrl+? itself only for a help-overlay.ui resource.
        gapp.set_accels_for_action("win.show-help-overlay", &["<Control>question"]);
        for (i, page) in Page::ALL.into_iter().enumerate() {
            gapp.set_accels_for_action(
                &format!("win.page::{}", page.id()),
                &[&format!("<Alt>{}", i + 1)],
            );
        }

        add(window, self, "page", string, |app, v| {
            if let Some(page) = v.and_then(|v| v.str()).and_then(Page::from_id) {
                app.show_page(page, true);
            }
        });
        add(window, self, "choose-file", None, |app, _| {
            app.choose(false, "Choose a File to Send", |app, path| {
                app.set_send_path(Some(path));
                app.show_page(Page::Send, true);
            });
        });
        add(window, self, "choose-folder", None, |app, _| {
            app.choose(true, "Choose a Folder to Send", |app, path| {
                app.set_send_path(Some(path));
            });
        });
        add(window, self, "send", None, |app, _| app.send());
        add(window, self, "copy", string, |app, v| {
            if let Some(text) = v.and_then(|v| v.str()) {
                app.copy(text);
            }
        });
        add(window, self, "open-folder", string, |app, v| {
            if let Some(path) = v.and_then(|v| v.str()) {
                app.open_folder(Path::new(path));
            }
        });
        add(window, self, "transfer-answer", answer, |app, v| {
            if let Some((id, accept)) = v.and_then(|v| v.get::<(String, bool)>()) {
                app.act(
                    move |c| async move { c.answer_transfer(&id, accept).await },
                    |_, ()| {},
                );
            }
        });
        add(window, self, "transfer-cancel", string, |app, v| {
            if let Some(id) = v.and_then(|v| v.get::<String>()) {
                app.act(
                    move |c| async move { c.cancel_transfer(&id).await },
                    |_, ()| {},
                );
            }
        });
        add(window, self, "transfer-forget", string, |app, v| {
            if let Some(id) = v.and_then(|v| v.str()) {
                app.data.borrow_mut().forget(id);
                app.render();
            }
        });
        add(window, self, "clear-finished", None, |app, _| {
            app.data.borrow_mut().clear_finished();
            app.render();
        });
        add(window, self, "share-again", string, |app, v| {
            if let Some(id) = v.and_then(|v| v.str()) {
                app.share_again(id);
            }
        });
        add(window, self, "ended-remove", string, |app, v| {
            if let Some(id) = v.and_then(|v| v.str()) {
                app.data.borrow_mut().forget_ended(id);
                app.render();
            }
        });
        add(window, self, "clear-history", None, |app, _| {
            app.data.borrow_mut().clear_ended();
            app.render();
        });
        add(window, self, "pairing-answer", answer, |app, v| {
            if let Some((id, accept)) = v.and_then(|v| v.get::<(String, bool)>()) {
                app.act(
                    move |c| async move { c.answer_pairing(&id, accept).await },
                    |_, ()| {},
                );
            }
        });
        add(window, self, "pairing-cancel", string, |app, v| {
            if let Some(id) = v.and_then(|v| v.get::<String>()) {
                app.act(
                    move |c| async move { c.cancel_pairing(&id).await },
                    |_, ()| {},
                );
            }
        });
        add(window, self, "contact-rename", pair, |app, v| {
            if let Some((id, name)) = v.and_then(|v| v.get::<(String, String)>()) {
                app.rename_contact(id, &name);
            }
        });
        add(window, self, "contact-remove", pair, |app, v| {
            if let Some((id, name)) = v.and_then(|v| v.get::<(String, String)>()) {
                app.confirm(
                    &format!("Remove {name}?"),
                    "Files from them are no longer offered to you, and sending to them needs a \
                     transfer key and a code again. You can pair again at any time.",
                    "_Remove",
                    move |app| {
                        app.act(
                            move |c| async move { c.remove_contact(&id).await },
                            |_, ()| {},
                        );
                    },
                );
            }
        });
        add(window, self, "link-stop", pair, |app, v| {
            if let Some((id, name)) = v.and_then(|v| v.get::<(String, String)>()) {
                app.confirm(
                    &format!("Stop the link for {name}?"),
                    "Nobody can download it after this, also not a download that has started.",
                    "_Stop Link",
                    move |app| app.stop_link(id),
                );
            }
        });
        add(window, self, "link-more-downloads", string, |app, v| {
            if let Some(id) = v.and_then(|v| v.get::<String>()) {
                let more = ChangeShare {
                    add_downloads: 1,
                    extend_secs: 0,
                };
                app.change_link(id, more, "One more download allowed.");
            }
        });
        add(window, self, "link-more-time", string, |app, v| {
            if let Some(id) = v.and_then(|v| v.get::<String>()) {
                let more = ChangeShare {
                    add_downloads: 0,
                    extend_secs: 86_400,
                };
                app.change_link(id, more, "The link works one more day.");
            }
        });
        if let Some(help) = window::shortcuts() {
            window.set_help_overlay(Some(&help));
        }
    }

    fn connect_widgets(self: &Rc<Self>) {
        let ui = &self.ui;
        let weak = Rc::downgrade(self);

        ui.window.connect_close_request(glib::clone!(
            #[strong]
            weak,
            move |_| match weak.upgrade() {
                Some(app) if app.go_to_background() => glib::Propagation::Stop,
                _ => glib::Propagation::Proceed,
            }
        ));

        ui.sidebar.connect_row_activated(glib::clone!(
            #[strong]
            weak,
            move |_, row| {
                let Some(app) = weak.upgrade() else { return };
                if let Some((page, _)) = app.ui.sidebar_rows.iter().find(|(_, r)| r == row) {
                    app.show_page(*page, true);
                }
            }
        ));

        for (kind, check) in &ui.send.kinds {
            let kind = *kind;
            check.connect_toggled(glib::clone!(
                #[strong]
                weak,
                move |check| {
                    if check.is_active()
                        && let Some(app) = weak.upgrade()
                    {
                        app.set_send_kind(kind);
                    }
                }
            ));
        }

        ui.send.only_people.connect_active_notify(glib::clone!(
            #[strong]
            weak,
            move |only| {
                if let Some(app) = weak.upgrade() {
                    app.update_send_button();
                    if only.is_active() {
                        app.ui.send.emails.grab_focus();
                    }
                }
            }
        ));
        ui.send.emails.connect_changed(glib::clone!(
            #[strong]
            weak,
            move |_| {
                if let Some(app) = weak.upgrade() {
                    app.update_send_button();
                }
            }
        ));

        ui.send.folder.connect_changed(glib::clone!(
            #[strong]
            weak,
            move || {
                if let Some(app) = weak.upgrade() {
                    app.update_send_button();
                }
            }
        ));

        // A file or folder dropped anywhere on the window is what to send.
        let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        drop.connect_drop(glib::clone!(
            #[strong]
            weak,
            move |_, value, _, _| {
                let Some(app) = weak.upgrade() else {
                    return false;
                };
                let path = value
                    .get::<gdk::FileList>()
                    .ok()
                    .and_then(|files| files.files().first().and_then(|f| f.path()));
                match path {
                    Some(path) => {
                        app.set_send_path(Some(path));
                        app.show_page(Page::Send, true);
                        true
                    }
                    None => {
                        app.toast("QuicFiles can only send a file or folder on this computer.");
                        false
                    }
                }
            }
        ));
        ui.toasts.add_controller(drop);

        let receive = &ui.receive;
        receive.transfer_key.connect_changed(glib::clone!(
            #[strong]
            weak,
            move |_| {
                if let Some(app) = weak.upgrade() {
                    app.update_receive_button();
                }
            }
        ));
        receive.transfer_key.connect_entry_activated(glib::clone!(
            #[strong]
            weak,
            move |_| {
                if let Some(app) = weak.upgrade() {
                    app.receive();
                }
            }
        ));
        receive.paste.connect_clicked(glib::clone!(
            #[strong]
            weak,
            move |_| {
                if let Some(app) = weak.upgrade() {
                    app.paste_into(app.ui.receive.transfer_key.clone());
                }
            }
        ));
        receive.change_dir.connect_clicked(glib::clone!(
            #[strong]
            weak,
            move |_| {
                if let Some(app) = weak.upgrade() {
                    app.choose(true, "Choose Where to Save", |app, path| {
                        app.set_receive_dir(path);
                    });
                }
            }
        ));
        receive.button.connect_clicked(glib::clone!(
            #[strong]
            weak,
            move |_| {
                if let Some(app) = weak.upgrade() {
                    app.receive();
                }
            }
        ));

        let contacts = &ui.contacts;
        contacts.invite.connect_activated(glib::clone!(
            #[strong]
            weak,
            move |_| {
                if let Some(app) = weak.upgrade() {
                    app.act(|c| async move { c.invite().await }, |_, _| {});
                }
            }
        ));
        contacts.join.connect_entry_activated(glib::clone!(
            #[strong]
            weak,
            move |_| {
                if let Some(app) = weak.upgrade() {
                    app.join();
                }
            }
        ));
        contacts.join.connect_apply(glib::clone!(
            #[strong]
            weak,
            move |_| {
                if let Some(app) = weak.upgrade() {
                    app.join();
                }
            }
        ));
        contacts.paste.connect_clicked(glib::clone!(
            #[strong]
            weak,
            move |_| {
                if let Some(app) = weak.upgrade() {
                    app.paste_into(app.ui.contacts.join.clone());
                }
            }
        ));
    }
}

/// Adds an action to `map` that calls `f` with the app, holding the app weakly.
fn add(
    map: &impl IsA<gio::ActionMap>,
    app: &Rc<App>,
    name: &str,
    parameter: Option<&glib::VariantTy>,
    f: impl Fn(&Rc<App>, Option<&glib::Variant>) + 'static,
) {
    let action = gio::SimpleAction::new(name, parameter);
    let weak: Weak<App> = Rc::downgrade(app);
    action.connect_activate(move |_, v| {
        if let Some(app) = weak.upgrade() {
            f(&app, v);
        }
    });
    map.add_action(&action);
}

/// Connects to the service (starting it), loads what it has and follows its events; again when it stops.
/// Runs on the Tokio runtime; what it learns goes to the window through `tx`.
async fn follow(shared: Arc<RwLock<Option<Client>>>, tx: mpsc::UnboundedSender<Msg>) {
    let say = |text: String, connected: bool| tx.send(Msg::Status(text, connected)).is_ok();
    loop {
        if !say("Starting the sharing service…".into(), false) {
            return;
        }
        let client = match Client::connect(true).await {
            Ok(Some(client)) => client,
            Ok(None) => continue,
            Err(e) => {
                say(format::sentence(&format!("{e:#}")), false);
                tokio::time::sleep(Duration::from_secs(3)).await;
                continue;
            }
        };
        // Events first, so nothing that happens while the lists load is missed.
        let loaded = async {
            let events = client.events().await?;
            let (shares, transfers, contacts, pairings, me) = tokio::try_join!(
                client.list(),
                client.transfers(),
                client.contacts(),
                client.pairings(),
                client.me(),
            )?;
            anyhow::Ok((
                events,
                Loaded {
                    shares,
                    transfers,
                    contacts,
                    pairings,
                    me,
                },
            ))
        };
        let (mut events, loaded) = match loaded.await {
            Ok(loaded) => loaded,
            Err(e) => {
                say(format::sentence(&format!("{e:#}")), false);
                tokio::time::sleep(Duration::from_secs(3)).await;
                continue;
            }
        };
        *shared.write().expect("client lock") = Some(client);
        if tx.send(Msg::Loaded(Box::new(loaded))).is_err() {
            return;
        }
        say("Connected to the sharing service.".into(), true);
        loop {
            match events.next().await {
                Ok(Some(event)) => {
                    if tx.send(Msg::Event(Box::new(event))).is_err() {
                        return;
                    }
                }
                Ok(None) => break,
                Err(e) => {
                    say(
                        format::sentence(&format!("the service's events stopped: {e:#}")),
                        false,
                    );
                    break;
                }
            }
        }
        *shared.write().expect("client lock") = None;
        if !say(
            "The sharing service stopped; starting it again…".into(),
            false,
        ) {
            return;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}
