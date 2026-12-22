//! What is in the folder being sent, with a tick box for each file and folder: send all of it, or a part.
//! The folder is read off the main thread, as it may be large or on a slow disk.

use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use adw::prelude::*;
use gtk::{gio, glib};

use super::widgets;
use crate::{
    folder::{Folder, Ticked},
    format,
};

/// The group on the Send page, shown while a folder is chosen.
pub struct Chooser {
    pub group: adw::PreferencesGroup,
    all: gtk::Button,
    none: gtk::Button,
    /// "reading", "failed", "empty" or "list".
    stack: gtk::Stack,
    error: gtk::Label,
    pub list: gtk::ListView,
    folder: Rc<RefCell<Option<Folder>>>,
    /// Set to stop the reading under way.
    reading: RefCell<Option<Arc<AtomicBool>>>,
    /// The rows the list has made; each shows one node at a time.
    rows: RefCell<Vec<Rc<Row>>>,
    /// Called when what is chosen, or whether it is known yet, changed.
    changed: RefCell<Option<Box<dyn Fn()>>>,
}

/// A line in the list: a tick box, an icon, a name and a size.
struct Row {
    check: gtk::CheckButton,
    icon: gtk::Image,
    name: gtk::Label,
    size: gtk::Label,
    node: Cell<Option<usize>>,
}

impl Row {
    fn new() -> Row {
        let name = gtk::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::Middle)
            .single_line_mode(true)
            .build();
        let size = gtk::Label::new(None);
        for class in ["caption", "dim-label", "numeric"] {
            size.add_css_class(class);
        }
        Row {
            check: gtk::CheckButton::new(),
            icon: gtk::Image::new(),
            name,
            size,
            node: Cell::new(None),
        }
    }

    fn draw(&self, folder: &Folder) {
        let Some(i) = self.node.get() else { return };
        let node = folder.node(i);
        let ticked = folder.ticked(i);
        self.check.set_inconsistent(ticked == Ticked::Some);
        self.check.set_active(ticked == Ticked::All);
        self.check
            .update_property(&[gtk::accessible::Property::Label(node.name())]);
        self.icon.set_icon_name(Some(if node.is_folder {
            "folder-symbolic"
        } else {
            "text-x-generic-symbolic"
        }));
        self.name.set_label(node.name());
        self.size.set_label(&format::bytes(node.size));
        for part in [
            self.name.upcast_ref::<gtk::Widget>(),
            self.icon.upcast_ref(),
        ] {
            if ticked == Ticked::None {
                part.add_css_class("dim-label");
            } else {
                part.remove_css_class("dim-label");
            }
        }
    }
}

impl Chooser {
    pub fn new() -> Rc<Chooser> {
        let button = |label: &str| {
            let button = gtk::Button::builder()
                .label(label)
                .valign(gtk::Align::Center)
                .build();
            button.add_css_class("flat");
            button
        };
        let (all, none) = (button("All"), button("None"));
        let suffix = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        suffix.append(&all);
        suffix.append(&none);
        let group = adw::PreferencesGroup::builder()
            .header_suffix(&suffix)
            .visible(false)
            .build();

        let list = gtk::ListView::builder().single_click_activate(true).build();
        list.update_property(&[gtk::accessible::Property::Label("Files in the folder")]);
        list.add_css_class("rich-list");
        list.add_css_class("folder-files");
        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .max_content_height(320)
            .propagate_natural_height(true)
            .overflow(gtk::Overflow::Hidden)
            .child(&list)
            .build();
        scrolled.add_css_class("card");
        let reading = widgets::waiting("Reading the folder…");
        reading.set_halign(gtk::Align::Center);
        let error = widgets::text("", &["error"]);
        let stack = gtk::Stack::builder().vhomogeneous(false).build();
        stack.add_named(&reading, Some("reading"));
        stack.add_named(&error, Some("failed"));
        stack.add_named(&widgets::dim("The folder is empty."), Some("empty"));
        stack.add_named(&scrolled, Some("list"));
        group.add(&stack);

        let chooser = Rc::new(Chooser {
            group,
            all,
            none,
            stack,
            error,
            list,
            folder: Rc::default(),
            reading: RefCell::default(),
            rows: RefCell::default(),
            changed: RefCell::default(),
        });
        chooser.connect();
        chooser
    }

