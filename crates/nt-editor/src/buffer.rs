//! The text of an open file.
//!
//! Text is kept in a *rope* (`ropey::Rope`): a tree of small chunks rather
//! than one big string. Inserting or deleting anywhere costs about the same
//! in a 10-line file and a 1-million-line file, and copying a rope (used for
//! undo snapshots) shares the chunks instead of duplicating them.
//!
//! Positions are counted in `char`s (Unicode scalar values), which is what
//! ropey uses. Lines end with `\n`; a `\r` before it (Windows line endings)
//! is kept in the text, so saving preserves the file's line endings, but is
//! hidden from line contents and cursor movement.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, bail};
use ropey::Rope;

use crate::reload::DiskStamp;

/// Files bigger than this aren't opened (64 MiB).
pub const MAX_FILE_SIZE: u64 = 200 * 1024 * 1024;

/// How many leading bytes are checked when deciding if a file is binary.
const BINARY_CHECK_LENGTH: usize = 8192;

/// The text of one file, and whether it has unsaved changes.
#[derive(Debug, Clone)]
pub struct Buffer {
    text: Rope,
    path: PathBuf,
    /// Increases on every change; lets the UI notice it must re-highlight.
    version: u64,
    /// `version` at the last save (or load).
    saved_version: u64,
    /// The file as it was when last read or written, to notice when
    /// another program changes it.
    disk: Option<DiskStamp>,
}

