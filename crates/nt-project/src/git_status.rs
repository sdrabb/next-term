//! Which files of a repository have changed (`git status`), for marking
//! them in the file tree like VS Code does.
//!
//! [`GitStatus::load`] runs `git status` once and keeps, for each changed
//! file, one [`FileStatus`]. Folders aren't listed by git; a folder "has
//! changes" when any changed file is inside it.
//!
//! Untracked folders are reported by git as the folder alone (`new/`), not
//! each file in it (listing them all could be slow): every path inside
//! such a folder counts as untracked.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

/// How a file differs from the last commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileStatus {
    /// Changed (staged or not).
    Modified,
    /// New and staged (`git add`).
    Added,
    /// New, not known to git yet.
    Untracked,
    /// Moved or renamed (staged).
    Renamed,
    /// Deleted (only seen for folders' "has changes"; the file is gone).
    Deleted,
    /// A merge conflict to resolve.
    Conflicted,
}

impl FileStatus {
    /// The letter shown next to the file, as in VS Code and `git status -s`.
    pub fn letter(self) -> char {
        match self {
            FileStatus::Modified => 'M',
            FileStatus::Added => 'A',
            FileStatus::Untracked => 'U',
            FileStatus::Renamed => 'R',
            FileStatus::Deleted => 'D',
            FileStatus::Conflicted => '!',
        }
    }
}

/// The changed files of one repository.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitStatus {
    /// Changed files (full paths) and how they changed.
    files: HashMap<PathBuf, FileStatus>,
    /// Untracked folders: everything inside them is new.
    untracked_folders: Vec<PathBuf>,
    /// Every folder that holds a changed file, up to the repository root.
    changed_folders: HashSet<PathBuf>,
}

impl GitStatus {
    /// Runs `git status` for the repository containing `folder`. `None` if
    /// it isn't in a repository or git isn't installed.
    pub fn load(folder: &Path) -> Option<Self> {
        let top = git(folder, &["rev-parse", "--show-toplevel"])?;
        let top = PathBuf::from(String::from_utf8(top).ok()?.trim_end());
        // `-z`: entries end with NUL and paths aren't quoted. Paths are
        // relative to the repository's top folder.
        let output = git(
            folder,
            &["status", "--porcelain=v1", "-z", "--untracked-files=normal"],
        )?;
        Some(Self::parse(&top, &output))
    }

    /// Reads `git status --porcelain=v1 -z` output for the repository at
    /// `top`.
    pub fn parse(top: &Path, output: &[u8]) -> Self {
        let mut status = GitStatus::default();
        let mut entries = output
            .split(|&byte| byte == 0)
            .filter(|entry| entry.len() > 3);
        while let Some(entry) = entries.next() {
            // "XY path": X is the staged state, Y the unstaged one.
            let (x, y) = (entry[0], entry[1]);
            let relative = String::from_utf8_lossy(&entry[3..]);
            let path = top.join(relative.trim_end_matches('/'));
            let file_status = match (x, y) {
                (b'?', b'?') => FileStatus::Untracked,
                (b'U', _) | (_, b'U') | (b'A', b'A') | (b'D', b'D') => FileStatus::Conflicted,
                (b'R', _) | (b'C', _) => {
                    // A rename is followed by its old path: skip it.
                    entries.next();
                    FileStatus::Renamed
                }
                (b'A', _) => FileStatus::Added,
                (b'D', _) | (_, b'D') => FileStatus::Deleted,
                _ => FileStatus::Modified,
            };
            if file_status == FileStatus::Untracked && relative.ends_with('/') {
                status.untracked_folders.push(path.clone());
            }
            status.add(path, file_status);
        }
        status
    }

    /// Records `path`, and marks its folders as holding a change.
    fn add(&mut self, path: PathBuf, file_status: FileStatus) {
        for folder in path.ancestors().skip(1) {
            if !self.changed_folders.insert(folder.to_path_buf()) {
                break; // Its ancestors are in already.
            }
        }
        self.files.insert(path, file_status);
    }