    fn connect(self: &Rc<Self>) {
        for (button, choose) in [
            (&self.all, Folder::choose_all as fn(&mut Folder)),
            (&self.none, Folder::choose_none),
        ] {
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(chooser) = weak.upgrade() {
                    chooser.choose(choose);
                }
            });
        }
        // A click anywhere on a line ticks it, and so does Enter.
        let weak = Rc::downgrade(self);
        self.list.connect_activate(move |list, position| {
            let item = list.model().and_then(|m| m.item(position));
            if let (Some(chooser), Some(node)) = (weak.upgrade(), item.as_ref().and_then(node_of)) {
                chooser.choose(|f| f.toggle(node));
            }
        });

        let factory = gtk::SignalListItemFactory::new();
        let weak = Rc::downgrade(self);
        factory.connect_setup(move |_, item| {
            if let (Some(chooser), Some(item)) = (weak.upgrade(), item.downcast_ref()) {
                chooser.make_row(item);
            }
        });
        let weak = Rc::downgrade(self);
        factory.connect_bind(move |_, item| {
            if let (Some(chooser), Some(item)) = (weak.upgrade(), item.downcast_ref()) {
                chooser.fill_row(item);
            }
        });
        let weak = Rc::downgrade(self);
        factory.connect_unbind(move |_, item| {
            if let (Some(chooser), Some(item)) = (weak.upgrade(), item.downcast_ref())
                && let Some((expander, row)) = chooser.row_of(item)
            {
                expander.set_list_row(None);
                row.node.set(None);
            }
        });
        let weak = Rc::downgrade(self);
        factory.connect_teardown(move |_, item| {
            if let (Some(chooser), Some(item)) = (weak.upgrade(), item.downcast_ref())
                && let Some((_, gone)) = chooser.row_of(item)
            {
                chooser.rows.borrow_mut().retain(|r| !Rc::ptr_eq(r, &gone));
            }
        });
        self.list.set_factory(Some(&factory));
    }

    fn make_row(self: &Rc<Self>, item: &gtk::ListItem) {
        let row = Rc::new(Row::new());
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        line.append(&row.check);
        line.append(&row.icon);
        line.append(&row.name);
        line.append(&row.size);
        item.set_child(Some(&gtk::TreeExpander::builder().child(&line).build()));
        let weak = Rc::downgrade(self);
        let of = Rc::downgrade(&row);
        row.check.connect_toggled(move |check| {
            let (Some(chooser), Some(node)) =
                (weak.upgrade(), of.upgrade().and_then(|r| r.node.get()))
            else {
                return;
            };
            // Drawing a row sets its tick box too: only a tick that differs from what is chosen is the owner's.
            let shown = chooser.folder.try_borrow().is_ok_and(|f| {
                f.as_ref()
                    .is_none_or(|f| (f.ticked(node) == Ticked::All) == check.is_active())
            });
            if !shown {
                chooser.choose(|f| f.toggle(node));
            }
        });
        self.rows.borrow_mut().push(row);
    }

    fn fill_row(&self, item: &gtk::ListItem) {
        let Some((expander, row)) = self.row_of(item) else {
            return;
        };
        let line = item.item().and_downcast::<gtk::TreeListRow>();
        row.node.set(line.as_ref().and_then(node_of));
        expander.set_list_row(line.as_ref());
        if let Some(folder) = self.folder.borrow().as_ref() {
            row.draw(folder);
        }
    }

    /// The expander and the row the list made for `item`.
    fn row_of(&self, item: &gtk::ListItem) -> Option<(gtk::TreeExpander, Rc<Row>)> {
        let expander = item.child().and_downcast::<gtk::TreeExpander>()?;
        let check = expander.child()?.first_child()?;
        let row = self
            .rows
            .borrow()
            .iter()
            .find(|r| r.check == check)
            .cloned()?;
        Some((expander, row))
    }

    pub fn connect_changed(&self, f: impl Fn() + 'static) {
        *self.changed.borrow_mut() = Some(Box::new(f));
    }

    /// Reads the folder at `path` and shows what is in it, all of it chosen; without one, shows nothing.
    pub fn show(self: &Rc<Self>, path: Option<&Path>) {
        if let Some(earlier) = self.reading.take() {
            earlier.store(true, Ordering::Relaxed);
        }
        self.list.set_model(None::<&gtk::NoSelection>);
        self.folder.replace(None);
        self.error.set_label("");
        self.group.set_visible(path.is_some());
        self.stack.set_visible_child_name("reading");
        self.draw();
        let Some(path) = path.map(Path::to_owned) else {
            return;
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        *self.reading.borrow_mut() = Some(cancelled.clone());
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let stop = cancelled.clone();
            // The names in the order Files has them.
            let read = gio::spawn_blocking(move || {
                Folder::read(&path, |name| glib::FilenameCollationKey::from(name), &stop)
            })
            .await
            .unwrap_or_else(|_| Err("Reading the folder failed.".into()));
            let Some(chooser) = weak.upgrade() else {
                return;
            };
            // Another folder was chosen meanwhile, or none.
            if cancelled.load(Ordering::Relaxed) {
                return;
            }
            chooser.reading.take();
            match read {
                Ok(Some(folder)) => chooser.fill(folder),
                Ok(None) => {}
                Err(e) => {
                    chooser.error.set_label(&e);
                    chooser.stack.set_visible_child_name("failed");
                }
            }
            chooser.draw();
        });
    }

    fn fill(&self, folder: Folder) {
        let empty = folder.is_empty();
        let top = nodes(&folder, Folder::ROOT);
        self.folder.replace(Some(folder));
        self.stack
            .set_visible_child_name(if empty { "empty" } else { "list" });
        let shared = self.folder.clone();
        let tree = gtk::TreeListModel::new(top, false, false, move |item| {
            let node = *item
                .downcast_ref::<glib::BoxedAnyObject>()?
                .borrow::<usize>();
            let folder = shared.borrow();
            let inside = nodes(folder.as_ref()?, node);
            (inside.n_items() > 0).then(|| inside.upcast())
        });
        self.list
            .set_model(Some(&gtk::NoSelection::new(Some(tree))));
    }

    fn choose(&self, change: impl FnOnce(&mut Folder)) {
        if let Some(folder) = self.folder.borrow_mut().as_mut() {
            change(folder);
        }
        self.draw();
    }

    /// Draws what is chosen again: the count, the buttons and each line on screen.
    fn draw(&self) {
        {
            let folder = self.folder.borrow();
            let folder = folder.as_ref();
            self.group
                .set_title(&folder.map(Folder::summary).unwrap_or_default());
            self.all
                .set_sensitive(folder.is_some_and(|f| !f.is_everything()));
            self.none
                .set_sensitive(folder.is_some_and(|f| f.chosen_files() > 0));
            if let Some(folder) = folder {
                for row in self.rows.borrow().iter() {
                    row.draw(folder);
                }
            }
        }
        if let Some(changed) = self.changed.borrow().as_ref() {
            changed();
        }
    }

    /// Whether the folder is still being read.
    pub fn is_reading(&self) -> bool {
        self.reading.borrow().is_some()
    }

    /// Why the folder cannot be sent as it is.
    pub fn problem(&self) -> Option<&'static str> {
        if !self.error.label().is_empty() {
            return Some("The folder cannot be shared until all of it can be read.");
        }
        self.folder
            .borrow()
            .as_ref()
            .is_some_and(|f| f.chosen_files() == 0)
            .then_some("Tick at least one file to share.")
    }

    /// The files to send, by their paths in the folder; none for a file.
    pub fn include(&self) -> Vec<PathBuf> {
        self.folder
            .borrow()
            .as_ref()
            .map(Folder::include)
            .unwrap_or_default()
    }
}

