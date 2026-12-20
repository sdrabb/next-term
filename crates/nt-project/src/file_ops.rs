//! Creating, renaming, copying, moving and deleting files and folders, for
//! the file tree's menu and keys.
//!
//! Names typed by the user may hold `/` to make (or reach) subfolders, as
//! in VS Code and nvim-tree: `src/new/mod.rs` creates `src/new` too, and a
//! trailing `/` makes a folder. Nothing is ever overwritten: an existing
//! name is an error, and copies get a free name ("main copy.rs").
//! Deleting moves to the system's trash when there is one.

use std::path::{Component, Path, PathBuf};

use anyhow::{Context as _, bail};

/// Checks a typed name: not empty, and no `..` or absolute path (it must
/// stay inside the folder it's typed in).
fn check(name: &str) -> anyhow::Result<&Path> {
    let name = name.trim();
    if name.is_empty() || name == "/" {
        bail!("Type a name first");
    }
    let path = Path::new(name);
    if path
        .components()
        .any(|part| !matches!(part, Component::Normal(_)))
    {
        bail!("Use a plain name (folders with /), without .. or a leading /");
    }
    Ok(path)
}

/// Creates `name` in `folder`: a file, or a folder if `name` ends with
/// `/`; missing folders on the way are created. Returns the new path.
pub fn create(folder: &Path, name: &str) -> anyhow::Result<PathBuf> {
    let as_folder = name.trim().ends_with('/');
    let path = folder.join(check(name)?);
    if path.exists() {
        bail!("{} already exists", path.display());
    }
    if as_folder {
        std::fs::create_dir_all(&path)
            .with_context(|| format!("couldn't create {}", path.display()))?;
    } else {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("couldn't create {}", parent.display()))?;
        }
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .with_context(|| format!("couldn't create {}", path.display()))?;
    }
    Ok(path)
}

/// Creates folder `name` in `folder` (with any missing parents).
pub fn create_folder(folder: &Path, name: &str) -> anyhow::Result<PathBuf> {
    let name = name.trim().trim_end_matches('/');
    create(folder, &format!("{name}/"))
}

/// Renames `path` to `name` (in the same folder; `/` moves it into a
/// subfolder, created if missing). Returns the new path.
pub fn rename(path: &Path, name: &str) -> anyhow::Result<PathBuf> {
    let parent = path.parent().context("can't rename the top folder")?;
    let target = parent.join(check(name.trim_end_matches('/'))?);
    if target == path {
        return Ok(target);
    }
    // Only a case change ("readme" -> "README") may meet "itself".
    let same_file = target.exists()
        && target.to_string_lossy().to_lowercase() == path.to_string_lossy().to_lowercase();
    if target.exists() && !same_file {
        bail!("{} already exists", target.display());
    }
    if let Some(folder) = target.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::rename(path, &target)
        .with_context(|| format!("couldn't rename {}", path.display()))?;
    Ok(target)
}

/// A name for a copy of `path` in `folder` that isn't taken: the same
/// name if free, else "name copy.ext", "name copy 2.ext", ...
pub fn free_name(folder: &Path, path: &Path) -> PathBuf {
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let first = folder.join(&file_name);
    if !first.exists() {
        return first;
    }
    // "archive.tar.gz" keeps ".tar.gz" together; dot files keep their name.
    let (stem, extension) = match file_name[1..].find('.') {
        Some(dot) if path.is_file() => file_name.split_at(dot + 1),
        _ => (file_name.as_str(), ""),
    };
    (1..)
        .map(|number| {
            let suffix = if number == 1 { " copy".to_string() } else { format!(" copy {number}") };
            folder.join(format!("{stem}{suffix}{extension}"))
        })
        .find(|candidate| !candidate.exists())
        .expect("some name is free")
}

/// Copies `source` (a file, or a folder with everything in it) into
/// `folder`, under a free name. Returns the copy's path.
pub fn copy_into(source: &Path, folder: &Path) -> anyhow::Result<PathBuf> {
    if folder.starts_with(source) && source.is_dir() {
        bail!("can't copy a folder into itself");
    }
    let target = free_name(folder, source);
    copy_recursively(source, &target)?;
    Ok(target)
}

/// A copy next to `path` ("name copy.ext").
pub fn duplicate(path: &Path) -> anyhow::Result<PathBuf> {
    let folder = path.parent().context("can't duplicate the top folder")?;
    copy_into(path, folder)
}

fn copy_recursively(source: &Path, target: &Path) -> anyhow::Result<()> {
    let metadata = std::fs::symlink_metadata(source)?;
    if metadata.is_dir() {
        std::fs::create_dir(target)?;
        for entry in std::fs::read_dir(source)? {
            let entry = entry?;
            copy_recursively(&entry.path(), &target.join(entry.file_name()))?;
        }
    } else if metadata.file_type().is_symlink() {
        let link = std::fs::read_link(source)?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(link, target)?;
        #[cfg(not(unix))]
        std::fs::copy(source, target).map(drop)?;
    } else {
        std::fs::copy(source, target)
            .with_context(|| format!("couldn't copy {}", source.display()))?;
    }
    Ok(())
}

