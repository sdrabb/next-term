//! A Zim notebook: a folder of pages, one plain-text file each, in Zim's
//! own wiki format, so the same notebook opens in Zim.
//!
//! - Page `Projects:Next Term` is `Projects/Next_Term.txt`: `:` separates
//!   sub-pages (folders), spaces are `_`, characters files can't have are
//!   `%XX`. A folder with no `.txt` of its own is a page too (Zim shows it).
//! - A page starts with Zim's header and its title:
//!   ```text
//!   Content-Type: text/x-zim-wiki
//!   Wiki-Format: zim 0.6
//!   Creation-Date: 2026-12-18T14:02:00+01:00
//!
//!   ====== Next Term ======
//!   Created Friday 18 December 2026
//!   ```
//! - `notebook.zim` at the top marks the folder as a notebook for Zim.
//! - A page's pictures (attachments) are in its folder, beside its
//!   sub-pages: a picture pasted into `Projects:Next Term` is
//!   `Projects/Next_Term/pasted_image.png`, shown by `{{./pasted_image.png}}`
//!   in the page, as Zim does.

use std::path::{Path, PathBuf};

use anyhow::Context as _;

/// What `notebook.zim` says for a new notebook.
const NOTEBOOK_FILE: &str = "[Notebook]\nversion=0.4\nname=Notes\ninterwiki=\nhome=Home\nicon=\ndocument_root=\nshared=True\nendofline=unix\ndisable_trash=False\nprofile=\n";

/// At most this many search results.
pub const MAX_HITS: usize = 500;

/// A page in the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageEntry {
    /// The full name, `Projects:Next Term`.
    pub name: String,
    /// How many `:` deep (0 for top pages).
    pub depth: usize,
}

impl PageEntry {
    /// The last part of the name, as shown in the tree.
    pub fn title(&self) -> &str {
        self.name.rsplit(':').next().unwrap_or(&self.name)
    }
}

/// A search result: a page whose name matches (`line: None`), or a line
/// of one (0-based, in the file).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub page: String,
    pub line: Option<usize>,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct Notebook {
    root: PathBuf,
}

impl Notebook {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// The notebook Zim opens: its default in `~/.config/zim/notebooks.list`,
    /// else the first one listed there, else `~/Notebooks/Notes` (where Zim
    /// makes its first).
    pub fn default_root() -> PathBuf {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        zim_list().and_then(|list| zim_default(&list, &home)).unwrap_or_else(|| home.join("Notebooks").join("Notes"))
    }

    /// The notebooks Zim knows (its `notebooks.list`).
    pub fn zims() -> Vec<PathBuf> {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        zim_list().map(|list| zim_notebooks(&list, &home)).unwrap_or_default()
    }

