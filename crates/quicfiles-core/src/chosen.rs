//! What was chosen in a shared folder: all of it, or some paths in it, each a file or a folder with all it
//! holds. The Mac app names every file ticked, so a folder of many files gives many paths: each check here
//! is a lookup, not a pass over all of them.

use std::{
    collections::HashSet,
    path::{Component, Path, PathBuf},
};

use anyhow::{Result, bail};

pub struct Chosen {
    paths: HashSet<PathBuf>,
    /// The folders on the way to a chosen path, which a walk must go into.
    on_the_way: HashSet<PathBuf>,
}

impl Chosen {
    /// From the paths relative to the folder; none means all of it. Each must stay inside the folder.
    pub fn new(include: &[PathBuf]) -> Result<Chosen> {
        let mut on_the_way = HashSet::new();
        for rel in include {
            let inside = !rel.as_os_str().is_empty()
                && rel.components().all(|c| matches!(c, Component::Normal(_)));
            if !inside {
                bail!("{} is not a path inside the folder", rel.display());
            }
            on_the_way.extend(rel.ancestors().skip(1).map(Path::to_path_buf));
        }
        Ok(Chosen {
            paths: include.iter().cloned().collect(),
            on_the_way,
        })
    }

    /// Checks that each chosen path is in `dir`: what was chosen and has gone since is an error, not left out
    /// without a word.
    pub fn check_in(&self, dir: &Path) -> Result<()> {
        for rel in &self.paths {
            if std::fs::symlink_metadata(dir.join(rel)).is_err() {
                bail!("{} is not in the folder any more", rel.display());
            }
        }
        Ok(())
    }

    /// Whether the file or folder at `rel` is chosen: itself, or by a chosen folder it is in.
    pub fn holds(&self, rel: &Path) -> bool {
        self.paths.is_empty() || rel.ancestors().any(|a| self.paths.contains(a))
    }

    /// Whether a walk goes into the folder at `rel`: it is chosen, or something in it is.
    pub fn enters(&self, rel: &Path) -> bool {
        self.holds(rel) || self.on_the_way.contains(rel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chooses_files_and_folders_and_nothing_beside_them() {
        let chosen = Chosen::new(&["day 1/raw".into(), "day 2/b.jpg".into()]).unwrap();
        assert!(chosen.holds(Path::new("day 1/raw/a.dng")));
        assert!(chosen.holds(Path::new("day 2/b.jpg")));
        assert!(!chosen.holds(Path::new("day 2/b.jpg.bak")));
        assert!(!chosen.holds(Path::new("day 2/c.jpg")));
        assert!(!chosen.holds(Path::new("day 1/a.jpg")));
        assert!(chosen.enters(Path::new("day 1")) && chosen.enters(Path::new("day 2")));
        assert!(!chosen.enters(Path::new("day 3")));

        let all = Chosen::new(&[]).unwrap();
        assert!(all.holds(Path::new("anything")));

        for bad in ["../secret", "/etc/hosts", "", "a/../../b"] {
            assert!(Chosen::new(&[bad.into()]).is_err(), "{bad}");
        }
    }
}
