//! The window's tests, on GTK's own thread (`#[gtk::test]`) with a virtual display:
//! `crates/quicfiles-gnome/display.sh cargo test -p quicfiles-gnome`. They read what the window shows (its
//! labels, buttons and their actions) from sample data, with no sharing service behind it.

use std::{path::PathBuf, rc::Rc, sync::OnceLock};

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use quicfiles_core::api::{
    ContactInfo, Direction, Event, MeInfo, PairingInfo, PairingRole, PairingState, ShareInfo,
    TransferInfo, TransferState,
};

use super::{App, Loaded, Msg};
use crate::{
    folder::tests::trip,
    state::{
        Data, Page, SendKind,
        tests::{share, transfer},
    },
};

/// libadwaita on GTK's thread; every test that makes a widget starts with it.
/// Only under display.sh: run straight on a desktop, the tests would reach its real session bus, show
/// notifications and ask the real Background portal.
pub fn init() {
    assert!(
        std::env::var_os("QUICFILES_TEST_BUS").is_some(),
        "run the window's tests with crates/quicfiles-gnome/display.sh, which gives them a display and a \
         session bus of their own"
    );
    adw::init().expect("libadwaita starts");
}

/// The window, as `App::new` makes it but without the service: what it asks of the service fails, as when
/// the service is not running yet.
pub fn app() -> Rc<App> {
    init();
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    let rt = RUNTIME.get_or_init(|| tokio::runtime::Runtime::new().expect("a Tokio runtime"));
    // An id of its own: each app takes its object path on the bus.
    static APPS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = APPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let gapp = adw::Application::builder()
        .application_id(format!("io.descoped.QuicFiles.Test{n}"))
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    gapp.register(None::<&gio::Cancellable>)
        .expect("the application registers");
    let app = App::build(&gapp, rt.handle().clone(), Data::default());
    app.ui.window.present();
    app
}

/// Every widget under `root`, `root` first, depth first.
pub fn descendants(root: &impl IsA<gtk::Widget>) -> Vec<gtk::Widget> {
    let mut all = vec![root.clone().upcast::<gtk::Widget>()];
    let mut i = 0;
    while i < all.len() {
        // Depth first: the children go right after their parent.
        let below = children(&all[i]);
        all.splice(i + 1..i + 1, below);
        i += 1;
    }
    all
}

/// The direct children of `parent`, in order.
pub fn children(parent: &impl IsA<gtk::Widget>) -> Vec<gtk::Widget> {
    let mut all = Vec::new();
    let mut child = parent.first_child();
    while let Some(c) = child {
        child = c.next_sibling();
        all.push(c);
    }
    all
}

/// Whether `widget` is shown: it and each widget above it, up to `root`, are visible.
fn shown(widget: &gtk::Widget, root: &gtk::Widget) -> bool {
    let mut w = Some(widget.clone());
    while let Some(current) = w {
        if !current.is_visible() {
            return false;
        }
        if &current == root {
            return true;
        }
        w = current.parent();
    }
    true
}

/// The shown widgets of type `T` under `root`.
pub fn shown_of<T: IsA<gtk::Widget>>(root: &impl IsA<gtk::Widget>) -> Vec<T> {
    let root = root.clone().upcast::<gtk::Widget>();
    descendants(&root)
        .into_iter()
        .filter(|w| shown(w, &root))
        .filter_map(|w| w.downcast::<T>().ok())
        .collect()
}

/// The text of every shown, non-empty label under `root`, in order, without markup.
pub fn texts(root: &impl IsA<gtk::Widget>) -> Vec<String> {
    shown_of::<gtk::Label>(root)
        .into_iter()
        .map(|l| l.text().to_string())
        .filter(|t| !t.is_empty())
        .collect()
}

/// Whether a shown label under `root` reads exactly `text`.
pub fn shows(root: &impl IsA<gtk::Widget>, text: &str) -> bool {
    texts(root).iter().any(|t| t == text)
}

/// A shown button: its label (else its tooltip), its action and the action's target.
#[derive(Debug, Clone, PartialEq)]
pub struct Button {
    pub label: String,
    pub action: Option<String>,
    pub target: Option<glib::Variant>,
}

pub fn buttons(root: &impl IsA<gtk::Widget>) -> Vec<Button> {
    shown_of::<gtk::Button>(root)
        .into_iter()
        .map(|b| Button {
            label: b
                .label()
                .or_else(|| b.tooltip_text())
                .map(|l| l.to_string())
                .unwrap_or_default(),
            action: b.action_name().map(|a| a.to_string()),
            target: b.action_target_value(),
        })
        .collect()
}

/// The shown button labelled `label` under `root`.
pub fn button(root: &impl IsA<gtk::Widget>, label: &str) -> Button {
    buttons(root)
        .into_iter()
        .find(|b| b.label == label)
        .unwrap_or_else(|| panic!("no button {label:?} in {:?}", buttons(root)))
}

/// A menu's items, sections flattened: the label, the action and its target.
pub fn menu_items(model: &gio::MenuModel) -> Vec<(String, String, Option<glib::Variant>)> {
    let mut items = Vec::new();
    for i in 0..model.n_items() {
        if let Some(section) = model.item_link(i, gio::MENU_LINK_SECTION) {
            items.extend(menu_items(&section));
            continue;
        }
        let attribute = |name: &str| model.item_attribute_value(i, name, None);
        items.push((
            attribute(gio::MENU_ATTRIBUTE_LABEL)
                .and_then(|v| v.get::<String>())
                .unwrap_or_default(),
            attribute(gio::MENU_ATTRIBUTE_ACTION)
                .and_then(|v| v.get::<String>())
                .unwrap_or_default(),
            attribute(gio::MENU_ATTRIBUTE_TARGET),
        ));
    }
    items
}