    /// How the file at `path` changed, if it did.
    pub fn file(&self, path: &Path) -> Option<FileStatus> {
        if let Some(status) = self.files.get(path) {
            return Some(*status);
        }
        self.untracked_folders
            .iter()
            .any(|folder| path.starts_with(folder))
            .then_some(FileStatus::Untracked)
    }

    /// Whether the folder at `path` holds a changed file (at any depth).
    pub fn folder_has_changes(&self, path: &Path) -> bool {
        self.changed_folders.contains(path) || self.file(path).is_some()
    }

    /// Whether nothing changed.
    pub fn is_clean(&self) -> bool {
        self.files.is_empty()
    }

    /// How many files changed (an untracked folder counts once).
    pub fn changed_count(&self) -> usize {
        self.files.len()
    }

    /// The changed files (and untracked folders), sorted by path.
    pub fn files(&self) -> Vec<(PathBuf, FileStatus)> {
        let mut files: Vec<_> = self.files.iter().map(|(path, status)| (path.clone(), *status)).collect();
        files.sort_by(|(a, _), (b, _)| a.cmp(b));
        files
    }
}

/// Runs `git -C folder args...`, returning its output if it succeeded.
fn git(folder: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let output = Command::new("git")
        .arg("-C")
        .arg(folder)
        .args(args)
        .output()
        .ok()?;
    output.status.success().then_some(output.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changed_files_are_listed_in_path_order() {
        let output = b" M src/main.rs\0?? scratch/\0 D gone.rs\0A  a.rs\0";
        let top = Path::new("/repo");
        let files = GitStatus::parse(top, output).files();
        let listed: Vec<_> = files.iter().map(|(path, status)| (path.strip_prefix(top).unwrap().to_str().unwrap(), status.letter())).collect();
        assert_eq!(listed, [("a.rs", 'A'), ("gone.rs", 'D'), ("scratch", 'U'), ("src/main.rs", 'M')]);
    }

    #[test]
    fn porcelain_output_is_parsed() {
        let output =
            b" M src/main.rs\0A  new.rs\0?? scratch/\0R  to.rs\0from.rs\0UU both.rs\0 D gone.rs\0";
        let top = Path::new("/repo");
        let status = GitStatus::parse(top, output);
        assert_eq!(
            status.file(&top.join("src/main.rs")),
            Some(FileStatus::Modified)
        );
        assert_eq!(status.file(&top.join("new.rs")), Some(FileStatus::Added));
        assert_eq!(
            status.file(&top.join("scratch/a/b.txt")),
            Some(FileStatus::Untracked)
        );
        assert_eq!(status.file(&top.join("to.rs")), Some(FileStatus::Renamed));
        assert_eq!(
            status.file(&top.join("from.rs")),
            None,
            "a rename's old path"
        );
        assert_eq!(
            status.file(&top.join("both.rs")),
            Some(FileStatus::Conflicted)
        );
        assert_eq!(status.file(&top.join("README.md")), None);

        assert!(status.folder_has_changes(&top.join("src")));
        assert!(status.folder_has_changes(top));
        assert!(!status.folder_has_changes(&top.join("docs")));
    }

    #[test]
    fn real_repository() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        let git = |args: &[&str]| {
            Command::new("git")
                .arg("-C")
                .arg(&root)
                .args(args)
                .output()
                .unwrap()
        };
        if !git(&["init", "-q"]).status.success() {
            return; // No git on this machine.
        }
        std::fs::write(root.join("kept.txt"), "a").unwrap();
        git(&["add", "kept.txt"]);
        git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-qm",
            "init",
        ]);
        std::fs::write(root.join("kept.txt"), "b").unwrap();
        std::fs::write(root.join("new.txt"), "c").unwrap();

        let status = GitStatus::load(&root).unwrap();
        assert_eq!(
            status.file(&root.join("kept.txt")),
            Some(FileStatus::Modified)
        );
        assert_eq!(
            status.file(&root.join("new.txt")),
            Some(FileStatus::Untracked)
        );
        assert!(!status.is_clean());
    }
}
