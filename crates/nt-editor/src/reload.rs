//! Noticing that an open file changed on disk (an AI agent, a `git
//! checkout`, a formatter wrote it), and taking the new version in without
//! losing one's place.

use std::path::Path;
use std::time::{Duration, SystemTime};

use ropey::Rope;

use crate::buffer::Buffer;

/// A file written less than this ago may still be being written.
const SETTLE_TIME: Duration = Duration::from_millis(150);

/// What tells one version of a file on disk from the next, without reading
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskStamp {
    modified: Option<SystemTime>,
    size: u64,
    /// Programs often write a new file and rename it over the old one.
    inode: u64,
}

impl DiskStamp {
    /// The file's stamp now; `None` if there's no such file.
    pub fn of(path: &Path) -> Option<Self> {
        let metadata = std::fs::metadata(path).ok().filter(std::fs::Metadata::is_file)?;
        #[cfg(unix)]
        let inode = std::os::unix::fs::MetadataExt::ino(&metadata);
        #[cfg(not(unix))]
        let inode = 0;
        Some(Self { modified: metadata.modified().ok(), size: metadata.len(), inode })
    }

    /// Whether the last write was long enough ago to be complete.
    pub fn is_settled(&self) -> bool {
        // A time in the future (a clock that was set back) counts as such.
        self.modified.and_then(|time| time.elapsed().ok()).is_none_or(|ago| ago >= SETTLE_TIME)
    }
}

/// Where the lines of a text went in its new version: the ones before the
/// change stayed, the ones after it moved by as much as it grew or shrank.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LineShift {
    /// Lines at the start that are the same.
    same_before: usize,
    /// The first line after the change, in the old and in the new version.
    old_after: usize,
    new_after: usize,
}

impl LineShift {
    pub fn between(old: &Rope, new: &Rope) -> Self {
        let (old_count, new_count) = (old.len_lines(), new.len_lines());
        let shorter = old_count.min(new_count);
        let same_before = old.lines().zip(new.lines()).take_while(|(a, b)| a == b).count();
        let same_after = old
            .lines_at(old_count)
            .reversed()
            .zip(new.lines_at(new_count).reversed())
            .take(shorter - same_before)
            .take_while(|(a, b)| a == b)
            .count();
        Self { same_before, old_after: old_count - same_after, new_after: new_count - same_after }
    }

    /// Where old line `line` is now. A line that changed: about there.
    pub fn apply(&self, line: usize) -> usize {
        if line < self.same_before {
            line
        } else if line >= self.old_after {
            line - self.old_after + self.new_after
        } else {
            line.min(self.new_after.saturating_sub(1)).max(self.same_before)
        }
    }
}

/// A file's new version, read and ready to be taken in by an editor.
#[derive(Debug, Clone)]
pub struct Reload {
    pub(crate) buffer: Buffer,
    pub(crate) shift: LineShift,
    /// The text is the one the editor has: only the file's date is new.
    pub(crate) same: bool,
}

impl Reload {
    /// Reads the file of `buffer` again. `None` if there's nothing to take
    /// in now: it's gone, isn't text any more, or is still being written.
    pub fn read(buffer: &Buffer) -> Option<Self> {
        let before = DiskStamp::of(buffer.path())?;
        if !before.is_settled() {
            return None;
        }
        let fresh = Buffer::open(buffer.path()).ok()?;
        // Written to while it was read: the next look will tell.
        if DiskStamp::of(buffer.path()) != Some(before) || fresh.disk_stamp() != Some(before) {
            return None;
        }
        let same = fresh.rope() == buffer.rope();
        let shift = if same { LineShift::default() } else { LineShift::between(buffer.rope(), fresh.rope()) };
        Some(Self { buffer: fresh, shift, same })
    }

    pub fn is_same_text(&self) -> bool {
        self.same
    }

    pub fn shift(&self) -> LineShift {
        self.shift
    }

    pub fn stamp(&self) -> Option<DiskStamp> {
        self.buffer.disk_stamp()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Editor, Position};

    fn shift(old: &str, new: &str) -> LineShift {
        LineShift::between(&Rope::from_str(old), &Rope::from_str(new))
    }

