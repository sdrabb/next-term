//! Comparing a buffer with the version of the file in git.
//!
//! Two uses:
//! - **Gutter markers**: [`LineChanges`] says, for each line of the buffer,
//!   whether it was added or modified, and where lines were deleted. The
//!   editor draws coloured marks next to the line numbers.
//! - **Diff view**: [`diff_rows`] lists the whole file with deleted lines
//!   put back in, each row marked as unchanged, added or removed, like a
//!   unified diff.
//!
//! The git version comes from running `git show HEAD:<file>` (see
//! [`git_head_text`]). Using the `git` command keeps us compatible with
//! every repository setup git itself supports.

use std::path::Path;
use std::process::Command;

use similar::{DiffTag, TextDiff};

/// How a buffer line differs from the git version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineStatus {
    Unchanged,
    /// Not in the git version.
    Added,
    /// Replaces different lines of the git version.
    Modified,
}

/// Per-line changes of a buffer compared with a base text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineChanges {
    /// One entry per buffer line.
    pub statuses: Vec<LineStatus>,
    /// `deleted_before[i]` is true if lines of the base were deleted just
    /// above buffer line `i` (one extra entry for "after the last line").
    pub deleted_before: Vec<bool>,
    /// The changes as groups of lines, in order (what a click on a gutter
    /// mark shows, reverts or stages).
    pub hunks: Vec<ChangeHunk>,
}

/// One change: buffer lines `new_start..new_start + new_len` stand where
/// the git version had `old_lines` (from its line `old_start`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeHunk {
    /// First buffer line (0-based); for a pure deletion, the line the
    /// deleted lines were above.
    pub new_start: usize,
    /// How many buffer lines (0 for a deletion).
    pub new_len: usize,
    /// First line in the git version (0-based).
    pub old_start: usize,
    /// The git version's lines (without line breaks); empty for an
    /// addition.
    pub old_lines: Vec<String>,
}

impl ChangeHunk {
    /// Whether a gutter mark on buffer line `line` belongs to this change.
    pub fn touches(&self, line: usize) -> bool {
        if self.new_len == 0 {
            line == self.new_start
        } else {
            (self.new_start..self.new_start + self.new_len).contains(&line)
        }
    }

    /// What kind of change it is, for colouring.
    pub fn status(&self) -> LineStatus {
        match (self.old_lines.is_empty(), self.new_len) {
            (true, _) => LineStatus::Added,
            (false, 0) => LineStatus::Unchanged, // A deletion.
            _ => LineStatus::Modified,
        }
    }
}

impl LineChanges {
    /// Compares `current` (the buffer) with `base` (the git version).
    pub fn compute(base: &str, current: &str) -> Self {
        let line_count = current.split('\n').count();
        let mut statuses = vec![LineStatus::Unchanged; line_count];
        let mut deleted_before = vec![false; line_count + 1];

        let base_lines: Vec<&str> = base
            .split_inclusive('\n')
            .map(|line| line.trim_end_matches('\n').trim_end_matches('\r'))
            .collect();
        let mut hunks = Vec::new();
        let diff = TextDiff::from_lines(base, current);
        for operation in diff.ops() {
            let (tag, old, new) = operation.as_tag_tuple();
            if tag != DiffTag::Equal {
                hunks.push(ChangeHunk {
                    new_start: new.start,
                    new_len: new.len(),
                    old_start: old.start,
                    old_lines: base_lines
                        .get(old.clone())
                        .unwrap_or_default()
                        .iter()
                        .map(|line| line.to_string())
                        .collect(),
                });
            }
            match tag {
                DiffTag::Equal => {}
                DiffTag::Insert => mark(&mut statuses, new, LineStatus::Added),
                DiffTag::Replace => mark(&mut statuses, new, LineStatus::Modified),
                DiffTag::Delete => {
                    if let Some(slot) = deleted_before.get_mut(new.start) {
                        *slot = true;
                    }
                }
            }
        }
        Self {
            statuses,
            deleted_before,
            hunks,
        }
    }

    /// The change a gutter mark on buffer line `line` shows, by index.
    pub fn hunk_at(&self, line: usize) -> Option<usize> {
        self.hunks.iter().position(|hunk| hunk.touches(line))
    }

    /// The change of git lines `old_start..old_start + old_len`, or what
    /// became of it: these lines stay the same while the buffer is edited.
    pub fn hunk_of(&self, old_start: usize, old_len: usize) -> Option<usize> {
        let same = |hunk: &ChangeHunk| hunk.old_start == old_start && hunk.old_lines.len() == old_len;
        let meets = |hunk: &ChangeHunk| {
            hunk.old_start <= old_start + old_len && old_start <= hunk.old_start + hunk.old_lines.len()
        };
        self.hunks.iter().position(same).or_else(|| self.hunks.iter().position(meets))
    }

