//! The files of a folder to be sent, as a tree with a tick on every file and folder: all of it is sent, or only
//! what stays ticked.

use std::{
    cell::RefCell,
    cmp::Ordering,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{self, AtomicBool},
    },
};

use anyhow::{Context, Result, bail};
use slint::SharedString;

use crate::{AppWindow, FolderInfo, FolderRow, FolderState, Tick, format, refresh};

/// A file or folder inside the folder to be sent.
struct Node {
    name: String,
    /// Relative to the folder to be sent, as the service takes it in `include`.
    rel: PathBuf,
    parent: usize,
    depth: i32,
    folder: bool,
    /// The bytes of the file, or of every file in the folder.
    size: u64,
    /// How many files are at or under this node, and how many of them are left out.
    files: usize,
    left_out: usize,
    /// Where the nodes under this one end: they come right after it.
    end: usize,
    expanded: bool,
}

/// The tree, a folder before what is in it. The first node is the folder to be sent itself.
struct Tree(Vec<Node>);

impl Tree {
    /// Reads `folder` as the service would send it: only regular files, so links and devices are left out, and
    /// so is `.DS_Store`. A folder that cannot be read, here or further down, is an error: it would be left out
    /// unseen. Stops when `cancelled`.
    fn read(folder: &Path, cancelled: &AtomicBool) -> Result<Tree> {
        let mut nodes = vec![Node {
            name: String::new(),
            rel: PathBuf::new(),
            parent: 0,
            depth: -1,
            folder: true,
            size: 0,
            files: 0,
            left_out: 0,
            end: 1,
            expanded: true,
        }];
        read_into(folder, 0, &mut nodes, cancelled)?;
        Ok(Tree(nodes))
    }

    fn tick(&self, node: usize) -> Tick {
        let n = &self.0[node];
        if n.left_out == 0 {
            Tick::All
        } else if n.left_out == n.files {
            Tick::Nothing
        } else {
            Tick::Some
        }
    }

    /// Ticks a node: everything in it is chosen, unless it all was, then none of it is.
    fn toggle(&mut self, node: usize) {
        if node < self.0.len() {
            self.choose(node, self.tick(node) != Tick::All);
        }
    }

    /// Chooses everything at and under `node`, or none of it.
    fn choose(&mut self, node: usize, chosen: bool) {
        let before = self.0[node].left_out;
        let end = self.0[node].end;
        for n in &mut self.0[node..end] {
            n.left_out = if chosen { 0 } else { n.files };
        }
        let after = self.0[node].left_out;
        let mut at = node;
        while at != 0 {
            at = self.0[at].parent;
            self.0[at].left_out = self.0[at].left_out + after - before;
        }
    }

    fn expand(&mut self, node: usize) {
        if let Some(n) = self.0.get_mut(node) {
            n.expanded = !n.expanded;
        }
    }

    /// What to send as `include`: each chosen file by its own path, also when all are chosen. Only the files
    /// shown here are sent then; one that turns up in the folder after it was read is not, as nobody saw it to
    /// choose it.
    fn include(&self) -> Vec<PathBuf> {
        self.0
            .iter()
            .filter(|n| !n.folder && n.left_out == 0)
            .map(|n| n.rel.clone())
            .collect()
    }

    fn info(&self) -> FolderInfo {
        let (files, left_out) = (self.0[0].files, self.0[0].left_out);
        let summary = if left_out == 0 {
            let s = if files == 1 { "" } else { "s" };
            format!("All {files} file{s} · {}", format::bytes(self.0[0].size))
        } else {
            let chosen: u64 = self
                .0
                .iter()
                .filter(|n| !n.folder && n.left_out == 0)
                .map(|n| n.size)
                .sum();
            format!(
                "{} of {files} files · {}",
                files - left_out,
                format::bytes(chosen)
            )
        };
        let count = |n: usize| i32::try_from(n).unwrap_or(i32::MAX);
        FolderInfo {
            state: FolderState::Ready,
            error: SharedString::new(),
            summary: summary.into(),
            files: count(files),
            chosen: count(files - left_out),
        }
    }

