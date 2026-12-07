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
    // A link is end-to-end encrypted too: what Cloudflare sees is information, not a warning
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
