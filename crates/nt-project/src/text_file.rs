//! Reading a file for display in the viewer.
//!
//! The viewer shows a file as a list of lines and draws only those on
//! screen, so even very long files scroll smoothly. This module reads the
//! file and prepares those lines; it refuses files it can't sensibly show
//! (binary data, or files too big to hold in memory comfortably).

use std::path::{Path, PathBuf};

use anyhow::{Context as _, bail};

/// Files bigger than this aren't opened (64 MiB).
pub const MAX_FILE_SIZE: u64 = 64 * 1024 * 1024;

/// How many columns a tab character takes when displayed.
pub const TAB_WIDTH: usize = 4;

/// How many leading bytes are checked when deciding if a file is binary.
const BINARY_CHECK_LENGTH: usize = 8192;

/// A text file's lines, ready to display.
#[derive(Debug, Clone)]
pub struct TextFile {
    /// Where it was read from.
    pub path: PathBuf,
    /// The lines, without line endings, with tabs expanded to spaces.
    pub lines: Vec<String>,
}

impl TextFile {
    /// Reads `path`. Fails for missing files, binary files, and files over
    /// [`MAX_FILE_SIZE`], with a message suitable for showing to the user.
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let size = std::fs::metadata(path)
            .with_context(|| format!("reading {}", path.display()))?
            .len();
        if size > MAX_FILE_SIZE {
            bail!(
                "{} is too large to show ({} MiB; the limit is {} MiB)",
                path.display(),
                size / 1024 / 1024,
                MAX_FILE_SIZE / 1024 / 1024
            );
        }

        let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        // Text files practically never contain a zero byte; binaries do.
        let head = &bytes[..bytes.len().min(BINARY_CHECK_LENGTH)];
        if head.contains(&0) {
            bail!("{} looks like a binary file", path.display());
        }

        // Invalid UTF-8 is shown with replacement characters, not refused.
        let text = String::from_utf8_lossy(&bytes);
        // `lines()` handles both "\n" and "\r\n" endings.
        let lines = text.lines().map(expand_tabs).collect();
        Ok(Self {
            path: path.to_path_buf(),
            lines,
        })
    }
}

/// Replaces each tab with spaces up to the next tab stop, so code indented
/// with tabs lines up the way editors show it.
fn expand_tabs(line: &str) -> String {
    if !line.contains('\t') {
        return line.to_string();
    }
    let mut out = String::with_capacity(line.len() + TAB_WIDTH);
    let mut column = 0;
    for ch in line.chars() {
        if ch == '\t' {
            let spaces = TAB_WIDTH - column % TAB_WIDTH;
            out.extend(std::iter::repeat_n(' ', spaces));
            column += spaces;
        } else {
            out.push(ch);
            column += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_lines_and_expands_tabs() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        std::fs::write(&path, "one\r\n\ttwo\nab\tc\n").unwrap();
        let file = TextFile::load(&path).unwrap();
        assert_eq!(file.lines, vec!["one", "    two", "ab  c"]);
    }

    #[test]
    fn refuses_binary_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin");
        std::fs::write(&path, [0x7f, b'E', b'L', b'F', 0, 1, 2]).unwrap();
        let error = TextFile::load(&path).unwrap_err();
        assert!(error.to_string().contains("binary"));
    }
}