/// What is directly in the folder `i`, as the list's items: each the node's number.
fn nodes(folder: &Folder, i: usize) -> gio::ListStore {
    let items: Vec<_> = folder
        .children(i)
        .into_iter()
        .map(glib::BoxedAnyObject::new)
        .collect();
    let store = gio::ListStore::new::<glib::BoxedAnyObject>();
    store.extend_from_slice(&items);
    store
}

/// The node an item of the list (a `GtkTreeListRow`) shows.
fn node_of(item: &impl IsA<glib::Object>) -> Option<usize> {
    let row = item
        .upcast_ref::<glib::Object>()
        .downcast_ref::<gtk::TreeListRow>()?;
    let item = row.item().and_downcast::<glib::BoxedAnyObject>()?;
    let node = *item.borrow::<usize>();
    Some(node)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        folder::tests::trip,
        gnome::tests::{init, shown_of, shows, texts, until},
    };

    /// The chooser in a window of its own, once it has read `path`.
    async fn chooser(path: &Path) -> (Rc<Chooser>, gtk::Window) {
        init();
        let chooser = Chooser::new();
        let window = gtk::Window::builder()
            .child(&chooser.group)
            .default_width(500)
            .default_height(500)
            .build();
        window.present();
        chooser.show(Some(path));
        assert!(chooser.is_reading());
        until("the folder", || !chooser.is_reading()).await;
        (chooser, window)
    }

    fn checks(chooser: &Chooser) -> Vec<(bool, bool)> {
        shown_of::<gtk::CheckButton>(&chooser.list)
            .iter()
            .map(|c| (c.is_active(), c.is_inconsistent()))
            .collect()
    }

    fn include(chooser: &Chooser) -> Vec<String> {
        chooser
            .include()
            .iter()
            .map(|p| p.display().to_string())
            .collect()
    }

    const TICKED: (bool, bool) = (true, false);
    const PART: (bool, bool) = (false, true);
    const LEFT: (bool, bool) = (false, false);

    #[gtk::test]
    async fn the_folder_is_a_tree_with_everything_ticked() {
        let dir = trip();
        let (chooser, window) = chooser(dir.path()).await;
        assert_eq!(chooser.group.title(), "All 4 files · 43.2 KB");
        until("the lines", || checks(&chooser).len() == 4).await;
        assert_eq!(checks(&chooser), [TICKED; 4]);
        for text in ["day 1", "210 bytes", "notes.txt", "40.0 KB"] {
            assert!(shows(&chooser.list, text), "{text}");
        }
        assert!(!chooser.all.is_sensitive() && chooser.none.is_sensitive());

        // A folder opens to show what is in it; an empty one has nothing to open.
        let line = |i| {
            chooser
                .list
                .model()
                .unwrap()
                .item(i)
                .and_downcast::<gtk::TreeListRow>()
        };
        assert!(!line(2).unwrap().is_expandable());
        line(0).unwrap().set_expanded(true);
        until("what is in day 1", || checks(&chooser).len() == 6).await;
        assert!(shows(&chooser.list, "a.jpg") && shows(&chooser.list, "raw"));
        window.destroy();
    }

    #[gtk::test]
    async fn what_is_not_ticked_is_not_sent() {
        let dir = trip();
        let (chooser, window) = chooser(dir.path()).await;
        let told = Rc::new(Cell::new(0));
        let count = told.clone();
        chooser.connect_changed(move || count.set(count.get() + 1));
        until("the lines", || checks(&chooser).len() == 4).await;
        chooser
            .list
            .model()
            .unwrap()
            .item(0)
            .and_downcast::<gtk::TreeListRow>()
            .unwrap()
            .set_expanded(true);
        until("what is in day 1", || checks(&chooser).len() == 6).await;

        // By its tick box, and by a click on the line.
        let a_jpg = shown_of::<gtk::CheckButton>(&chooser.list)
            .into_iter()
            .find(|c| {
                c.next_sibling()
                    .and_then(|icon| icon.next_sibling())
                    .is_some_and(|name| texts(&name) == ["a.jpg"])
            })
            .expect("a.jpg");
        a_jpg.set_active(false);
        assert_eq!(told.get(), 1, "one tick is one change");
        chooser.list.emit_by_name::<()>("activate", &[&3u32]);
        assert_eq!(include(&chooser), ["day 1/raw/a.dng", "notes.txt"]);
        assert_eq!(chooser.group.title(), "2 of 4 files · 40.2 KB");
        let mut now = checks(&chooser);
        now.sort_unstable();
        assert_eq!(now, [LEFT, LEFT, PART, TICKED, TICKED, TICKED]);
        assert_eq!(chooser.problem(), None);

        chooser.none.emit_clicked();
        assert_eq!(chooser.problem(), Some("Tick at least one file to share."));
        assert!(!chooser.none.is_sensitive());
        chooser.all.emit_clicked();
        assert_eq!(chooser.include().len(), 4);
        window.destroy();
    }

    #[gtk::test]
    async fn a_folder_that_cannot_be_read_says_so() {
        let dir = trip();
        let (chooser, window) = chooser(&dir.path().join("gone")).await;
        assert!(chooser.problem().unwrap().contains("cannot be shared"));
        assert!(
            texts(&chooser.group)
                .iter()
                .any(|t| t.starts_with("Cannot read “"))
        );
        // An empty one says it is.
        chooser.show(Some(&dir.path().join("empty")));
        assert_eq!(chooser.problem(), None, "not known yet");
        until("the empty folder", || !chooser.is_reading()).await;
        assert!(shows(&chooser.group, "The folder is empty."));
        assert!(chooser.problem().is_some());
        window.destroy();
    }

    #[gtk::test]
    async fn another_folder_chosen_meanwhile_is_the_one_shown() {
        let (first, second) = (trip(), tempfile::tempdir().unwrap());
        std::fs::write(second.path().join("only.txt"), "x").unwrap();
        init();
        let chooser = Chooser::new();
        chooser.show(Some(first.path()));
        let earlier = chooser.reading.borrow().clone().unwrap();
        chooser.show(Some(second.path()));
        assert!(earlier.load(Ordering::Relaxed), "the first is stopped");
        until("the second", || !chooser.is_reading()).await;
        assert_eq!(include(&chooser), ["only.txt"]);
        chooser.show(None);
        assert!(!chooser.group.is_visible());
        assert!(chooser.include().is_empty());
    }
}