/// Runs the main loop until `done` holds, for what comes back later (an answer, a toast); fails after five
/// seconds.
pub async fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !done() {
        assert!(std::time::Instant::now() < deadline, "timed out: {what}");
        glib::timeout_future(std::time::Duration::from_millis(10)).await;
    }
}

/// The toasts shown over the window, newest last.
pub fn toasts(app: &App) -> Vec<String> {
    descendants(&app.ui.toasts)
        .into_iter()
        .filter(|w| w.type_().name() == "AdwToastWidget")
        .flat_map(|w| texts(&w))
        .collect()
}

// ---------------------------------------------------------------------- the app, without its service

const NOT_RUNNING: &str = "The sharing service is not running yet; try again in a moment.";

fn me() -> MeInfo {
    MeInfo {
        name: "Desktop".into(),
        port: 41_641,
        public: None,
        receive_dir: PathBuf::from("/home/example/Downloads"),
        reachable_from_internet: None,
    }
}

fn contact(id: &str, name: &str) -> ContactInfo {
    ContactInfo {
        id: id.into(),
        name: name.into(),
        addrs: Vec::new(),
        paired_at: 0,
        last_seen: 0,
    }
}

fn sent(id: &str, state: TransferState, created_at: u64) -> TransferInfo {
    TransferInfo {
        created_at,
        ..transfer(id, Direction::Send, state)
    }
}

/// What the service has, as it says it on (re)connecting.
fn load(
    app: &Rc<App>,
    shares: Vec<ShareInfo>,
    transfers: Vec<TransferInfo>,
    contacts: Vec<ContactInfo>,
) {
    app.handle(Msg::Loaded(Box::new(Loaded {
        shares,
        transfers,
        contacts,
        pairings: Vec::new(),
        me: me(),
    })));
}

fn activate(app: &App, action: &str, target: Option<glib::Variant>) {
    WidgetExt::activate_action(&app.ui.window, action, target.as_ref())
        .unwrap_or_else(|e| panic!("{action}: {e}"));
}

fn page(app: &App) -> Option<String> {
    app.ui.stack.visible_child_name().map(|n| n.to_string())
}

/// A shown toast reads `text`.
async fn toasted(app: &App, text: &str) {
    until(text, || toasts(app).iter().any(|t| t == text)).await;
}

#[gtk::test]
fn the_window_builds_without_the_service() {
    let app = app();
    assert!(shows(&app.ui.window, "Starting the sharing service…"));
    assert_eq!(page(&app).as_deref(), Some(Page::Send.id()));
    assert_eq!(app.ui.content.title(), "Send");
    app.ui.window.destroy();
}

