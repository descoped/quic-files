//! A folder being sent: everything in it, and which of its files are chosen. No GTK here, as in `state.rs`.
//! The same as the Mac app's `FolderTree.swift`.

use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

/// One file or folder in a [`Folder`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    /// The path relative to the folder, as the service takes it in `include`.
    rel: String,
    pub is_folder: bool,
    /// The bytes of the file, or of every file in the folder.
    pub size: u64,
    /// The files at or under this node.
    files: usize,
    parent: usize,
    /// One past the last node under this one: a folder's nodes follow it, each with its own.
    end: usize,
}

impl Node {
    pub fn name(&self) -> &str {
        self.rel.rsplit('/').next().unwrap_or_default()
    }
}

/// Whether what is at or under a node is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ticked {
    All,
    Some,
    None,
}

/// What a folder held when it was read, and which of its files are chosen: all of them at first.
#[derive(Debug)]
pub struct Folder {
    /// The folder itself is first; each folder comes right before what is in it.
    nodes: Vec<Node>,
    /// The files left out.
    left: HashSet<usize>,
    /// How many files at or under each node are left out, and their bytes.
    out: Vec<(usize, u64)>,
}

/// A folder whose entries are being read.
struct Reading {
    node: usize,
    entries: std::vec::IntoIter<Entry>,
}

struct Entry {
    name: String,
    is_folder: bool,
    size: u64,
}

impl Folder {
    /// The folder itself.
    pub const ROOT: usize = 0;

    /// Reads the folder at `path` as the service would send it: only regular files, so symbolic links, named
    /// pipes, sockets and devices are left out, and so is `.DS_Store`. `key` gives the order of names.
    /// A folder that cannot be read, here or further down, is an error: it would be left out unseen. So is a
    /// name that is not Unicode, as the service takes the files by name, in JSON.
    /// `None` when `cancelled` is set meanwhile.
    pub fn read<K: Ord>(
        path: &Path,
        key: impl Fn(&str) -> K,
        cancelled: &AtomicBool,
    ) -> Result<Option<Folder>, String> {
        let mut nodes = vec![Node {
            rel: String::new(),
            is_folder: true,
            size: 0,
            files: 0,
            parent: Self::ROOT,
            end: 1,
        }];
        // Not recursive: how deep the folders go is not ours to say.
        let mut open = vec![Reading {
            node: Self::ROOT,
            entries: list(path, "", &key)?.into_iter(),
        }];
        while let Some(reading) = open.last_mut() {
            if cancelled.load(Ordering::Relaxed) {
                return Ok(None);
            }
            let parent = reading.node;
            let Some(entry) = reading.entries.next() else {
                open.pop();
                nodes[parent].end = nodes.len();
                if parent != Self::ROOT {
                    let (size, files) = (nodes[parent].size, nodes[parent].files);
                    let above = nodes[parent].parent;
                    nodes[above].size = nodes[above].size.saturating_add(size);
                    nodes[above].files += files;
                }
                continue;
            };
            let rel = if parent == Self::ROOT {
                entry.name
            } else {
                format!("{}/{}", nodes[parent].rel, entry.name)
            };
            let node = nodes.len();
            if entry.is_folder {
                open.push(Reading {
                    node,
                    entries: list(path, &rel, &key)?.into_iter(),
                });
            } else {
                nodes[parent].size = nodes[parent].size.saturating_add(entry.size);
                nodes[parent].files += 1;
            }
            nodes.push(Node {
                rel,
                is_folder: entry.is_folder,
                size: entry.size,
                files: usize::from(!entry.is_folder),
                parent,
                end: node + 1,
            });
        }
        let out = vec![(0, 0); nodes.len()];
        Ok(Some(Folder {
            nodes,
            left: HashSet::new(),
            out,
        }))
    }

    pub fn node(&self, i: usize) -> &Node {
        &self.nodes[i]
    }

    /// What is directly in the folder `i`, in order.
    pub fn children(&self, i: usize) -> Vec<usize> {
        let mut children = Vec::new();
        let mut child = i + 1;
        while child < self.nodes[i].end {
            children.push(child);
            child = self.nodes[child].end;
        }
        children
    }

    pub fn ticked(&self, i: usize) -> Ticked {
        match self.out[i].0 {
            0 => Ticked::All,
            out if out == self.nodes[i].files => Ticked::None,
            _ => Ticked::Some,
        }
    }

