//! Listing every file of a project, for the file finder (`SPC p f`).
//!
//! The walk honours `.gitignore` (and `.ignore`) like `git` and ripgrep, and
//! runs on several threads, so even large repositories list quickly.

use std::path::Path;
use std::sync::Mutex;

use ignore::{WalkBuilder, WalkState};

/// All files under `root`, as `/`-separated paths relative to it, sorted.
/// Ignored files and `.git` are skipped. At most `limit` are returned.
pub fn list_files(root: &Path, limit: usize) -> Vec<String> {
    let found = Mutex::new(Vec::new());
    walker(root).build_parallel().run(|| {
        let found = &found;
        Box::new(move |entry| {
            let Ok(entry) = entry else {
                return WalkState::Continue;
            };
            if !entry.file_type().is_some_and(|kind| kind.is_file()) {
                return WalkState::Continue;
            }
            let Ok(relative) = entry.path().strip_prefix(root) else {
                return WalkState::Continue;
            };
            let mut found = found.lock().unwrap_or_else(|poison| poison.into_inner());
            if found.len() >= limit {
                return WalkState::Quit;
            }
            found.push(to_slash_path(relative));
            WalkState::Continue
        })
    });
    let mut files = found
        .into_inner()
        .unwrap_or_else(|poison| poison.into_inner());
    files.sort_unstable();
    files
}

/// The walker settings shared by the file finder and project search:
/// include dotfiles, honour ignore files even outside git, skip `.git`.
pub(crate) fn walker(root: &Path) -> WalkBuilder {
    let mut builder = WalkBuilder::new(root);
    builder
        .hidden(false)
        .require_git(false)
        .filter_entry(|entry| entry.file_name() != ".git");
    builder
}

/// A relative path written with `/`, whatever the platform.
pub(crate) fn to_slash_path(path: &Path) -> String {
    path.components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_files_recursively_and_honours_gitignore() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("src/deep")).unwrap();
        std::fs::create_dir_all(root.join("target")).unwrap();
        std::fs::write(root.join(".gitignore"), "target/\n").unwrap();
        std::fs::write(root.join("src/deep/a.rs"), "").unwrap();
        std::fs::write(root.join("README.md"), "").unwrap();
        std::fs::write(root.join("target/junk"), "").unwrap();

        let files = list_files(root, 100);
        assert_eq!(files, vec![".gitignore", "README.md", "src/deep/a.rs"]);
        assert_eq!(list_files(root, 1).len(), 1);
    }
}
