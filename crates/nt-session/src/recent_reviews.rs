//! A repository's recent PRs and the last place read in each.
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use super::review_comments::{self, DiffLine};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    /// None means All changes.
    pub commit: Option<String>,
    pub file: Option<String>,
    pub version: Option<String>,
    pub base: Option<String>,
    pub line: Option<DiffLine>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentReview {
    pub number: u64,
    pub target: Option<String>,
    pub place: Place,
    pub reviewed: usize,
    pub files: usize,
    pub comments: usize,
    pub visited: i64,
}

pub fn path(root: &Path) -> anyhow::Result<PathBuf> {
    Ok(review_comments::path(root, 0, None)?.with_file_name("recent.json"))
}

pub fn load(path: &Path) -> anyhow::Result<Vec<RecentReview>> {
    review_comments::read_or_default(path)
}

pub fn update(path: &Path, number: u64, entry: Option<&RecentReview>) -> anyhow::Result<Vec<RecentReview>> {
    let _lock = review_comments::lock(path)?;
    let mut entries = load(path)?;
    entries.retain(|r| r.number != number);
    if let Some(entry) = entry {
        entries.insert(0, entry.clone());
    }
    entries.truncate(10);
    super::write_json(path, &entries)?;
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_reviews_are_bounded_reordered_and_removable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("recent.json");
        for number in 1..=12 {
            update(&path, number, Some(&RecentReview { number, ..Default::default() })).unwrap();
        }
        let mut entry = load(&path).unwrap().pop().unwrap();
        assert_eq!(entry.number, 3);
        entry.place.line = Some(DiffLine { number: 7, removed: true });
        update(&path, 3, Some(&entry)).unwrap();
        let loaded = load(&path).unwrap();
        assert_eq!(loaded.len(), 10);
        assert_eq!(loaded[0], entry);
        update(&path, 3, None).unwrap();
        assert_eq!(load(&path).unwrap()[0].number, 12);
    }
}