    /// Status of buffer line `line` (unchanged if out of range).
    pub fn status(&self, line: usize) -> LineStatus {
        self.statuses
            .get(line)
            .copied()
            .unwrap_or(LineStatus::Unchanged)
    }

    /// Which line of the git version buffer line `line` is (both from 0), or
    /// `None` if it was added or modified.
    pub fn old_line(&self, line: usize) -> Option<usize> {
        // The last change that starts at the line or above it.
        let after = self.hunks.partition_point(|hunk| hunk.new_start <= line);
        let Some(hunk) = after.checked_sub(1).map(|index| &self.hunks[index]) else { return Some(line) };
        let below = line.checked_sub(hunk.new_start + hunk.new_len)?;
        Some(hunk.old_start + hunk.old_lines.len() + below)
    }

    /// Whether base lines were deleted just above buffer line `line`.
    pub fn has_deletion_before(&self, line: usize) -> bool {
        self.deleted_before.get(line).copied().unwrap_or(false)
    }

    /// True if nothing differs.
    pub fn is_empty(&self) -> bool {
        self.statuses
            .iter()
            .all(|status| *status == LineStatus::Unchanged)
            && !self.deleted_before.iter().any(|deleted| *deleted)
    }
}

fn mark(statuses: &mut [LineStatus], lines: std::ops::Range<usize>, status: LineStatus) {
    for line in lines {
        if let Some(slot) = statuses.get_mut(line) {
            *slot = status;
        }
    }
}

/// What a row of the diff view shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffRowKind {
    Unchanged,
    Added,
    Removed,
}

/// One row of the diff view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffRow {
    pub kind: DiffRowKind,
    /// Line number in the git version (1-based), if the row exists there.
    pub old_line: Option<usize>,
    /// Line number in the buffer (1-based), if the row exists there.
    pub new_line: Option<usize>,
    /// The line's text, without its line ending.
    pub text: String,
}

/// The whole file as a unified diff: every line, with removed lines shown
/// where they used to be.
pub fn diff_rows(base: &str, current: &str) -> Vec<DiffRow> {
    let diff = TextDiff::from_lines(base, current);
    diff.iter_all_changes()
        .map(|change| {
            let kind = match change.tag() {
                similar::ChangeTag::Equal => DiffRowKind::Unchanged,
                similar::ChangeTag::Insert => DiffRowKind::Added,
                similar::ChangeTag::Delete => DiffRowKind::Removed,
            };
            let text = change.value().trim_end_matches('\n').trim_end_matches('\r');
            DiffRow {
                kind,
                old_line: change.old_index().map(|index| index + 1),
                new_line: change.new_index().map(|index| index + 1),
                text: text.to_string(),
            }
        })
        .collect()
}

/// The text of `path` as of the last commit (`HEAD`), or `None` if the file
/// isn't in a git repository, isn't committed yet, or git isn't installed.
pub fn git_head_text(path: &Path) -> Option<String> {
    let folder = path.parent()?;
    let file_name = path.file_name()?.to_str()?;
    if let Some(text) = committed_text(folder, file_name) {
        return Some(text);
    }
    // Not in HEAD: a file git doesn't know yet (or a repository without
    // commits) is all new, so it's compared with nothing. An ignored file,
    // or one outside a repository, has no git version.
    let quiet = |args: &[&str]| {
        Command::new("git")
            .arg("-C")
            .arg(folder)
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    };
    let in_repository = quiet(&["rev-parse", "--is-inside-work-tree"]);
    (in_repository && !quiet(&["check-ignore", "-q", "--", file_name])).then(String::new)
}

