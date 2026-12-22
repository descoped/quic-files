//! The cards of Transfers, Contacts and Links. Each is updated in place: progress comes twice a second,
//! and a card built again each time would lose a click whose press and release fell on either side (the
//! Windows app learnt that). A card's body is drawn again only when what it shows changes.
//!
//! Buttons run window actions with the card's id as their target, so a card holds no reference to the app.

use std::{cell::RefCell, collections::HashMap};

use adw::prelude::*;
use gtk::glib;
use quicfiles_core::{
    api::{PairingState, TransferState},
    follow::PENDING_LINK,
};

use super::{
    activity::ActivityRow,
    qr,
    widgets::{self, action_button, icon_button},
};
use crate::state::{self, LinkKind, LinkRow, PairingRow, TransferRow};

/// A card for one row of a list, found again by its id.
pub trait Card {
    type Row;
    fn id(row: &Self::Row) -> &str;
    fn build() -> Self;
    fn update(&self, row: &Self::Row);
    fn widget(&self) -> gtk::Widget;
}

/// The cards of one list, in a box, in the rows' order.
pub struct Cards<C: Card> {
    container: gtk::Box,
    cards: RefCell<Vec<(String, C)>>,
}

impl<C: Card> Cards<C> {
    pub fn new(container: gtk::Box) -> Self {
        Cards {
            container,
            cards: RefCell::default(),
        }
    }

    /// Shows `rows`: new cards for new ids, the others updated, moved or removed.
    pub fn set(&self, rows: &[C::Row]) {
        let mut cards = self.cards.borrow_mut();
        let mut old: HashMap<String, C> = cards.drain(..).collect();
        let mut next = Vec::with_capacity(rows.len());
        for row in rows {
            let id = C::id(row).to_owned();
            let card = old.remove(&id).unwrap_or_else(C::build);
            card.update(row);
            next.push((id, card));
        }
        for card in old.values() {
            self.container.remove(&card.widget());
        }
        let mut before: Option<gtk::Widget> = None;
        for (_, card) in &next {
            let widget = card.widget();
            if widget.parent().is_none() {
                self.container.insert_child_after(&widget, before.as_ref());
            } else if widget.prev_sibling() != before {
                self.container.reorder_child_after(&widget, before.as_ref());
            }
            before = Some(widget);
        }
        self.container.set_visible(!next.is_empty());
        *cards = next;
    }
}

/// A direct transfer: a line saying what and with whom, and below it what it waits for.
pub struct TransferCard {
    list: gtk::ListBox,
    header: adw::ActionRow,
    icon: gtk::Image,
    cancel: gtk::Button,
    forget: gtk::Button,
    body: gtk::Box,
    activity: ActivityRow,
    drawn: RefCell<Option<TransferRow>>,
    progress: RefCell<Option<(gtk::ProgressBar, gtk::Label)>>,
}

impl Card for TransferCard {
    type Row = TransferRow;

    fn id(row: &TransferRow) -> &str {
        &row.id
    }

    fn build() -> Self {
        let list = widgets::card();
        let icon = gtk::Image::new();
        let header = adw::ActionRow::builder().title_lines(2).build();
        header.add_prefix(&icon);
        let none = "".to_variant();
        let cancel = icon_button(
            "process-stop-symbolic",
            "Cancel",
            "win.transfer-cancel",
            none.clone(),
        );
        let forget = icon_button("user-trash-symbolic", "Remove", "win.transfer-forget", none);
        header.add_suffix(&cancel);
        header.add_suffix(&forget);
        list.append(&header);
        let (row, body) = widgets::body_row();
        list.append(&row);
        let activity = ActivityRow::new();
        list.append(&activity.row);
        TransferCard {
            list,
            header,
            icon,
            cancel,
            forget,
            body,
            activity,
            drawn: RefCell::default(),
            progress: RefCell::default(),
        }
    }

    fn update(&self, t: &TransferRow) {
        self.header.set_title(&glib::markup_escape_text(&t.title));
        self.header.set_subtitle(&glib::markup_escape_text(&format!(
            "{} · {}",
            t.status(),
            t.detail
        )));
        self.icon.set_icon_name(Some(if t.sending {
            "document-send-symbolic"
        } else {
            "folder-download-symbolic"
        }));
        self.icon
            .set_tooltip_text(Some(if t.sending { "Sending" } else { "Receiving" }));
        let id = t.id.to_variant();
        self.cancel.set_action_target_value(Some(&id));
        self.forget.set_action_target_value(Some(&id));
        self.cancel.set_visible(!t.finished());
        self.forget.set_visible(t.finished());

        let key = t.body_key();
        if self.drawn.borrow().as_ref() != Some(&key) {
            self.draw_body(t);
            *self.drawn.borrow_mut() = Some(key);
        }
        if let Some((bar, label)) = self.progress.borrow().as_ref() {
            bar.set_fraction(t.fraction);
            label.set_label(&t.progress);
        }
        self.activity.set(&t.activity);
    }

