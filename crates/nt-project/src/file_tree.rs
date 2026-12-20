//! The project file tree shown in the sidebar.
//!
//! The tree is kept as a flat list of the rows currently visible: a folder's
//! children appear right after it, one level deeper, only while it's
//! expanded. A flat list is exactly what the UI draws, and lets it draw only
//! the rows on screen, however big the project is.
//!
//! Folders are read **lazily**: only when the user expands them. Opening a
//! huge repository therefore reads just its top-level folder.
//!
//! Listings follow the same rules as `git` and `ripgrep`: anything matched
//! by `.gitignore` (including ignore files in parent folders) is hidden, as
//! is the `.git` folder itself. Other dotfiles, such as `.github` or
//! `.env.example`, are shown.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use anyhow::Context as _;

/// Whether a row is a folder or a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    Directory,
    File,
}

/// One visible row of the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Full path on disk.
    pub path: PathBuf,
    /// The last part of the path, shown in the UI.
    pub name: String,
    /// Nesting level: 0 for items directly in the project folder.
    pub depth: usize,
    /// Folder or file.
    pub kind: EntryKind,
    /// For folders: whether its children are currently listed below it.
    pub expanded: bool,
}

/// The visible rows of a project's file tree.
#[derive(Debug, Clone)]
pub struct FileTree {
    root: PathBuf,
    entries: Vec<Entry>,
}

impl FileTree {
    /// Opens the tree for `root`, listing only its top level.
    pub fn open(root: impl Into<PathBuf>) -> anyhow::Result<Self> {
        let root = root.into();
        let entries = list_directory(&root, 0)?;
        Ok(Self { root, entries })
    }

    /// Re-reads every listed folder from disk (files may have been added
    /// or removed by other programs), keeping the same folders expanded.
    pub fn refresh(&mut self) -> anyhow::Result<()> {
        // In list order, so a folder is expanded before its subfolders.
        let expanded: Vec<PathBuf> = self
            .entries
            .iter()
            .filter(|entry| entry.kind == EntryKind::Directory && entry.expanded)
            .map(|entry| entry.path.clone())
            .collect();
        let mut fresh = Self::open(self.root.clone())?;
        for path in expanded {
            let index = fresh
                .entries
                .iter()
                .position(|entry| entry.path == path && entry.kind == EntryKind::Directory);
            // A folder that's gone, or can't be read any more, stays out.
            if let Some(index) = index {
                let _ = fresh.expand(index);
            }
        }
        *self = fresh;
        Ok(())
    }

    /// The project folder.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The visible rows, top to bottom.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Expands a collapsed folder or collapses an expanded one. Does nothing
    /// for files or out-of-range indices.
    pub fn toggle(&mut self, index: usize) -> anyhow::Result<()> {
        match self.entries.get(index) {
            Some(entry) if entry.kind == EntryKind::Directory && entry.expanded => {
                self.collapse(index);
                Ok(())
            }
            Some(entry) if entry.kind == EntryKind::Directory => self.expand(index),
            _ => Ok(()),
        }
    }

    /// Lists a folder's children below it. Does nothing if it's already
    /// expanded or isn't a folder.
    pub fn expand(&mut self, index: usize) -> anyhow::Result<()> {
        let Some(entry) = self.entries.get(index) else {
            return Ok(());
        };
        if entry.kind != EntryKind::Directory || entry.expanded {
            return Ok(());
        }
        let children = list_directory(&entry.path, entry.depth + 1)?;
        self.entries[index].expanded = true;
        // Insert the children right after the folder.
        self.entries.splice(index + 1..index + 1, children);
        Ok(())
    }

    /// Hides a folder's children (and theirs, recursively).
    pub fn collapse(&mut self, index: usize) {
        let Some(entry) = self.entries.get_mut(index) else {
            return;
        };
        if !entry.expanded {
            return;
        }
        entry.expanded = false;
        let depth = entry.depth;
        // Descendants are the rows right after it that are nested deeper.
        let end = self.entries[index + 1..]
            .iter()
            .position(|row| row.depth <= depth)
            .map_or(self.entries.len(), |offset| index + 1 + offset);
        self.entries.drain(index + 1..end);
    }

    /// Shows `path` (a file or folder inside the project): expands every
    /// folder on the way to it and returns its row. `None` if it isn't in
    /// the tree (outside the project, ignored, or deleted).
    pub fn reveal(&mut self, path: &Path) -> Option<usize> {
        let relative = path.strip_prefix(&self.root).ok()?;
        let mut parent: Option<usize> = None;
        for (depth, part) in relative.components().enumerate() {
            // Search the parent's children: the rows right after it, one
            // level deeper (or the top level, for the first part).
            let start = parent.map_or(0, |index| index + 1);
            let index = self.entries[start..]
                .iter()
                .take_while(|row| row.depth >= depth)
                .position(|row| {
                    row.depth == depth && row.name == part.as_os_str().to_string_lossy()
                })
                .map(|offset| start + offset)?;
            // Folders on the way (not the target itself) get expanded.
            if has_more_parts(relative, depth) {
                self.expand(index).ok()?;
            }
            parent = Some(index);
        }
        parent
    }