    /// The rows on screen: what is in the folder, and in each folder in it that is open.
    fn rows(&self) -> Vec<FolderRow> {
        let mut rows = Vec::new();
        let mut at = 1;
        while let Some(n) = self.0.get(at) {
            rows.push(FolderRow {
                node: at as i32,
                name: n.name.as_str().into(),
                depth: n.depth,
                folder: n.folder,
                expanded: n.expanded,
                tick: self.tick(at),
                size: format::bytes(n.size).into(),
            });
            at = if n.expanded { at + 1 } else { n.end };
        }
        rows
    }
}

/// Adds what is in `dir`, the folder of node `parent`, and counts it there.
fn read_into(
    dir: &Path,
    parent: usize,
    nodes: &mut Vec<Node>,
    cancelled: &AtomicBool,
) -> Result<()> {
    let cannot_read = || format!("cannot read {}", dir.display());
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .with_context(cannot_read)?
        .map(|e| e.map(|e| (e.file_name().to_string_lossy().into_owned(), e)))
        .collect::<std::io::Result<_>>()
        .with_context(cannot_read)?;
    entries.sort_by(|(a, _), (b, _)| by_name(a, b));
    for (name, entry) in entries {
        if cancelled.load(atomic::Ordering::Relaxed) {
            bail!("cancelled");
        }
        let kind = entry.file_type().with_context(cannot_read)?;
        let folder = kind.is_dir();
        if !folder && (!kind.is_file() || name == ".DS_Store") {
            continue;
        }
        let size = if folder {
            0
        } else {
            entry.metadata().with_context(cannot_read)?.len()
        };
        let at = nodes.len();
        nodes.push(Node {
            name,
            rel: nodes[parent].rel.join(entry.file_name()),
            parent,
            depth: nodes[parent].depth + 1,
            folder,
            size,
            files: usize::from(!folder),
            left_out: 0,
            end: at + 1,
            expanded: !folder,
        });
        if folder {
            read_into(&entry.path(), at, nodes, cancelled)?;
        }
        nodes[parent].size += nodes[at].size;
        nodes[parent].files += nodes[at].files;
    }
    nodes[parent].end = nodes.len();
    Ok(())
}

/// The order a file manager lists names in: capitals or not, and a number by its value ("photo 9" before
/// "photo 10").
fn by_name(a: &str, b: &str) -> Ordering {
    /// The number `text` starts with (its digits without zeros in front), and what follows it.
    fn number(text: &str) -> (&str, &str) {
        let end = text
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(text.len());
        (text[..end].trim_start_matches('0'), &text[end..])
    }
    let (lower_a, lower_b) = (a.to_lowercase(), b.to_lowercase());
    let (mut x, mut y) = (lower_a.as_str(), lower_b.as_str());
    loop {
        let (Some(c), Some(d)) = (x.chars().next(), y.chars().next()) else {
            return x.len().cmp(&y.len()).then_with(|| a.cmp(b));
        };
        let order = if c.is_ascii_digit() && d.is_ascii_digit() {
            let ((n, rest_x), (m, rest_y)) = (number(x), number(y));
            (x, y) = (rest_x, rest_y);
            n.len().cmp(&m.len()).then_with(|| n.cmp(m))
        } else {
            (x, y) = (&x[c.len_utf8()..], &y[d.len_utf8()..]);
            c.cmp(&d)
        };
        if order != Ordering::Equal {
            return order;
        }
    }
}

/// What is to be sent, and for a folder, which of its files. Lives on the window's thread.
pub struct Chooser {
    ui: slint::Weak<AppWindow>,
    rt: tokio::runtime::Handle,
    tree: RefCell<Option<Tree>>,
    /// Set when another file or folder is taken, which stops the reading of this one.
    cancelled: RefCell<Arc<AtomicBool>>,
}

