//! One file's diff, split into hunks.
//!
//! `git diff` output for one file is a header (`diff --git ...`, `---`,
//! `+++` lines) followed by hunks, each starting with `@@ -a,b +c,d @@`.
//! The raw text of the header and of each hunk is kept as is: a patch
//! made of the header plus one hunk is exactly what `git apply` needs to
//! stage (or unstage) that hunk alone.
//!
//! To stage only *some lines* of a hunk, [`FileDiff::patch_for_lines`]
//! rewrites the hunk so the other lines change nothing (the technique of
//! `git add -p`'s line editing and git-cola).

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

    /// A patch holding only the chosen `lines` (indexes into hunk
    /// `index`'s [`Hunk::lines`]) of hunk `index`.
    ///
    /// `reverse` says how the patch will be applied:
    /// - `false` (staging: applied forwards onto the old side, the index):
    ///   unchosen added lines are dropped, unchosen removed lines become
    ///   context (they stay, as in the old side);
    /// - `true` (unstaging or discarding: applied in reverse onto the new
    ///   side): unchosen added lines become context (they stay, as in the
    ///   new side), unchosen removed lines are dropped.
    ///
    /// Fails if none of the chosen lines is an added or removed line.
    pub fn patch_for_lines(
        &self,
        index: usize,
        lines: &[usize],
        reverse: bool,
    ) -> anyhow::Result<String> {
        let Some(hunk) = self.hunks.get(index) else {
            bail!("no hunk {index} in this diff");
        };
        if self.header.is_empty() {
            bail!("this diff has no file header");
        }
        // The raw lines after the `@@` header, one per `hunk.lines` entry.
        let raw_lines: Vec<&str> = hunk.raw.split_inclusive('\n').skip(1).collect();
        let mut body = String::new();
        let (mut old_count, mut new_count) = (0, 0);
        let mut changes = 0;
        // Whether the last line was kept (a "\ No newline" marker belongs
        // to the line before it, and goes where that line goes).
        let mut kept_previous = false;
        for (position, (line, raw)) in hunk.lines.iter().zip(&raw_lines).enumerate() {
            let chosen = lines.contains(&position);
            let rest = raw.get(1..).unwrap_or("");
            let rewritten = match (line.kind, chosen, reverse) {
                (LineKind::Context, _, _) => Some(raw.to_string()),
                (LineKind::NoNewline, _, _) => kept_previous.then(|| raw.to_string()),
                // Chosen changes stay changes.
                (LineKind::Added | LineKind::Removed, true, _) => {
                    changes += 1;
                    Some(raw.to_string())
                }
                // Unchosen lines that exist on the side the patch applies to
                // become context; the others are left out.
                (LineKind::Removed, false, false) | (LineKind::Added, false, true) => {
                    Some(format!(" {rest}"))
                }
                (LineKind::Added, false, false) | (LineKind::Removed, false, true) => None,
            };
            if line.kind != LineKind::NoNewline {
                kept_previous = rewritten.is_some();
            }
            let Some(text) = rewritten else { continue };
            match text.chars().next() {
                Some('+') => new_count += 1,
                Some('-') => old_count += 1,
                Some('\\') => {}
                _ => {
                    old_count += 1;
                    new_count += 1;
                }
            }
            body.push_str(&text);
            if !text.ends_with('\n') {
                body.push('\n');
            }
        }
        if changes == 0 {
            bail!("no added or removed line selected");
        }
        let (old_start, new_start) = hunk_starts(&hunk.header);
        // An empty side starts one line earlier ("-0,0" for a new file).
        let start = |start: usize, count: usize| {
            if count == 0 {
                start.saturating_sub(1)
            } else {
                start
            }
        };
        Ok(format!(
            "{}@@ -{},{} +{},{} @@\n{}",
            self.header,
            start(old_start, old_count),
            old_count,
            start(new_start, new_count),
            new_count,
            body
        ))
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
    fn line_patches_keep_only_the_chosen_changes() {
        let diff = FileDiff::parse(DIFF);
        // Hunk 0: " one", "-two", "+TWO", " three". Stage only the removal:
        // "TWO" isn't added, "two" goes.
        let patch = diff.patch_for_lines(0, &[1], false).unwrap();
        assert!(
            patch.ends_with("@@ -1,3 +1,2 @@\n one\n-two\n three\n"),
            "{patch}"
        );
        // Stage only the addition: "two" stays (as context), "TWO" is added.
        let patch = diff.patch_for_lines(0, &[2], false).unwrap();
        assert!(
            patch.ends_with("@@ -1,3 +1,4 @@\n one\n two\n+TWO\n three\n"),
            "{patch}"
        );
        // Unstaging the addition (reverse): "two" isn't on the new side.
        let patch = diff.patch_for_lines(0, &[2], true).unwrap();
        assert!(
            patch.ends_with("@@ -1,2 +1,3 @@\n one\n+TWO\n three\n"),
            "{patch}"
        );
        // Only context chosen: nothing to do.
        assert!(diff.patch_for_lines(0, &[0, 3], false).is_err());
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