    /// The notebook's name: its folder's.
    pub fn name(&self) -> String {
        self.root.file_name().map_or_else(|| self.root.display().to_string(), |name| name.to_string_lossy().into_owned())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Makes the notebook's folder, if there's none yet (with
    /// `notebook.zim`, for Zim). A folder that's there is left as it is.
    pub fn ensure(&self) -> anyhow::Result<()> {
        if self.root.is_dir() {
            return Ok(());
        }
        std::fs::create_dir_all(&self.root).with_context(|| format!("couldn't create {}", self.root.display()))?;
        let marker = self.root.join("notebook.zim");
        std::fs::write(&marker, NOTEBOOK_FILE).with_context(|| format!("couldn't create {}", marker.display()))
    }

    /// The file of page `name`.
    pub fn path_of(&self, name: &str) -> PathBuf {
        let mut path = self.root.clone();
        let parts: Vec<&str> = name.split(':').collect();
        for (index, part) in parts.iter().enumerate() {
            let encoded = encode(part.trim());
            if index + 1 == parts.len() {
                path.push(format!("{encoded}.txt"));
            } else {
                path.push(encoded);
            }
        }
        path
    }

    /// The page shown in file `path`, if it's in the notebook.
    pub fn page_of(&self, path: &Path) -> Option<String> {
        let relative = path.strip_prefix(&self.root).ok()?;
        let parts: Vec<String> = relative
            .iter()
            .map(|part| decode(part.to_string_lossy().trim_end_matches(".txt")))
            .collect();
        (!parts.is_empty() && path.extension().is_some_and(|extension| extension == "txt")).then(|| parts.join(":"))
    }

    /// Every page, in tree order (a page, then its sub-pages; A to Z).
    pub fn pages(&self) -> Vec<PageEntry> {
        let mut names = Vec::new();
        collect(&self.root, &mut Vec::new(), &mut names);
        names.sort_by_key(|parts: &Vec<String>| parts.iter().map(|part| part.to_lowercase()).collect::<Vec<_>>());
        names.dedup();
        names.into_iter().map(|parts| PageEntry { depth: parts.len() - 1, name: parts.join(":") }).collect()
    }

    /// Creates page `name` (and makes the folder a notebook), if it doesn't
    /// exist. Returns its file.
    pub fn create(&self, name: &str) -> anyhow::Result<PathBuf> {
        let name = clean_name(name)?;
        self.ensure()?;
        let path = self.path_of(&name);
        if !path.exists() {
            if let Some(folder) = path.parent() {
                std::fs::create_dir_all(folder)?;
            }
            let title = name.rsplit(':').next().unwrap_or(&name);
            std::fs::write(&path, new_page(title, &jiff::Zoned::now()))
                .with_context(|| format!("couldn't create {}", path.display()))?;
        }
        Ok(path)
    }

    /// Adds `text` at the end of page `name` (created if needed).
    pub fn append(&self, name: &str, text: &str) -> anyhow::Result<PathBuf> {
        use std::io::Write as _;
        let path = self.create(name)?;
        let mut file = std::fs::OpenOptions::new().append(true).open(&path)?;
        file.write_all(text.as_bytes())?;
        Ok(path)
    }

    /// Renames page `old` to `new`, with its sub-pages, and its title.
    pub fn rename(&self, old: &str, new: &str) -> anyhow::Result<PathBuf> {
        let new = clean_name(new)?;
        let (old_file, new_file) = (self.path_of(old), self.path_of(&new));
        let (old_folder, new_folder) = (old_file.with_extension(""), new_file.with_extension(""));
        anyhow::ensure!(!new_file.exists() && !new_folder.exists(), "there's already a page {new}");
        if let Some(parent) = new_file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if old_file.exists() {
            std::fs::rename(&old_file, &new_file)?;
            // Its title, if it's the page's name.
            let old_title = old.rsplit(':').next().unwrap_or(old);
            let new_title = new.rsplit(':').next().unwrap_or(&new);
            let text = std::fs::read_to_string(&new_file)?;
            let heading = format!("====== {old_title} ======");
            if text.lines().any(|line| line.trim() == heading) {
                std::fs::write(&new_file, text.replacen(&heading, &format!("====== {new_title} ======"), 1))?;
            }
        }
        if old_folder.is_dir() {
            std::fs::rename(&old_folder, &new_folder)?;
        }
        Ok(new_file)
    }

    /// Copies page `name` (only the page, not its sub-pages) to a new page
    /// beside it, `name copy` (or `name copy 2`, …), with its title changed.
    /// Returns the copy's name.
    pub fn duplicate(&self, name: &str) -> anyhow::Result<String> {
        let source = self.path_of(name);
        let text = std::fs::read_to_string(&source).unwrap_or_default();
        let copy = (1..)
            .map(|n| if n == 1 { format!("{name} copy") } else { format!("{name} copy {n}") })
            .find(|candidate| !self.path_of(candidate).exists() && !self.path_of(candidate).with_extension("").exists())
            .expect("a free name");
        let title = name.rsplit(':').next().unwrap_or(name);
        let new_title = copy.rsplit(':').next().unwrap_or(&copy);
        let heading = format!("====== {title} ======");
        let text = if text.is_empty() {
            new_page(new_title, &jiff::Zoned::now())
        } else if text.lines().any(|line| line.trim() == heading) {
            text.replacen(&heading, &format!("====== {new_title} ======"), 1)
        } else {
            text
        };
        std::fs::write(self.path_of(&copy), text)?;
        // Its pictures (the files in its folder; not its sub-pages).
        if let Ok(entries) = std::fs::read_dir(self.attachments(name)) {
            let target = self.attachments(&copy);
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file() && path.extension().is_none_or(|extension| extension != "txt") {
                    std::fs::create_dir_all(&target)?;
                    std::fs::copy(&path, target.join(entry.file_name()))?;
                }
            }
        }
        Ok(copy)
    }

    /// The folder of page `name`'s attachments (and sub-pages).
    pub fn attachments(&self, name: &str) -> PathBuf {
        self.path_of(name).with_extension("")
    }

    /// Saves a pasted picture for page `name`, named as Zim does
    /// (`pasted_image.png`, then `pasted_image001.png`, …). `extension`:
    /// "png", "jpeg", …. Returns the link to put in the page,
    /// `{{./pasted_image.png}}`.
    pub fn save_image(&self, name: &str, bytes: &[u8], extension: &str) -> anyhow::Result<String> {
        let folder = self.attachments(name);
        std::fs::create_dir_all(&folder).with_context(|| format!("couldn't create {}", folder.display()))?;
        let file = (0..)
            .map(|n| if n == 0 { format!("pasted_image.{extension}") } else { format!("pasted_image{n:03}.{extension}") })
            .find(|file| !folder.join(file).exists())
            .expect("a free name");
        let path = folder.join(&file);
        std::fs::write(&path, bytes).with_context(|| format!("couldn't save {}", path.display()))?;
        Ok(format!("{{{{./{file}}}}}"))
    }

    /// The picture a link of page `name` shows: `{{./a.png}}` (in its
    /// folder), `{{../b.png}}`, `{{~/c.png}}`, `{{/d.png}}`, `{{file:///e.png}}`.
    pub fn image_path(&self, name: &str, link: &str) -> PathBuf {
        let link = link.strip_prefix("file://").unwrap_or(link);
        if let Some(rest) = link.strip_prefix("~/") {
            return dirs::home_dir().unwrap_or_default().join(rest);
        }
        if link.starts_with('/') {
            return PathBuf::from(link);
        }
        self.attachments(name).join(link)
    }

    /// How many sub-pages page `name` has.
    pub fn sub_pages(&self, name: &str) -> usize {
        let prefix = format!("{name}:");
        self.pages().iter().filter(|page| page.name.starts_with(&prefix)).count()
    }

    /// Deletes page `name` and its sub-pages (to the trash, if there's one).
    pub fn delete(&self, name: &str) -> anyhow::Result<nt_project::file_ops::Deleted> {
        let file = self.path_of(name);
        let folder = file.with_extension("");
        let mut deleted = nt_project::file_ops::Deleted::ToTrash;
        for path in [file, folder] {
            if path.exists() {
                deleted = nt_project::file_ops::delete(&path)?;
            }
        }
        Ok(deleted)
    }

    /// Pages whose name, or a line of their text, contains `query` (any
    /// case). Names first, then lines, in tree order.
    pub fn search(&self, query: &str) -> Vec<Hit> {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return Vec::new();
        }
        let pages = self.pages();
        let mut hits: Vec<Hit> = pages
            .iter()
            .filter(|page| page.name.to_lowercase().contains(&query))
            .map(|page| Hit { page: page.name.clone(), line: None, text: page.name.clone() })
            .collect();
        for page in &pages {
            let Ok(text) = std::fs::read_to_string(self.path_of(&page.name)) else { continue };
            let body = body_start(&text);
            for (line, content) in text.lines().enumerate().skip(body) {
                if hits.len() >= MAX_HITS {
                    return hits;
                }
                if content.to_lowercase().contains(&query) {
                    hits.push(Hit { page: page.name.clone(), line: Some(line), text: content.trim().to_string() });
                }
            }
        }
        hits
    }
}

