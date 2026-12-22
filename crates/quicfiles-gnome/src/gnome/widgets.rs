//! Small pieces the pages and cards are made of. Colours come from libadwaita's style classes only, so the
//! system's light or dark style and accent colour apply.

use adw::prelude::*;
use gtk::glib;

/// A label that wraps, aligned to the start.
pub fn text(text: &str, classes: &[&str]) -> gtk::Label {
    let label = gtk::Label::builder()
        .label(text)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .xalign(0.0)
        .halign(gtk::Align::Fill)
        .build();
    for class in classes {
        label.add_css_class(class);
    }
    label
}

pub fn heading(label: &str) -> gtk::Label {
    text(label, &["heading"])
}

pub fn dim(label: &str) -> gtk::Label {
    text(label, &["dim-label"])
}

/// A transfer key, an invite, a link or a command: monospace, selectable, broken anywhere.
pub fn mono(label: &str) -> gtk::Label {
    let label = text(label, &["monospace"]);
    label.set_wrap_mode(gtk::pango::WrapMode::Char);
    label.set_selectable(true);
    label
}

/// The six-digit code the two compare, large.
pub fn code(label: &str) -> gtk::Label {
    let label = text(label, &["title-1", "numeric"]);
    label.set_selectable(true);
    label
}

/// A spinner and a line: something is under way.
pub fn waiting(label: &str) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let spinner = gtk::Spinner::new();
    spinner.set_spinning(true);
    spinner.set_valign(gtk::Align::Start);
    spinner.set_margin_top(2);
    row.append(&spinner);
    let label = dim(label);
    label.set_hexpand(true);
    row.append(&label);
    row
}

/// An icon in a state colour (`success`, `accent`, `warning`, `error`, `dim-label`) and a line beside it.
pub fn hint(icon: &str, class: &str, label: &str) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let image = gtk::Image::from_icon_name(icon);
    image.add_css_class(class);
    image.set_valign(gtk::Align::Start);
    image.set_margin_top(2);
    row.append(&image);
    let label = text(label, &[]);
    label.set_hexpand(true);
    row.append(&label);
    row
}

/// The icon and its colour for a way of sharing: green when nothing passes through a server.
pub fn privacy_icon(private: bool) -> (&'static str, &'static str) {
    // A sealed link is end-to-end encrypted too: what Cloudflare sees is information, not a warning
    if private {
        ("channel-secure-symbolic", "success")
    } else {
        ("dialog-information-symbolic", "accent")
    }
}

/// A button that runs a window action with `target`.
pub fn action_button(label: &str, action: &str, target: glib::Variant, class: &str) -> gtk::Button {
    let button = gtk::Button::builder()
        .label(label)
        .action_name(action)
        .action_target(&target)
        .valign(gtk::Align::Center)
        .build();
    if !class.is_empty() {
        button.add_css_class(class);
    }
    button
}

/// A flat icon button for a row's end, with what it does as its tooltip and accessible name.
pub fn icon_button(icon: &str, tooltip: &str, action: &str, target: glib::Variant) -> gtk::Button {
    let button = gtk::Button::builder()
        .icon_name(icon)
        .tooltip_text(tooltip)
        .action_name(action)
        .action_target(&target)
        .valign(gtk::Align::Center)
        .build();
    button.add_css_class("flat");
    button.update_property(&[gtk::accessible::Property::Label(tooltip)]);
    button
}

/// Buttons side by side, at the start; they go under each other when the window is narrow.
pub fn buttons(children: &[gtk::Button]) -> gtk::FlowBox {
    let flow = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .column_spacing(8)
        .row_spacing(8)
        .homogeneous(false)
        .max_children_per_line(4)
        .halign(gtk::Align::Start)
        .build();
    for child in children {
        flow.append(child);
    }
    // The flow box's children take no focus of their own: the buttons in them do.
    let mut child = flow.first_child();
    while let Some(c) = child {
        c.set_focusable(false);
        child = c.next_sibling();
    }
    flow
}

/// A card: a boxed list of rows.
pub fn card() -> gtk::ListBox {
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    list.add_css_class("boxed-list");
    list
}

