//! The window: a sidebar of pages beside the page chosen, which folds into one column when the window is
//! narrow. Only widgets here; what they do is in `mod.rs`.

use std::{collections::HashMap, rc::Rc};

use adw::prelude::*;
use gtk::gio;

use super::{
    cards::{Cards, LinkCard, PairingCard, TransferCard},
    chooser::Chooser,
    ended::EndedCard,
    widgets,
};
use crate::state::{self, Page, SendKind};

pub struct Ui {
    pub window: adw::ApplicationWindow,
    pub toasts: adw::ToastOverlay,
    pub split: adw::NavigationSplitView,
    pub sidebar: gtk::ListBox,
    pub sidebar_rows: Vec<(Page, gtk::ListBoxRow)>,
    pub badges: HashMap<Page, gtk::Label>,
    pub status: gtk::Label,
    pub status_icon: gtk::Image,
    pub content: adw::NavigationPage,
    pub stack: gtk::Stack,
    pub banner: adw::Banner,
    pub clear_finished: gtk::Button,
    pub send: SendPage,
    pub receive: ReceivePage,
    pub transfers: ListPage<TransferCard>,
    pub contacts: ContactsPage,
    pub links: LinksPage,
}

pub struct SendPage {
    pub page: adw::PreferencesPage,
    pub path: adw::ActionRow,
    pub path_icon: gtk::Image,
    /// What is in the folder chosen, to send all of it or a part.
    pub folder: Rc<Chooser>,
    pub kinds: Vec<(SendKind, gtk::CheckButton)>,
    pub privacy: adw::ActionRow,
    pub privacy_icon: gtk::Image,
    pub to: adw::ComboRow,
    pub recipients: gtk::StringList,
    pub expiry: adw::ComboRow,
    pub downloads: adw::SpinRow,
    /// Whether only the people named in `emails` may open the link.
    pub only_people: adw::SwitchRow,
    pub emails: adw::EntryRow,
    pub passphrase: adw::PasswordEntryRow,
    /// What is wrong with what was typed or ticked, under the button.
    pub problem: gtk::Label,
    pub button: gtk::Button,
    pub busy: gtk::Box,
}

pub struct ReceivePage {
    pub page: adw::PreferencesPage,
    pub transfer_key: adw::EntryRow,
    pub paste: gtk::Button,
    pub dir: adw::ActionRow,
    pub change_dir: gtk::Button,
    pub button: gtk::Button,
}

/// A page of cards, with a status page while there are none.
pub struct ListPage<C: super::cards::Card> {
    pub stack: gtk::Stack,
    /// Holds the cards; more can go under them.
    pub content: gtk::Box,
    pub cards: Cards<C>,
}

/// The links that run, and under them those that ended.
pub struct LinksPage {
    pub running: ListPage<LinkCard>,
    /// The heading over the ended ones, with Clear History, and their cards.
    pub history: gtk::Box,
    pub ended: Cards<EndedCard>,
}

pub struct ContactsPage {
    pub invite: adw::ActionRow,
    pub join: adw::EntryRow,
    pub paste: gtk::Button,
    pub pairings: Cards<PairingCard>,
    pub contacts: gtk::ListBox,
}