/// The notebook folder in Zim's `notebooks.list`: `Default=` if it's
/// set, else the first listed (`1=`). Entries are `~/…` paths, absolute
/// paths or `file://` URIs.
fn zim_default(list: &str, home: &Path) -> Option<PathBuf> {
    let value = |key: &str| {
        list.lines()
            .find_map(|line| line.trim().strip_prefix(key))
            .map(str::trim)
            .filter(|value| !value.is_empty() && *value != "None")
    };
    let entry = value("Default=").or_else(|| value("1="))?;
    Some(zim_path(entry, home))
}

/// Every notebook in Zim's `notebooks.list` (`1=`, `2=`, … of its
/// `[NotebookList]`), in order.
fn zim_notebooks(list: &str, home: &Path) -> Vec<PathBuf> {
    let mut notebooks = Vec::new();
    let mut in_list = false;
    for line in list.lines().map(str::trim) {
        if line.starts_with('[') {
            in_list = line == "[NotebookList]";
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.trim();
        if in_list && key.trim().parse::<u32>().is_ok() && !value.is_empty() && value != "None" {
            let path = zim_path(value, home);
            if !notebooks.contains(&path) {
                notebooks.push(path);
            }
        }
    }
    notebooks
}

fn zim_list() -> Option<String> {
    dirs::config_dir().and_then(|config| std::fs::read_to_string(config.join("zim").join("notebooks.list")).ok())
}

/// A path as Zim writes it: `~/…`, absolute, or a `file://` URI.
fn zim_path(entry: &str, home: &Path) -> PathBuf {
    let path = entry.strip_prefix("file://").unwrap_or(entry);
    // `%20` and the like (in URIs); `_` stays.
    let path = path.split('_').map(decode).collect::<Vec<_>>().join("_");
    match path.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None if path == "~" => home.to_path_buf(),
        None => PathBuf::from(path),
    }
}

