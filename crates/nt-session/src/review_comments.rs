//! Local PR notes, separate from the workspace layout and the checkout.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, ensure};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffLine {
    pub number: usize,
    pub removed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Anchor {
    pub path: String,
    pub version: String,
    pub head: String,
    pub base: Option<String>,
    pub whole: bool,
    pub first: DiffLine,
    pub last: DiffLine,
    pub excerpt: String,
}

impl Anchor {
    pub fn location(&self) -> String {
        let label = |line: &DiffLine| format!("{}{}", if line.removed { "-" } else { "" }, line.number);
        let mut location = format!("{}:{}", self.path, label(&self.first));
        if self.first != self.last {
            location.push_str(&format!("..{}", label(&self.last)));
        }
        location
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comment {
    pub anchor: Anchor,
    pub body: String,
    pub resolved: bool,
}

pub fn path(root: &Path, number: u64, url: Option<&str>) -> anyhow::Result<PathBuf> {
    let base = dirs::state_dir().or_else(dirs::data_local_dir).context("no local state directory")?;
    // Stable directory key without embedding filesystem separators or a remote URL.
    let key = root.as_os_str().as_encoded_bytes().iter().copied().chain([0])
        .chain(url.unwrap_or_default().bytes())
        .fold(0xcbf29ce484222325u64, |hash, b| (hash ^ u64::from(b)).wrapping_mul(0x100000001b3));
    Ok(base.join("next-term/reviews").join(format!("{key:016x}")).join(format!("{number}.json")))
}

pub fn load(path: &Path) -> anyhow::Result<Vec<Comment>> {
    read_or_default(path)
}

pub(super) fn read_or_default<T: serde::de::DeserializeOwned + Default>(path: &Path) -> anyhow::Result<T> {
    match std::fs::read(path) {
        Ok(data) => Ok(serde_json::from_slice(&data)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e.into()),
    }
}

pub fn save(path: &Path, previous: &[Comment], comments: &[Comment]) -> anyhow::Result<()> {
    let _lock = lock(path)?;
    ensure!(load(path)? == previous, "comments changed in another window; refresh this PR first");
    super::write_json(path, &comments)
}

pub(super) fn lock(path: &Path) -> anyhow::Result<std::fs::File> {
    let dir = path.parent().context("missing review directory")?;
    std::fs::create_dir_all(dir)?;
    let lock = std::fs::File::options().create(true).truncate(false).write(true).open(path.with_extension("lock"))?;
    lock.try_lock().context("review data is being saved in another window")?;
    Ok(lock)
}

#[derive(Default, Serialize, Deserialize)]
pub struct ReviewedFiles(BTreeMap<String, BTreeSet<String>>);

impl ReviewedFiles {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        read_or_default(path)
    }

    pub fn contains(&self, file: &str, version: &str) -> bool {
        self.0.get(file).is_some_and(|versions| versions.contains(version))
    }

    /// Apply the requested state to the latest marks, including those from other windows.
    pub fn set_saved(path: &Path, file: &str, version: &str, checked: bool) -> anyhow::Result<Self> {
        let _lock = lock(path)?;
        let mut marks = Self::load(path)?;
        if checked {
            marks.0.entry(file.to_owned()).or_default().insert(version.to_owned());
        } else if let Some(versions) = marks.0.get_mut(file) {
            versions.remove(version);
            if versions.is_empty() {
                marks.0.remove(file);
            }
        }
        super::write_json(path, &marks)?;
        Ok(marks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_marks_survive_reopening_and_unchecking_one_version() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("12.reviewed.json");
        ReviewedFiles::set_saved(&path, "main.rs", "v1", true).unwrap();
        let reopened = ReviewedFiles::load(&path).unwrap();
        assert!(reopened.contains("main.rs", "v1"));
        assert!(!reopened.contains("main.rs", "v2"));
        assert!(!reopened.contains("other.rs", "v1"));
        assert!(!ReviewedFiles::load(&dir.path().join("13.reviewed.json")).unwrap().contains("main.rs", "v1"));
        ReviewedFiles::set_saved(&path, "main.rs", "v2", true).unwrap();
        ReviewedFiles::set_saved(&path, "main.rs", "v1", false).unwrap();
        let reopened = ReviewedFiles::load(&path).unwrap();
        assert!(!reopened.contains("main.rs", "v1"));
        assert!(reopened.contains("main.rs", "v2"));
    }

    #[test]
    fn saved_removed_line_survives_reopening_and_stale_writes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pr.json");
        let line = DiffLine { number: 7, removed: true };
        let comment = Comment { anchor: Anchor { path: "a.rs".into(), version: "v".into(), head: "h".into(),
            base: Some("b".into()), whole: true, first: line.clone(), last: line, excerpt: "-old".into() },
            body: "Why remove this?".into(), resolved: false };
        save(&path, &[], std::slice::from_ref(&comment)).unwrap();
        assert!(save(&path, &[], &[]).is_err());
        assert_eq!(load(&path).unwrap(), [comment]);
    }
}
