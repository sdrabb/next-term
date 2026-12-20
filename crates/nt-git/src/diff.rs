//! One file's diff, split into hunks.
//!
//! `git diff` output for one file is a header (`diff --git ...`, `---`,
//! `+++` lines) followed by hunks, each starting with `@@ -a,b +c,d @@`.
//! The raw text of the header and of each hunk is kept as is: a patch
//! made of the header plus one hunk is exactly what `git apply` needs to
//! stage (or unstage) that hunk alone.

use anyhow::bail;

/// What a diff line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    /// Unchanged, shown for context.
    Context,
    Added,
    Removed,
    /// "\ No newline at end of file".
    NoNewline,
}

/// One line of a hunk, for showing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    /// The line without its leading `+`, `-` or space.
    pub text: String,
    /// Line number in the old version (not for added lines).
    pub old_line: Option<usize>,
    /// Line number in the new version (not for removed lines).
    pub new_line: Option<usize>,
}

/// One hunk: a group of nearby changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    /// The `@@ -a,b +c,d @@ context` line.
    pub header: String,
    pub lines: Vec<DiffLine>,
    /// The hunk's raw text (header included), for building patches.
    raw: String,
}

/// A file's diff.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileDiff {
    /// The raw header lines (before the first hunk), for patches.
    header: String,
    pub hunks: Vec<Hunk>,
    /// Set for binary files, which have no hunks to show.
    pub binary: bool,
}

impl FileDiff {
    /// Reads `git diff` output for one file.
    pub fn parse(text: &str) -> Self {
        let mut diff = FileDiff::default();
        // Line numbers of the next old / new line in the current hunk.
        let (mut old_line, mut new_line) = (0, 0);
        for line in text.split_inclusive('\n') {
            if line.starts_with("@@") {
                (old_line, new_line) = hunk_starts(line);
                diff.hunks.push(Hunk {
                    header: line.trim_end().to_string(),
                    lines: Vec::new(),
                    raw: line.to_string(),
                });
                continue;
            }
            let Some(hunk) = diff.hunks.last_mut() else {
                if line.starts_with("Binary files") || line.starts_with("GIT binary patch") {
                    diff.binary = true;
                }
                diff.header.push_str(line);
                continue;
            };
            hunk.raw.push_str(line);
            let content = line.trim_end_matches('\n').trim_end_matches('\r');
            let (kind, text) = match content.chars().next() {
                Some('+') => (LineKind::Added, &content[1..]),
                Some('-') => (LineKind::Removed, &content[1..]),
                Some('\\') => (LineKind::NoNewline, content),
                Some(' ') => (LineKind::Context, &content[1..]),
                _ => (LineKind::Context, content),
            };
            let (old, new) = match kind {
                LineKind::Context => (Some(old_line), Some(new_line)),
                LineKind::Added => (None, Some(new_line)),
                LineKind::Removed => (Some(old_line), None),
                LineKind::NoNewline => (None, None),
            };
            if old.is_some() {
                old_line += 1;
            }
            if new.is_some() {
                new_line += 1;
            }
            hunk.lines.push(DiffLine {
                kind,
                text: text.to_string(),
                old_line: old,
                new_line: new,
            });
        }
        diff
    }

    /// A patch holding only hunk `index`, for `git apply`.
    pub fn patch_for(&self, index: usize) -> anyhow::Result<String> {
        let Some(hunk) = self.hunks.get(index) else {
            bail!("no hunk {index} in this diff");
        };
        if self.header.is_empty() {
            bail!("this diff has no file header");
        }
        Ok(format!("{}{}", self.header, hunk.raw))
    }

    /// Whether there's nothing to show.
    pub fn is_empty(&self) -> bool {
        self.hunks.is_empty()
    }
}

/// The first old and new line numbers of a hunk, from its `@@ -a,b +c,d @@`
/// header.
fn hunk_starts(header: &str) -> (usize, usize) {
    let mut parts = header.split_whitespace().skip(1);
    let start = |part: Option<&str>| {
        part.and_then(|part| part[1..].split(',').next()?.parse().ok())
            .unwrap_or(1)
    };
    (start(parts.next()), start(parts.next()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIFF: &str = "diff --git a/f.txt b/f.txt
index 1234567..89abcde 100644
--- a/f.txt
+++ b/f.txt
@@ -1,3 +1,3 @@
 one
-two
+TWO
 three
@@ -10,2 +10,3 @@ fn context()
 ten
+ten and a half
 eleven
\\ No newline at end of file
";

    #[test]
    fn hunks_lines_and_numbers() {
        let diff = FileDiff::parse(DIFF);
        assert_eq!(diff.hunks.len(), 2);
        let first = &diff.hunks[0];
        assert_eq!(first.header, "@@ -1,3 +1,3 @@");
        let kinds: Vec<_> = first.lines.iter().map(|line| line.kind).collect();
        assert_eq!(
            kinds,
            vec![
                LineKind::Context,
                LineKind::Removed,
                LineKind::Added,
                LineKind::Context
            ]
        );
        assert_eq!(first.lines[1].text, "two");
        assert_eq!(first.lines[1].old_line, Some(2));
        assert_eq!(first.lines[2].new_line, Some(2));
        let second = &diff.hunks[1];
        assert_eq!(second.lines[1].new_line, Some(11));
        assert_eq!(second.lines[3].kind, LineKind::NoNewline);
        assert!(!diff.binary);
    }

    #[test]
    fn a_patch_has_the_header_and_one_hunk() {
        let diff = FileDiff::parse(DIFF);
        let patch = diff.patch_for(1).unwrap();
        assert!(patch.starts_with("diff --git a/f.txt b/f.txt\n"));
        assert!(patch.contains("@@ -10,2 +10,3 @@"));
        assert!(!patch.contains("-two"));
        assert!(patch.ends_with("\\ No newline at end of file\n"));
        assert!(diff.patch_for(5).is_err());
    }

    #[test]
    fn binary_files_have_no_hunks() {
        let diff = FileDiff::parse(
            "diff --git a/i.png b/i.png\nindex 1..2 100644\nBinary files a/i.png and b/i.png differ\n",
        );
        assert!(diff.binary);
        assert!(diff.is_empty());
    }
}
