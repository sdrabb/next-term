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
}

impl LineChanges {
    /// Compares `current` (the buffer) with `base` (the git version).
    pub fn compute(base: &str, current: &str) -> Self {
        let line_count = current.split('\n').count();
        let mut statuses = vec![LineStatus::Unchanged; line_count];
        let mut deleted_before = vec![false; line_count + 1];

        let diff = TextDiff::from_lines(base, current);
        for operation in diff.ops() {
            let (tag, _old, new) = operation.as_tag_tuple();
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
        }
    }

    /// Status of buffer line `line` (unchanged if out of range).
    pub fn status(&self, line: usize) -> LineStatus {
        self.statuses
            .get(line)
            .copied()
            .unwrap_or(LineStatus::Unchanged)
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
    fn files_outside_git_have_no_head_version() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        std::fs::write(&path, "x").unwrap();
        assert_eq!(git_head_text(&path), None);
    }
}