    fn widget(&self) -> gtk::Widget {
        self.list.clone().upcast()
    }
}

impl TransferCard {
    fn draw_body(&self, t: &TransferRow) {
        let body = &self.body;
        widgets::clear(body);
        *self.progress.borrow_mut() = None;
        let id = t.id.as_str();
        let answer = |accept: bool| (id, accept).to_variant();
        match t.state {
            TransferState::Waiting if t.gives_transfer_key() => {
                body.append(&widgets::heading(
                    "Give the recipient this transfer key, privately",
                ));
                body.append(&widgets::mono(&t.transfer_key));
                body.append(&widgets::buttons(&[action_button(
                    "Copy Transfer Key",
                    "win.copy",
                    t.transfer_key.to_variant(),
                    "suggested-action",
                )]));
                body.append(&widgets::dim(
                    "They open QuicFiles, choose Receive and paste it. It works once, and only while \
                     QuicFiles runs here. Whoever has it can ask for the files, so you compare a code \
                     before anything is sent; only the contact you send to needs none.",
                ));
                if !t.reachable {
                    body.append(&widgets::hint(
                        "dialog-information-symbolic",
                        "accent",
                        state::NOT_REACHABLE,
                    ));
                }
                body.append(&widgets::waiting("Waiting for the recipient to connect…"));
            }
            TransferState::Waiting => {
                body.append(&widgets::waiting(if t.message.is_empty() {
                    "Connecting directly…"
                } else {
                    &t.message
                }));
            }
            TransferState::ConfirmCode => {
                body.append(&widgets::heading("Someone connected with the transfer key"));
                body.append(&widgets::code(&t.code));
                body.append(&widgets::dim(
                    "Ask the recipient to read you the code on their screen. Send only if it is the \
                     same: if not, someone else has the transfer key.",
                ));
                body.append(&widgets::buttons(&[
                    action_button(
                        "Codes Match, Send",
                        "win.transfer-answer",
                        answer(true),
                        "suggested-action",
                    ),
                    action_button("Not the Same", "win.transfer-answer", answer(false), ""),
                ]));
            }
            TransferState::ShowCode => {
                body.append(&widgets::heading("Read this code to the sender"));
                body.append(&widgets::code(&t.code));
                body.append(&widgets::waiting(
                    "By phone or in person. The files come once they confirm it is the code they see.",
                ));
            }
            TransferState::Offered => {
                body.append(&widgets::heading(&format!("{} is offered to you", t.title)));
                body.append(&widgets::dim(&t.files));
                body.append(&widgets::buttons(&[
                    action_button(
                        "Receive",
                        "win.transfer-answer",
                        answer(true),
                        "suggested-action",
                    ),
                    action_button("Decline", "win.transfer-answer", answer(false), ""),
                ]));
            }
            TransferState::Transferring => {
                let bar = gtk::ProgressBar::new();
                bar.set_fraction(t.fraction);
                body.append(&bar);
                let label = widgets::text(&t.progress, &["dim-label", "numeric"]);
                body.append(&label);
                *self.progress.borrow_mut() = Some((bar, label));
            }
            TransferState::Done => {
                body.append(&widgets::hint(
                    "object-select-symbolic",
                    "success",
                    if t.sending {
                        "Sent. The recipient has every file, and each one matched its checksum."
                    } else {
                        "Received. Every file arrived and matched its checksum."
                    },
                ));
                if !t.saved.is_empty() {
                    body.append(&widgets::buttons(&[action_button(
                        "Open Folder",
                        "win.open-folder",
                        t.saved.to_variant(),
                        "",
                    )]));
                }
            }
            TransferState::Failed => {
                body.append(&widgets::hint(
                    "dialog-warning-symbolic",
                    "warning",
                    if t.message.is_empty() {
                        "It did not finish."
                    } else {
                        &t.message
                    },
                ));
            }
            TransferState::Cancelled => {
                body.append(&widgets::hint(
                    "process-stop-symbolic",
                    "dim-label",
                    if t.message.is_empty() {
                        "Cancelled."
                    } else {
                        &t.message
                    },
                ));
            }
        }
        if let Some(note) = t.note() {
            body.append(&widgets::dim(note));
        }
    }
}