#[gtk::test]
fn pages_open_from_the_sidebar_the_keyboard_and_a_notification() {
    let app = app();
    activate(&app, "win.page", Some(Page::Transfers.id().to_variant()));
    assert_eq!(page(&app).as_deref(), Some("transfers"));
    assert_eq!(app.ui.content.title(), "Transfers");
    // Clear Finished belongs to Transfers only.
    assert!(app.ui.clear_finished.is_visible());
    let selected = app.ui.sidebar.selected_row();
    assert_eq!(selected.as_ref(), Some(&app.ui.sidebar_rows[2].1));

    let (_, contacts) = &app.ui.sidebar_rows[3];
    app.ui
        .sidebar
        .emit_by_name::<()>("row-activated", &[contacts]);
    assert_eq!(page(&app).as_deref(), Some("contacts"));
    assert!(!app.ui.clear_finished.is_visible());

    // An unknown page is ignored.
    activate(&app, "win.page", Some("elsewhere".to_variant()));
    assert_eq!(page(&app).as_deref(), Some("contacts"));

    let accels = |action: &str| {
        app.gapp
            .accels_for_action(action)
            .iter()
            .map(|a| a.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(accels("win.page::links"), ["<Alt>5"]);
    assert_eq!(accels("app.preferences"), ["<Control>comma"]);
    assert_eq!(accels("win.choose-file"), ["<Control>o"]);
    assert!(app.ui.window.help_overlay().is_some());
    app.ui.window.destroy();
}

#[gtk::test]
fn each_way_of_sending_asks_only_what_it_needs() {
    let app = app();
    let send = &app.ui.send;
    for (kind, check) in &send.kinds {
        check.set_active(true);
        assert_eq!(app.send_kind.get(), *kind);
        assert_eq!(send.button.label().as_deref(), Some(kind.button()));
        assert_eq!(send.privacy.title(), kind.badge());
        let direct = *kind == SendKind::Direct;
        assert_eq!(send.to.is_visible(), direct, "{kind:?}: To");
        assert_eq!(send.expiry.is_visible(), !direct, "{kind:?}: Ends After");
        assert_eq!(send.downloads.is_visible(), !direct, "{kind:?}: Downloads");
        assert_eq!(
            send.passphrase.is_visible(),
            *kind == SendKind::Link,
            "{kind:?}: Passphrase"
        );
        assert_eq!(
            send.only_people.is_visible(),
            *kind == SendKind::Link,
            "{kind:?}: Only People I Name"
        );
    }
    app.ui.window.destroy();
}

#[gtk::test]
fn what_to_send_shows_by_its_name_and_where_it_is() {
    let app = app();
    let send = &app.ui.send;
    app.set_send_path(Some(PathBuf::from("/home/example/report.pdf")));
    assert!(send.path.is_visible());
    assert_eq!(send.path.title(), "report.pdf");
    assert_eq!(send.path.subtitle().as_deref(), Some("/home/example"));
    assert_eq!(
        send.path_icon.icon_name().as_deref(),
        Some("text-x-generic-symbolic")
    );
    assert!(send.button.is_sensitive());

    let folder = std::env::temp_dir();
    app.set_send_path(Some(folder));
    assert_eq!(
        send.path_icon.icon_name().as_deref(),
        Some("folder-symbolic")
    );

    app.set_send_path(None);
    assert!(!send.path.is_visible());
    assert!(!send.button.is_sensitive());
    app.ui.window.destroy();
}

/// A folder is sent once all of it is read, and only while something in it is ticked.
#[gtk::test]
async fn a_folder_is_sent_as_it_is_ticked() {
    let app = app();
    let send = &app.ui.send;
    let dir = trip();
    app.set_send_path(Some(dir.path().to_owned()));
    assert!(send.folder.group.is_visible());
    assert!(!send.button.is_sensitive(), "not read yet");
    app.send();
    assert!(!send.busy.is_visible());
    until("the folder", || send.button.is_sensitive()).await;
    let click = |label: &str| {
        shown_of::<gtk::Button>(&send.folder.group)
            .into_iter()
            .find(|b| b.label().as_deref() == Some(label))
            .expect("the button")
            .emit_clicked();
    };
    click("None");
    assert!(!send.button.is_sensitive());
    assert!(shows(&send.page, "Tick at least one file to share."));
    click("All");
    assert!(send.button.is_sensitive() && !send.problem.is_visible());

    // A file has nothing to choose from.
    app.set_send_path(Some(dir.path().join("notes.txt")));
    assert!(!send.folder.group.is_visible());
    assert!(send.button.is_sensitive());
    app.set_send_path(Some(dir.path().join("day 1")));
    app.set_send_path(None);
    assert!(!send.folder.group.is_visible() && !send.button.is_sensitive());
    app.ui.window.destroy();
}

/// Only the people named may open a link: it cannot be made before there is a name, and what is typed wrong is
/// said. A curl command and a direct transfer take none.
#[gtk::test]
async fn a_link_for_named_people_needs_their_addresses() {
    let app = app();
    let send = &app.ui.send;
    app.set_send_path(Some(PathBuf::from("/home/example/report.pdf")));
    assert!(!send.emails.is_visible());
    send.only_people.set_active(true);
    assert!(send.emails.is_visible());
    assert!(!send.button.is_sensitive());
    // Nothing typed yet: nothing to complain about.
    assert!(!send.problem.is_visible());
    send.emails.set_text("name@example.com, <b>");
    assert!(!send.button.is_sensitive());
    assert!(shows(&send.page, "“<b>” is not an email address."));
    app.send();
    assert!(!send.busy.is_visible(), "not sent as it is");

    send.kinds[1].1.set_active(true);
    assert!(send.button.is_sensitive() && !send.emails.is_visible());
    assert!(!send.problem.is_visible());
    send.kinds[0].1.set_active(true);
    send.emails.set_text("name@example.com, *@example.org");
    assert!(send.button.is_sensitive() && !send.problem.is_visible());
    activate(&app, "win.send", None);
    assert!(send.busy.is_visible());
    toasted(&app, NOT_RUNNING).await;
    assert_eq!(send.emails.text(), "name@example.com, *@example.org");
    app.ui.window.destroy();
}

#[gtk::test]
fn connect_waits_for_a_transfer_key_and_a_folder() {
    let app = app();
    let receive = &app.ui.receive;
    receive.transfer_key.set_text("qf1-example");
    assert!(!receive.button.is_sensitive(), "no folder yet");
    app.set_receive_dir(PathBuf::from("/home/example/Downloads"));
    assert!(receive.button.is_sensitive());
    assert_eq!(
        receive.dir.subtitle().as_deref(),
        Some("/home/example/Downloads")
    );
    receive.transfer_key.set_text("   ");
    assert!(!receive.button.is_sensitive(), "only spaces");
    app.ui.window.destroy();
}

#[gtk::test]
fn the_service_state_shows_beside_the_pages_and_over_them() {
    let app = app();
    app.set_status("Connected to the sharing service.".into(), true);
    assert!(!app.ui.banner.is_revealed());
    assert_eq!(app.ui.status.label(), "Connected to the sharing service.");
    assert_eq!(
        app.ui.status_icon.icon_name().as_deref(),
        Some("network-wired-symbolic")
    );
    app.set_status("The service <stopped> & restarts".into(), false);
    assert!(app.ui.banner.is_revealed());
    assert_eq!(
        app.ui.banner.title(),
        "The service &lt;stopped&gt; &amp; restarts"
    );
    assert_eq!(
        app.ui.status_icon.icon_name().as_deref(),
        Some("network-wired-acquiring-symbolic")
    );
    app.ui.window.destroy();
}

#[gtk::test]
fn what_the_service_has_is_drawn() {
    let app = app();
    load(
        &app,
        vec![share("l1")],
        vec![
            sent("t1", TransferState::Waiting, 100),
            TransferInfo {
                created_at: 200,
                ..transfer("t2", Direction::Receive, TransferState::Offered)
            },
        ],
        Vec::new(),
    );
    let ui = &app.ui;
    assert_eq!(
        ui.transfers.stack.visible_child_name().as_deref(),
        Some("list")
    );
    let transfers = ui.transfers.stack.child_by_name("list").unwrap();
    let cards: Vec<String> = texts(&transfers)
        .into_iter()
        .filter(|t| t.ends_with("is offered to you") || t.starts_with("Give the recipient"))
        .collect();
    assert_eq!(
        cards,
        [
            "holiday.zip is offered to you",
            "Give the recipient this transfer key, privately"
        ],
        "newest first"
    );
    // One offer waits for an answer.
    let badge = &ui.badges[&Page::Transfers];
    assert!(badge.is_visible());
    assert_eq!(badge.label(), "1");
    assert!(!ui.badges[&Page::Contacts].is_visible());
    assert_eq!(
        ui.links.running.stack.visible_child_name().as_deref(),
        Some("list")
    );
    assert!(shows(&ui.contacts.contacts, "No contacts yet."));
    // The folder for files received comes from the service until the owner chooses one.
    assert_eq!(
        ui.receive.dir.subtitle().as_deref(),
        Some("/home/example/Downloads")
    );
    ui.window.destroy();
}

#[gtk::test]
fn contacts_are_listed_and_the_one_chosen_stays_chosen() {
    let app = app();
    load(
        &app,
        Vec::new(),
        Vec::new(),
        vec![contact("a", "Anna"), contact("b", "Bo")],
    );
    let send = &app.ui.send;
    let names = |list: &gtk::StringList| {
        (0..list.n_items())
            .filter_map(|i| list.string(i))
            .map(|s| s.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names(&send.recipients),
        [crate::state::ONE_OFF, "Anna", "Bo"]
    );
    send.to.set_selected(2);
    let list = &app.ui.contacts.contacts;
    assert!(shows(list, "Anna") && shows(list, "Bo") && shows(list, "Not seen yet"));
    let of_bo: Vec<_> = buttons(list).into_iter().skip(2).collect();
    assert_eq!(of_bo[0].action.as_deref(), Some("win.contact-rename"));
    assert_eq!(of_bo[1].action.as_deref(), Some("win.contact-remove"));
    for b in &of_bo {
        assert_eq!(b.target, Some(("b", "Bo").to_variant()));
    }

    // Bo moves up: still the one chosen.
    load(
        &app,
        Vec::new(),
        Vec::new(),
        vec![contact("b", "Bo"), contact("a", "Anna")],
    );
    assert_eq!(send.to.selected(), 1);
    // Bo is gone: back to a one-off transfer key.
    load(&app, Vec::new(), Vec::new(), vec![contact("a", "Anna")]);
    assert_eq!(send.to.selected(), 0);
    assert!(!shows(list, "Bo"));
    app.ui.window.destroy();
}

#[gtk::test]
fn a_renamed_contact_has_its_new_name_on_the_send_page() {
    let app = app();
    let contacts = |bo: &str| vec![contact("a", "Anna"), contact("b", bo)];
    load(&app, Vec::new(), Vec::new(), contacts("Bo"));
    let send = &app.ui.send;
    send.to.set_selected(2);
    load(&app, Vec::new(), Vec::new(), contacts("Bo's laptop"));
    assert_eq!(send.recipients.string(2).as_deref(), Some("Bo's laptop"));
    assert_eq!(send.to.selected(), 2, "still the one chosen");
    app.ui.window.destroy();
}

#[gtk::test]
async fn the_times_go_on_while_the_service_says_nothing() {
    let app = app();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let ends_soon = ShareInfo {
        expires_at: now + 3601,
        ..share("l1")
    };
    let just_seen = ContactInfo {
        last_seen: now - 58,
        ..contact("a", "Anna")
    };
    load(&app, vec![ends_soon], Vec::new(), vec![just_seen]);
    let links = app.ui.links.running.stack.child_by_name("list").unwrap();
    let ends = |time: &str| texts(&links).iter().any(|t| t.contains(time));
    let contacts = &app.ui.contacts.contacts;
    assert!(ends("ends in 1 hour"));
    assert!(shows(contacts, "Last seen less than a minute ago"));
    let row = contacts.row_at_index(0);
    until("less than an hour", || ends("ends in 59 minutes")).await;
    until("a minute", || shows(contacts, "Last seen 1 minute ago")).await;
    assert_eq!(contacts.row_at_index(0), row, "the same row, not a new one");
    app.ui.window.destroy();
}

#[gtk::test]
fn a_question_from_the_service_opens_its_page() {
    let app = app();
    load(
        &app,
        Vec::new(),
        vec![sent("t1", TransferState::Waiting, 100)],
        Vec::new(),
    );
    assert_eq!(page(&app).as_deref(), Some("send"));
    app.handle(Msg::Event(Box::new(Event::TransferUpdated {
        transfer: sent("t1", TransferState::ConfirmCode, 100),
    })));
    assert_eq!(page(&app).as_deref(), Some("transfers"));
    assert_eq!(app.ui.badges[&Page::Transfers].label(), "1");
    app.ui.window.destroy();
}

#[gtk::test]
fn finished_transfers_can_be_removed_one_or_all() {
    let app = app();
    load(
        &app,
        Vec::new(),
        vec![
            sent("t1", TransferState::Done, 100),
            sent("t2", TransferState::Failed, 200),
            sent("t3", TransferState::Transferring, 300),
        ],
        Vec::new(),
    );
    activate(&app, "win.transfer-forget", Some("t1".to_variant()));
    assert_eq!(
        app.data.borrow().transfers.keys().collect::<Vec<_>>(),
        ["t2", "t3"]
    );
    activate(&app, "win.clear-finished", None);
    assert_eq!(
        app.data.borrow().transfers.keys().collect::<Vec<_>>(),
        ["t3"]
    );
    let list = app.ui.transfers.stack.child_by_name("list").unwrap();
    assert_eq!(
        buttons(&list)
            .iter()
            .filter(|b| b.label == "Cancel")
            .count(),
        1
    );
    app.ui.window.destroy();
}

/// The cards name window actions by their names (`cards.rs`), and `mod.rs` makes them: a button whose action is
/// missing, or takes another type, is greyed out by GTK and does nothing.
#[gtk::test]
async fn every_button_on_a_card_runs_an_action_the_window_has() {
    let app = app();
    // One link that ended, once the next is all there is.
    load(&app, vec![share("l0")], Vec::new(), Vec::new());
    load(
        &app,
        vec![share("l1")],
        vec![
            sent("t1", TransferState::Waiting, 100),
            TransferInfo {
                created_at: 200,
                ..transfer("t2", Direction::Receive, TransferState::Offered)
            },
            sent("t3", TransferState::ConfirmCode, 300),
            TransferInfo {
                created_at: 400,
                saved: Some(PathBuf::from("/home/example/Downloads/holiday.zip")),
                ..transfer("t4", Direction::Receive, TransferState::Done)
            },
        ],
        vec![contact("c1", "Anna")],
    );
    app.handle(Msg::Event(Box::new(Event::PairingUpdated {
        pairing: PairingInfo {
            id: "p1".into(),
            role: PairingRole::Invite,
            state: PairingState::ConfirmCode,
            code: Some("654321".into()),
            invite: Some("qf1p-example".into()),
            peer: Some("Laptop".into()),
            message: None,
            created_at: 0,
        },
    })));

    let ui = &app.ui;
    let pages = [
        ui.transfers.stack.child_by_name("list").unwrap(),
        ui.stack.child_by_name(Page::Contacts.id()).unwrap(),
        ui.links.running.stack.child_by_name("list").unwrap(),
    ];
    let mut used: Vec<(String, Option<glib::Variant>)> = pages
        .iter()
        .flat_map(buttons)
        .filter_map(|b| Some((b.action?, b.target)))
        .collect();
    for menu in shown_of::<gtk::MenuButton>(&pages[2]) {
        let model = menu.menu_model().expect("a link's menu");
        used.extend(
            menu_items(&model)
                .into_iter()
                .map(|(_, action, target)| (action, target)),
        );
    }
    let mut names: Vec<&str> = used.iter().map(|(action, _)| action.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(
        names,
        [
            "win.clear-history",
            "win.contact-remove",
            "win.contact-rename",
            "win.copy",
            "win.ended-remove",
            "win.link-more-downloads",
            "win.link-more-time",
            "win.link-stop",
            "win.open-folder",
            "win.pairing-answer",
            "win.pairing-cancel",
            "win.share-again",
            "win.transfer-answer",
            "win.transfer-cancel",
            "win.transfer-forget",
        ],
        "every kind of card is on screen"
    );
    for (action, target) in &used {
        let name = action.strip_prefix("win.").expect("a window action");
        let made = ui
            .window
            .lookup_action(name)
            .unwrap_or_else(|| panic!("{action} is made"));
        assert_eq!(
            made.parameter_type(),
            target.as_ref().map(|t| t.type_().to_owned()),
            "{action} takes what its button gives"
        );
    }

    // Answering, cancelling and changing go to the service; here there is none, and it says so.
    activate(&app, "win.transfer-answer", Some(("t3", true).to_variant()));
    toasted(&app, NOT_RUNNING).await;
    for (action, target) in [
        ("win.transfer-cancel", "t1".to_variant()),
        ("win.pairing-answer", ("p1", false).to_variant()),
        ("win.pairing-cancel", "p1".to_variant()),
        ("win.link-more-time", "l1".to_variant()),
    ] {
        activate(&app, action, Some(target));
    }
    app.ui.window.destroy();
}

#[gtk::test]
async fn copy_puts_the_text_on_the_clipboard() {
    let app = app();
    activate(&app, "win.copy", Some("qf1-example".to_variant()));
    toasted(&app, "Copied.").await;
    let text = app
        .ui
        .window
        .clipboard()
        .read_text_future()
        .await
        .expect("read");
    assert_eq!(text.as_deref(), Some("qf1-example"));
    app.ui.window.destroy();
}

#[gtk::test]
async fn paste_takes_the_clipboard_only_when_pressed() {
    let app = app();
    let clipboard = app.ui.window.clipboard();
    clipboard.set_text("  qf1-pasted \n");
    app.ui.receive.paste.emit_clicked();
    until("the pasted key", || {
        app.ui.receive.transfer_key.text() == "qf1-pasted"
    })
    .await;

    clipboard
        .set_content(None::<&gdk::ContentProvider>)
        .expect("emptied");
    app.ui.contacts.paste.emit_clicked();
    toasted(&app, "There is no text to paste.").await;
    assert_eq!(app.ui.contacts.join.text(), "");
    app.ui.window.destroy();
}

#[gtk::test]
async fn without_the_service_a_change_says_so() {
    let app = app();
    activate(&app, "win.link-more-downloads", Some("l1".to_variant()));
    toasted(&app, NOT_RUNNING).await;
    app.ui.window.destroy();
}

/// What happened to a link is on its card, with a change that failed.
#[gtk::test]
async fn a_links_activity_is_on_its_card() {
    let app = app();
    load(&app, vec![share("l1")], Vec::new(), Vec::new());
    let latest = |app: &App| {
        shown_of::<adw::ExpanderRow>(&app.ui.links.running.stack)
            .into_iter()
            .find(|r| r.title() == "Activity")
            .map(|r| r.subtitle().to_string())
    };
    assert_eq!(latest(&app).as_deref(), Some("Sharing started."));
    app.handle(Msg::Event(Box::new(Event::DownloadStarted {
        id: "l1".into(),
        from: "203.0.113.7".into(),
        resumed_at_percent: None,
    })));
    assert_eq!(
        latest(&app).as_deref(),
        Some("Download started from 203.0.113.7.")
    );
    activate(&app, "win.link-more-time", Some("l1".to_variant()));
    toasted(&app, NOT_RUNNING).await;
    let failed = format!("Could not change it: {NOT_RUNNING}");
    assert_eq!(latest(&app), Some(failed));
    app.ui.window.destroy();
}

/// A link that ended goes under those that run, and what it shared can be sent again.
#[gtk::test]
async fn a_link_that_ended_is_in_the_history() {
    let app = app();
    let links = &app.ui.links;
    let dir = trip();
    let mut of_trip = share("l1");
    of_trip.path = dir.path().to_owned();
    load(&app, vec![of_trip, share("l2")], Vec::new(), Vec::new());
    assert!(!links.history.is_visible());
    // Gone while the service was away: nothing is said over the window.
    load(&app, Vec::new(), Vec::new(), Vec::new());
    // No link runs, but there is something to show.
    assert_eq!(
        links.running.stack.visible_child_name().as_deref(),
        Some("list")
    );
    assert!(links.history.is_visible());
    assert!(shows(&links.history, "Ended"));

    // The one whose file is gone stays where it is.
    activate(&app, "win.share-again", Some("l2".to_variant()));
    toasted(&app, "It is no longer where it was.").await;
    activate(&app, "win.share-again", Some("unknown".to_variant()));
    assert!(app.send_path.borrow().is_none());
    activate(&app, "win.share-again", Some("l1".to_variant()));
    assert_eq!(page(&app).as_deref(), Some("send"));
    assert_eq!(app.send_path.borrow().as_deref(), Some(dir.path()));

    activate(&app, "win.ended-remove", Some("l2".to_variant()));
    let kept = |app: &App| app.data.borrow().ended.len();
    assert_eq!(kept(&app), 1);
    assert!(links.history.is_visible());
    let clear = button(&links.history, "Clear History");
    assert_eq!(clear.action.as_deref(), Some("win.clear-history"));
    activate(&app, "win.clear-history", None);
    assert_eq!(kept(&app), 0);
    assert_eq!(
        links.running.stack.visible_child_name().as_deref(),
        Some("empty")
    );
    app.ui.window.destroy();
}

#[gtk::test]
async fn sending_without_the_service_keeps_what_was_chosen() {
    let app = app();
    let send = &app.ui.send;
    app.set_send_path(Some(PathBuf::from("/home/example/report.pdf")));
    activate(&app, "win.send", None);
    // While it works, it cannot be sent twice.
    assert!(send.busy.is_visible());
    assert!(!send.button.is_sensitive());
    toasted(&app, NOT_RUNNING).await;
    assert!(!send.busy.is_visible());
    assert!(send.button.is_sensitive());
    assert_eq!(send.path.title(), "report.pdf");
    assert_eq!(page(&app).as_deref(), Some("send"));

    // The same for a direct transfer (its toast waits behind the first one).
    send.kinds[2].1.set_active(true);
    activate(&app, "win.send", None);
    assert!(send.busy.is_visible());
    until("the send to give up", || !send.busy.is_visible()).await;
    assert!(send.button.is_sensitive());
    assert_eq!(page(&app).as_deref(), Some("send"));
    app.ui.window.destroy();
}

#[gtk::test]
async fn receiving_without_the_service_keeps_the_transfer_key() {
    let app = app();
    let receive = &app.ui.receive;
    app.set_receive_dir(PathBuf::from("/home/example/Downloads"));
    receive.transfer_key.set_text(" qf1-example ");
    receive.button.emit_clicked();
    // A transfer key works once: Connect waits for the answer.
    assert!(!receive.button.is_sensitive());
    toasted(&app, NOT_RUNNING).await;
    assert!(receive.button.is_sensitive());
    assert_eq!(receive.transfer_key.text(), " qf1-example ");
    app.ui.window.destroy();
}

#[gtk::test]
async fn joining_and_inviting_without_the_service_say_so() {
    let app = app();
    let contacts = &app.ui.contacts;
    // Nothing typed: nothing asked.
    app.join();
    contacts.join.set_text("qf1p-example");
    contacts.join.emit_by_name::<()>("apply", &[]);
    toasted(&app, NOT_RUNNING).await;
    assert_eq!(contacts.join.text(), "qf1p-example", "kept, to try again");
    app.ui.window.destroy();

    let app = self::app();
    app.ui.contacts.invite.emit_by_name::<()>("activated", &[]);
    toasted(&app, NOT_RUNNING).await;
    app.ui.window.destroy();
}

/// An invite works once: Enter twice sends it once.
#[gtk::test]
async fn an_invite_is_sent_once_until_its_answer() {
    let app = app();
    let join = &app.ui.contacts.join;
    join.set_text("qf1p-example");
    join.emit_by_name::<()>("apply", &[]);
    join.emit_by_name::<()>("entry-activated", &[]);
    toasted(&app, NOT_RUNNING).await;
    assert!(!app.joining.get(), "it can be tried again");
    // A second one would have failed too, its toast waiting behind the first.
    let toast = descendants(&app.ui.toasts)
        .into_iter()
        .find(|w| w.type_().name() == "AdwToastWidget")
        .expect("the first toast");
    shown_of::<gtk::Button>(&toast)
        .last()
        .expect("its close button")
        .emit_clicked();
    glib::timeout_future(std::time::Duration::from_secs(1)).await;
    assert_eq!(toasts(&app), Vec::<String>::new());
    app.ui.window.destroy();
}

/// The dialog shown over the window, once it is.
async fn dialog<T: IsA<adw::Dialog>>(app: &App) -> T {
    until("a dialog", || {
        app.ui.window.visible_dialog().and_downcast::<T>().is_some()
    })
    .await;
    app.ui.window.visible_dialog().and_downcast::<T>().unwrap()
}

#[gtk::test]
async fn stopping_a_link_asks_first() {
    let app = app();
    activate(
        &app,
        "win.link-stop",
        Some(("l1", "report.pdf").to_variant()),
    );
    let ask = dialog::<adw::AlertDialog>(&app).await;
    assert_eq!(
        ask.heading().as_deref(),
        Some("Stop the link for report.pdf?")
    );
    assert_eq!(ask.response_label("yes"), "_Stop Link");
    assert_eq!(
        ask.response_appearance("yes"),
        adw::ResponseAppearance::Destructive
    );
    assert_eq!(ask.default_response().as_deref(), Some("cancel"));
    ask.emit_by_name::<()>("response", &[&"yes"]);
    toasted(&app, NOT_RUNNING).await;
    app.ui.window.destroy();
}

#[gtk::test]
async fn removing_a_contact_asks_first() {
    let app = app();
    activate(&app, "win.contact-remove", Some(("b", "Bo").to_variant()));
    let ask = dialog::<adw::AlertDialog>(&app).await;
    assert_eq!(ask.heading().as_deref(), Some("Remove Bo?"));
    ask.emit_by_name::<()>("response", &[&"yes"]);
    toasted(&app, NOT_RUNNING).await;
    app.ui.window.destroy();
}

#[gtk::test]
async fn renaming_a_contact_starts_from_its_name_and_takes_no_empty_one() {
    let app = app();
    activate(&app, "win.contact-rename", Some(("b", "Bo").to_variant()));
    let ask = dialog::<adw::AlertDialog>(&app).await;
    assert_eq!(ask.heading().as_deref(), Some("Rename Contact"));
    assert_eq!(ask.default_response().as_deref(), Some("rename"));
    let entry = shown_of::<adw::EntryRow>(&ask).pop().expect("the name");
    assert_eq!(entry.text(), "Bo");
    entry.set_text("  ");
    assert!(!ask.is_response_enabled("rename"));
    entry.set_text("Bo's laptop");
    assert!(ask.is_response_enabled("rename"));
    // It goes to the service; here there is none, and it says so.
    ask.emit_by_name::<()>("response", &[&"rename"]);
    toasted(&app, NOT_RUNNING).await;
    app.ui.window.destroy();
}

#[gtk::test]
async fn a_long_message_shows_its_start_and_the_whole_on_details() {
    let app = app();
    let long = format!("The sharing service said {}", "something long ".repeat(12));
    app.toast(&long);
    let start: String = long.chars().take(80).collect();
    let shown = format!("{}…", start.trim_end());
    toasted(&app, &shown).await;
    assert!(toasts(&app).iter().any(|t| t == "Details"));
    app.ui.window.destroy();
}

#[gtk::test]
async fn about_tells_what_quicfiles_is() {
    let app = app();
    app.gapp.activate_action("about", None);
    let about = dialog::<adw::AboutDialog>(&app).await;
    assert_eq!(about.application_name(), "QuicFiles");
    assert_eq!(about.version(), env!("CARGO_PKG_VERSION"));
    assert_eq!(about.website(), "https://quicfiles.app");
    assert_eq!(about.license_type(), gtk::License::Apache20);
    app.ui.window.destroy();
}

#[gtk::test]
async fn preferences_open_over_the_window_and_are_let_go_when_closed() {
    let app = app();
    app.set_status("Connected to the sharing service.".into(), true);
    app.gapp.activate_action("preferences", None);
    let prefs = dialog::<adw::PreferencesDialog>(&app).await;
    assert!(app.prefs.borrow().is_some());
    // It asks the service what it has now; there is none.
    toasted(&app, NOT_RUNNING).await;
    // Closed: the app lets go of it. (The signal is sent here, as how soon libadwaita sends it on a
    // virtual display differs between its versions.)
    prefs.emit_by_name::<()>("closed", &[]);
    assert!(app.prefs.borrow().is_none());
    app.ui.window.destroy();
}

#[gtk::test]
async fn preferences_open_once() {
    let app = app();
    app.gapp.activate_action("preferences", None);
    let first = dialog::<adw::PreferencesDialog>(&app).await;
    app.gapp.activate_action("preferences", None);
    assert_eq!(app.ui.window.dialogs().n_items(), 1);
    assert_eq!(app.prefs.borrow().as_ref().unwrap().dialog, first);
    app.ui.window.destroy();
}

/// Opened while the service starts, they are blank until it says what this computer is.
#[gtk::test]
async fn preferences_opened_early_are_filled_once_connected() {
    let app = app();
    app.gapp.activate_action("preferences", None);
    let prefs = dialog::<adw::PreferencesDialog>(&app).await;
    let rows = || {
        shown_of::<adw::EntryRow>(&prefs)
            .iter()
            .map(|r| r.text().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(rows(), ["", "", ""]);
    load(&app, Vec::new(), Vec::new(), Vec::new());
    assert_eq!(rows(), ["Desktop", "41641", ""]);
    app.ui.window.destroy();
}

#[gtk::test]
fn closing_the_window_outside_the_flatpak_closes_it() {
    let app = app();
    load(&app, vec![share("l1")], Vec::new(), Vec::new());
    // A link runs, but only the Flatpak keeps the window in the background; here the service goes on alone.
    assert!(!app.go_to_background());
    app.ui.window.close();
    assert!(!app.ui.window.is_visible());
}

#[gtk::test]
fn in_the_background_the_window_closes_once_nothing_is_left() {
    let app = app();
    load(&app, vec![share("l1")], Vec::new(), Vec::new());
    app.background.set(true);
    app.ui.window.set_visible(false);
    // Still a link: it stays.
    load(&app, vec![share("l1")], Vec::new(), Vec::new());
    assert!(app.background.get());
    load(&app, Vec::new(), Vec::new(), Vec::new());
    // The window is closed for good: GTK lets go of it.
    assert!(app.gapp.windows().is_empty());
}

/// The Background portal as the desktop runs it, played on the test's own session bus (display.sh) by a
/// connection of its own that takes the portal's name: it answers `RequestBackground` with the request's
/// path, made of the caller and its token, and keeps each request's options.
struct Portal {
    connection: gio::DBusConnection,
    requests: Rc<std::cell::RefCell<Vec<(String, glib::VariantDict)>>>,
    _object: gio::RegistrationId,
}

const BACKGROUND: &str = r#"<node>
  <interface name="org.freedesktop.portal.Background">
    <method name="RequestBackground">
      <arg type="s" name="parent_window" direction="in"/>
      <arg type="a{sv}" name="options" direction="in"/>
      <arg type="o" name="handle" direction="out"/>
    </method>
  </interface>
</node>"#;

impl Portal {
    async fn start() -> Portal {
        let address =
            gio::dbus_address_get_for_bus_sync(gio::BusType::Session, None::<&gio::Cancellable>)
                .expect("a session bus (run the tests with display.sh)");
        let connection = gio::DBusConnection::for_address_future(
            &address,
            gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
                | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
            None,
        )
        .await
        .expect("a connection of its own");
        let interface = gio::DBusNodeInfo::for_xml(BACKGROUND)
            .expect("the interface")
            .lookup_interface("org.freedesktop.portal.Background")
            .expect("Background");
        let requests: Rc<std::cell::RefCell<Vec<(String, glib::VariantDict)>>> = Rc::default();
        let seen = requests.clone();
        let object = connection
            .register_object("/org/freedesktop/portal/desktop", &interface)
            .method_call(move |_, sender, _, _, _, parameters, invocation| {
                let options: glib::VariantDict = parameters.child_value(1).get().expect("a{sv}");
                let token: String = options
                    .lookup("handle_token")
                    .ok()
                    .flatten()
                    .expect("a handle_token");
                let caller = sender
                    .unwrap_or_default()
                    .trim_start_matches(':')
                    .replace('.', "_");
                let path = format!("/org/freedesktop/portal/desktop/request/{caller}/{token}");
                seen.borrow_mut().push((path.clone(), options));
                let handle = glib::variant::ObjectPath::try_from(path).expect("an object path");
                invocation.return_value(Some(&(handle,).to_variant()));
            })
            .build()
            .expect("the portal's object");
        let taken = connection
            .call_future(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "RequestName",
                Some(&("org.freedesktop.portal.Desktop", 4u32).to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                -1,
            )
            .await
            .expect("the portal's name");
        // 1: this connection is the portal now, and nothing else answers for it.
        assert_eq!(
            taken.get::<(u32,)>(),
            Some((1,)),
            "the portal's name is free"
        );
        Portal {
            connection,
            requests,
            _object: object,
        }
    }

    /// Waits for request number `n` (from 1), and answers it as the desktop does once the owner decided:
    /// `response` 0 is success, and `background` says whether it may run without a window.
    async fn answer(&self, n: usize, response: u32, background: Option<bool>) -> glib::VariantDict {
        until("the request", || self.requests.borrow().len() >= n).await;
        let (path, options) = self.requests.borrow()[n - 1].clone();
        let results = glib::VariantDict::new(None);
        if let Some(allowed) = background {
            results.insert("background", allowed);
        }
        // (ua{sv}), as the portal sends it.
        let answer = glib::Variant::tuple_from_iter([response.to_variant(), results.end()]);
        self.connection
            .emit_signal(
                None,
                &path,
                "org.freedesktop.portal.Request",
                "Response",
                Some(&answer),
            )
            .expect("the answer");
        options
    }
}

#[gtk::test]
async fn the_window_comes_back_when_the_desktop_refuses_the_background() {
    let app = app();
    let portal = Portal::start().await;
    load(&app, vec![share("l1")], Vec::new(), Vec::new());
    app.background.set(true);
    app.ui.window.set_visible(false);

    // Allowed: it stays in the background.
    app.request_background();
    let options = portal.answer(1, 0, Some(true)).await;
    assert_eq!(
        options.lookup::<bool>("autostart").unwrap(),
        Some(false),
        "never started with the session"
    );
    let reason: Option<String> = options.lookup("reason").unwrap();
    assert!(reason.unwrap().starts_with("QuicFiles keeps your links"));
    until("the answer to be taken", || {
        app.background_request.borrow().is_none()
    })
    .await;
    assert!(app.background.get());
    assert!(!app.ui.window.is_visible());

    // Refused in the system's settings: the window comes back and says why.
    app.request_background();
    portal.answer(2, 0, Some(false)).await;
    until("the window to come back", || app.ui.window.is_visible()).await;
    assert!(!app.background.get());
    until("the reason", || {
        toasts(&app).iter().any(|t| {
            t.starts_with("The system's settings do not let QuicFiles run in the background")
        })
    })
    .await;
    app.ui.window.destroy();
}