impl Chooser {
    /// Connects the window's folder list.
    pub fn wire(ui: &AppWindow, rt: &tokio::runtime::Handle) -> Rc<Chooser> {
        let chooser = Rc::new(Chooser {
            ui: slint::ComponentHandle::as_weak(ui),
            rt: rt.clone(),
            tree: RefCell::default(),
            cancelled: RefCell::default(),
        });
        let this = chooser.clone();
        ui.on_take(move |path| this.take(&path));
        let this = chooser.clone();
        ui.on_toggle_file(move |node| this.change(|t| t.toggle(node as usize)));
        let this = chooser.clone();
        ui.on_expand_folder(move |node| this.change(|t| t.expand(node as usize)));
        let this = chooser.clone();
        ui.on_choose_all(move || this.change(|t| t.choose(0, true)));
        let this = chooser.clone();
        ui.on_choose_none(move || this.change(|t| t.choose(0, false)));
        chooser
    }

    /// What to send of the folder: nothing for a file, and `None` while the folder is not (or could not be) read.
    pub fn include(&self) -> Option<Vec<PathBuf>> {
        let ui = self.ui.upgrade()?;
        if ui.get_folder().state == FolderState::None {
            return Some(Vec::new());
        }
        self.tree.borrow().as_ref().map(Tree::include)
    }

    /// Takes the file or folder at `path` to be sent, or nothing when it is empty. A folder is read away from
    /// the window's thread.
    fn take(self: &Rc<Self>, path: &SharedString) {
        let Some(ui) = self.ui.upgrade() else { return };
        let cancelled = Arc::new(AtomicBool::new(false));
        self.cancelled
            .replace(cancelled.clone())
            .store(true, atomic::Ordering::Relaxed);
        self.tree.take();
        ui.set_send_path(path.clone());
        let folder = PathBuf::from(path.as_str());
        if !folder.is_dir() {
            self.show(FolderInfo::default());
            return;
        }
        self.show(FolderInfo {
            state: FolderState::Reading,
            ..Default::default()
        });
        let stop = cancelled.clone();
        let reading = self.rt.spawn_blocking(move || Tree::read(&folder, &stop));
        let this = self.clone();
        let _ = slint::spawn_local(async move {
            let read = reading.await;
            if cancelled.load(atomic::Ordering::Relaxed) {
                return;
            }
            match read.map_err(anyhow::Error::from).flatten() {
                Ok(tree) => {
                    this.tree.replace(Some(tree));
                    this.change(|_| {});
                }
                Err(e) => this.show(FolderInfo {
                    state: FolderState::Failed,
                    error: format::sentence(&format!("{e:#}")).into(),
                    ..Default::default()
                }),
            }
        });
    }

    fn change(&self, change: impl FnOnce(&mut Tree)) {
        let info = match self.tree.borrow_mut().as_mut() {
            Some(tree) => {
                change(tree);
                tree.info()
            }
            None => return,
        };
        self.show(info);
    }

    fn show(&self, info: FolderInfo) {
        let Some(ui) = self.ui.upgrade() else { return };
        let rows = self
            .tree
            .borrow()
            .as_ref()
            .map(Tree::rows)
            .unwrap_or_default();
        if let Some(m) = refresh(&ui.get_folder_rows(), rows) {
            ui.set_folder_rows(m);
        }
        ui.set_folder(info);
    }
}