/// The pictures a page's text shows: (line, link) for each `{{link}}`,
/// without Zim's `?width=…` options.
pub fn images(text: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    for (line, content) in text.lines().enumerate() {
        let mut rest = content;
        while let Some(start) = rest.find("{{") {
            let Some(end) = rest[start..].find("}}") else { break };
            let link = &rest[start + 2..start + end];
            let link = link.split('?').next().unwrap_or(link).trim();
            let is_image = std::path::Path::new(link).extension().is_some_and(|extension| {
                matches!(extension.to_ascii_lowercase().to_str(), Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "tif" | "tiff"))
            });
            if is_image {
                found.push((line, link.to_string()));
            }
            rest = &rest[start + end + 2..];
        }
    }
    found
}

/// The first line after Zim's header (0 if there's none).
pub fn body_start(text: &str) -> usize {
    if !text.starts_with("Content-Type:") {
        return 0;
    }
    text.lines().position(str::is_empty).map_or(0, |blank| blank + 1)
}

/// The text of a page without Zim's header, for exporting.
pub fn without_header(text: &str) -> String {
    text.lines().skip(body_start(text)).map(|line| format!("{line}\n")).collect()
}

/// A note for a page: `text`, from `source`, at `time`, under a heading,
/// in a verbatim block (so Zim shows it as it was).
pub fn note(time: &str, source: &str, text: &str) -> String {
    let text = text.trim_end_matches(['\n', '\r', ' ', '\t']);
    format!("\n==== {time} · {source} ====\n'''\n{text}\n'''\n")
}

/// A new page's text.
fn new_page(title: &str, now: &jiff::Zoned) -> String {
    format!(
        "Content-Type: text/x-zim-wiki\nWiki-Format: zim 0.6\nCreation-Date: {}\n\n====== {title} ======\nCreated {}\n\n",
        now.strftime("%Y-%m-%dT%H:%M:%S%:z"),
        now.strftime("%A %-d %B %Y"),
    )
}

/// `name` tidied (`a : b` → `a:b`), or why it can't be a page name.
pub fn clean_name(name: &str) -> anyhow::Result<String> {
    let parts: Vec<&str> = name.trim().trim_matches(':').split(':').map(str::trim).collect();
    anyhow::ensure!(parts.iter().all(|part| !part.is_empty()), "a page needs a name");
    anyhow::ensure!(
        parts.iter().all(|part| !part.starts_with('.') && !part.contains(['/', '\\'])),
        "a page name can't have / or \\ or start with ."
    );
    Ok(parts.join(":"))
}