/// A row with a name and, larger below it, what it is (libadwaita's `property` style).
pub fn property_row(title: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle_lines(0)
        .subtitle_selectable(true)
        .build();
    row.add_css_class("property");
    row
}

/// A row in a card that holds anything, laid out top to bottom.
pub fn body_row() -> (gtk::ListBoxRow, gtk::Box) {
    let body = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build();
    let row = gtk::ListBoxRow::builder()
        .activatable(false)
        .selectable(false)
        .child(&body)
        .build();
    (row, body)
}

/// Removes everything from a box.
pub fn clear(container: &gtk::Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

/// A scrolling page of groups, as wide as is comfortable to read.
pub fn scrolled_page() -> (gtk::ScrolledWindow, gtk::Box) {
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(24)
        .margin_top(24)
        .margin_bottom(24)
        .margin_start(12)
        .margin_end(12)
        .build();
    let clamp = adw::Clamp::builder()
        .maximum_size(720)
        .tightening_threshold(560)
        .child(&content)
        .build();
    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&clamp)
        .build();
    (scrolled, content)
}

/// The suggested, pill-shaped button that finishes a page, centred under it, with a line beside it for
/// while it works.
pub fn finish_button(label: &str) -> (gtk::Box, gtk::Button, gtk::Box) {
    let button = gtk::Button::builder()
        .label(label)
        .halign(gtk::Align::Center)
        .build();
    button.add_css_class("pill");
    button.add_css_class("suggested-action");
    let busy = waiting("");
    busy.set_halign(gtk::Align::Center);
    busy.set_visible(false);
    let area = gtk::Box::new(gtk::Orientation::Vertical, 12);
    area.append(&button);
    area.append(&busy);
    (area, button, busy)
}