/// Two machines becoming contacts.
pub struct PairingCard {
    list: gtk::ListBox,
    header: adw::ActionRow,
    cancel: gtk::Button,
    body: gtk::Box,
    drawn: RefCell<Option<PairingRow>>,
}

impl Card for PairingCard {
    type Row = PairingRow;

    fn id(row: &PairingRow) -> &str {
        &row.id
    }

    fn build() -> Self {
        let list = widgets::card();
        let header = adw::ActionRow::new();
        header.add_prefix(&gtk::Image::from_icon_name("contact-new-symbolic"));
        let cancel = icon_button(
            "process-stop-symbolic",
            "Cancel",
            "win.pairing-cancel",
            "".to_variant(),
        );
        header.add_suffix(&cancel);
        list.append(&header);
        let (row, body) = widgets::body_row();
        list.append(&row);
        PairingCard {
            list,
            header,
            cancel,
            body,
            drawn: RefCell::default(),
        }
    }

    fn update(&self, p: &PairingRow) {
        self.header.set_title(&glib::markup_escape_text(&p.title()));
        self.cancel
            .set_action_target_value(Some(&p.id.to_variant()));
        if self.drawn.borrow().as_ref() == Some(p) {
            return;
        }
        *self.drawn.borrow_mut() = Some(p.clone());
        let body = &self.body;
        widgets::clear(body);
        let answer = |accept: bool| (p.id.as_str(), accept).to_variant();
        match p.state {
            PairingState::Waiting if p.inviting => {
                body.append(&widgets::dim(
                    "Give the other person this invite, privately. They choose Join in Contacts and \
                     paste it; then you compare a code once, and never again.",
                ));
                body.append(&widgets::mono(&p.invite));
                body.append(&widgets::buttons(&[action_button(
                    "Copy Invite",
                    "win.copy",
                    p.invite.to_variant(),
                    "suggested-action",
                )]));
                body.append(&widgets::waiting("Waiting for the other person to join…"));
            }
            PairingState::Waiting => body.append(&widgets::waiting("Connecting directly…")),
            PairingState::ConfirmCode => {
                body.append(&widgets::heading(&format!(
                    "{} wants to become a contact",
                    p.peer
                )));
                body.append(&widgets::code(&p.code));
                body.append(&widgets::dim(
                    "Ask the other person to read you the code on their screen. Accept only if it is \
                     the same.",
                ));
                body.append(&widgets::buttons(&[
                    action_button(
                        "Codes Match, Add",
                        "win.pairing-answer",
                        answer(true),
                        "suggested-action",
                    ),
                    action_button("Not the Same", "win.pairing-answer", answer(false), ""),
                ]));
            }
            PairingState::ShowCode => {
                body.append(&widgets::heading(&format!("Read this code to {}", p.peer)));
                body.append(&widgets::code(&p.code));
                body.append(&widgets::waiting("Waiting for them to confirm it…"));
            }
            PairingState::Done | PairingState::Failed | PairingState::Cancelled => {
                if !p.message.is_empty() {
                    body.append(&widgets::dim(&p.message));
                }
            }
        }
    }

    fn widget(&self) -> gtk::Widget {
        self.list.clone().upcast()
    }
}

/// A running link: what it is, who can read it, the link or command to give, how far a download has come,
/// and what can be changed.
pub struct LinkCard {
    list: gtk::ListBox,
    header: adw::ActionRow,
    icon: gtk::Image,
    menu: gtk::MenuButton,
    body: gtk::Box,
    downloading: gtk::ListBoxRow,
    bar: gtk::ProgressBar,
    progress: gtk::Label,
    access: adw::ActionRow,
    checksum: adw::ActionRow,
    copy_checksum: gtk::Button,
    activity: ActivityRow,
    drawn: RefCell<Option<(LinkKind, String, String, bool)>>,
}

impl Card for LinkCard {
    type Row = LinkRow;

    fn id(row: &LinkRow) -> &str {
        &row.id
    }