    /// Ticks a node: everything in it is chosen, unless it all was, then none of it is.
    pub fn toggle(&mut self, i: usize) {
        let leave_out = self.ticked(i) == Ticked::All;
        for file in (i..self.nodes[i].end).filter(|&n| !self.nodes[n].is_folder) {
            if leave_out {
                self.left.insert(file);
            } else {
                self.left.remove(&file);
            }
        }
        self.count();
    }

    pub fn choose_all(&mut self) {
        self.left.clear();
        self.count();
    }

    pub fn choose_none(&mut self) {
        self.left = (0..self.nodes.len())
            .filter(|&n| !self.nodes[n].is_folder)
            .collect();
        self.count();
    }

    /// Counts what is left out under each node again, from the last up.
    fn count(&mut self) {
        self.out.fill((0, 0));
        for i in (1..self.nodes.len()).rev() {
            if self.left.contains(&i) {
                self.out[i] = (1, self.nodes[i].size);
            }
            let (files, size) = self.out[i];
            let above = &mut self.out[self.nodes[i].parent];
            above.0 += files;
            above.1 = above.1.saturating_add(size);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.len() == 1
    }

    pub fn is_everything(&self) -> bool {
        self.left.is_empty()
    }

    pub fn chosen_files(&self) -> usize {
        self.nodes[Self::ROOT].files - self.left.len()
    }

    /// "All 5 files · 31.8 MB" or "2 of 5 files · 5.5 MB".
    pub fn summary(&self) -> String {
        let root = &self.nodes[Self::ROOT];
        let size = crate::format::bytes(root.size.saturating_sub(self.out[Self::ROOT].1));
        if self.is_everything() {
            let s = if root.files == 1 { "" } else { "s" };
            format!("All {} file{s} · {size}", root.files)
        } else {
            format!("{} of {} files · {size}", self.chosen_files(), root.files)
        }
    }

    /// What to send as `include`: each chosen file by its own path, also when all are chosen. Only the files
    /// shown are sent then; one that turns up in the folder after it was read is not, as nobody saw it to
    /// choose it.
    pub fn include(&self) -> Vec<PathBuf> {
        self.nodes
            .iter()
            .enumerate()
            .filter(|(i, n)| !n.is_folder && !self.left.contains(i))
            .map(|(_, n)| PathBuf::from(&n.rel))
            .collect()
    }
}

/// The files and folders directly in the folder `rel` of `root`, in the order of their names.
fn list<K: Ord>(root: &Path, rel: &str, key: &impl Fn(&str) -> K) -> Result<Vec<Entry>, String> {
    let dir = root.join(rel);
    let cannot = |e: io::Error| format!("Cannot read “{}”: {e}.", dir.display());
    let mut entries = Vec::new();
    for entry in fs::read_dir(&dir).map_err(cannot)? {
        let entry = entry.map_err(cannot)?;
        // The entry itself, not what a link points at.
        let kind = entry.file_type().map_err(cannot)?;
        if entry.file_name() == ".DS_Store" || !(kind.is_dir() || kind.is_file()) {
            continue;
        }
        let size = match entry.metadata() {
            Ok(meta) if kind.is_file() => meta.len(),
            Ok(_) => 0,
            // Gone since the folder was listed.
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(cannot(e)),
        };
        let name = entry.file_name().into_string().map_err(|name| {
            format!(
                "The name of “{}” in “{}” is not valid text. Rename it first.",
                name.display(),
                dir.display()
            )
        })?;
        entries.push(Entry {
            name,
            is_folder: kind.is_dir(),
            size,
        });
    }
    entries.sort_by_cached_key(|e| key(&e.name));
    Ok(entries)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Trip/{day 1/{a.jpg, raw/a.dng}, day 2/b.jpg, empty/, notes.txt}
    pub fn trip() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for folder in ["day 1/raw", "day 2", "empty"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        for (file, len) in [
            ("day 1/a.jpg", 10),
            ("day 1/raw/a.dng", 200),
            ("day 2/b.jpg", 3000),
            ("notes.txt", 40_000),
            (".DS_Store", 1),
        ] {
            fs::write(root.join(file), vec![0; len]).unwrap();
        }
        dir
    }

    fn read(path: &Path) -> Folder {
        Folder::read(path, str::to_owned, &AtomicBool::new(false))
            .unwrap()
            .expect("not cancelled")
    }

    fn find(f: &Folder, rel: &str) -> usize {
        f.nodes.iter().position(|n| n.rel == rel).expect(rel)
    }

    fn include(f: &Folder) -> Vec<String> {
        f.include()
            .iter()
            .map(|p| p.display().to_string())
            .collect()
    }

    const EVERYTHING: [&str; 4] = ["day 1/a.jpg", "day 1/raw/a.dng", "day 2/b.jpg", "notes.txt"];

    #[test]
    fn everything_is_chosen_at_first() {
        let dir = trip();
        let f = read(dir.path());
        assert!(f.is_everything());
        assert_eq!(include(&f), EVERYTHING);
        assert_eq!(f.summary(), "All 4 files · 43.2 KB");
        let names = |i| {
            f.children(i)
                .into_iter()
                .map(|c| f.node(c).name().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(Folder::ROOT),
            ["day 1", "day 2", "empty", "notes.txt"]
        );
        assert_eq!(names(find(&f, "day 1")), ["a.jpg", "raw"]);
        assert_eq!(f.node(find(&f, "day 1")).size, 210);
        assert!(names(find(&f, "empty")).is_empty());
    }

    #[test]
    fn each_chosen_file_is_named() {
        let dir = trip();
        let mut f = read(dir.path());
        f.toggle(find(&f, "day 2"));
        f.toggle(find(&f, "day 1/a.jpg"));
        assert_eq!(f.ticked(find(&f, "day 1")), Ticked::Some);
        assert_eq!(f.ticked(find(&f, "day 1/raw")), Ticked::All);
        assert_eq!(f.ticked(find(&f, "day 2")), Ticked::None);
        assert_eq!(f.ticked(Folder::ROOT), Ticked::Some);
        assert_eq!(include(&f), ["day 1/raw/a.dng", "notes.txt"]);
        assert_eq!(f.summary(), "2 of 4 files · 40.2 KB");
        // A folder chosen in part is chosen whole first.
        f.toggle(find(&f, "day 1"));
        assert_eq!(f.ticked(find(&f, "day 1")), Ticked::All);
        f.choose_none();
        assert_eq!(f.chosen_files(), 0);
        assert!(include(&f).is_empty());
        f.choose_all();
        assert_eq!(include(&f), EVERYTHING);
        // Nothing in it to leave out.
        f.toggle(find(&f, "empty"));
        assert!(f.is_everything());
    }

    #[test]
    fn a_file_that_turns_up_later_is_not_sent() {
        let dir = trip();
        let f = read(dir.path());
        fs::write(dir.path().join("day 2/later.jpg"), "later").unwrap();
        assert_eq!(include(&f), EVERYTHING);
    }

    #[test]
    fn an_empty_folder_has_nothing_to_choose() {
        let dir = tempfile::tempdir().unwrap();
        let f = read(dir.path());
        assert!(f.is_empty());
        assert_eq!(f.chosen_files(), 0);
        assert_eq!(f.summary(), "All 0 files · 0 bytes");
    }

    #[test]
    fn a_folder_that_cannot_be_read_is_an_error() {
        let gone = Path::new("/nonexistent/Trip");
        let error = Folder::read(gone, str::to_owned, &AtomicBool::new(false)).unwrap_err();
        assert!(
            error.starts_with("Cannot read “/nonexistent/Trip"),
            "{error}"
        );
    }

    #[test]
    fn reading_stops_when_it_is_cancelled() {
        let dir = trip();
        let read = Folder::read(dir.path(), str::to_owned, &AtomicBool::new(true));
        assert!(read.unwrap().is_none());
    }

    /// The service sends only regular files: what it leaves out is not shown, nor counted.
    #[cfg(unix)]
    #[test]
    fn only_regular_files_are_offered() {
        let dir = trip();
        std::os::unix::fs::symlink("/etc/hosts", dir.path().join("link")).unwrap();
        std::os::unix::fs::symlink("/etc", dir.path().join("folder link")).unwrap();
        let _socket =
            std::os::unix::net::UnixListener::bind(dir.path().join("day 2/socket")).unwrap();
        assert_eq!(include(&read(dir.path())), EVERYTHING);
    }

    /// The service would send such a file, but it cannot be named to it: it is not left out unseen.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_name_that_is_not_unicode_is_an_error() {
        use std::os::unix::ffi::OsStrExt as _;
        let dir = trip();
        let name = std::ffi::OsStr::from_bytes(b"caf\xe9.txt");
        fs::write(dir.path().join(name), "x").unwrap();
        let error = Folder::read(dir.path(), str::to_owned, &AtomicBool::new(false)).unwrap_err();
        assert!(error.contains("is not valid text"), "{error}");
    }
}