pub fn build(app: &adw::Application) -> Ui {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("QuicFiles")
        .default_width(940)
        .default_height(680)
        .width_request(360)
        .height_request(294)
        .build();

    // The sidebar.
    let sidebar = gtk::ListBox::new();
    sidebar.add_css_class("navigation-sidebar");
    let mut sidebar_rows = Vec::new();
    let mut badges = HashMap::new();
    for page in Page::ALL {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        line.append(&gtk::Image::from_icon_name(page.icon()));
        let title = gtk::Label::builder()
            .label(page.title())
            .xalign(0.0)
            .hexpand(true)
            .build();
        line.append(&title);
        if matches!(page, Page::Transfers | Page::Contacts) {
            // How many wait for the owner's answer.
            let badge = gtk::Label::builder().visible(false).build();
            badge.add_css_class("badge");
            badge.add_css_class("numeric");
            line.append(&badge);
            badges.insert(page, badge);
        }
        let row = gtk::ListBoxRow::builder().child(&line).build();
        row.update_property(&[gtk::accessible::Property::Label(page.title())]);
        sidebar.append(&row);
        sidebar_rows.push((page, row));
    }
    let menu = gio::Menu::new();
    let section = gio::Menu::new();
    section.append(Some("_Preferences"), Some("app.preferences"));
    section.append(Some("_Keyboard Shortcuts"), Some("win.show-help-overlay"));
    section.append(Some("_About QuicFiles"), Some("app.about"));
    menu.append_section(None, &section);
    let menu_button = gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .menu_model(&menu)
        .primary(true)
        .tooltip_text("Main Menu")
        .build();
    let sidebar_header = adw::HeaderBar::new();
    sidebar_header.pack_end(&menu_button);
    let status_icon = gtk::Image::from_icon_name("network-wired-acquiring-symbolic");
    status_icon.add_css_class("dim-label");
    let status = gtk::Label::builder()
        .label("Starting the sharing service…")
        .wrap(true)
        .xalign(0.0)
        .hexpand(true)
        .build();
    status.add_css_class("caption");
    status.add_css_class("dim-label");
    let status_bar = gtk::Box::builder()
        .spacing(8)
        .margin_top(8)
        .margin_bottom(8)
        .margin_start(12)
        .margin_end(12)
        .build();
    status_bar.append(&status_icon);
    status_bar.append(&status);
    let sidebar_view = adw::ToolbarView::new();
    sidebar_view.add_top_bar(&sidebar_header);
    sidebar_view.set_content(Some(
        &gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&sidebar)
            .build(),
    ));
    sidebar_view.add_bottom_bar(&status_bar);
    let sidebar_page = adw::NavigationPage::builder()
        .title("QuicFiles")
        .tag("sidebar")
        .child(&sidebar_view)
        .build();

    // The pages.
    let send = send_page();
    let receive = receive_page();
    let transfers = list_page(
        "network-transmit-receive-symbolic",
        "No Transfers",
        "Nothing yet. Files you send directly, and files sent to you, show here.",
    );
    let (contacts_widget, contacts) = contacts_page();
    let links = links_page();
    let stack = gtk::Stack::new();
    stack.set_transition_type(gtk::StackTransitionType::Crossfade);
    stack.add_named(&send.page, Some(Page::Send.id()));
    stack.add_named(&receive.page, Some(Page::Receive.id()));
    stack.add_named(&transfers.stack, Some(Page::Transfers.id()));
    stack.add_named(&contacts_widget, Some(Page::Contacts.id()));
    stack.add_named(&links.running.stack, Some(Page::Links.id()));

    let clear_finished = gtk::Button::builder()
        .icon_name("edit-clear-all-symbolic")
        .tooltip_text("Clear Finished")
        .action_name("win.clear-finished")
        .visible(false)
        .build();
    clear_finished.update_property(&[gtk::accessible::Property::Label("Clear Finished")]);
    let content_header = adw::HeaderBar::new();
    content_header.pack_end(&clear_finished);
    let banner = adw::Banner::new("Starting the sharing service…");
    banner.set_revealed(true);
    let content_view = adw::ToolbarView::new();
    content_view.add_top_bar(&content_header);
    content_view.add_top_bar(&banner);
    content_view.set_content(Some(&stack));
    let content = adw::NavigationPage::builder()
        .title(Page::Send.title())
        .tag("content")
        .child(&content_view)
        .build();

    let split = adw::NavigationSplitView::builder()
        .sidebar(&sidebar_page)
        .content(&content)
        .min_sidebar_width(200.0)
        .max_sidebar_width(260.0)
        .build();
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&split));
    window.set_content(Some(&toasts));

    // Narrow: the sidebar and the page are shown one at a time.
    let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        600.0,
        adw::LengthUnit::Sp,
    ));
    narrow.add_setter(&split, "collapsed", Some(&true.to_value()));
    window.add_breakpoint(narrow);

    Ui {
        window,
        toasts,
        split,
        sidebar,
        sidebar_rows,
        badges,
        status,
        status_icon,
        content,
        stack,
        banner,
        clear_finished,
        send,
        receive,
        transfers,
        contacts,
        links,
    }
}

