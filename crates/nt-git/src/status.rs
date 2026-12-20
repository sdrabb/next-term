//! Which files changed, split like git-cola: **unstaged** (working tree vs
//! the index, plus untracked files) and **staged** (the index vs the last
//! commit). A file can be in both lists when only part of it is staged.
//!
//! Read from `git status --porcelain=v1 -z`: one entry per file, "XY path",
//! where X is the staged state and Y the unstaged one.

/// How a file changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Modified,
    Added,
    Deleted,
    Renamed,
    Copied,
    /// Type changed (e.g. file -> symlink).
    TypeChanged,
    /// New, not known to git yet.
    Untracked,
    /// Both sides of a merge changed it: resolve, then stage.
    Conflicted,
}

impl ChangeKind {
    /// One letter for lists, as in `git status -s` (untracked: "?").
    pub fn letter(self) -> char {
        match self {
            ChangeKind::Modified => 'M',
            ChangeKind::Added => 'A',
            ChangeKind::Deleted => 'D',
            ChangeKind::Renamed => 'R',
            ChangeKind::Copied => 'C',
            ChangeKind::TypeChanged => 'T',
            ChangeKind::Untracked => '?',
            ChangeKind::Conflicted => '!',
        }
    }

    /// From one status column letter; `None` for "unchanged".
    fn from_letter(letter: u8) -> Option<Self> {
        Some(match letter {
            b'M' => ChangeKind::Modified,
            b'A' => ChangeKind::Added,
            b'D' => ChangeKind::Deleted,
            b'R' => ChangeKind::Renamed,
            b'C' => ChangeKind::Copied,
            b'T' => ChangeKind::TypeChanged,
            _ => return None,
        })
    }
}

/// One changed file in a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    /// Path relative to the repository's top folder.
    pub path: String,
    pub kind: ChangeKind,
    /// For a rename or copy: where it came from.
    pub old_path: Option<String>,
}

/// The changed files, as two lists.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    /// Changes not staged yet (including untracked and conflicted files).
    pub unstaged: Vec<FileEntry>,
    /// Changes staged for the next commit.
    pub staged: Vec<FileEntry>,
}

impl Status {
    /// Reads `git status --porcelain=v1 -z` output.
    pub fn parse(output: &[u8]) -> Self {
        let mut status = Status::default();
        let mut entries = output
            .split(|&byte| byte == 0)
            .filter(|entry| entry.len() > 3);
        while let Some(entry) = entries.next() {
            let (x, y) = (entry[0], entry[1]);
            let path = String::from_utf8_lossy(&entry[3..]).into_owned();
            // A rename or copy is followed by its old path.
            let old_path = matches!(x, b'R' | b'C')
                .then(|| entries.next())
                .flatten()
                .map(|old| String::from_utf8_lossy(old).into_owned());

            let conflicted = matches!((x, y), (b'U', _) | (_, b'U') | (b'A', b'A') | (b'D', b'D'));
            if conflicted {
                status.unstaged.push(FileEntry {
                    path,
                    kind: ChangeKind::Conflicted,
                    old_path: None,
                });
                continue;
            }
            if (x, y) == (b'?', b'?') {
                status.unstaged.push(FileEntry {
                    path,
                    kind: ChangeKind::Untracked,
                    old_path: None,
                });
                continue;
            }
            if let Some(kind) = ChangeKind::from_letter(x) {
                status.staged.push(FileEntry {
                    path: path.clone(),
                    kind,
                    old_path: old_path.clone(),
                });
            }
            if let Some(kind) = ChangeKind::from_letter(y) {
                status.unstaged.push(FileEntry {
                    path,
                    kind,
                    old_path: None,
                });
            }
        }
        status.unstaged.sort_by(|a, b| a.path.cmp(&b.path));
        status.staged.sort_by(|a, b| a.path.cmp(&b.path));
        status
    }

    /// Whether nothing changed.
    pub fn is_clean(&self) -> bool {
        self.unstaged.is_empty() && self.staged.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn porcelain_output_splits_into_staged_and_unstaged() {
        let output =
            b"MM both.rs\0A  added.rs\0 D gone.rs\0?? new.txt\0R  to.rs\0from.rs\0UU conflict.rs\0";
        let status = Status::parse(output);
        let names = |entries: &[FileEntry]| {
            entries
                .iter()
                .map(|entry| (entry.path.clone(), entry.kind.letter()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(&status.staged),
            vec![
                ("added.rs".to_string(), 'A'),
                ("both.rs".to_string(), 'M'),
                ("to.rs".to_string(), 'R'),
            ]
        );
        assert_eq!(
            names(&status.unstaged),
            vec![
                ("both.rs".to_string(), 'M'),
                ("conflict.rs".to_string(), '!'),
                ("gone.rs".to_string(), 'D'),
                ("new.txt".to_string(), '?'),
            ]
        );
        let renamed = status
            .staged
            .iter()
            .find(|entry| entry.path == "to.rs")
            .unwrap();
        assert_eq!(renamed.old_path.as_deref(), Some("from.rs"));
        assert!(!status.is_clean());
    }
}