/// The file's text in HEAD, if it's there.
fn committed_text(folder: &Path, file_name: &str) -> Option<String> {
    // `HEAD:./name` resolves `name` relative to the folder git runs in.
    let output = Command::new("git")
        .arg("-C")
        .arg(folder)
        .arg("show")
        .arg(format!("HEAD:./{file_name}"))
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_found_in_the_git_version() {
        let old_lines = |base: &str, current: &str| {
            let changes = LineChanges::compute(base, current);
            (0..current.split('\n').count()).map(|line| changes.old_line(line)).collect::<Vec<_>>()
        };
        assert_eq!(old_lines("a\nb\n", "a\nb\n"), [Some(0), Some(1), Some(2)]);
        assert_eq!(old_lines("a\nb\nc\n", "new\na\nB\nc\n"), [None, Some(0), None, Some(2), Some(3)]);
        // Deleted lines: what's below has moved up.
        assert_eq!(old_lines("a\nb\nc\nd\n", "a\nd\n"), [Some(0), Some(3), Some(4)]);
        assert_eq!(old_lines("a\nb\n", "b\n"), [Some(1), Some(2)]);
        assert_eq!(old_lines("", "a\n"), [None, Some(0)]);
    }

    #[test]
    fn a_change_is_found_again_after_edits() {
        let base = "a\nb\nc\nd\ne\n";
        let before = LineChanges::compute(base, "a\nB\nc\nd\nE\n");
        let (start, len) = (before.hunks[1].old_start, before.hunks[1].old_lines.len());
        // A line added above it, and the other change undone.
        let after = LineChanges::compute(base, "new\na\nb\nc\nd\nE\n");
        assert_eq!(after.hunk_of(start, len), Some(1));
        assert_eq!(after.hunks[1].new_start, 5);
        // It grew, then it was undone.
        assert_eq!(LineChanges::compute(base, "a\nb\nc\nD\nE\n").hunk_of(start, len), Some(0));
        assert_eq!(LineChanges::compute(base, "A\nb\nc\nd\ne\n").hunk_of(start, len), None);
    }

    #[test]
    fn line_changes_mark_added_modified_and_deleted() {
        let base = "a\nb\nc\nd\n";
        let current = "a\nB\nc\nnew\n";
        // b -> B (modified), d deleted and "new" added (a replace).
        let changes = LineChanges::compute(base, current);
        assert_eq!(changes.status(0), LineStatus::Unchanged);
        assert_eq!(changes.status(1), LineStatus::Modified);
        assert_eq!(changes.status(3), LineStatus::Modified);

        let changes = LineChanges::compute("a\nb\nc\n", "a\nc\n");
        assert!(changes.has_deletion_before(1));
        assert!(!changes.is_empty());

        let changes = LineChanges::compute("a\n", "a\nb\n");
        assert_eq!(changes.status(1), LineStatus::Added);
    }

    #[test]
    fn diff_rows_include_removed_lines() {
        let rows = diff_rows("a\nold\nc\n", "a\nnew\nc\n");
        let kinds: Vec<_> = rows
            .iter()
            .map(|row| (row.kind, row.text.as_str()))
            .collect();
        assert_eq!(
            kinds,
            vec![
                (DiffRowKind::Unchanged, "a"),
                (DiffRowKind::Removed, "old"),
                (DiffRowKind::Added, "new"),
                (DiffRowKind::Unchanged, "c"),
            ]
        );
        assert_eq!(rows[1].old_line, Some(2));
        assert_eq!(rows[2].new_line, Some(2));
    }

    #[test]
    fn hunks_hold_the_old_lines() {
        let base = "a\nb\nc\nd\ne\n";
        let current = "a\nB\nc\ne\nnew\n";
        let changes = LineChanges::compute(base, current);
        let hunks = &changes.hunks;
        assert_eq!(hunks.len(), 3, "{hunks:?}");
        // b -> B
        assert_eq!((hunks[0].new_start, hunks[0].new_len), (1, 1));
        assert_eq!(hunks[0].old_lines, ["b"]);
        assert_eq!(hunks[0].status(), LineStatus::Modified);
        // d deleted above "e" (line 3)
        assert_eq!((hunks[1].new_start, hunks[1].new_len), (3, 0));
        assert_eq!(hunks[1].old_lines, ["d"]);
        assert_eq!(changes.hunk_at(3), Some(1));
        // "new" added
        assert_eq!(hunks[2].old_lines, Vec::<String>::new());
        assert_eq!(hunks[2].status(), LineStatus::Added);
        assert_eq!(changes.hunk_at(4), Some(2));
        assert_eq!(changes.hunk_at(0), None);
    }

    #[test]
    fn files_outside_git_have_no_head_version() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        std::fs::write(&path, "x").unwrap();
        assert_eq!(git_head_text(&path), None);
    }

    #[test]
    fn new_files_in_git_are_all_added() {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            Command::new("git").arg("-C").arg(dir.path()).args(args).output().unwrap()
        };
        git(&["init", "-q"]);
        std::fs::write(dir.path().join(".gitignore"), "skip.txt\n").unwrap();
        std::fs::write(dir.path().join("new.txt"), "x\n").unwrap();
        std::fs::write(dir.path().join("skip.txt"), "x\n").unwrap();
        assert_eq!(git_head_text(&dir.path().join("new.txt")).as_deref(), Some(""));
        assert_eq!(git_head_text(&dir.path().join("skip.txt")), None);
        let changes = LineChanges::compute("", "x\ny\n");
        assert_eq!(changes.status(0), LineStatus::Added);
    }
}