impl Buffer {
    /// Reads `path`. Fails for binary files and files over
    /// [`MAX_FILE_SIZE`], with a message fit for the user. A missing file
    /// gives an empty buffer, created on first save (like `vim newfile`).
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        // Before reading: a write meanwhile then counts as a change.
        let disk = DiskStamp::of(path);
        let text = if path.exists() {
            let size = std::fs::metadata(path)
                .with_context(|| format!("reading {}", path.display()))?
                .len();
            if size > MAX_FILE_SIZE {
                bail!(
                    "{} is too large to open ({} MiB; the limit is {} MiB)",
                    path.display(),
                    size / 1024 / 1024,
                    MAX_FILE_SIZE / 1024 / 1024
                );
            }
            let bytes =
                std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
            // Text files practically never contain a zero byte; binaries do.
            if bytes[..bytes.len().min(BINARY_CHECK_LENGTH)].contains(&0) {
                bail!("{} looks like a binary file", path.display());
            }
            match String::from_utf8(bytes) {
                Ok(text) => Rope::from_str(&text),
                Err(_) => bail!(
                    "{} isn't valid UTF-8 text; opening it could corrupt it on save",
                    path.display()
                ),
            }
        } else {
            Rope::new()
        };
        Ok(Self { disk, ..Self::from_rope(text, path.to_path_buf()) })
    }

    /// A buffer with the given text, as if loaded from `path`. Mostly for tests.
    pub fn from_text(text: &str, path: impl Into<PathBuf>) -> Self {
        Self::from_rope(Rope::from_str(text), path.into())
    }

    fn from_rope(text: Rope, path: PathBuf) -> Self {
        Self {
            text,
            path,
            version: 0,
            saved_version: 0,
            disk: None,
        }
    }

    /// Writes the text back to the file.
    pub fn save(&mut self) -> anyhow::Result<()> {
        let mut file = std::fs::File::create(&self.path)
            .with_context(|| format!("writing {}", self.path.display()))?;
        self.text
            .write_to(&mut file)
            .with_context(|| format!("writing {}", self.path.display()))?;
        self.saved_version = self.version;
        self.disk = DiskStamp::of(&self.path);
        Ok(())
    }

    /// The file as it was when last read or written here.
    pub fn disk_stamp(&self) -> Option<DiskStamp> {
        self.disk
    }

    /// Whether another program changed the file's text since it was read
    /// or written here. (Not if it only has a new date, or is gone.)
    pub fn changed_on_disk(&self) -> bool {
        match DiskStamp::of(&self.path) {
            None => false,
            now if now == self.disk => false,
            _ => std::fs::read(&self.path).is_ok_and(|bytes| self.text != *String::from_utf8_lossy(&bytes)),
        }
    }

    /// Takes in the version of the file in `fresh`, as saved.
    pub(crate) fn take_from_disk(&mut self, fresh: Buffer) {
        if self.text != fresh.text {
            self.set_rope(fresh.text);
        }
        self.saved_version = self.version;
        self.disk = fresh.disk;
    }

    /// The file this buffer belongs to.
    /// Points the buffer at a new path (the file was renamed or moved);
    /// saving writes there from now on.
    pub fn set_path(&mut self, path: impl Into<PathBuf>) {
        self.path = path.into();
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The whole text.
    pub fn rope(&self) -> &Rope {
        &self.text
    }

    /// Replaces the whole text (used by undo/redo).
    pub(crate) fn set_rope(&mut self, text: Rope) {
        self.text = text;
        self.version += 1;
    }

    /// Changes whenever the text changes.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// True if there are changes since the last save.
    pub fn is_modified(&self) -> bool {
        self.version != self.saved_version
    }

    /// Number of lines. An empty file, or one ending in a newline, still
    /// counts the (empty) last line, as editors show it.
    pub fn line_count(&self) -> usize {
        self.text.len_lines()
    }

    /// Line `index` without its line ending.
    pub fn line(&self, index: usize) -> String {
        if index >= self.line_count() {
            return String::new();
        }
        let mut line = self.text.line(index).to_string();
        if line.ends_with('\n') {
            line.pop();
        }
        if line.ends_with('\r') {
            line.pop();
        }
        line
    }

    /// Length of line `index` in chars, without its line ending.
    pub fn line_len(&self, index: usize) -> usize {
        if index >= self.line_count() {
            return 0;
        }
        let line = self.text.line(index);
        let mut length = line.len_chars();
        if length > 0 && line.char(length - 1) == '\n' {
            length -= 1;
        }
        if length > 0 && line.char(length - 1) == '\r' {
            length -= 1;
        }
        length
    }

    /// Char index of the start of line `index` (or the end of the text).
    pub fn line_start(&self, index: usize) -> usize {
        if index >= self.line_count() {
            self.text.len_chars()
        } else {
            self.text.line_to_char(index)
        }
    }

    /// Total length in chars.
    pub fn len_chars(&self) -> usize {
        self.text.len_chars()
    }

    /// The char at `index`, if any.
    pub fn char_at(&self, index: usize) -> Option<char> {
        (index < self.text.len_chars()).then(|| self.text.char(index))
    }

    /// The line containing char `index`.
    pub fn char_to_line(&self, index: usize) -> usize {
        self.text.char_to_line(index.min(self.text.len_chars()))
    }

    /// Text between two char indices.
    pub fn slice(&self, start: usize, end: usize) -> String {
        let end = end.min(self.len_chars());
        let start = start.min(end);
        self.text.slice(start..end).to_string()
    }

    /// Inserts `text` at char `index`.
    pub fn insert(&mut self, index: usize, text: &str) {
        if text.is_empty() {
            return;
        }
        self.text.insert(index.min(self.len_chars()), text);
        self.version += 1;
    }

    /// Removes the chars in `start..end`.
    pub fn remove(&mut self, start: usize, end: usize) {
        let end = end.min(self.len_chars());
        if start >= end {
            return;
        }
        self.text.remove(start..end);
        self.version += 1;
    }

    /// The whole text as a string (for highlighting and diffing).
    pub fn to_text(&self) -> String {
        self.text.to_string()
    }

    /// Whether the file indents with tabs (any line starting with one).
    pub fn uses_tabs(&self) -> bool {
        self.text
            .lines()
            .take(1000)
            .any(|line| line.chars().next() == Some('\t'))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_hide_line_endings() {
        let buffer = Buffer::from_text("one\r\ntwo\n", "x");
        assert_eq!(buffer.line_count(), 3);
        assert_eq!(buffer.line(0), "one");
        assert_eq!(buffer.line_len(0), 3);
        assert_eq!(buffer.line(2), "");
    }

    #[test]
    fn edits_mark_the_buffer_modified_until_saved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        std::fs::write(&path, "hello\r\n").unwrap();

        let mut buffer = Buffer::open(&path).unwrap();
        assert!(!buffer.is_modified());
        buffer.insert(5, " world");
        assert!(buffer.is_modified());
        buffer.save().unwrap();
        assert!(!buffer.is_modified());
        // The Windows line ending survives the round trip.
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello world\r\n");
    }

    #[test]
    fn missing_files_open_empty() {
        let dir = tempfile::tempdir().unwrap();
        let buffer = Buffer::open(&dir.path().join("new.txt")).unwrap();
        assert_eq!(buffer.len_chars(), 0);
    }

    #[test]
    fn binary_files_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin");
        std::fs::write(&path, [1, 0, 2]).unwrap();
        assert!(Buffer::open(&path).is_err());
    }
}
