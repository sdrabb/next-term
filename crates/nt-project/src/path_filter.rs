//! "Files to include" / "files to exclude" for project search, read as VS
//! Code reads them: comma-separated globs, relative to the project.
//!
//! - A name without `/` matches a file or folder of that name anywhere:
//!   `tests` skips every `tests` folder, `*.rs` keeps Rust files anywhere,
//!   `*.min.js` drops minified scripts.
//! - With a `/` it's a path from the project folder: `src/ui`,
//!   `crates/*/src`, `docs/**/*.md` (a leading `./` or `/` is ignored).
//! - A folder pattern covers everything in it.
//! - In the include box, `!pattern` excludes.
//!
//! An empty include box includes everything.

use globset::{Glob, GlobBuilder, GlobSet, GlobSetBuilder};

/// Which files a search looks at.
#[derive(Debug, Clone, Default)]
pub struct PathFilter {
    include: Option<GlobSet>,
    exclude: Option<GlobSet>,
}

impl PathFilter {
    /// Reads the two boxes. Errors name the pattern that isn't a glob.
    pub fn new(include: &str, exclude: &str) -> Result<Self, String> {
        let mut included = Vec::new();
        let mut excluded = Vec::new();
        for pattern in split(include) {
            match pattern.strip_prefix('!') {
                Some(rest) => excluded.push(rest.to_string()),
                None => included.push(pattern.to_string()),
            }
        }
        excluded.extend(split(exclude).map(|pattern| pattern.trim_start_matches('!').to_string()));
        Ok(Self {
            include: build(&included)?,
            exclude: build(&excluded)?,
        })
    }

    /// Whether it lets everything through.
    pub fn is_empty(&self) -> bool {
        self.include.is_none() && self.exclude.is_none()
    }

    /// Whether to search file `path` (relative, `/`-separated).
    pub fn allows_file(&self, path: &str) -> bool {
        if self.exclude.as_ref().is_some_and(|set| set.is_match(path)) {
            return false;
        }
        self.include.as_ref().is_none_or(|set| set.is_match(path))
    }

    /// Whether folder `path` is excluded (so the search needn't go in).
    pub fn skips_folder(&self, path: &str) -> bool {
        self.exclude.as_ref().is_some_and(|set| set.is_match(path))
    }
}

/// The patterns in a box: split on commas, trimmed, empty ones dropped.
fn split(text: &str) -> impl Iterator<Item = &str> {
    text.split(',').map(str::trim).filter(|pattern| !pattern.is_empty())
}

/// The globs for some patterns (`None` if there are none).
fn build(patterns: &[String]) -> Result<Option<GlobSet>, String> {
    if patterns.is_empty() {
        return Ok(None);
    }
    let mut set = GlobSetBuilder::new();
    for pattern in patterns {
        let clean = pattern.trim_start_matches("./").trim_start_matches('/').trim_end_matches('/');
        if clean.is_empty() {
            continue;
        }
        // A bare name matches anywhere; a path, from the top.
        let base = if clean.contains('/') || clean.starts_with("**") {
            clean.to_string()
        } else {
            format!("**/{clean}")
        };
        for glob in [base.clone(), format!("{base}/**")] {
            set.add(glob_for(&glob).map_err(|error| format!("{pattern}: {error}"))?);
        }
    }
    set.build().map(Some).map_err(|error| error.to_string())
}

fn glob_for(pattern: &str) -> Result<Glob, globset::Error> {
    // `*` stays within a folder name, as in VS Code and .gitignore.
    GlobBuilder::new(pattern).literal_separator(true).build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_match_anywhere() {
        let filter = PathFilter::new("*.rs", "tests, target").unwrap();
        assert!(filter.allows_file("src/main.rs"));
        assert!(filter.allows_file("main.rs"));
        assert!(!filter.allows_file("README.md"));
        assert!(!filter.allows_file("crates/a/tests/x.rs"));
        assert!(filter.skips_folder("target"));
        assert!(filter.skips_folder("crates/a/tests"));
        assert!(!filter.skips_folder("src"));
    }

    #[test]
    fn paths_match_from_the_top() {
        let filter = PathFilter::new("src/ui, docs/**/*.md", "").unwrap();
        assert!(filter.allows_file("src/ui/button.rs"));
        assert!(!filter.allows_file("other/src/ui/button.rs"));
        assert!(filter.allows_file("docs/a/b/guide.md"));
        assert!(!filter.allows_file("docs/a/b/guide.txt"));
        let star = PathFilter::new("crates/*/src", "").unwrap();
        assert!(star.allows_file("crates/nt-git/src/lib.rs"));
        assert!(!star.allows_file("crates/nt-git/tests/lib.rs"));
    }

    #[test]
    fn bang_excludes_and_empty_keeps_all() {
        let filter = PathFilter::new("src, !*.min.js", "").unwrap();
        assert!(filter.allows_file("src/app.js"));
        assert!(!filter.allows_file("src/app.min.js"));
        let none = PathFilter::new(" , ", "").unwrap();
        assert!(none.is_empty());
        assert!(none.allows_file("anything/at/all.txt"));
        assert!(PathFilter::new("src/[", "").is_err());
    }
}
