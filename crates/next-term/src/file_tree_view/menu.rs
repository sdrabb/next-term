//! The file tree's right-click menu and its file commands: new file or
//! folder, rename, duplicate, cut / copy / paste, delete, copy the path,
//! open a terminal there, show in the system's file manager.
//!
//! The same commands have keys while the tree has focus (nvim-tree's):
//! `a` new file (`a/b.rs` makes the folders too; a trailing `/` makes a
//! folder), `A` new folder, `r` or F2 rename, `d` or Delete delete, `D`
//! duplicate, `y` copy, `x` cut, `p` paste, `c` copy the path, `C` copy
//! the path from the project folder, `R` re-read the folders.
//!
//! A name is typed in a line at the top of the tree (Enter: done, Esc:
//! cancel); deleting asks first (`y` or Enter: yes) and moves to the trash
//! when the system has one.

use std::path::{Path, PathBuf};

use gpui::{ClipboardItem, Context, Pixels, Point};
use nt_project::EntryKind;
use nt_project::file_ops::{self, Deleted};

use super::{FileTreeEvent, FileTreeView};
use crate::line_input::LineInput;

/// A file command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum TreeOp {
    Open(PathBuf),
    /// Ask for a name, then create a file (or folder) in this folder.
    NewFile(PathBuf),
    NewFolder(PathBuf),
    Rename(PathBuf),
    Duplicate(PathBuf),
    Delete(PathBuf),
    Copy(PathBuf),
    Cut(PathBuf),
    /// Paste the copied or cut file into this folder.
    Paste(PathBuf),
    CopyName(PathBuf),
    CopyPath(PathBuf),
    CopyRelativePath(PathBuf),
    OpenTerminal(PathBuf),
    Reveal(PathBuf),
    Refresh,
}

/// One entry of the menu (a separator without `op`).
pub(super) struct TreeMenuItem {
    pub label: String,
    pub key: &'static str,
    pub op: Option<TreeOp>,
    pub danger: bool,
}

/// The open menu.
pub(super) struct TreeMenu {
    pub position: Point<Pixels>,
    pub items: Vec<TreeMenuItem>,
    pub selected: usize,
}

/// What a typed name is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum NameFor {
    NewFile(PathBuf),
    NewFolder(PathBuf),
    Rename(PathBuf),
}

/// A name being typed.
pub(super) struct NamePrompt {
    pub label: String,
    pub text: LineInput,
    pub purpose: NameFor,
}

fn item(label: impl Into<String>, key: &'static str, op: TreeOp) -> TreeMenuItem {
    TreeMenuItem { label: label.into(), key, op: Some(op), danger: false }
}

fn separator() -> TreeMenuItem {
    TreeMenuItem { label: String::new(), key: "", op: None, danger: false }
}

impl FileTreeView {
    /// The folder new things go in for `path`: itself if a folder, else
    /// its parent.
    fn folder_for(path: &Path) -> PathBuf {
        if path.is_dir() {
            path.to_path_buf()
        } else {
            path.parent().map_or_else(|| path.to_path_buf(), Path::to_path_buf)
        }
    }

    /// The selected row's path, or the project folder.
    pub(super) fn target(&self) -> Option<PathBuf> {
        if self.changes_mode {
            return self.selected_change().map(|(path, _)| path);
        }
        let tree = self.tree.as_ref()?;
        Some(
            tree.entries()
                .get(self.selected)
                .map_or_else(|| tree.root().to_path_buf(), |entry| entry.path.clone()),
        )
    }