/// Moves `source` into `folder` (keeping its name; refused if taken).
pub fn move_into(source: &Path, folder: &Path) -> anyhow::Result<PathBuf> {
    if folder.starts_with(source) {
        bail!("can't move a folder into itself");
    }
    let name = source.file_name().context("nothing to move")?;
    let target = folder.join(name);
    if target == source {
        return Ok(target);
    }
    if target.exists() {
        bail!("{} already exists", target.display());
    }
    // Across file systems `rename` fails: copy, then delete.
    if std::fs::rename(source, &target).is_err() {
        copy_recursively(source, &target)?;
        remove(source)?;
    }
    Ok(target)
}

/// How a delete went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deleted {
    /// Moved to the system's trash (it can be restored from there).
    ToTrash,
    /// Removed for good (no trash was available).
    ForGood,
}

/// Deletes `path`: to the trash if the system has one, else for good.
pub fn delete(path: &Path) -> anyhow::Result<Deleted> {
    if move_to_trash(path) {
        return Ok(Deleted::ToTrash);
    }
    remove(path)?;
    Ok(Deleted::ForGood)
}

fn remove(path: &Path) -> anyhow::Result<()> {
    let metadata = std::fs::symlink_metadata(path)?;
    if metadata.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
    .with_context(|| format!("couldn't delete {}", path.display()))
}

/// Asks the desktop to move `path` to the trash. False if it couldn't.
fn move_to_trash(path: &Path) -> bool {
    let quiet = |command: &mut std::process::Command| {
        command
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    };
    if cfg!(target_os = "macos") {
        let script = format!(
            "tell application \"Finder\" to delete POSIX file \"{}\"",
            path.display().to_string().replace('\\', "\\\\").replace('"', "\\\"")
        );
        quiet(std::process::Command::new("osascript").args(["-e", &script]))
    } else {
        quiet(std::process::Command::new("gio").arg("trash").arg(path))
            || quiet(std::process::Command::new("kioclient5").arg("move").arg(path).arg("trash:/"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_files_folders_and_paths() {
        let dir = tempfile::tempdir().unwrap();
        let file = create(dir.path(), "a.txt").unwrap();
        assert!(file.is_file());
        assert!(create(dir.path(), "a.txt").is_err(), "never overwrites");
        let nested = create(dir.path(), "src/deep/mod.rs").unwrap();
        assert!(nested.is_file());
        let folder = create(dir.path(), "docs/").unwrap();
        assert!(folder.is_dir());
        assert!(create_folder(dir.path(), "more").unwrap().is_dir());
        assert!(create(dir.path(), "../escape").is_err());
        assert!(create(dir.path(), "/abs").is_err());
        assert!(create(dir.path(), "  ").is_err());
    }

    #[test]
    fn renames_and_moves() {
        let dir = tempfile::tempdir().unwrap();
        let file = create(dir.path(), "a.txt").unwrap();
        create(dir.path(), "b.txt").unwrap();
        assert!(rename(&file, "b.txt").is_err(), "the name is taken");
        let renamed = rename(&file, "c.txt").unwrap();
        assert!(renamed.is_file() && !file.exists());
        let moved = rename(&renamed, "sub/c.txt").unwrap();
        assert_eq!(moved, dir.path().join("sub/c.txt"));
        let folder = create_folder(dir.path(), "target").unwrap();
        let into = move_into(&moved, &folder).unwrap();
        assert_eq!(into, folder.join("c.txt"));
        assert!(move_into(&folder, &folder.join("x")).is_err());
    }

    #[test]
    fn copies_get_free_names() {
        let dir = tempfile::tempdir().unwrap();
        let file = create(dir.path(), "main.rs").unwrap();
        std::fs::write(&file, "fn main() {}").unwrap();
        let copy = duplicate(&file).unwrap();
        assert_eq!(copy, dir.path().join("main copy.rs"));
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "fn main() {}");
        assert_eq!(duplicate(&file).unwrap(), dir.path().join("main copy 2.rs"));
        let archive = create(dir.path(), "a.tar.gz").unwrap();
        assert_eq!(free_name(dir.path(), &archive), dir.path().join("a copy.tar.gz"));

        let folder = create(dir.path(), "src/lib/x.rs").unwrap().parent().unwrap().to_path_buf();
        let copied = copy_into(&folder, dir.path()).unwrap();
        assert!(copied.join("x.rs").is_file());
        assert!(copy_into(&folder, &folder).is_err());
    }

    #[test]
    fn removes_folders_with_their_files() {
        // (Not `delete`: it would put test files in the real trash.)
        let dir = tempfile::tempdir().unwrap();
        let folder = create(dir.path(), "gone/inner.txt").unwrap().parent().unwrap().to_path_buf();
        remove(&folder).unwrap();
        assert!(!folder.exists());
    }
}
