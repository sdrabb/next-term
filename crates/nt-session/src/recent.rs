//! The projects and files used recently, for `SPC p p` (switch project)
//! and `SPC p r` (recent files).
//!
//! One list for the whole app (not per project), saved as `recent.json`
//! next to the session files. Most recent first, without duplicates, and
//! capped so the file stays small.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// How many projects, and how many files, are remembered.
pub const MAX_ENTRIES: usize = 100;

/// Recently used project folders and files, most recent first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recent {
    pub projects: Vec<PathBuf>,
    pub files: Vec<PathBuf>,
}

impl Recent {
    /// Where the list is saved (`None` if the system has no state folder).
    pub fn path() -> Option<PathBuf> {
        let base = dirs::state_dir().or_else(dirs::data_local_dir)?;
        Some(base.join("next-term").join("recent.json"))
    }

    /// Reads the list at `path`; empty if it's missing or unreadable.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Writes the list to `path` (via a temporary file, so a crash never
    /// leaves half a file).
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let temporary = path.with_extension("json.tmp");
        std::fs::write(&temporary, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(&temporary, path)?;
        Ok(())
    }

    /// Moves (or adds) `project` to the front of the projects.
    pub fn add_project(&mut self, project: &Path) {
        push_front(&mut self.projects, project);
    }

    /// Moves (or adds) `file` to the front of the files.
    pub fn add_file(&mut self, file: &Path) {
        push_front(&mut self.files, file);
    }

    /// The recent files inside `project` that still exist.
    pub fn files_in(&self, project: &Path) -> Vec<PathBuf> {
        self.files
            .iter()
            .filter(|file| file.starts_with(project) && file.is_file())
            .cloned()
            .collect()
    }

    /// All the recent files that still exist, from any project.
    pub fn existing_files(&self) -> Vec<PathBuf> {
        self.files.iter().filter(|file| file.is_file()).cloned().collect()
    }

    /// The recent projects that still exist.
    pub fn existing_projects(&self) -> Vec<PathBuf> {
        self.projects
            .iter()
            .filter(|project| project.is_dir())
            .cloned()
            .collect()
    }
}

/// Puts `path` first in `list`, removing an older copy, and drops entries
/// past [`MAX_ENTRIES`].
fn push_front(list: &mut Vec<PathBuf>, path: &Path) {
    list.retain(|entry| entry != path);
    list.insert(0, path.to_path_buf());
    list.truncate(MAX_ENTRIES);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn most_recent_first_without_duplicates() {
        let mut recent = Recent::default();
        recent.add_file(Path::new("/p/a"));
        recent.add_file(Path::new("/p/b"));
        recent.add_file(Path::new("/p/a"));
        assert_eq!(
            recent.files,
            vec![PathBuf::from("/p/a"), PathBuf::from("/p/b")]
        );
    }

    #[test]
    fn capped_at_max_entries() {
        let mut recent = Recent::default();
        for index in 0..MAX_ENTRIES + 5 {
            recent.add_project(Path::new(&format!("/p/{index}")));
        }
        assert_eq!(recent.projects.len(), MAX_ENTRIES);
        assert_eq!(
            recent.projects[0],
            PathBuf::from(format!("/p/{}", MAX_ENTRIES + 4))
        );
    }

    #[test]
    fn saved_and_loaded() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a.rs");
        std::fs::write(&file, "").unwrap();
        let mut recent = Recent::default();
        recent.add_file(&file);
        recent.add_file(Path::new("/gone/b.rs"));
        recent.add_project(folder.path());

        let path = folder.path().join("state").join("recent.json");
        recent.save(&path).unwrap();
        let loaded = Recent::load(&path);
        assert_eq!(loaded, recent);
        // Only existing files of that project are offered.
        assert_eq!(loaded.files_in(folder.path()), vec![file]);
        assert_eq!(
            loaded.existing_projects(),
            vec![folder.path().to_path_buf()]
        );
    }
}