fn send_page() -> SendPage {
    let page = adw::PreferencesPage::new();

    let what = adw::PreferencesGroup::builder()
        .title("File or Folder")
        .description("Choose one, or drop it on this window.")
        .build();
    let path_icon = gtk::Image::from_icon_name("document-open-symbolic");
    let path = adw::ActionRow::builder()
        .title("Nothing chosen yet")
        .subtitle_lines(2)
        .build();
    path.add_prefix(&path_icon);
    what.add(&path);
    for (label, icon, action) in [
        ("Choose File…", "document-open-symbolic", "win.choose-file"),
        (
            "Choose Folder…",
            "folder-open-symbolic",
            "win.choose-folder",
        ),
    ] {
        let row = adw::ActionRow::builder()
            .title(label)
            .activatable(true)
            .action_name(action)
            .build();
        row.add_prefix(&gtk::Image::from_icon_name(icon));
        what.add(&row);
    }
    page.add(&what);
    let folder = Chooser::new();
    page.add(&folder.group);

    let how = adw::PreferencesGroup::builder()
        .title("How It Goes")
        .build();
    let mut kinds = Vec::new();
    let mut first: Option<gtk::CheckButton> = None;
    for (kind, subtitle) in [
        (
            SendKind::Link,
            "For anyone with a browser, through Cloudflare",
        ),
        (
            SendKind::Network,
            "For a device on this network with only curl",
        ),
        (
            SendKind::Direct,
            "To QuicFiles on this network, with nobody in between",
        ),
    ] {
        let check = gtk::CheckButton::builder()
            .valign(gtk::Align::Center)
            .active(kind == SendKind::Link)
            .build();
        if let Some(first) = &first {
            check.set_group(Some(first));
        } else {
            first = Some(check.clone());
        }
        let row = adw::ActionRow::builder()
            .title(kind.title())
            .subtitle(subtitle)
            .activatable_widget(&check)
            .build();
        row.add_prefix(&check);
        let (icon, class) = widgets::privacy_icon(kind.private());
        let image = gtk::Image::from_icon_name(icon);
        image.add_css_class(class);
        row.add_suffix(&image);
        how.add(&row);
        kinds.push((kind, check));
    }
    page.add(&how);

    let options = adw::PreferencesGroup::new();
    let privacy_icon = gtk::Image::new();
    let privacy = adw::ActionRow::builder()
        .title_lines(0)
        .subtitle_lines(0)
        .build();
    privacy.add_prefix(&privacy_icon);
    options.add(&privacy);
    let recipients = gtk::StringList::new(&[state::ONE_OFF]);
    let to = adw::ComboRow::builder()
        .title("To")
        .model(&recipients)
        .use_subtitle(true)
        .build();
    options.add(&to);
    let expiry = adw::ComboRow::builder()
        .title("Ends After")
        .model(&gtk::StringList::new(
            &state::EXPIRIES.map(|(label, _)| label),
        ))
        .selected(1)
        .build();
    options.add(&expiry);
    let downloads = adw::SpinRow::builder()
        .title("Downloads")
        .adjustment(&gtk::Adjustment::new(1.0, 1.0, 1000.0, 1.0, 10.0, 0.0))
        .numeric(true)
        .build();
    options.add(&downloads);
    let only_people = adw::SwitchRow::builder()
        .title("Only People I Name")
        .subtitle(
            "Cloudflare emails them a one-time PIN before the link opens. Separate addresses with commas; \
             *@example.com allows a whole domain.",
        )
        .build();
    options.add(&only_people);
    let emails = adw::EntryRow::builder()
        .title("Email Addresses")
        .input_purpose(gtk::InputPurpose::Email)
        .visible(false)
        .build();
    options.add(&emails);
    let passphrase = adw::PasswordEntryRow::builder()
        .title("Passphrase (optional, give it another way than the link)")
        .build();
    options.add(&passphrase);
    page.add(&options);

    let finish = adw::PreferencesGroup::new();
    let (area, button, busy) = widgets::finish_button(SendKind::Direct.button());
    button.set_action_name(Some("win.send"));
    let problem = widgets::text("", &["error"]);
    problem.set_justify(gtk::Justification::Center);
    problem.set_xalign(0.5);
    problem.set_visible(false);
    area.append(&problem);
    finish.add(&area);
    page.add(&finish);

    SendPage {
        page,
        path,
        path_icon,
        folder,
        kinds,
        privacy,
        privacy_icon,
        to,
        recipients,
        expiry,
        downloads,
        only_people,
        emails,
        passphrase,
        problem,
        button,
        busy,
    }
}

