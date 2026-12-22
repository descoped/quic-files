//! What happened to a link, in a row that opens to list it.

use std::cell::RefCell;

use adw::prelude::*;
use gtk::glib;

use super::widgets;
use crate::{activity::Entry, format};

/// Closed it shows the latest thing that happened; opened, all of it, oldest first.
pub struct ActivityRow {
    pub row: adw::ExpanderRow,
    lines: gtk::Box,
    drawn: RefCell<Vec<Entry>>,
}

impl ActivityRow {
    pub fn new() -> ActivityRow {
        let row = adw::ExpanderRow::builder()
            .title("Activity")
            .subtitle_lines(2)
            .visible(false)
            .build();
        let (inner, lines) = widgets::body_row();
        row.add_row(&inner);
        ActivityRow {
            row,
            lines,
            drawn: RefCell::default(),
        }
    }

    /// Lists `entries`. What is listed already stays, so a row being read does not jump.
    pub fn set(&self, entries: &[Entry]) {
        let mut drawn = self.drawn.borrow_mut();
        if *drawn == entries {
            return;
        }
        if !entries.starts_with(&drawn) {
            widgets::clear(&self.lines);
            drawn.clear();
        }
        for entry in &entries[drawn.len()..] {
            self.lines.append(&line(entry));
        }
        *drawn = entries.to_vec();
        self.row.set_visible(!entries.is_empty());
        let latest = entries.last().map(|e| e.text.as_str()).unwrap_or_default();
        self.row.set_subtitle(&glib::markup_escape_text(latest));
    }
}

fn line(entry: &Entry) -> gtk::Box {
    let line = widgets::hint(&entry.icon, "dim-label", &entry.text);
    if let Some(text) = line.last_child() {
        line.remove(&text);
        let both = gtk::Box::new(gtk::Orientation::Vertical, 0);
        both.append(&text);
        both.append(&widgets::text(
            &format::date(entry.at),
            &["caption", "dim-label", "numeric"],
        ));
        line.append(&both);
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gnome::tests::{children, init, texts};

    #[gtk::test]
    fn what_happened_is_listed_and_added_to() {
        init();
        let activity = ActivityRow::new();
        activity.set(&[]);
        assert!(!activity.row.is_visible());

        let mut entries = vec![Entry::new(0, "insert-link-symbolic", "Sharing started.")];
        activity.set(&entries);
        assert!(activity.row.is_visible());
        assert_eq!(activity.row.subtitle(), "Sharing started.");
        let first = children(&activity.lines);
        assert_eq!(texts(&first[0]), ["Sharing started.", &format::date(0)]);

        entries.push(Entry::new(
            60,
            "folder-download-symbolic",
            "Download started from <b>.",
        ));
        activity.set(&entries);
        let now = children(&activity.lines);
        assert_eq!(now.len(), 2);
        assert_eq!(now[0], first[0], "the first line stays");
        assert_eq!(
            texts(&now[1]),
            ["Download started from <b>.", &format::date(60)]
        );
        assert_eq!(
            activity.row.subtitle(),
            "Download started from &lt;b&gt;.",
            "the row reads markup"
        );

        // Another list altogether is drawn anew.
        activity.set(&entries[1..]);
        assert_eq!(children(&activity.lines).len(), 1);
    }
}