    /// The row of the folder containing row `index`, if it isn't top-level.
    pub fn parent_index(&self, index: usize) -> Option<usize> {
        let depth = self.entries.get(index)?.depth;
        if depth == 0 {
            return None;
        }
        self.entries[..index]
            .iter()
            .rposition(|row| row.depth == depth - 1)
    }
}

/// True if component `depth` of `path` isn't its last one.
fn has_more_parts(path: &Path, depth: usize) -> bool {
    depth + 1 < path.components().count()
}

/// Lists one folder (not recursively), skipping ignored files, sorted with
/// folders first and then by name, ignoring case.
fn list_directory(dir: &Path, depth: usize) -> anyhow::Result<Vec<Entry>> {
    let walker = ignore::WalkBuilder::new(dir)
        .max_depth(Some(1)) // Just this folder's direct children.
        .hidden(false) // Show dotfiles...
        .filter_entry(|entry| entry.file_name() != ".git") // ...except .git.
        .require_git(false) // Honour .gitignore even outside a git repo.
        .build();

    let mut entries = Vec::new();
    for result in walker {
        let item = result.with_context(|| format!("listing {}", dir.display()))?;
        if item.depth() == 0 {
            continue; // The folder itself.
        }
        let is_dir = item.file_type().is_some_and(|kind| kind.is_dir());
        entries.push(Entry {
            name: item.file_name().to_string_lossy().into_owned(),
            path: item.into_path(),
            depth,
            kind: if is_dir {
                EntryKind::Directory
            } else {
                EntryKind::File
            },
            expanded: false,
        });
    }
    entries.sort_by(compare_entries);
    Ok(entries)
}

/// Folders before files; otherwise alphabetical, ignoring case.
fn compare_entries(a: &Entry, b: &Entry) -> Ordering {
    let rank = |entry: &Entry| match entry.kind {
        EntryKind::Directory => 0,
        EntryKind::File => 1,
    };
    rank(a)
        .cmp(&rank(b))
        .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A small project:
    /// ```text
    /// .gitignore   (ignores "target/")
    /// README.md
    /// src/main.rs
    /// src/util/mod.rs
    /// target/out.bin
    /// ```
    fn sample_project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join(".gitignore"), "target/\n").unwrap();
        fs::write(root.join("README.md"), "hello").unwrap();
        fs::create_dir_all(root.join("src/util")).unwrap();
        fs::write(root.join("src/main.rs"), "fn main() {}").unwrap();
        fs::write(root.join("src/util/mod.rs"), "").unwrap();
        fs::create_dir_all(root.join("target")).unwrap();
        fs::write(root.join("target/out.bin"), "").unwrap();
        dir
    }

    fn names(tree: &FileTree) -> Vec<&str> {
        tree.entries()
            .iter()
            .map(|entry| entry.name.as_str())
            .collect()
    }

    #[test]
    fn reveal_expands_the_folders_on_the_way() {
        let dir = sample_project();
        let mut tree = FileTree::open(dir.path()).unwrap();
        let row = tree.reveal(&dir.path().join("src/util/mod.rs")).unwrap();
        assert_eq!(tree.entries()[row].name, "mod.rs");
        assert_eq!(
            names(&tree),
            vec![
                "src",
                "util",
                "mod.rs",
                "main.rs",
                ".gitignore",
                "README.md"
            ]
        );
        // A folder itself is selected but not expanded.
        let mut tree = FileTree::open(dir.path()).unwrap();
        let row = tree.reveal(&dir.path().join("src")).unwrap();
        assert_eq!((row, tree.entries()[row].expanded), (0, false));
        // Outside the project, or ignored: not found.
        assert_eq!(tree.reveal(Path::new("/")), None);
        assert_eq!(tree.reveal(&dir.path().join("target")), None);
        // The root itself has no row.
        assert_eq!(tree.reveal(dir.path()), None);
    }

    #[test]
    fn refresh_sees_new_files_and_keeps_folders_open() {
        let project = sample_project();
        let mut tree = FileTree::open(project.path()).unwrap();
        tree.reveal(&project.path().join("src/main.rs")).unwrap();
        fs::write(project.path().join("src/added.rs"), "").unwrap();
        tree.refresh().unwrap();
        let names = names(&tree);
        assert!(names.contains(&"added.rs"), "{names:?}");
        assert!(names.contains(&"main.rs"), "src stays expanded: {names:?}");
    }

    #[test]
    fn top_level_lists_folders_first_and_skips_ignored() {
        let dir = sample_project();
        let tree = FileTree::open(dir.path()).unwrap();
        // `target/` is ignored; folders come before files.
        assert_eq!(names(&tree), vec!["src", ".gitignore", "README.md"]);
    }

    #[test]
    fn expanding_inserts_children_and_collapsing_removes_them() {
        let dir = sample_project();
        let mut tree = FileTree::open(dir.path()).unwrap();

        tree.toggle(0).unwrap(); // expand src
        tree.toggle(1).unwrap(); // expand src/util
        assert_eq!(
            names(&tree),
            vec![
                "src",
                "util",
                "mod.rs",
                "main.rs",
                ".gitignore",
                "README.md"
            ]
        );
        assert_eq!(tree.entries()[2].depth, 2);
        assert_eq!(tree.parent_index(2), Some(1));

        tree.toggle(0).unwrap(); // collapse src: util's rows go too
        assert_eq!(names(&tree), vec!["src", ".gitignore", "README.md"]);
    }
}