fn receive_page() -> ReceivePage {
    let page = adw::PreferencesPage::new();
    let group = adw::PreferencesGroup::builder()
        .title("Receive with a Transfer Key")
        .description(
            "Paste the transfer key the sender gave you. A contact's files come by themselves: you are \
             asked in Transfers.",
        )
        .build();
    let privacy = adw::ActionRow::builder()
        .title(state::DIRECT)
        .title_lines(0)
        .build();
    let (icon, class) = widgets::privacy_icon(true);
    let image = gtk::Image::from_icon_name(icon);
    image.add_css_class(class);
    privacy.add_prefix(&image);
    group.add(&privacy);
    let transfer_key = adw::EntryRow::builder()
        .title("Transfer Key (qf1-…)")
        .build();
    let paste = paste_button();
    transfer_key.add_suffix(&paste);
    group.add(&transfer_key);
    let dir = adw::ActionRow::builder().title("Save In").build();
    dir.add_prefix(&gtk::Image::from_icon_name("folder-symbolic"));
    let change_dir = gtk::Button::builder()
        .label("Change…")
        .valign(gtk::Align::Center)
        .build();
    dir.add_suffix(&change_dir);
    group.add(&dir);
    page.add(&group);

    let finish = adw::PreferencesGroup::new();
    let (area, button, _) = widgets::finish_button("Connect");
    button.set_sensitive(false);
    finish.add(&area);
    page.add(&finish);
    ReceivePage {
        page,
        transfer_key,
        paste,
        dir,
        change_dir,
        button,
    }
}

fn links_page() -> LinksPage {
    let running: ListPage<LinkCard> = list_page(
        "insert-link-symbolic",
        "No Links Running",
        "Make one in Send, as a download link or with curl.",
    );
    let heading = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let title = widgets::heading("Ended");
    title.set_hexpand(true);
    heading.append(&title);
    let clear = gtk::Button::builder()
        .label("Clear History")
        .action_name("win.clear-history")
        .build();
    clear.add_css_class("flat");
    heading.append(&clear);
    let cards = gtk::Box::new(gtk::Orientation::Vertical, 12);
    let history = gtk::Box::new(gtk::Orientation::Vertical, 12);
    history.append(&heading);
    history.append(&cards);
    running.content.append(&history);
    LinksPage {
        running,
        history,
        ended: Cards::new(cards),
    }
}

fn list_page<C: super::cards::Card>(icon: &str, title: &str, description: &str) -> ListPage<C> {
    let empty = adw::StatusPage::builder()
        .icon_name(icon)
        .title(title)
        .description(description)
        .build();
    let (scrolled, content) = widgets::scrolled_page();
    let stack = gtk::Stack::new();
    stack.add_named(&empty, Some("empty"));
    stack.add_named(&scrolled, Some("list"));
    stack.set_visible_child_name("empty");
    let cards = gtk::Box::new(gtk::Orientation::Vertical, 24);
    content.append(&cards);
    ListPage {
        stack,
        content,
        cards: Cards::new(cards),
    }
}

fn contacts_page() -> (gtk::ScrolledWindow, ContactsPage) {
    let (scrolled, content) = widgets::scrolled_page();
    let pair = adw::PreferencesGroup::builder()
        .title("Pair with Someone")
        .description(
            "Pair once with another QuicFiles, comparing a code; after that, files go between you \
             directly, without transfer keys or codes, and only contacts can offer you files.",
        )
        .build();
    let invite = adw::ActionRow::builder()
        .title("Make an Invite")
        .subtitle("For the other person to join with")
        .activatable(true)
        .build();
    invite.add_prefix(&gtk::Image::from_icon_name("contact-new-symbolic"));
    pair.add(&invite);
    // Its apply button (a tick, once something is typed) joins, as Enter does.
    let join = adw::EntryRow::builder()
        .title("Join with an Invite (qf1p-…)")
        .show_apply_button(true)
        .build();
    let paste = paste_button();
    join.add_suffix(&paste);
    pair.add(&join);
    content.append(&pair);

    let pairings_box = gtk::Box::new(gtk::Orientation::Vertical, 24);
    content.append(&pairings_box);

    let group = adw::PreferencesGroup::builder()
        .title("Your Contacts")
        .build();
    let contacts = widgets::card();
    group.add(&contacts);
    content.append(&group);

    (
        scrolled,
        ContactsPage {
            invite,
            join,
            paste,
            pairings: Cards::new(pairings_box),
            contacts,
        },
    )
}

/// Paste, for an entry row: it reads the clipboard only when pressed.
fn paste_button() -> gtk::Button {
    let paste = gtk::Button::builder()
        .icon_name("edit-paste-symbolic")
        .tooltip_text("Paste")
        .valign(gtk::Align::Center)
        .build();
    paste.add_css_class("flat");
    paste.update_property(&[gtk::accessible::Property::Label("Paste")]);
    paste
}

