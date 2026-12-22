//! File names in a program's output, as compilers and AI agents write
//! them: `src/main.rs`, `src/main.rs:10`, `src/main.rs:10:5`,
//! `src/main.rs:10-20`.

use std::sync::OnceLock;

use regex::Regex;

/// A file named in a text, with the place in it, counted from 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRef {
    pub path: String,
    pub line: Option<usize>,
    pub column: Option<usize>,
}

/// The file name that `index` (a byte of `line`) is part of, if any.
/// Whether there is such a file is for the caller to find out.
pub fn file_ref_at(line: &str, index: usize) -> Option<FileRef> {
    static NAME: OnceLock<Regex> = OnceLock::new();
    // A path with an extension; or without one, but with a folder and a
    // line number (`src/Makefile:3`).
    let name = NAME.get_or_init(|| {
        Regex::new(r"((?:~?/|\.{1,2}/)?(?:[\w.@+-]+/)*[\w.@+-]*\.\w+|(?:~?/|\.{1,2}/)?(?:[\w.@+-]+/)+[\w@+-]+)(?::(\d+))?(?::(\d+))?")
            .expect("valid file name pattern")
    });
    name.captures_iter(line).find_map(|found| {
        let whole = found.get(0)?;
        if !whole.range().contains(&index) {
            return None;
        }
        // Part of a web address: that's a link, not a file.
        let word = line[..whole.start()].rfind(char::is_whitespace).map_or(0, |space| space + 1);
        if line[word..whole.end()].contains("://") {
            return None;
        }
        let number = |group: usize| found.get(group).and_then(|text| text.as_str().parse().ok());
        Some(FileRef { path: found[1].to_string(), line: number(2), column: number(3) })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(line: &str, word: &str) -> Option<(String, Option<usize>, Option<usize>)> {
        file_ref_at(line, line.find(word).unwrap()).map(|file| (file.path, file.line, file.column))
    }

    #[test]
    fn names_are_found_with_their_place() {
        assert_eq!(at("  tabs.rs:91", "tabs"), Some(("tabs.rs".into(), Some(91), None)));
        assert_eq!(at("--> crates/a-b/src/x.rs:4:17", "src"), Some(("crates/a-b/src/x.rs".into(), Some(4), Some(17))));
        assert_eq!(at("see (docs/GUIDE.md), then", "GUIDE"), Some(("docs/GUIDE.md".into(), None, None)));
        assert_eq!(at("Update(src/main.rs)", "main"), Some(("src/main.rs".into(), None, None)));
        assert_eq!(at("lines src/main.rs:10-20 now", "main"), Some(("src/main.rs".into(), Some(10), None)));
        assert_eq!(at("/etc/hosts.conf is", "hosts"), Some(("/etc/hosts.conf".into(), None, None)));
        assert_eq!(at("in ./src/Makefile:3", "Make"), Some(("./src/Makefile".into(), Some(3), None)));
        // A sentence's full stop isn't part of the name.
        assert_eq!(at("I changed tabs.rs.", "tabs"), Some(("tabs.rs".into(), None, None)));
    }

    #[test]
    fn other_words_are_not_files() {
        assert_eq!(at("just some words", "some"), None);
        assert_eq!(at("https://example.org/a/b.html", "b.html"), None);
        assert_eq!(at("tabs.rs and more", "more"), None);
    }
}
