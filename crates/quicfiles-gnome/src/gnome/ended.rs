//! A link that ended: why, what happened to it, and sharing the same file or folder again.

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};

use adw::prelude::*;
use gtk::glib;

use super::{
    activity::ActivityLines,
    cards::Card,
    widgets::{self, action_button},
};
use crate::state::EndedRow;

pub struct EndedCard {
    list: gtk::ListBox,
    row: adw::ExpanderRow,
    ended: adw::ActionRow,
    downloads: adw::ActionRow,
    shared: adw::ActionRow,
    activity: ActivityLines,
    again: gtk::Button,
    remove: gtk::Button,
    path: Rc<RefCell<PathBuf>>,
}

impl Card for EndedCard {
    type Row = EndedRow;

    fn id(row: &EndedRow) -> &str {
        &row.id
    }

    fn build() -> Self {
        let list = widgets::card();
        let row = adw::ExpanderRow::builder().title_lines(2).build();
        list.append(&row);
        let property = |title: &str| {
            let property = widgets::property_row(title);
            row.add_row(&property);
            property
        };
        let (ended, downloads, shared) =
            (property("Ended"), property("Downloads"), property("Shared"));
        let (inner, body) = widgets::body_row();
        row.add_row(&inner);
        body.append(&widgets::heading("Activity"));
        let activity = ActivityLines::new();
        body.append(&activity.lines);

        let none = "".to_variant();
        let again = action_button("Share Again…", "win.share-again", none.clone(), "");
        let remove = action_button("Remove from History", "win.ended-remove", none, "");
        let gone = widgets::dim("It is no longer where it was.");
        let (inner, body) = widgets::body_row();
        row.add_row(&inner);
        body.append(&gone);
        body.append(&widgets::buttons(&[again.clone(), remove.clone()]));
        // Looked for when the row opens, not at each drawing: it may be on a slow disk. Its action keeps the
        // button sensitive, so it is hidden instead.
        let path: Rc<RefCell<PathBuf>> = Rc::default();
        let look = glib::clone!(
            #[strong]
            path,
            #[weak]
            again,
            #[weak]
            gone,
            move |row: &adw::ExpanderRow| {
                if row.is_expanded() {
                    let there = path.borrow().exists();
                    if let Some(place) = again.parent() {
                        place.set_visible(there);
                    }
                    gone.set_visible(!there);
                }
            }
        );
        row.connect_expanded_notify(look);
        EndedCard {
            list,
            row,
            ended,
            downloads,
            shared,
            activity,
            again,
            remove,
            path,
        }
    }

    fn update(&self, e: &EndedRow) {
        self.row.set_title(&glib::markup_escape_text(&e.name));
        self.row.set_subtitle(&e.detail);
        self.ended.set_subtitle(&e.ended);
        self.downloads.set_subtitle(&e.downloads);
        self.shared.set_subtitle(&e.shared);
        self.activity.set(&e.activity);
        for button in [&self.again, &self.remove] {
            button.set_action_target_value(Some(&e.id.to_variant()));
        }
        if self.path.borrow().as_path() != Path::new(&e.path) {
            self.path.replace(e.path.clone());
        }
    }

    fn widget(&self) -> gtk::Widget {
        self.list.clone().upcast()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        activity::Entry,
        gnome::tests::{button, buttons, init, shows},
        history::{EndedShare, Reason},
        state::tests::share,
    };

    fn row(path: &Path) -> EndedRow {
        let mut s = share("l1");
        s.name = "Tom & Jerry.pdf".into();
        s.path = path.to_owned();
        let activity = vec![Entry::new(0, "insert-link-symbolic", "Sharing started.")];
        EndedRow::new(&EndedShare::new(&s, Reason::Locked, 0, activity))
    }

    #[gtk::test]
    fn an_ended_link_says_why_and_can_be_shared_again() {
        init();
        let dir = tempfile::tempdir().unwrap();
        let card = EndedCard::build();
        card.update(&row(dir.path()));
        let widget = card.widget();
        assert!(shows(&widget, "Tom & Jerry.pdf"));
        assert!(card.row.subtitle().starts_with("Locked · "));
        card.row.set_expanded(true);
        assert!(
            card.ended
                .subtitle()
                .unwrap()
                .ends_with(". Someone typed a wrong passphrase five times.")
        );
        assert!(shows(&widget, "1 of 3"));
        assert!(shows(&widget, "Sharing started."));
        for (label, action) in [
            ("Share Again…", "win.share-again"),
            ("Remove from History", "win.ended-remove"),
        ] {
            let button = button(&widget, label);
            assert_eq!(button.action.as_deref(), Some(action));
            assert_eq!(button.target, Some("l1".to_variant()));
        }
        assert!(!shows(&widget, "It is no longer where it was."));
    }

    #[gtk::test]
    fn what_is_gone_cannot_be_shared_again() {
        init();
        let card = EndedCard::build();
        card.update(&row(Path::new("/nonexistent/report.pdf")));
        card.row.set_expanded(true);
        let widget = card.widget();
        assert!(shows(&widget, "It is no longer where it was."));
        let labels: Vec<_> = buttons(&widget).into_iter().map(|b| b.label).collect();
        assert!(!labels.contains(&"Share Again…".to_owned()));
        assert!(labels.contains(&"Remove from History".to_owned()));
    }
}