    /// The menu for `path` (a row, or the project folder for empty space).
    fn menu_items(&self, path: &Path, is_root: bool) -> Vec<TreeMenuItem> {
        let folder = Self::folder_for(path);
        let mut items = Vec::new();
        if path.is_file() {
            items.push(item("Open", "Enter", TreeOp::Open(path.to_path_buf())));
            items.push(separator());
        }
        items.push(item("New file…", "a", TreeOp::NewFile(folder.clone())));
        items.push(item("New folder…", "A", TreeOp::NewFolder(folder.clone())));
        items.push(separator());
        if !is_root {
            items.push(item("Cut", "x", TreeOp::Cut(path.to_path_buf())));
            items.push(item("Copy", "y", TreeOp::Copy(path.to_path_buf())));
        }
        if let Some((copied, cut)) = &self.clipboard {
            let name = copied.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let verb = if *cut { "Move" } else { "Paste" };
            items.push(item(format!("{verb} {name} here"), "p", TreeOp::Paste(folder.clone())));
        }
        if !is_root {
            items.push(item("Duplicate", "D", TreeOp::Duplicate(path.to_path_buf())));
            items.push(item("Rename…", "r", TreeOp::Rename(path.to_path_buf())));
        }
        items.push(separator());
        let name_label = if path.is_dir() { "Copy folder name" } else { "Copy file name" };
        items.push(item(name_label, "", TreeOp::CopyName(path.to_path_buf())));
        items.push(item("Copy path", "c", TreeOp::CopyPath(path.to_path_buf())));
        items.push(item("Copy relative path", "C", TreeOp::CopyRelativePath(path.to_path_buf())));
        items.push(separator());
        items.push(item("Open terminal here", "", TreeOp::OpenTerminal(folder)));
        items.push(item(
            if cfg!(target_os = "macos") { "Reveal in Finder" } else { "Show in file manager" },
            "",
            TreeOp::Reveal(path.to_path_buf()),
        ));
        items.push(item("Refresh", "R", TreeOp::Refresh));
        if !is_root {
            items.push(separator());
            items.push(TreeMenuItem {
                label: "Delete".into(),
                key: "d",
                op: Some(TreeOp::Delete(path.to_path_buf())),
                danger: true,
            });
        }
        items
    }

    /// Right-click on row `row` (or on empty space: `None`) at `position`.
    pub(super) fn open_menu(&mut self, row: Option<usize>, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(tree) = &self.tree else { return };
        let (path, is_root) = match row.and_then(|row| tree.entries().get(row)) {
            Some(entry) => (entry.path.clone(), false),
            None => (tree.root().to_path_buf(), true),
        };
        if let Some(row) = row {
            self.selected = row;
        }
        let items = self.menu_items(&path, is_root);
        let selected = items.iter().position(|item| item.op.is_some()).unwrap_or(0);
        self.menu = Some(TreeMenu { position, items, selected });
        cx.notify();
    }

    /// Moves the menu's highlight.
    pub(super) fn move_in_menu(&mut self, forward: bool) {
        let Some(menu) = &mut self.menu else { return };
        let count = menu.items.len();
        let mut index = menu.selected;
        for _ in 0..count {
            index = if forward { (index + 1) % count } else { (index + count - 1) % count };
            if menu.items[index].op.is_some() {
                menu.selected = index;
                return;
            }
        }
    }

    /// Runs menu entry `index`.
    pub(super) fn pick(&mut self, index: usize, cx: &mut Context<Self>) {
        let op = self
            .menu
            .take()
            .and_then(|menu| menu.items.into_iter().nth(index))
            .and_then(|item| item.op);
        if let Some(op) = op {
            self.run(op, cx);
        }
        cx.notify();
    }

    /// The command for a key in the tree (on the selected row), if any.
    pub(super) fn key_op(&self, key: &str) -> Option<TreeOp> {
        let path = self.target()?;
        let root = self.tree.as_ref()?.root().to_path_buf();
        let is_root = path == root;
        let folder = Self::folder_for(&path);
        Some(match key {
            "a" => TreeOp::NewFile(folder),
            "A" => TreeOp::NewFolder(folder),
            "r" | "f2" if !is_root => TreeOp::Rename(path),
            "d" | "delete" if !is_root => TreeOp::Delete(path),
            "D" if !is_root => TreeOp::Duplicate(path),
            "y" if !is_root => TreeOp::Copy(path),
            "x" if !is_root => TreeOp::Cut(path),
            "p" if self.clipboard.is_some() => TreeOp::Paste(folder),
            "c" => TreeOp::CopyPath(path),
            "C" => TreeOp::CopyRelativePath(path),
            "R" => TreeOp::Refresh,
            _ => return None,
        })
    }