    fn build() -> Self {
        let list = widgets::card();
        let icon = gtk::Image::new();
        let header = adw::ActionRow::builder().subtitle_lines(3).build();
        header.add_prefix(&icon);
        let menu = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text("More")
            .valign(gtk::Align::Center)
            .build();
        menu.add_css_class("flat");
        menu.update_property(&[gtk::accessible::Property::Label("More")]);
        header.add_suffix(&menu);
        list.append(&header);
        let (row, body) = widgets::body_row();
        list.append(&row);
        // Updated in place, twice a second, apart from the body.
        let (downloading, progress_box) = widgets::body_row();
        let bar = gtk::ProgressBar::new();
        progress_box.append(&bar);
        let progress = widgets::text("", &["dim-label", "numeric"]);
        progress_box.append(&progress);
        downloading.set_visible(false);
        list.append(&downloading);
        let access = widgets::property_row("Who Can Open It");
        list.append(&access);
        let checksum = adw::ActionRow::builder()
            .title("SHA-256")
            .subtitle_selectable(true)
            .build();
        checksum.add_css_class("property");
        let copy_checksum = icon_button(
            "edit-copy-symbolic",
            "Copy Checksum",
            "win.copy",
            "".to_variant(),
        );
        checksum.add_suffix(&copy_checksum);
        list.append(&checksum);
        let activity = ActivityRow::new();
        list.append(&activity.row);
        LinkCard {
            list,
            header,
            icon,
            menu,
            body,
            downloading,
            bar,
            progress,
            access,
            checksum,
            copy_checksum,
            activity,
            drawn: RefCell::default(),
        }
    }

    fn update(&self, l: &LinkRow) {
        self.header.set_title(&glib::markup_escape_text(&l.name));
        self.header
            .set_subtitle(&glib::markup_escape_text(&l.detail));
        // Cloudflare can read what a plain link carries: that is a warning, not information.
        let (icon, class) = if l.kind == LinkKind::Plain {
            ("dialog-warning-symbolic", "warning")
        } else {
            widgets::privacy_icon(l.kind.private())
        };
        self.icon.set_icon_name(Some(icon));
        self.icon.set_css_classes(&[class]);
        self.access
            .set_subtitle(&glib::markup_escape_text(&l.access));
        self.checksum.set_subtitle(&l.sha256);
        self.copy_checksum
            .set_action_target_value(Some(&l.sha256.to_variant()));
        self.downloading.set_visible(!l.progress.is_empty());
        self.bar.set_fraction(l.fraction);
        self.progress.set_label(&l.progress);
        self.activity.set(&l.activity);

        let drawn = (
            l.kind,
            l.shown().to_owned(),
            l.curl_windows.clone(),
            l.pending,
        );
        if self.drawn.borrow().as_ref() == Some(&drawn) {
            return;
        }
        *self.drawn.borrow_mut() = Some(drawn);
        let menu = gtk::gio::Menu::new();
        let changes = gtk::gio::Menu::new();
        changes.append(
            Some("Allow One More Download"),
            Some(&action("win.link-more-downloads", &l.id.to_variant())),
        );
        changes.append(
            Some("One More Day"),
            Some(&action("win.link-more-time", &l.id.to_variant())),
        );
        changes.append(
            Some("Copy Checksum"),
            Some(&action("win.copy", &l.sha256.to_variant())),
        );
        menu.append_section(None, &changes);
        let stop = gtk::gio::Menu::new();
        stop.append(
            Some("Stop Link…"),
            Some(&action(
                "win.link-stop",
                &(l.id.as_str(), l.name.as_str()).to_variant(),
            )),
        );
        menu.append_section(None, &stop);
        self.menu.set_menu_model(Some(&menu));

        let body = &self.body;
        widgets::clear(body);
        if l.pending {
            body.append(&widgets::hint(
                "dialog-warning-symbolic",
                "warning",
                PENDING_LINK,
            ));
        }
        body.append(&widgets::hint(icon, class, l.kind.badge()));
        if !l.pending {
            body.append(&widgets::mono(l.shown()));
        }
        let mut buttons = vec![action_button(
            l.copy_label(),
            "win.copy",
            l.shown().to_variant(),
            if l.pending { "" } else { "suggested-action" },
        )];
        if !l.curl_windows.is_empty() {
            buttons.push(action_button(
                "Copy for Windows",
                "win.copy",
                l.curl_windows.to_variant(),
                "",
            ));
        }
        body.append(&widgets::buttons(&buttons));
        // A curl command is for a terminal, not for a phone's camera. And a code shows its link, so there is none
        // before the link opens.
        if l.curl.is_empty() && !l.pending {
            body.append(&qr::code(&l.link));
        }
    }

    fn widget(&self) -> gtk::Widget {
        self.list.clone().upcast()
    }
}

