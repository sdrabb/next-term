//! Finding the project a folder belongs to.

use std::path::{Path, PathBuf};

/// The project containing `dir`: the nearest folder at or above it holding
/// `.git` (a repository or worktree), or `dir` itself if there's none.
pub fn project_root_of(dir: &Path) -> PathBuf {
    dir.ancestors()
        .find(|folder| folder.join(".git").exists())
        .unwrap_or(dir)
        .to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_enclosing_repository() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("repo/src/deep");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::create_dir_all(dir.path().join("repo/.git")).unwrap();
        assert_eq!(project_root_of(&nested), dir.path().join("repo"));

        let plain = dir.path().join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        assert_eq!(project_root_of(&plain), plain);
    }
}
