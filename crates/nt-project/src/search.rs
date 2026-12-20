//! Project-wide text search, as in `SPC /`.
//!
//! The query is a regular expression (plain words work as-is; if the query
//! isn't valid regex syntax it's searched literally). Like ripgrep's
//! `--smart-case`, an all-lowercase query ignores case.
//!
//! Files are searched on several threads, skipping ignored and binary
//! files. A search can be cancelled (the user typed more) through a flag.

use std::ops::Range;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use ignore::WalkState;
use regex::{Regex, RegexBuilder};

use crate::files::{to_slash_path, walker};
use crate::path_filter::PathFilter;

/// Files bigger than this are skipped (generated data, logs...).
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;

/// Long lines are cut to this many bytes in results.
const MAX_LINE_BYTES: usize = 300;

/// One matching line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchMatch {
    /// File, relative to the project, `/`-separated.
    pub path: String,
    /// Line number, from 0.
    pub line: usize,
    /// The line's text (cut if very long), without the line ending.
    pub text: String,
    /// Byte ranges of the matches in `text`.
    pub ranges: Vec<Range<usize>>,
}

/// What a search found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchResults {
    /// Sorted by file, then line.
    pub matches: Vec<SearchMatch>,
    /// True if there were more than the limit.
    pub truncated: bool,
}

/// Builds the regex for `query` (see the module docs).
pub fn build_query(query: &str) -> Option<Regex> {
    if query.is_empty() {
        return None;
    }
    let ignore_case = !query.chars().any(char::is_uppercase);
    RegexBuilder::new(query)
        .case_insensitive(ignore_case)
        .build()
        .or_else(|_| {
            RegexBuilder::new(&regex::escape(query))
                .case_insensitive(ignore_case)
                .build()
        })
        .ok()
}

/// Searches every file under `root` that `filter` allows for `query`,
/// returning at most `limit` matching lines. Stops early, with what it
/// has, once `cancel` is set.
pub fn search_project(
    root: &Path,
    query: &Regex,
    filter: &PathFilter,
    limit: usize,
    cancel: &AtomicBool,
) -> SearchResults {
    let results = Mutex::new(SearchResults::default());
    walker(root).build_parallel().run(|| {
        let results = &results;
        Box::new(move |entry| {
            if cancel.load(Ordering::Relaxed) {
                return WalkState::Quit;
            }
            let Ok(entry) = entry else {
                return WalkState::Continue;
            };
            if !filter.is_empty() {
                let relative = to_slash_path(entry.path().strip_prefix(root).unwrap_or(entry.path()));
                let is_folder = entry.file_type().is_some_and(|kind| kind.is_dir());
                if is_folder && !relative.is_empty() && filter.skips_folder(&relative) {
                    return WalkState::Skip;
                }
                if !is_folder && !filter.allows_file(&relative) {
                    return WalkState::Continue;
                }
            }
            let is_small_file = entry.file_type().is_some_and(|kind| kind.is_file())
                && entry
                    .metadata()
                    .is_ok_and(|meta| meta.len() <= MAX_FILE_BYTES);
            if !is_small_file {
                return WalkState::Continue;
            }
            let found = search_file(entry.path(), root, query);
            if found.is_empty() {
                return WalkState::Continue;
            }
            let mut results = results.lock().unwrap_or_else(|poison| poison.into_inner());
            let room = limit.saturating_sub(results.matches.len());
            if found.len() > room {
                results.truncated = true;
            }
            results.matches.extend(found.into_iter().take(room));
            if results.truncated {
                WalkState::Quit
            } else {
                WalkState::Continue
            }
        })
    });
    let mut results = results
        .into_inner()
        .unwrap_or_else(|poison| poison.into_inner());
    results
        .matches
        .sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
    results
}

/// The matching lines of one file (none if it's binary or unreadable).
fn search_file(path: &Path, root: &Path, query: &Regex) -> Vec<SearchMatch> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    // A NUL byte near the start means binary, as git and ripgrep assume.
    if bytes[..bytes.len().min(8192)].contains(&0) {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&bytes);
    let relative = to_slash_path(path.strip_prefix(root).unwrap_or(path));

    // Quick check on the whole file before going line by line.
    if !query.is_match(&text) {
        return Vec::new();
    }
    text.lines()
        .enumerate()
        .filter_map(|(line, content)| {
            let content = cut(content.trim_end_matches('\r'), MAX_LINE_BYTES);
            let ranges: Vec<_> = query.find_iter(content).map(|m| m.range()).collect();
            (!ranges.is_empty()).then(|| SearchMatch {
                path: relative.clone(),
                line,
                text: content.to_string(),
                ranges,
            })
        })
        .collect()
}

/// `text` cut to at most `max` bytes, on a char boundary.
fn cut(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("a.txt"),
            "hello world\nnothing\nHello again\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("b.bin"), b"hello\0binary").unwrap();
        dir
    }

    #[test]
    fn smart_case_and_binary_files() {
        let dir = project();
        let never = AtomicBool::new(false);

        let query = build_query("hello").unwrap();
        let results = search_project(dir.path(), &query, &PathFilter::default(), 100, &never);
        let lines: Vec<_> = results
            .matches
            .iter()
            .map(|m| (m.path.as_str(), m.line))
            .collect();
        assert_eq!(lines, vec![("a.txt", 0), ("a.txt", 2)]);
        assert_eq!(results.matches[0].ranges, vec![0..5]);

        // An uppercase letter makes the search case-sensitive.
        let query = build_query("Hello").unwrap();
        let results = search_project(dir.path(), &query, &PathFilter::default(), 100, &never);
        assert_eq!(results.matches.len(), 1);
    }

    #[test]
    fn invalid_regex_is_searched_literally_and_limit_applies() {
        let dir = project();
        let never = AtomicBool::new(false);
        assert!(build_query("(").is_some());
        let query = build_query("hello").unwrap();
        let results = search_project(dir.path(), &query, &PathFilter::default(), 1, &never);
        assert_eq!(results.matches.len(), 1);
        assert!(results.truncated);
    }

    #[test]
    fn include_and_exclude() {
        let dir = project();
        std::fs::create_dir_all(dir.path().join("src/gen")).unwrap();
        std::fs::write(dir.path().join("src/x.rs"), "hello rust\n").unwrap();
        std::fs::write(dir.path().join("src/gen/y.rs"), "hello generated\n").unwrap();
        let never = AtomicBool::new(false);
        let query = build_query("hello").unwrap();
        let paths = |include: &str, exclude: &str| {
            let filter = PathFilter::new(include, exclude).unwrap();
            let mut paths: Vec<String> = search_project(dir.path(), &query, &filter, 100, &never)
                .matches
                .into_iter()
                .map(|m| m.path)
                .collect();
            paths.dedup();
            paths
        };
        assert_eq!(paths("*.rs", ""), ["src/gen/y.rs", "src/x.rs"]);
        assert_eq!(paths("*.rs", "gen"), ["src/x.rs"]);
        assert_eq!(paths("", "src"), ["a.txt"]);
        assert_eq!(paths("src/gen", ""), ["src/gen/y.rs"]);
    }
}