#[cfg(test)]
mod tests {
    use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementQuery};
    use serde_json::json;
    use slint::{ComponentHandle, Model, platform::Key};

    use super::*;
    use crate::{
        SendKind,
        testing::{button, enabled, press, run_until, shown, window_with_service},
    };

    /// photos/{day 2/{a.jpg,b.jpg}, day 10/c.jpg, empty/, notes.txt}
    fn photos() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (file, size) in [
            ("day 2/a.jpg", 1000),
            ("day 2/b.jpg", 2000),
            ("day 10/c.jpg", 4000),
            ("Notes.txt", 8000),
            (".DS_Store", 1),
        ] {
            let path = dir.path().join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, vec![0; size]).unwrap();
        }
        std::fs::create_dir(dir.path().join("empty")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("/etc/hosts", dir.path().join("link")).unwrap();
        dir
    }

    fn read(dir: &Path) -> Tree {
        Tree::read(dir, &AtomicBool::default()).unwrap()
    }

    fn at(tree: &Tree, name: &str) -> usize {
        tree.0.iter().position(|n| n.name == name).expect(name)
    }

    #[test]
    fn names_are_in_the_order_a_file_manager_lists_them() {
        let mut names = [
            "photo 10",
            "b",
            "Photo 9",
            "photo 010b",
            "a2",
            "A",
            "a10",
            "",
            "æ",
        ];
        names.sort_by(|a, b| by_name(a, b));
        assert_eq!(
            names,
            [
                "",
                "A",
                "a2",
                "a10",
                "b",
                "Photo 9",
                "photo 10",
                "photo 010b",
                "æ"
            ]
        );
    }

    #[test]
    fn a_folder_is_listed_as_the_service_would_send_it() {
        let dir = photos();
        let mut tree = read(dir.path());
        let shown =
            |t: &Tree| -> Vec<String> { t.rows().iter().map(|r| r.name.to_string()).collect() };
        assert_eq!(shown(&tree), ["day 2", "day 10", "empty", "Notes.txt"]);
        assert_eq!(tree.info().summary, "All 4 files · 15.0 KB");
        // Each file is named, also when all of them are sent.
        let all: Vec<PathBuf> = [
            ["day 2", "a.jpg"].iter().collect(),
            ["day 2", "b.jpg"].iter().collect(),
            ["day 10", "c.jpg"].iter().collect(),
            "Notes.txt".into(),
        ]
        .into();
        assert_eq!(tree.include(), all);

        tree.expand(at(&tree, "day 2"));
        assert_eq!(
            shown(&tree),
            ["day 2", "a.jpg", "b.jpg", "day 10", "empty", "Notes.txt"]
        );
        assert_eq!(tree.rows()[1].depth, 1);
    }

    #[test]
    fn what_is_left_out_is_not_sent() {
        let dir = photos();
        let mut tree = read(dir.path());
        let (day, a, b) = (at(&tree, "day 2"), at(&tree, "a.jpg"), at(&tree, "b.jpg"));
        tree.toggle(a);
        assert_eq!(tree.tick(day), Tick::Some);
        assert_eq!(tree.tick(0), Tick::Some);
        assert_eq!(tree.info().summary, "3 of 4 files · 14.0 KB");
        assert!(!tree.include().contains(&tree.0[a].rel));
        // The last of its files goes, and the folder with it; a folder ticked again brings all it holds.
        tree.toggle(b);
        assert_eq!(tree.tick(day), Tick::Nothing);
        tree.toggle(day);
        assert_eq!((tree.tick(day), tree.tick(0)), (Tick::All, Tick::All));
        // Partly chosen, a folder's tick chooses the rest first.
        tree.toggle(a);
        tree.toggle(day);
        assert_eq!(tree.tick(day), Tick::All);

        tree.choose(0, false);
        assert_eq!(tree.info().chosen, 0);
        assert!(tree.include().is_empty());
        tree.toggle(at(&tree, "Notes.txt"));
        assert_eq!(tree.include(), [PathBuf::from("Notes.txt")]);
        tree.toggle(usize::MAX);
    }

    #[test]
    fn a_folder_that_cannot_be_read_is_an_error() {
        let dir = photos();
        assert!(Tree::read(&dir.path().join("gone"), &AtomicBool::default()).is_err());
        assert!(Tree::read(dir.path(), &AtomicBool::new(true)).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let closed = dir.path().join("day 2");
            std::fs::set_permissions(&closed, PermissionsExt::from_mode(0o000)).unwrap();
            // Root reads it all the same.
            if std::fs::read_dir(&closed).is_err() {
                let e = Tree::read(dir.path(), &AtomicBool::default())
                    .err()
                    .unwrap();
                assert!(format!("{e:#}").contains("day 2"), "{e:#}");
            }
            std::fs::set_permissions(&closed, PermissionsExt::from_mode(0o700)).unwrap();
        }
    }

    fn rows(ui: &AppWindow) -> Vec<ElementHandle> {
        ElementQuery::from_root(ui)
            .match_descendants()
            .match_accessible_role(AccessibleRole::Checkbox)
            .match_predicate(|e| e.accessible_expandable().is_some())
            .find_all()
    }

    /// From the folder taken to the request the service gets, for a link and for a direct transfer.
    #[test]
    fn only_the_files_ticked_in_the_window_are_sent() {
        crate::testing::on_event_loop(|| {
            let dir = photos();
            let rt = tokio::runtime::Runtime::new().unwrap();
            let (ui, _app, asked) = window_with_service(&rt, |_| None);
            let take = |path: &Path| {
                ui.invoke_take(path.display().to_string().into());
                let weak = ui.as_weak();
                run_until(move || weak.unwrap().get_folder().state != FolderState::Reading);
            };
            ui.invoke_take(dir.path().display().to_string().into());
            assert_eq!(enabled(&ui, "Make Link"), Some(false), "not read yet");
            ui.invoke_send();
            assert!(!ui.get_busy());
            take(dir.path());
            assert_eq!(shown(&ui, "All 4 files · 15.0 KB"), 1);

            // A screen reader opens a folder and unticks a file in it.
            let day = &rows(&ui)[0];
            assert_eq!(day.accessible_label().unwrap(), "day 2, 3.0 KB");
            day.invoke_accessible_expand_action();
            rows(&ui)[1].invoke_accessible_default_action();
            assert_eq!(rows(&ui)[1].accessible_checked(), Some(false));
            assert_eq!(shown(&ui, "3 of 4 files · 14.0 KB"), 1);

            let day: PathBuf = ["day 2", "b.jpg"].iter().collect();
            let ten: PathBuf = ["day 10", "c.jpg"].iter().collect();
            for (kind, request) in [
                (SendKind::Link, "POST /v1/shares"),
                (SendKind::Direct, "POST /v1/transfers/send"),
            ] {
                ui.set_send_kind(kind);
                asked.lock().unwrap().clear();
                ui.invoke_send();
                let weak = ui.as_weak();
                run_until(move || !weak.unwrap().get_busy());
                let (path, body) = asked.lock().unwrap().remove(0);
                assert_eq!(path, request);
                assert_eq!(body["include"], json!([day, ten, "Notes.txt"]));
            }

            // Nothing ticked, nothing to send.
            button(&ui, "None")
                .unwrap()
                .invoke_accessible_default_action();
            assert_eq!(shown(&ui, "Tick at least one file to share."), 1);
            assert_eq!(enabled(&ui, "Send Directly"), Some(false));
            button(&ui, "All")
                .unwrap()
                .invoke_accessible_default_action();
            assert_eq!(enabled(&ui, "Send Directly"), Some(true));

            // An empty folder holds nothing to send; a file has no list, and goes whole.
            take(&dir.path().join("empty"));
            assert_eq!(shown(&ui, "The folder is empty."), 1);
            assert_eq!(enabled(&ui, "Send Directly"), Some(false));
            take(&dir.path().join("Notes.txt"));
            assert_eq!(ui.get_folder().state, FolderState::None);
            assert_eq!(ui.get_folder_rows().row_count(), 0);
            assert_eq!(enabled(&ui, "Send Directly"), Some(true));
        });
    }

    #[test]
    fn the_folder_list_is_reached_by_keyboard() {
        let ui = crate::window_tests::window();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let chooser = Chooser::wire(&ui, rt.handle());
        let dir = photos();
        chooser.tree.replace(Some(read(dir.path())));
        chooser.change(|_| {});
        let names =
            || -> Vec<String> { ui.get_folder_rows().iter().map(|r| r.name.into()).collect() };
        for _ in 0..20 {
            press(&ui, Key::Tab);
            press(&ui, Key::RightArrow);
            if names().len() > 4 {
                break;
            }
        }
        assert_eq!(names()[1], "a.jpg", "the folder opens");
        press(&ui, Key::DownArrow);
        press(&ui, Key::Space);
        assert_eq!(
            ui.get_folder_rows().row_data(1).unwrap().tick,
            Tick::Nothing
        );
        press(&ui, Key::UpArrow);
        press(&ui, Key::UpArrow);
        press(&ui, Key::LeftArrow);
        assert_eq!(names()[1], "day 10", "and closes");
        for _ in 0..9 {
            press(&ui, Key::DownArrow);
        }
        press(&ui, Key::Space);
        assert_eq!(
            ui.get_folder_rows().row_data(3).unwrap().tick,
            Tick::Nothing
        );
    }
}