    /// Does `op` (asking for a name, or for a yes, first when needed).
    pub(super) fn run(&mut self, op: TreeOp, cx: &mut Context<Self>) {
        self.message = None;
        let root = self.tree.as_ref().map(|tree| tree.root().to_path_buf()).unwrap_or_default();
        let relative = |path: &Path| path.strip_prefix(&root).unwrap_or(path).display().to_string();
        match op {
            TreeOp::Open(path) => cx.emit(FileTreeEvent::OpenFile(path)),
            TreeOp::NewFile(folder) => {
                self.prompt = Some(NamePrompt {
                    label: format!("New file in {}/", relative(&folder)).replace("//", "/"),
                    text: LineInput::default(),
                    purpose: NameFor::NewFile(folder),
                });
            }
            TreeOp::NewFolder(folder) => {
                self.prompt = Some(NamePrompt {
                    label: format!("New folder in {}/", relative(&folder)).replace("//", "/"),
                    text: LineInput::default(),
                    purpose: NameFor::NewFolder(folder),
                });
            }
            TreeOp::Rename(path) => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.prompt = Some(NamePrompt {
                    label: format!("Rename {name} to"),
                    text: LineInput::new(name),
                    purpose: NameFor::Rename(path),
                });
            }
            TreeOp::Delete(path) => {
                let what = if path.is_dir() { "folder" } else { "file" };
                self.confirm_delete = Some((format!("Delete {what} {}?", relative(&path)), path));
            }
            TreeOp::Duplicate(path) => match file_ops::duplicate(&path) {
                Ok(copy) => self.done(&copy, format!("Created {}", relative(&copy)), cx),
                Err(error) => self.fail(error, cx),
            },
            TreeOp::Copy(path) => {
                self.say(format!("Copied {} (p pastes it)", relative(&path)), false, cx);
                self.clipboard = Some((path, false));
            }
            TreeOp::Cut(path) => {
                self.say(format!("Cut {} (p moves it)", relative(&path)), false, cx);
                self.clipboard = Some((path, true));
            }
            TreeOp::Paste(folder) => {
                let Some((source, cut)) = self.clipboard.clone() else { return };
                let result = if cut {
                    file_ops::move_into(&source, &folder)
                } else {
                    file_ops::copy_into(&source, &folder)
                };
                match result {
                    Ok(target) => {
                        if cut {
                            self.clipboard = None;
                            cx.emit(FileTreeEvent::Renamed { from: source, to: target.clone() });
                        }
                        self.done(&target, format!("Pasted {}", relative(&target)), cx);
                    }
                    Err(error) => self.fail(error, cx),
                }
            }
            TreeOp::CopyName(path) => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                cx.write_to_clipboard(ClipboardItem::new_string(name.clone()));
                self.say(format!("Copied {name}"), false, cx);
            }
            TreeOp::CopyPath(path) => {
                cx.write_to_clipboard(ClipboardItem::new_string(path.display().to_string()));
                self.say(format!("Copied {}", path.display()), false, cx);
            }
            TreeOp::CopyRelativePath(path) => {
                let text = relative(&path);
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                self.say(format!("Copied {text}"), false, cx);
            }
            TreeOp::OpenTerminal(folder) => cx.emit(FileTreeEvent::OpenTerminal(folder)),
            TreeOp::Reveal(path) => reveal_in_file_manager(&path),
            TreeOp::Refresh => {
                if let Some(tree) = &mut self.tree
                    && let Err(error) = tree.refresh()
                {
                    self.fail(error, cx);
                }
            }
        }
        cx.notify();
    }

    /// Enter on the name line.
    pub(super) fn submit_prompt(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = self.prompt.take() else { return };
        let root = self.tree.as_ref().map(|tree| tree.root().to_path_buf()).unwrap_or_default();
        let relative = |path: &Path| path.strip_prefix(&root).unwrap_or(path).display().to_string();
        let result = match &prompt.purpose {
            NameFor::NewFile(folder) => file_ops::create(folder, prompt.text.text()),
            NameFor::NewFolder(folder) => file_ops::create_folder(folder, prompt.text.text()),
            NameFor::Rename(path) => file_ops::rename(path, prompt.text.text()),
        };
        match result {
            Ok(path) => {
                if let NameFor::Rename(old) = &prompt.purpose {
                    cx.emit(FileTreeEvent::Renamed { from: old.clone(), to: path.clone() });
                }
                let verb = match prompt.purpose {
                    NameFor::Rename(_) => "Renamed to",
                    _ => "Created",
                };
                self.done(&path, format!("{verb} {}", relative(&path)), cx);
                // A new file opens, ready to type in.
                if matches!(prompt.purpose, NameFor::NewFile(_)) && path.is_file() {
                    cx.emit(FileTreeEvent::OpenFile(path));
                }
            }
            Err(error) => {
                // Keep what was typed, to fix it.
                self.say(format!("{error:#}"), true, cx);
                self.prompt = Some(prompt);
            }
        }
        cx.notify();
    }

    /// The answer to "Delete …?".
    pub(super) fn answer_delete(&mut self, yes: bool, cx: &mut Context<Self>) {
        let Some((_, path)) = self.confirm_delete.take() else { return };
        if yes {
            match file_ops::delete(&path) {
                Ok(how) => {
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let message = match how {
                        Deleted::ToTrash => format!("Moved {name} to the trash"),
                        Deleted::ForGood => format!("Deleted {name}"),
                    };
                    self.say(message, false, cx);
                    if let Some(tree) = &mut self.tree {
                        let _ = tree.refresh();
                        let count = tree.entries().len();
                        self.selected = self.selected.min(count.saturating_sub(1));
                    }
                    cx.emit(FileTreeEvent::Deleted(path));
                }
                Err(error) => self.fail(error, cx),
            }
        }
        cx.notify();
    }

    /// After a change: re-read the folders, select `path`, say `message`.
    fn done(&mut self, path: &Path, message: String, cx: &mut Context<Self>) {
        self.say(message, false, cx);
        if let Some(tree) = &mut self.tree {
            let _ = tree.refresh();
        }
        self.reveal(path, cx);
    }

    fn fail(&mut self, error: anyhow::Error, cx: &mut Context<Self>) {
        self.say(format!("{error:#}"), true, cx);
    }

    /// Says what happened: under the tree, and as a toast.
    fn say(&mut self, message: String, error: bool, cx: &mut Context<Self>) {
        let toast = if error { crate::toast::Toast::failed(message.clone()) } else { crate::toast::Toast::done(message.clone()) };
        cx.emit(FileTreeEvent::Notify(toast));
        self.message = Some((message, error));
    }

    /// Whether the tree is in a menu, a name or a question (keys go there,
    /// not to the tree's own bindings).
    pub(super) fn is_busy(&self) -> bool {
        self.menu.is_some() || self.prompt.is_some() || self.confirm_delete.is_some()
    }

    /// Whether row `index` is a folder.
    #[allow(dead_code)]
    pub(super) fn is_folder(&self, index: usize) -> bool {
        self.tree
            .as_ref()
            .and_then(|tree| tree.entries().get(index))
            .is_some_and(|entry| entry.kind == EntryKind::Directory)
    }
}

/// Opens the system's file manager on `path` (selecting it on macOS).
fn reveal_in_file_manager(path: &Path) {
    let result = if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg("-R").arg(path).spawn()
    } else {
        let folder = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
        std::process::Command::new("xdg-open").arg(folder).spawn()
    };
    if let Err(error) = result {
        log::warn!("could not open the file manager: {error}");
    }
}