/// The keyboard shortcuts window (Ctrl+?), from the window's own actions.
pub fn shortcuts() -> Option<gtk::ShortcutsWindow> {
    const UI: &str = r#"<interface>
  <object class="GtkShortcutsWindow" id="help_overlay">
    <property name="modal">True</property>
    <child>
      <object class="GtkShortcutsSection">
        <property name="section-name">shortcuts</property>
        <child>
          <object class="GtkShortcutsGroup">
            <property name="title">General</property>
            <child><object class="GtkShortcutsShortcut">
              <property name="title">Preferences</property>
              <property name="action-name">app.preferences</property>
            </object></child>
            <child><object class="GtkShortcutsShortcut">
              <property name="title">Keyboard Shortcuts</property>
              <property name="action-name">win.show-help-overlay</property>
            </object></child>
            <child><object class="GtkShortcutsShortcut">
              <property name="title">Close Window</property>
              <property name="action-name">window.close</property>
            </object></child>
            <child><object class="GtkShortcutsShortcut">
              <property name="title">Quit</property>
              <property name="action-name">app.quit</property>
            </object></child>
          </object>
        </child>
        <child>
          <object class="GtkShortcutsGroup">
            <property name="title">Sending</property>
            <child><object class="GtkShortcutsShortcut">
              <property name="title">Choose a File to Send</property>
              <property name="action-name">win.choose-file</property>
            </object></child>
            <child><object class="GtkShortcutsShortcut">
              <property name="title">Receive with a Transfer Key</property>
              <property name="accelerator">&lt;Alt&gt;2</property>
            </object></child>
          </object>
        </child>
        <child>
          <object class="GtkShortcutsGroup">
            <property name="title">Pages</property>
            <child><object class="GtkShortcutsShortcut">
              <property name="title">Send, Receive, Transfers, Contacts, Links</property>
              <property name="accelerator">&lt;Alt&gt;1...&lt;Alt&gt;5</property>
            </object></child>
          </object>
        </child>
      </object>
    </child>
  </object>
</interface>"#;
    gtk::Builder::from_string(UI).object("help_overlay")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gnome::tests::{app, init, shows, texts};

    #[gtk::test]
    fn the_sidebar_lists_every_page_and_counts_questions_on_two() {
        let app = app();
        let ui = &app.ui;
        let pages: Vec<Page> = ui.sidebar_rows.iter().map(|(page, _)| *page).collect();
        assert_eq!(pages, Page::ALL);
        for (page, row) in &ui.sidebar_rows {
            assert_eq!(
                texts(row),
                [page.title()],
                "a row shows only its title until asked"
            );
        }
        let mut counted: Vec<Page> = ui.badges.keys().copied().collect();
        counted.sort_by_key(|p| p.id());
        assert_eq!(counted, [Page::Contacts, Page::Transfers]);
        for page in Page::ALL {
            assert!(
                ui.stack.child_by_name(page.id()).is_some(),
                "{page:?} has a page"
            );
        }
        assert!(ui.banner.is_revealed());
        assert!(shows(&ui.window, "Starting the sharing service…"));
        app.ui.window.destroy();
    }

    #[gtk::test]
    fn send_starts_as_a_link_for_a_day_and_one_download() {
        let app = app();
        let send = &app.ui.send;
        let kinds: Vec<(SendKind, bool)> = send
            .kinds
            .iter()
            .map(|(k, c)| (*k, c.is_active()))
            .collect();
        assert_eq!(
            kinds,
            [
                (SendKind::Link, true),
                (SendKind::Network, false),
                (SendKind::Direct, false)
            ]
        );
        assert_eq!(send.expiry.selected(), 1);
        assert_eq!(send.downloads.value(), 1.0);
        assert_eq!(send.recipients.n_items(), 1);
        assert_eq!(send.recipients.string(0).as_deref(), Some(state::ONE_OFF));
        // Nothing chosen: nothing to send yet.
        assert!(!send.path.is_visible());
        assert!(!send.button.is_sensitive());
        assert!(!app.ui.receive.button.is_sensitive());
        app.ui.window.destroy();
    }

    #[gtk::test]
    fn lists_without_cards_say_so() {
        let app = app();
        for (stack, title) in [
            (&app.ui.transfers.stack, "No Transfers"),
            (&app.ui.links.running.stack, "No Links Running"),
        ] {
            assert_eq!(stack.visible_child_name().as_deref(), Some("empty"));
            assert!(shows(&stack.visible_child().unwrap(), title));
        }
        app.ui.window.destroy();
    }

    #[gtk::test]
    fn the_shortcuts_window_is_built_from_its_description() {
        init();
        let help = shortcuts().expect("the shortcuts window");
        assert!(help.is_modal());
    }
}
