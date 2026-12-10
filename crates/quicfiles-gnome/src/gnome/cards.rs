//! The cards of Transfers, Contacts and Links. Each is updated in place: progress comes twice a second,
//! and a card built again each time would lose a click whose press and release fell on either side (the
//! Windows app learnt that). A card's body is drawn again only when what it shows changes.
//!
//! Buttons run window actions with the card's id as their target, so a card holds no reference to the app.

use std::{cell::RefCell, collections::HashMap};

use adw::prelude::*;
use gtk::glib;
use quicfiles_core::api::{PairingState, TransferState};

use super::widgets::{self, action_button, icon_button};
use crate::state::{self, LinkRow, PairingRow, TransferRow};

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
        TransferCard {
            list,
            header,
            icon,
            cancel,
            forget,
            body,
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
    checksum: adw::ActionRow,
    copy_checksum: gtk::Button,
    drawn: RefCell<Option<(state::LinkKind, String, String)>>,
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
        LinkCard {
            list,
            header,
            icon,
            menu,
            body,
            downloading,
            bar,
            progress,
            checksum,
            copy_checksum,
            drawn: RefCell::default(),
        }
    }

    fn update(&self, l: &LinkRow) {
        self.header.set_title(&glib::markup_escape_text(&l.name));
        self.header
            .set_subtitle(&glib::markup_escape_text(&l.detail));
        let (icon, class) = widgets::privacy_icon(l.kind.private());
        self.icon.set_icon_name(Some(icon));
        self.icon.set_css_classes(&[class]);
        self.checksum.set_subtitle(&l.sha256);
        self.copy_checksum
            .set_action_target_value(Some(&l.sha256.to_variant()));
        self.downloading.set_visible(!l.progress.is_empty());
        self.bar.set_fraction(l.fraction);
        self.progress.set_label(&l.progress);

        let drawn = (l.kind, l.shown().to_owned(), l.curl_windows.clone());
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
        body.append(&widgets::hint(icon, class, l.kind.badge()));
        body.append(&widgets::mono(l.shown()));
        let mut buttons = vec![action_button(
            l.copy_label(),
            "win.copy",
            l.shown().to_variant(),
            "suggested-action",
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
    }

    fn widget(&self) -> gtk::Widget {
        self.list.clone().upcast()
    }
}

/// A menu item's detailed action: the action and its target.
fn action(name: &str, target: &glib::Variant) -> String {
    gtk::gio::Action::print_detailed_name(name, Some(target)).to_string()
}