/// The pages under `folder` (`parts` is its own name), into `names`.
fn collect(folder: &Path, parts: &mut Vec<String>, names: &mut Vec<Vec<String>>) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        let file_name = entry.file_name().to_string_lossy().into_owned();
        // Hidden files, and Zim's attachments folder.
        if file_name.starts_with('.') || file_name == "_resources" {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            parts.push(decode(&file_name));
            names.push(parts.clone());
            collect(&path, parts, names);
            parts.pop();
        } else if let Some(stem) = file_name.strip_suffix(".txt") {
            let mut name = parts.clone();
            name.push(decode(stem));
            names.push(name);
        }
    }
}

/// A page name's part as Zim writes it in a file name.
fn encode(part: &str) -> String {
    part.chars()
        .map(|c| match c {
            ' ' => "_".to_string(),
            '%' | '?' | '*' | '|' | '"' | '<' | '>' | '\t' | '\n' | '/' | '\\' => format!("%{:02X}", c as u32),
            c => c.to_string(),
        })
        .collect()
}

/// The other way.
fn decode(part: &str) -> String {
    let mut bytes = Vec::new();
    let raw = part.as_bytes();
    let mut index = 0;
    while index < raw.len() {
        match raw[index] {
            b'_' => bytes.push(b' '),
            b'%' if let Some(byte) = raw
                .get(index + 1..index + 3)
                .and_then(|hex| std::str::from_utf8(hex).ok())
                .and_then(|hex| u8::from_str_radix(hex, 16).ok()) =>
            {
                bytes.push(byte);
                index += 2;
            }
            byte => bytes.push(byte),
        }
        index += 1;
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> Notebook {
        let root = std::env::temp_dir().join(format!("nt-notebook-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        Notebook::new(root)
    }

    #[test]
    fn zims_default_notebook() {
        let home = Path::new("/home/me");
        let list = "[NotebookList]\nDefault=\n1=~/Notebooks\n\n[Notebook 1]\nuri=~/Notebooks\n";
        assert_eq!(zim_default(list, home), Some(PathBuf::from("/home/me/Notebooks")));
        let list = "[NotebookList]\nDefault=file:///data/Work\n1=~/Notebooks\n";
        assert_eq!(zim_default(list, home), Some(PathBuf::from("/data/Work")));
        assert_eq!(zim_default("[NotebookList]\nDefault=\n", home), None);
        let list = "[NotebookList]\nDefault=~/A\n1=~/A\n2=file:///data/My%20Work\n\n[Notebook 1]\nuri=~/A\n3=x\n";
        assert_eq!(zim_notebooks(list, home), [PathBuf::from("/home/me/A"), PathBuf::from("/data/My Work")]);
    }

    #[test]
    fn a_folder_that_is_there_is_left_alone() {
        let notebook = scratch("existing");
        std::fs::create_dir_all(notebook.root()).unwrap();
        notebook.create("Page").unwrap();
        assert!(!notebook.root().join("notebook.zim").exists());
        std::fs::remove_dir_all(notebook.root()).unwrap();
    }

    #[test]
    fn pictures() {
        let notebook = scratch("pictures");
        notebook.create("A:B").unwrap();
        assert_eq!(notebook.save_image("A:B", b"png1", "png").unwrap(), "{{./pasted_image.png}}");
        assert_eq!(notebook.save_image("A:B", b"png2", "png").unwrap(), "{{./pasted_image001.png}}");
        assert_eq!(std::fs::read(notebook.root().join("A/B/pasted_image001.png")).unwrap(), b"png2");
        // The folder is the page's own: no new page appears.
        let names: Vec<String> = notebook.pages().into_iter().map(|page| page.name).collect();
        assert_eq!(names, ["A", "A:B"]);
        assert_eq!(notebook.image_path("A:B", "./pasted_image.png"), notebook.root().join("A/B/./pasted_image.png"));
        assert_eq!(notebook.image_path("A:B", "/tmp/x.png"), PathBuf::from("/tmp/x.png"));

        let text = "intro\n{{./pasted_image.png}}\nsee {{./a.jpg?width=300}} and {{./doc.pdf}}\n";
        assert_eq!(images(text), [(1, "./pasted_image.png".to_string()), (2, "./a.jpg".to_string())]);

        // A copy of the page has its pictures too.
        let copy = notebook.duplicate("A:B").unwrap();
        assert!(notebook.attachments(&copy).join("pasted_image001.png").exists());
        std::fs::remove_dir_all(notebook.root()).unwrap();
    }

    #[test]
    fn names_and_files() {
        let notebook = Notebook::new(PathBuf::from("/n"));
        assert_eq!(notebook.path_of("Projects:Next Term"), PathBuf::from("/n/Projects/Next_Term.txt"));
        assert_eq!(notebook.path_of("What?"), PathBuf::from("/n/What%3F.txt"));
        assert_eq!(notebook.page_of(Path::new("/n/Projects/Next_Term.txt")).as_deref(), Some("Projects:Next Term"));
        assert_eq!(notebook.page_of(Path::new("/n/What%3F.txt")).as_deref(), Some("What?"));
        assert_eq!(notebook.page_of(Path::new("/elsewhere/a.txt")), None);
        assert_eq!(clean_name(" Rust : Async ").unwrap(), "Rust:Async");
        assert!(clean_name("a::b").is_err());
        assert!(clean_name("  ").is_err());
        assert!(clean_name("a/b").is_err());
    }

    #[test]
    fn pages_are_created_listed_searched_renamed_and_deleted() {
        let notebook = scratch("pages");
        notebook.create("Rust").unwrap();
        notebook.append("Rust:Async Code", &note("2026-12-18 14:02", "~/a/main.rs:3", "async fn go() {}")).unwrap();
        notebook.create("journal").unwrap();
        assert!(notebook.root().join("notebook.zim").exists());
        let names: Vec<(String, usize)> = notebook.pages().into_iter().map(|page| (page.name, page.depth)).collect();
        assert_eq!(names, [("journal".into(), 0), ("Rust".into(), 0), ("Rust:Async Code".into(), 1)]);

        let text = std::fs::read_to_string(notebook.path_of("Rust:Async Code")).unwrap();
        assert!(text.starts_with("Content-Type: text/x-zim-wiki\nWiki-Format: zim 0.6\nCreation-Date: "));
        assert!(text.contains("\n\n====== Async Code ======\nCreated "));
        assert!(text.ends_with("\n\n==== 2026-12-18 14:02 · ~/a/main.rs:3 ====\n'''\nasync fn go() {}\n'''\n"), "{text}");
        assert!(without_header(&text).starts_with("====== Async Code ======\n"));

        let hits = notebook.search("ASYNC");
        assert_eq!(hits[0], Hit { page: "Rust:Async Code".into(), line: None, text: "Rust:Async Code".into() });
        assert!(hits.iter().any(|hit| hit.line.is_some() && hit.text == "async fn go() {}"));
        // The header doesn't match.
        assert!(notebook.search("x-zim-wiki").is_empty());

        notebook.rename("Rust", "Languages:Rust").unwrap();
        let names: Vec<String> = notebook.pages().into_iter().map(|page| page.name).collect();
        assert_eq!(names, ["journal", "Languages", "Languages:Rust", "Languages:Rust:Async Code"]);
        assert!(std::fs::read_to_string(notebook.path_of("Languages:Rust")).unwrap().contains("====== Rust ======"));
        assert!(notebook.rename("journal", "Languages:Rust").is_err());

        assert_eq!(notebook.sub_pages("Languages:Rust"), 1);
        assert_eq!(notebook.duplicate("Languages:Rust").unwrap(), "Languages:Rust copy");
        assert_eq!(notebook.duplicate("Languages:Rust").unwrap(), "Languages:Rust copy 2");
        let copy = std::fs::read_to_string(notebook.path_of("Languages:Rust copy")).unwrap();
        assert!(copy.contains("====== Rust copy ======") && copy.contains("async") == false);
        assert_eq!(notebook.sub_pages("Languages:Rust copy"), 0);
        std::fs::remove_dir_all(notebook.root()).unwrap();
    }
}