/// A menu item's detailed action: the action and its target.
fn action(name: &str, target: &glib::Variant) -> String {
    gtk::gio::Action::print_detailed_name(name, Some(target)).to_string()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use quicfiles_core::api::{Direction, TransferInfo};

    use super::*;
    use crate::gnome::tests::{
        button, buttons, children, init, menu_items, shown_of, shows, texts,
    };
    use crate::state::tests::{share, transfer};

    fn info(id: &str, direction: Direction, state: TransferState) -> TransferInfo {
        transfer(id, direction, state)
    }

    fn transfer_card(t: &TransferInfo) -> TransferCard {
        let card = TransferCard::build();
        card.update(&TransferRow::new(t, 0));
        card
    }

    fn labels(root: &impl IsA<gtk::Widget>) -> Vec<String> {
        buttons(root).into_iter().map(|b| b.label).collect()
    }

    // ------------------------------------------------------------------ the list of cards

    #[gtk::test]
    fn cards_follow_the_rows_keeping_each_cards_widget() {
        init();
        let container = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let cards: Cards<LinkCard> = Cards::new(container.clone());
        let row = |id: &str| LinkRow::new(&share(id));
        cards.set(&[row("a"), row("b")]);
        let first = children(&container);
        assert_eq!(first.len(), 2);
        assert!(container.is_visible());
        let (a, b) = (first[0].clone(), first[1].clone());

        // Moved, one added: the same widgets, in the rows' order.
        cards.set(&[row("b"), row("a"), row("c")]);
        let now = children(&container);
        assert_eq!(now.len(), 3);
        assert_eq!((&now[0], &now[1]), (&b, &a));

        // Gone from the rows, gone from the box; none left hides the box.
        cards.set(&[row("c")]);
        assert_eq!(children(&container).len(), 1);
        assert!(a.parent().is_none() && b.parent().is_none());
        cards.set(&[]);
        assert!(children(&container).is_empty());
        assert!(!container.is_visible());
    }

    // ------------------------------------------------------------------ a direct transfer

    #[gtk::test]
    fn a_transfer_waiting_for_the_recipient_gives_its_transfer_key() {
        init();
        let card = transfer_card(&info("t1", Direction::Send, TransferState::Waiting));
        let shown = texts(&card.widget());
        assert_eq!(card.header.title(), "holiday.zip");
        assert!(
            card.header
                .subtitle()
                .unwrap()
                .starts_with("Waiting for the recipient · To the recipient · 1 file")
        );
        assert_eq!(
            card.icon.icon_name().as_deref(),
            Some("document-send-symbolic")
        );
        assert!(shows(
            &card.widget(),
            "Give the recipient this transfer key, privately"
        ));
        assert!(shows(&card.widget(), "qf1-example"));
        assert!(shows(
            &card.widget(),
            "Waiting for the recipient to connect…"
        ));
        // Not reachable from the internet: it says only this network can connect.
        assert!(shown.iter().any(|t| t == state::NOT_REACHABLE));
        let copy = button(&card.widget(), "Copy Transfer Key");
        assert_eq!(copy.action.as_deref(), Some("win.copy"));
        assert_eq!(copy.target, Some("qf1-example".to_variant()));
        // Under way: it can be cancelled, not removed.
        let cancel = button(&card.widget(), "Cancel");
        assert_eq!(cancel.action.as_deref(), Some("win.transfer-cancel"));
        assert_eq!(cancel.target, Some("t1".to_variant()));
        assert!(!labels(&card.widget()).contains(&"Remove".to_owned()));

        let reachable = TransferInfo {
            reachable_from_internet: true,
            ..info("t2", Direction::Send, TransferState::Waiting)
        };
        assert!(!shows(
            &transfer_card(&reachable).widget(),
            state::NOT_REACHABLE
        ));
    }

    #[gtk::test]
    fn a_transfer_connecting_says_what_it_waits_for_once() {
        init();
        let card = transfer_card(&info("t1", Direction::Receive, TransferState::Waiting));
        assert_eq!(
            card.icon.icon_name().as_deref(),
            Some("folder-download-symbolic")
        );
        assert!(shows(&card.widget(), "Connecting directly…"));
        // The service's words take the waiting line, and are not repeated under it.
        let asking = TransferInfo {
            message: Some("Asking Laptop to receive it…".into()),
            ..info("t1", Direction::Receive, TransferState::Waiting)
        };
        let shown = texts(&transfer_card(&asking).widget());
        assert_eq!(
            shown
                .iter()
                .filter(|t| *t == "Asking Laptop to receive it…")
                .count(),
            1
        );
    }

    #[gtk::test]
    fn checking_the_code_answers_for_this_transfer() {
        init();
        let refused = TransferInfo {
            message: Some("The last code was not the same.".into()),
            ..info("t1", Direction::Send, TransferState::ConfirmCode)
        };
        let card = transfer_card(&refused);
        assert!(shows(
            &card.widget(),
            "Someone connected with the transfer key"
        ));
        assert!(shows(&card.widget(), "123456"));
        // What the service said shows under the question.
        assert!(shows(&card.widget(), "The last code was not the same."));
        let yes = button(&card.widget(), "Codes Match, Send");
        let no = button(&card.widget(), "Not the Same");
        assert_eq!(yes.action.as_deref(), Some("win.transfer-answer"));
        assert_eq!(yes.target, Some(("t1", true).to_variant()));
        assert_eq!(no.target, Some(("t1", false).to_variant()));
    }

    #[gtk::test]
    fn the_recipient_reads_the_code_to_the_sender() {
        init();
        let card = transfer_card(&info("t1", Direction::Receive, TransferState::ShowCode));
        assert!(shows(&card.widget(), "Read this code to the sender"));
        assert!(shows(&card.widget(), "123456"));
        assert!(buttons(&card.widget()).iter().all(|b| b.label == "Cancel"));
    }

    #[gtk::test]
    fn an_offer_names_the_files_and_where_they_go() {
        init();
        let card = transfer_card(&info("t1", Direction::Receive, TransferState::Offered));
        assert!(shows(&card.widget(), "holiday.zip is offered to you"));
        let files = texts(&card.widget())
            .into_iter()
            .find(|t| t.starts_with("holiday.zip  ("))
            .expect("the list of files");
        assert!(files.ends_with("To be saved in /home/example/Downloads"));
        assert_eq!(
            button(&card.widget(), "Receive").target,
            Some(("t1", true).to_variant())
        );
        assert_eq!(
            button(&card.widget(), "Decline").target,
            Some(("t1", false).to_variant())
        );
    }

    #[gtk::test]
    fn progress_moves_without_drawing_the_card_again() {
        init();
        let mut t = info("t1", Direction::Send, TransferState::Transferring);
        let card = transfer_card(&t);
        let bar = shown_of::<gtk::ProgressBar>(&card.widget())
            .pop()
            .expect("a progress bar");
        assert!((bar.fraction() - 1.0 / 3.1).abs() < 1e-6);

        t.done = 2_000_000;
        card.update(&TransferRow::new(&t, 500_000));
        let now = shown_of::<gtk::ProgressBar>(&card.widget());
        assert_eq!(
            now,
            std::slice::from_ref(&bar),
            "the same bar, not a new one"
        );
        assert!((bar.fraction() - 2.0 / 3.1).abs() < 1e-6);
        let progress = TransferRow::new(&t, 500_000).progress;
        assert!(progress.ends_with("/s"));
        assert!(shows(&card.widget(), &progress));
    }

    #[gtk::test]
    fn a_finished_transfer_says_how_it_ended_and_can_be_removed() {
        init();
        let sent = transfer_card(&info("t1", Direction::Send, TransferState::Done));
        assert!(shows(
            &sent.widget(),
            "Sent. The recipient has every file, and each one matched its checksum."
        ));
        assert_eq!(labels(&sent.widget()), ["Remove"]);
        assert_eq!(
            button(&sent.widget(), "Remove").target,
            Some("t1".to_variant())
        );

        let received = TransferInfo {
            saved: Some(PathBuf::from("/home/example/Downloads/holiday.zip")),
            ..info("t2", Direction::Receive, TransferState::Done)
        };
        let card = transfer_card(&received);
        assert!(shows(
            &card.widget(),
            "Received. Every file arrived and matched its checksum."
        ));
        let open = button(&card.widget(), "Open Folder");
        assert_eq!(open.action.as_deref(), Some("win.open-folder"));
        assert_eq!(
            open.target,
            Some("/home/example/Downloads/holiday.zip".to_variant())
        );

        for (state, plain) in [
            (TransferState::Failed, "It did not finish."),
            (TransferState::Cancelled, "Cancelled."),
        ] {
            assert!(shows(
                &transfer_card(&info("t3", Direction::Send, state)).widget(),
                plain
            ));
            let told = TransferInfo {
                message: Some("The recipient went away.".into()),
                ..info("t3", Direction::Send, state)
            };
            let card = transfer_card(&told);
            assert!(shows(&card.widget(), "The recipient went away."));
            assert!(!shows(&card.widget(), plain));
        }
    }

    #[gtk::test]
    fn a_name_is_shown_as_it_is_written() {
        init();
        let odd = TransferInfo {
            name: "Tom & Jerry <b>1</b>.zip".into(),
            ..info("t1", Direction::Send, TransferState::Done)
        };
        let card = transfer_card(&odd);
        assert!(shows(&card.widget(), "Tom & Jerry <b>1</b>.zip"));
    }

    // ------------------------------------------------------------------ an invite

    fn pairing(inviting: bool, state: PairingState) -> PairingRow {
        PairingRow {
            id: "p1".into(),
            inviting,
            state,
            code: "654321".into(),
            invite: "qf1p-example".into(),
            peer: "Laptop".into(),
            message: String::new(),
        }
    }

    fn pairing_card(p: &PairingRow) -> PairingCard {
        let card = PairingCard::build();
        card.update(p);
        card
    }

    #[gtk::test]
    fn an_invite_waits_to_be_joined() {
        init();
        let card = pairing_card(&pairing(true, PairingState::Waiting));
        assert_eq!(card.header.title(), "Inviting a contact");
        assert!(shows(&card.widget(), "qf1p-example"));
        assert!(shows(
            &card.widget(),
            "Waiting for the other person to join…"
        ));
        assert_eq!(
            button(&card.widget(), "Copy Invite").target,
            Some("qf1p-example".to_variant())
        );
        let cancel = button(&card.widget(), "Cancel");
        assert_eq!(cancel.action.as_deref(), Some("win.pairing-cancel"));
        assert_eq!(cancel.target, Some("p1".to_variant()));

        let joining = pairing_card(&pairing(false, PairingState::Waiting));
        assert_eq!(joining.header.title(), "Joining Laptop");
        assert!(shows(&joining.widget(), "Connecting directly…"));
    }

    #[gtk::test]
    fn becoming_contacts_compares_a_code() {
        init();
        let card = pairing_card(&pairing(true, PairingState::ConfirmCode));
        assert!(shows(&card.widget(), "Laptop wants to become a contact"));
        assert!(shows(&card.widget(), "654321"));
        let yes = button(&card.widget(), "Codes Match, Add");
        assert_eq!(yes.action.as_deref(), Some("win.pairing-answer"));
        assert_eq!(yes.target, Some(("p1", true).to_variant()));
        assert_eq!(
            button(&card.widget(), "Not the Same").target,
            Some(("p1", false).to_variant())
        );

        let reading = pairing_card(&pairing(false, PairingState::ShowCode));
        assert!(shows(&reading.widget(), "Read this code to Laptop"));
        assert!(shows(&reading.widget(), "Waiting for them to confirm it…"));
    }

    #[gtk::test]
    fn an_ended_invite_says_why_and_is_drawn_once() {
        init();
        let quiet = pairing_card(&pairing(true, PairingState::Failed));
        assert_eq!(texts(&quiet.body), Vec::<String>::new());
        let told = PairingRow {
            message: "Laptop is now a contact.".into(),
            ..pairing(true, PairingState::Done)
        };
        let card = pairing_card(&told);
        assert!(shows(&card.widget(), "Laptop is now a contact."));
        let line = card.body.first_child();
        card.update(&told);
        assert_eq!(
            card.body.first_child(),
            line,
            "the same row is not drawn again"
        );
    }

    // ------------------------------------------------------------------ a link

    fn link_card(row: &LinkRow) -> LinkCard {
        let card = LinkCard::build();
        card.update(row);
        card
    }

    #[gtk::test]
    fn a_sealed_link_card_gives_the_link_and_its_checksum() {
        init();
        let row = LinkRow::new(&share("l1"));
        let card = link_card(&row);
        assert_eq!(card.header.title(), "report.pdf");
        assert_eq!(card.header.subtitle().as_deref(), Some(row.detail.as_str()));
        assert_eq!(
            card.icon.icon_name().as_deref(),
            Some("dialog-information-symbolic")
        );
        assert!(card.icon.has_css_class("accent"));
        assert!(shows(&card.widget(), state::SEALED_LINK));
        assert!(shows(
            &card.widget(),
            "https://word-word.example.com/l1#key"
        ));
        let copy = button(&card.widget(), "Copy Link");
        assert_eq!(
            copy.target,
            Some("https://word-word.example.com/l1#key".to_variant())
        );
        assert!(!labels(&card.widget()).contains(&"Copy for Windows".to_owned()));
        assert_eq!(
            card.checksum.subtitle().as_deref(),
            Some("ab".repeat(32).as_str())
        );
        assert_eq!(
            button(&card.widget(), "Copy Checksum").target,
            Some("ab".repeat(32).to_variant())
        );
        assert!(shows(&card.widget(), "Scan on a phone"));
        // No download under way: no progress row.
        assert!(!card.downloading.is_visible());
    }

    #[gtk::test]
    fn a_link_card_says_who_can_open_it() {
        init();
        let mut s = share("l1");
        let card = link_card(&LinkRow::new(&s));
        assert!(shows(&card.widget(), "Anyone with the link"));
        s.allow = vec!["a&b@example.com".into()];
        card.update(&LinkRow::new(&s));
        assert!(shows(
            &card.widget(),
            "Only a&b@example.com, after an emailed PIN"
        ));
    }

    #[gtk::test]
    fn a_link_that_does_not_open_yet_says_so() {
        init();
        let mut s = share("l1");
        s.pending = true;
        let card = link_card(&LinkRow::new(&s));
        assert!(shows(&card.widget(), PENDING_LINK));
        // Nor is it shown, or copied as if it opened.
        assert!(!shows(&card.widget(), &s.link));
        assert!(!shows(&card.widget(), "Scan on a phone"));
        assert!(!labels(&card.widget()).contains(&"Copy Link".to_owned()));
        let anyway = button(&card.widget(), "Copy Link Anyway");
        assert_eq!(anyway.target, Some(s.link.to_variant()));
        s.pending = false;
        card.update(&LinkRow::new(&s));
        assert!(!shows(&card.widget(), PENDING_LINK));
        assert!(shows(&card.widget(), &s.link));
        assert!(shows(&card.widget(), "Scan on a phone"));
        button(&card.widget(), "Copy Link");
    }

    #[gtk::test]
    fn a_plain_link_card_warns() {
        init();
        let mut s = share("l1");
        s.sealed = false;
        let card = link_card(&LinkRow::new(&s));
        assert!(shows(&card.widget(), state::PLAIN_LINK));
        // In the card's first line, and beside what the kind of link means.
        let warnings = shown_of::<gtk::Image>(&card.widget())
            .into_iter()
            .filter(|i| i.icon_name().as_deref() == Some("dialog-warning-symbolic"))
            .filter(|i| i.has_css_class("warning"))
            .count();
        assert_eq!(warnings, 2);
    }

    #[gtk::test]
    fn a_network_link_card_gives_the_curl_commands() {
        init();
        // The card passes the commands through as they are; their quoting is the service's (network.rs).
        let mut s = share("l1");
        s.curl =
            Some("curl --pinnedpubkey sha256//x https://203.0.113.5:8443/l1 -o report.pdf".into());
        s.curl_windows = Some(
            "curl.exe --pinnedpubkey sha256//x https://203.0.113.5:8443/l1 -o report.pdf".into(),
        );
        let card = link_card(&LinkRow::new(&s));
        assert_eq!(
            card.icon.icon_name().as_deref(),
            Some("channel-secure-symbolic")
        );
        assert!(card.icon.has_css_class("success"));
        assert!(shows(&card.widget(), state::NETWORK_LINK));
        assert_eq!(
            button(&card.widget(), "Copy curl Command").target,
            Some(s.curl.unwrap().to_variant())
        );
        assert_eq!(
            button(&card.widget(), "Copy for Windows").target,
            Some(s.curl_windows.unwrap().to_variant())
        );
        assert!(!shows(&card.widget(), "Scan on a phone"));
    }

    #[gtk::test]
    fn a_link_cards_menu_changes_or_stops_this_link() {
        init();
        let card = link_card(&LinkRow::new(&share("l1")));
        let model = card.menu.menu_model().expect("a menu");
        let items = menu_items(&model);
        let sha = "ab".repeat(32);
        assert_eq!(
            items,
            [
                (
                    "Allow One More Download".to_owned(),
                    "win.link-more-downloads".to_owned(),
                    Some("l1".to_variant())
                ),
                (
                    "One More Day".to_owned(),
                    "win.link-more-time".to_owned(),
                    Some("l1".to_variant())
                ),
                (
                    "Copy Checksum".to_owned(),
                    "win.copy".to_owned(),
                    Some(sha.to_variant())
                ),
                (
                    "Stop Link…".to_owned(),
                    "win.link-stop".to_owned(),
                    Some(("l1", "report.pdf").to_variant())
                ),
            ]
        );
    }

    #[gtk::test]
    fn a_download_shows_on_the_card_without_drawing_it_again() {
        init();
        let mut row = LinkRow::new(&share("l1"));
        let card = link_card(&row);
        let line = card.body.first_child();
        row.fraction = 0.4;
        row.progress = "1.0 MB of 2.4 MB".into();
        card.update(&row);
        assert!(card.downloading.is_visible());
        assert!((card.bar.fraction() - 0.4).abs() < 1e-9);
        assert!(shows(&card.widget(), "1.0 MB of 2.4 MB"));
        assert_eq!(card.body.first_child(), line, "the body is not drawn again");
    }

    #[test]
    fn a_menu_items_action_carries_its_target() {
        assert_eq!(
            action("win.link-more-time", &"l1".to_variant()),
            "win.link-more-time::l1"
        );
        assert_eq!(
            action("win.link-stop", &("l1", "report.pdf").to_variant()),
            "win.link-stop(('l1', 'report.pdf'))"
        );
    }
}