/// Sets the line of a [`waiting`] box.
pub fn set_waiting_text(busy: &gtk::Box, label: &str) {
    if let Some(l) = busy
        .last_child()
        .and_then(|w| w.downcast::<gtk::Label>().ok())
    {
        l.set_label(label);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gnome::tests::{self as t, children, init, texts};

    #[gtk::test]
    fn labels_wrap_and_carry_their_style() {
        init();
        let plain = text("A line", &["one", "two"]);
        assert!(plain.wraps());
        assert_eq!(plain.wrap_mode(), gtk::pango::WrapMode::WordChar);
        assert!(plain.has_css_class("one") && plain.has_css_class("two"));
        assert!(heading("H").has_css_class("heading"));
        assert!(dim("D").has_css_class("dim-label"));

        // A transfer key or a link breaks anywhere and can be selected, to copy part of it.
        let key = mono("qf1-example");
        assert!(key.has_css_class("monospace") && key.is_selectable());
        assert_eq!(key.wrap_mode(), gtk::pango::WrapMode::Char);
        let six = code("123 456");
        assert!(
            six.has_css_class("title-1") && six.has_css_class("numeric") && six.is_selectable()
        );
    }

    #[gtk::test]
    fn waiting_spins_and_its_line_can_change() {
        init();
        let busy = waiting("Connecting…");
        let spinner = busy
            .first_child()
            .and_downcast::<gtk::Spinner>()
            .expect("a spinner first");
        assert!(spinner.is_spinning());
        assert_eq!(texts(&busy), ["Connecting…"]);
        set_waiting_text(&busy, "Listing every file…");
        assert_eq!(texts(&busy), ["Listing every file…"]);
        // A box without a line is left as it is.
        let empty = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        set_waiting_text(&empty, "nothing to set");
        assert!(empty.first_child().is_none());
    }

    #[gtk::test]
    fn a_hint_is_an_icon_in_its_colour_beside_a_line() {
        init();
        let row = hint("dialog-warning-symbolic", "warning", "It did not finish.");
        let image = row
            .first_child()
            .and_downcast::<gtk::Image>()
            .expect("an icon first");
        assert_eq!(
            image.icon_name().as_deref(),
            Some("dialog-warning-symbolic")
        );
        assert!(image.has_css_class("warning"));
        assert_eq!(texts(&row), ["It did not finish."]);
    }

    #[test]
    fn nothing_through_a_server_is_green() {
        assert_eq!(privacy_icon(true), ("channel-secure-symbolic", "success"));
        assert_eq!(
            privacy_icon(false),
            ("dialog-information-symbolic", "accent")
        );
    }

    #[gtk::test]
    fn buttons_run_their_window_action_with_its_target() {
        init();
        let copy = action_button("Copy", "win.copy", "text".to_variant(), "suggested-action");
        assert_eq!(copy.label().as_deref(), Some("Copy"));
        assert_eq!(copy.action_name().as_deref(), Some("win.copy"));
        assert_eq!(copy.action_target_value(), Some("text".to_variant()));
        assert!(copy.has_css_class("suggested-action"));
        let plain = action_button(
            "Decline",
            "win.transfer-answer",
            ("t1", false).to_variant(),
            "",
        );
        assert!(!plain.has_css_class("suggested-action"));

        let remove = icon_button(
            "user-trash-symbolic",
            "Remove",
            "win.transfer-forget",
            "t1".to_variant(),
        );
        assert_eq!(remove.icon_name().as_deref(), Some("user-trash-symbolic"));
        assert_eq!(remove.tooltip_text().as_deref(), Some("Remove"));
        assert!(remove.has_css_class("flat"));
        assert_eq!(remove.action_target_value(), Some("t1".to_variant()));
    }

    #[gtk::test]
    fn in_a_row_of_buttons_only_the_buttons_take_focus() {
        init();
        let flow = buttons(&[
            action_button("One", "win.copy", "1".to_variant(), ""),
            action_button("Two", "win.copy", "2".to_variant(), ""),
        ]);
        let wrappers = children(&flow);
        assert_eq!(wrappers.len(), 2);
        assert!(wrappers.iter().all(|w| !w.is_focusable()));
        let shown = t::buttons(&flow);
        assert_eq!(
            shown.iter().map(|b| b.label.as_str()).collect::<Vec<_>>(),
            ["One", "Two"]
        );
        assert!(
            shown
                .iter()
                .all(|b| b.action.as_deref() == Some("win.copy"))
        );
    }

    #[gtk::test]
    fn a_card_is_a_boxed_list_of_rows_that_are_not_chosen() {
        init();
        let list = card();
        assert!(list.has_css_class("boxed-list"));
        assert_eq!(list.selection_mode(), gtk::SelectionMode::None);
        let (row, body) = body_row();
        assert!(!row.is_activatable() && !row.is_selectable());
        assert_eq!(row.child(), Some(body.clone().upcast()));
        assert_eq!(body.orientation(), gtk::Orientation::Vertical);
    }

    #[gtk::test]
    fn clear_empties_a_box() {
        init();
        let container = gtk::Box::new(gtk::Orientation::Vertical, 0);
        container.append(&dim("a"));
        container.append(&dim("b"));
        clear(&container);
        assert!(container.first_child().is_none());
    }

    #[gtk::test]
    fn a_page_scrolls_down_only_and_keeps_a_width_to_read() {
        init();
        let (scrolled, content) = scrolled_page();
        assert_eq!(scrolled.hscrollbar_policy(), gtk::PolicyType::Never);
        let clamp = scrolled
            .child()
            .and_then(|viewport| viewport.first_child())
            .and_downcast::<adw::Clamp>()
            .expect("a clamp in the viewport");
        assert_eq!(clamp.maximum_size(), 720);
        assert_eq!(clamp.child(), Some(content.upcast()));
    }

    #[gtk::test]
    fn the_finish_button_is_suggested_and_its_busy_line_hidden() {
        init();
        let (area, button, busy) = finish_button("Connect");
        assert_eq!(button.label().as_deref(), Some("Connect"));
        assert!(button.has_css_class("pill") && button.has_css_class("suggested-action"));
        assert!(!busy.is_visible());
        assert_eq!(
            children(&area),
            [button.upcast::<gtk::Widget>(), busy.upcast()]
        );
        assert_eq!(t::buttons(&area).len(), 1);
    }
}