    #[test]
    fn lines_after_a_change_move_with_it() {
        let added = shift("a\nb\nc\n", "a\nnew\nnew\nb\nc\n");
        assert_eq!([0, 1, 2].map(|line| added.apply(line)), [0, 3, 4]);
        let removed = shift("a\nb\nc\nd\n", "a\nd\n");
        assert_eq!([0, 1, 2, 3].map(|line| removed.apply(line)), [0, 1, 1, 1]);
        let changed = shift("a\nb\nc\n", "a\nB\nc\n");
        assert_eq!([0, 1, 2].map(|line| changed.apply(line)), [0, 1, 2]);
        // Nothing in common, and emptied files.
        assert_eq!(shift("a\nb", "x").apply(1), 0);
        assert_eq!(shift("a\nb\n", "").apply(1), 0);
        assert!(shift("", "a\nb\n").apply(0) <= 2);
        // Repeated lines aren't counted from both ends.
        assert!(shift("a\na\na\n", "a\na\n").apply(3) <= 2);
    }

    /// A file with `text`, as if written a while ago.
    fn file(name: &str, text: &str) -> std::path::PathBuf {
        let folder = std::env::temp_dir().join(format!("nt-reload-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join(name);
        write(&path, text, 60);
        path
    }

    /// Writes `path`, dated `age` seconds ago.
    fn write(path: &Path, text: &str, age: u64) {
        std::fs::write(path, text).unwrap();
        let time = SystemTime::now() - Duration::from_secs(age);
        std::fs::File::options().write(true).open(path).unwrap().set_modified(time).unwrap();
    }

    #[test]
    fn a_reload_keeps_the_place_and_can_be_undone() {
        let path = file("place.txt", "one\ntwo\nthree\n");
        let mut editor = Editor::new(Buffer::open(&path).unwrap());
        editor.set_cursor(Position::new(2, 3));
        write(&path, "zero\none\ntwo\nthree\n", 30);
        assert!(editor.buffer().changed_on_disk());

        editor.reload(Reload::read(editor.buffer()).unwrap());
        assert_eq!(editor.buffer().to_text(), "zero\none\ntwo\nthree\n");
        assert_eq!(editor.cursor(), Position::new(3, 3));
        assert!(!editor.buffer().is_modified());
        assert!(!editor.buffer().changed_on_disk());

        editor.undo();
        assert_eq!(editor.buffer().to_text(), "one\ntwo\nthree\n");
        assert!(editor.buffer().is_modified());
    }

    #[test]
    fn a_file_that_is_gone_or_being_written_is_left_alone() {
        let path = file("gone.txt", "text\n");
        let buffer = Buffer::open(&path).unwrap();
        std::fs::write(&path, "").unwrap(); // Just now: maybe not complete.
        assert!(Reload::read(&buffer).is_none());
        std::fs::remove_file(&path).unwrap();
        assert!(Reload::read(&buffer).is_none());
        assert!(!buffer.changed_on_disk());
    }

    #[test]
    fn saving_over_someone_elses_change_must_be_confirmed() {
        let path = file("conflict.txt", "one\n");
        let mut editor = Editor::new(Buffer::open(&path).unwrap());
        editor.paste_text("mine ");
        write(&path, "theirs\n", 30);
        assert!(!editor.save());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "theirs\n");
        // Changed yet again: the first warning wasn't about that.
        write(&path, "theirs, again\n", 20);
        assert!(!editor.save());
        assert!(editor.save());
        assert!(std::fs::read_to_string(&path).unwrap().contains("mine"));
        // Its own save isn't someone else's change.
        editor.paste_text("more ");
        assert!(editor.save());
    }

    #[test]
    fn a_new_date_alone_is_no_change() {
        let path = file("touched.txt", "one\n");
        let mut editor = Editor::new(Buffer::open(&path).unwrap());
        write(&path, "one\n", 30);
        let reload = Reload::read(editor.buffer()).unwrap();
        assert!(reload.is_same_text());
        let version = editor.buffer().version();
        editor.reload(reload);
        assert_eq!(editor.buffer().version(), version);
        assert!(!editor.buffer().changed_on_disk());
    }
}
