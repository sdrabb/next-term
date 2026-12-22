//! The sidebar showing the project's files.
//!
//! Wraps an `nt_project::FileTree` (which decides what rows exist) and draws
//! it with GPUI's `uniform_list`, which only builds the rows on screen, so
//! a huge expanded tree costs no more to draw than a small one.
//!
//! Keys (Vim-style, plus arrows), while the tree has focus:
//! - `j` / `k` (or ↓ / ↑): move the selection;
//! - `l` / → : expand a folder; `h` / ← : collapse, or jump to the parent;
//! - Enter: open a file, or expand/collapse a folder;
//! - Escape: go back to the focused pane.
//!
//! Right-click (or keys `a`, `A`, `r`, `d`, `y`, `x`, `p`, ...) creates,
//! renames, copies, moves and deletes files and folders; see `menu.rs`.
//!
//! Opening a file is reported to the workspace with
//! [`FileTreeEvent::OpenFile`]; the workspace decides where to show it.
//!
//! Changed files are marked as in VS Code: every couple of seconds the
//! tree asks git which files changed (in the background) and colours them
//! with a letter on the right (M modified, A added, U untracked/new,
//! R renamed, ! conflict); folders holding changes get a dot. When that
//! changes, the listed folders are also re-read, so files created by other
//! programs (an agent in a terminal, say) appear without a manual refresh.

mod changes;
mod menu;

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, AppContext as _, Context, EventEmitter, ExternalPaths, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, ParentElement as _, Render, Rgba, ScrollStrategy,
    StatefulInteractiveElement as _, Styled as _, Task, UniformListScrollHandle, Window, anchored,
    deferred, div, px, uniform_list,
};
use nt_project::{EntryKind, FileStatus, FileTree, GitStatus};

use crate::icons::Icon;
use crate::line_input::LineKey;
use crate::actions::{Activate, Collapse, Dismiss, Expand, SelectNext, SelectPrevious};
use crate::chrome;
use crate::file_colors;
use crate::syntax_theme;
use crate::workspace::TabTooltip;

/// Height of one row.
const ROW_HEIGHT: f32 = 24.0;
/// Extra indentation per nesting level.
const INDENT_PER_LEVEL: f32 = 14.0;
/// How often git is asked which files changed.
const STATUS_INTERVAL: Duration = Duration::from_secs(2);

/// What the file tree asks its owner to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileTreeEvent {
    /// Show this file.
    OpenFile(PathBuf),
    /// Show this file with its diff against the last commit.
    OpenDiff(PathBuf),
    /// The user pressed Escape: give focus back to the panes.
    Dismiss,
    /// Open a terminal in this folder.
    OpenTerminal(PathBuf),
    /// A file or folder was renamed or moved (open editors follow it).
    Renamed { from: PathBuf, to: PathBuf },
    /// A file or folder was deleted.
    Deleted(PathBuf),
    /// Something was done (created, renamed, copied, ...) or failed: say so.
    Notify(crate::toast::Toast),
}

/// The sidebar view.
pub struct FileTreeView {
    /// The rows; `None` if the project folder couldn't be read.
    tree: Option<FileTree>,
    /// Shown instead of the rows when something went wrong.
    error: Option<String>,
    /// Index of the highlighted row.
    selected: usize,
    /// Keyboard focus for this view.
    focus_handle: FocusHandle,
    /// Lets us scroll the list to keep the selected row visible.
    scroll: UniformListScrollHandle,
    /// The changed files, from the last `git status` (`None` outside a
    /// git repository).
    git: Option<GitStatus>,
    /// The repository's current branch (or short commit), for the
    /// project header; loaded with the status.
    branch: Option<String>,
    /// Showing the changed files instead of the folders (see changes.rs).
    changes_mode: bool,
    change_selected: usize,
    change_scroll: UniformListScrollHandle,
    /// The right-click menu, a name being typed, a delete to confirm
    /// (text, path), and the last result (text, is_error); see `menu.rs`.
    menu: Option<menu::TreeMenu>,
    prompt: Option<menu::NamePrompt>,
    confirm_delete: Option<(String, PathBuf)>,
    message: Option<(String, bool)>,
    /// A copied (false) or cut (true) file or folder, to paste.
    clipboard: Option<(PathBuf, bool)>,
    /// Keeps the loop that refreshes `git` running.
    _status_watcher: Task<()>,
}

impl EventEmitter<FileTreeEvent> for FileTreeView {}

impl Focusable for FileTreeView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl FileTreeView {
    /// A tree for the project in `root`.
    pub fn new(root: &Path, cx: &mut Context<Self>) -> Self {
        let (tree, error) = match FileTree::open(root) {
            Ok(tree) => (Some(tree), None),
            Err(error) => (None, Some(format!("{error:#}"))),
        };
        Self {
            tree,
            error,
            selected: 0,
            focus_handle: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            git: None,
            branch: None,
            changes_mode: false,
            change_selected: 0,
            change_scroll: UniformListScrollHandle::new(),
            menu: None,
            prompt: None,
            confirm_delete: None,
            message: None,
            clipboard: None,
            _status_watcher: Self::watch_status(cx),
        }
    }

    /// Every [`STATUS_INTERVAL`], runs `git status` on a background thread
    /// and applies the result. Stops when the view is dropped.
    fn watch_status(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(root) = this.update(cx, |this, _| this.root().map(Path::to_path_buf)) else {
                    break; // The view is gone.
                };
                if let Some(root) = root {
                    let (status, branch) = cx
                        .background_executor()
                        .spawn(async move { (GitStatus::load(&root), current_branch(&root)) })
                        .await;
                    if this
                        .update(cx, |this, cx| {
                            if this.branch != branch {
                                this.branch = branch;
                                cx.notify();
                            }
                            this.apply_status(status, cx)
                        })
                        .is_err()
                    {
                        break;
                    }
                }
                cx.background_executor().timer(STATUS_INTERVAL).await;
            }
        })
    }

    /// Takes a new `git status`. If it differs from the last one, files may
    /// have been created or deleted, so the listed folders are re-read too
    /// (keeping the selection on the same path).
    fn apply_status(&mut self, status: Option<GitStatus>, cx: &mut Context<Self>) {
        if status == self.git {
            return;
        }
        self.git = status;
        if let Some(tree) = &mut self.tree {
            let selected_path = tree
                .entries()
                .get(self.selected)
                .map(|entry| entry.path.clone());
            if tree.refresh().is_ok() {
                let entries = tree.entries();
                self.selected = selected_path
                    .and_then(|path| entries.iter().position(|entry| entry.path == path))
                    .unwrap_or(self.selected)
                    .min(entries.len().saturating_sub(1));
            }
        }
        cx.notify();
    }

    /// The colour and marker of a row for its git state: changed files get
    /// a status colour and letter, folders holding changes a dot.
    fn git_decoration(&self, path: &Path, is_folder: bool) -> Option<(Rgba, char)> {
        let git = self.git.as_ref()?;
        if is_folder {
            return git
                .folder_has_changes(path)
                .then(|| (syntax_theme::modified(), '●'));
        }
        let status = git.file(path)?;
        let color = match status {
            FileStatus::Modified | FileStatus::Renamed => syntax_theme::modified(),
            FileStatus::Added | FileStatus::Untracked => syntax_theme::added(),
            FileStatus::Deleted | FileStatus::Conflicted => syntax_theme::removed(),
        };
        Some((color, status.letter()))
    }

    /// How many files changed, as of the last `git status`.
    pub fn change_count(&self) -> usize {
        self.git.as_ref().map_or(0, GitStatus::changed_count)
    }

    /// The project folder shown, if it could be read.
    pub fn root(&self) -> Option<&Path> {
        self.tree.as_ref().map(|tree| tree.root())
    }

    /// The project's git branch (or short commit when detached), if it's
    /// in a repository.
    pub fn branch(&self) -> Option<&str> {
        self.branch.as_deref()
    }

    /// Shows a different folder (e.g. the project a terminal moved to).
    pub fn set_root(&mut self, root: &Path, cx: &mut Context<Self>) {
        match FileTree::open(root) {
            Ok(tree) => {
                self.tree = Some(tree);
                self.error = None;
            }
            Err(error) => self.error = Some(format!("{error:#}")),
        }
        self.selected = 0;
        cx.notify();
    }

    /// Expands the folders down to `path` and selects it. Returns false if
    /// it isn't in the tree (outside the project, or ignored).
    pub fn reveal(&mut self, path: &Path, cx: &mut Context<Self>) -> bool {
        let Some(row) = self.tree.as_mut().and_then(|tree| tree.reveal(path)) else {
            return false;
        };
        self.select(row, cx);
        true
    }

    /// Number of visible rows.
    fn row_count(&self) -> usize {
        self.tree.as_ref().map_or(0, |tree| tree.entries().len())
    }

    /// Highlights row `index` and scrolls it into view.
    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        let count = self.row_count();
        if count == 0 {
            return;
        }
        self.selected = index.min(count - 1);
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// Runs a tree operation, showing any error it reports.
    fn change_tree(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut FileTree) -> anyhow::Result<()>,
    ) {
        if let Some(tree) = &mut self.tree {
            self.error = change(tree).err().map(|error| format!("{error:#}"));
            cx.notify();
        }
    }

    /// Opens the file in row `index`, or expands/collapses the folder.
    fn activate_row(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(entry) = self
            .tree
            .as_ref()
            .and_then(|tree| tree.entries().get(index))
        else {
            return;
        };
        match entry.kind {
            EntryKind::File => cx.emit(FileTreeEvent::OpenFile(entry.path.clone())),
            EntryKind::Directory => self.change_tree(cx, |tree| tree.toggle(index)),
        }
    }

    // ----- Action handlers --------------------------------------------------

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        if self.changes_mode {
            return self.select_change(self.change_selected + 1, cx);
        }
        self.select(self.selected + 1, cx);
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        if self.changes_mode {
            return self.select_change(self.change_selected.saturating_sub(1), cx);
        }
        self.select(self.selected.saturating_sub(1), cx);
    }

    fn activate(&mut self, _: &Activate, _: &mut Window, cx: &mut Context<Self>) {
        if self.changes_mode {
            return self.open_change(self.change_selected, false, cx);
        }
        self.activate_row(self.selected, cx);
    }

    /// Expands the selected folder; on an expanded folder, moves into it.
    fn expand(&mut self, _: &Expand, _: &mut Window, cx: &mut Context<Self>) {
        if self.changes_mode {
            return self.open_change(self.change_selected, false, cx);
        }
        let selected = self.selected;
        let Some(entry) = self
            .tree
            .as_ref()
            .and_then(|tree| tree.entries().get(selected))
        else {
            return;
        };
        match (entry.kind, entry.expanded) {
            (EntryKind::Directory, false) => self.change_tree(cx, |tree| tree.expand(selected)),
            (EntryKind::Directory, true) => self.select(selected + 1, cx),
            (EntryKind::File, _) => {}
        }
    }

    /// Collapses the selected folder; otherwise jumps to the parent folder.
    fn collapse(&mut self, _: &Collapse, _: &mut Window, cx: &mut Context<Self>) {
        if self.changes_mode {
            return;
        }
        let selected = self.selected;
        let Some(tree) = &mut self.tree else { return };
        let Some(entry) = tree.entries().get(selected) else {
            return;
        };
        if entry.kind == EntryKind::Directory && entry.expanded {
            tree.collapse(selected);
            cx.notify();
        } else if let Some(parent) = tree.parent_index(selected) {
            self.select(parent, cx);
        }
    }

    fn dismiss(&mut self, _: &Dismiss, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(FileTreeEvent::Dismiss);
    }

    /// Keys for the file commands, the menu, the name line and questions
    /// (the moving keys are bindings; see actions.rs).
    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        // A name being typed, before the shortcuts: Ctrl+← → and the like
        // edit it.
        if self.menu.is_none()
            && self.confirm_delete.is_none()
            && let Some(prompt) = &mut self.prompt
        {
            match prompt.text.key(keystroke) {
                LineKey::Cancel => self.prompt = None,
                LineKey::Submit => self.submit_prompt(cx),
                LineKey::Changed => {}
                LineKey::Ignored => return,
            }
            cx.stop_propagation();
            return cx.notify();
        }
        if modifiers.control || modifiers.platform || modifiers.alt {
            return;
        }
        let key = if keystroke.key.chars().count() > 1 {
            keystroke.key.as_str()
        } else {
            keystroke.key_char.as_deref().unwrap_or(keystroke.key.as_str())
        };
        if self.menu.is_some() {
            match key {
                "j" | "down" => self.move_in_menu(true),
                "k" | "up" => self.move_in_menu(false),
                "enter" => {
                    let index = self.menu.as_ref().map_or(0, |menu| menu.selected);
                    self.pick(index, cx);
                }
                _ => self.menu = None,
            }
        } else if self.confirm_delete.is_some() {
            self.answer_delete(matches!(key, "y" | "enter"), cx);
        } else if key == "tab" {
            self.show_changes(!self.changes_mode, cx);
        } else if key == "=" && self.changes_mode {
            self.open_change(self.change_selected, true, cx);
        } else if let Some(op) = self.key_op(key) {
            self.run(op, cx);
        } else {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The name line, the delete question, or the last result, under the
    /// header.
    fn render_status(&self) -> Option<gpui::AnyElement> {
        let line = |text: String, color: Rgba| {
            div()
                .flex_shrink_0()
                .px_2()
                .py_1()
                .border_b_1()
                .border_color(chrome::divider())
                .text_color(color)
                .child(text)
                .into_any_element()
        };
        if let Some(prompt) = &self.prompt {
            let error = self
                .message
                .as_ref()
                .filter(|(_, is_error)| *is_error)
                .map(|(text, _)| format!("\n{text}"))
                .unwrap_or_default();
            return Some(line(
                format!("{}: {}  (Enter / Esc){error}", prompt.label, prompt.text.text_with_bar()),
                chrome::view_active(),
            ));
        }
        if let Some((question, _)) = &self.confirm_delete {
            return Some(line(format!("{question}  y / Enter: yes"), chrome::error_text()));
        }
        let (text, is_error) = self.message.as_ref()?;
        Some(line(
            text.clone(),
            if *is_error { chrome::error_text() } else { chrome::hint_text() },
        ))
    }

    /// The open right-click menu.
    fn render_menu(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let menu = self.menu.as_ref()?;
        let mut list = div()
            .id("file-tree-menu")
            .flex()
            .flex_col()
            .py_1()
            .min_w(px(220.0))
            .bg(chrome::bar_background())
            .text_color(chrome::bar_text())
            .border_1()
            .border_color(chrome::divider())
            .rounded_md()
            .shadow_lg()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }));
        for (index, item) in menu.items.iter().enumerate() {
            if item.op.is_none() {
                list = list.child(div().my_1().h(px(1.0)).bg(chrome::divider()));
                continue;
            }
            let highlighted = index == menu.selected;
            list = list.child(
                div()
                    .id(("file-tree-menu-item", index))
                    .flex()
                    .justify_between()
                    .gap_4()
                    .px_3()
                    .py(px(2.0))
                    .cursor_pointer()
                    .when(item.danger, |d| d.text_color(chrome::error_text()))
                    .when(highlighted, |d| {
                        d.bg(chrome::accent()).text_color(chrome::text_on_accent())
                    })
                    .hover(|d| d.bg(chrome::divider()))
                    .child(item.label.clone())
                    .child(div().text_color(chrome::hint_text()).child(item.key))
                    .on_click(cx.listener(move |this, _, _, cx| this.pick(index, cx))),
            );
        }
        Some(
            deferred(
                anchored()
                    .position(menu.position)
                    .snap_to_window_with_margin(px(8.0))
                    .child(list),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    // ----- Rendering --------------------------------------------------------

    /// Builds the rows in `range` (only the visible ones are requested).
    fn render_rows(
        &mut self,
        range: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let Some(tree) = &self.tree else {
            return Vec::new();
        };
        let is_focused = self.focus_handle.is_focused(window);
        let entries = tree.entries();

        range
            .filter_map(|index| entries.get(index).map(|entry| (index, entry)))
            .map(|(index, entry)| {
                let arrow = match (entry.kind, entry.expanded) {
                    (EntryKind::Directory, true) => Some(Icon::ChevronDown),
                    (EntryKind::Directory, false) => Some(Icon::ChevronRight),
                    (EntryKind::File, _) => None,
                };
                let is_selected = index == self.selected;
                // Names are coloured by file type.
                let is_folder = entry.kind == EntryKind::Directory;
                let kind = file_colors::kind_of(&entry.name, is_folder);
                // A changed file takes its git colour instead (as in VS
                // Code); a folder keeps its own and just gets the dot.
                let decoration = self.git_decoration(&entry.path, is_folder);
                let name_color = match decoration {
                    Some((color, _)) if !is_folder => color,
                    _ => file_colors::color(kind),
                };
                // The tree's ring says it has the focus; the selection only
                // says where you are.
                let text = if is_selected && is_focused { chrome::text() } else { name_color };
                // A line from each open folder down to its last entry leads
                // from a file up to the folder it's in.
                let guides = (0..entry.depth).map(|level| {
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(px(13.0 + INDENT_PER_LEVEL * level as f32))
                        .w(px(1.0))
                        .bg(chrome::divider())
                });
                let name = entry.name.clone();
                div()
                    .id(("file-tree-row", index))
                    .w_full()
                    .flex()
                    .items_center()
                    .h(px(ROW_HEIGHT))
                    .relative()
                    .rounded_md()
                    .pl(px(7.0 + INDENT_PER_LEVEL * entry.depth as f32))
                    .pr_2()
                    .gap_1()
                    .when(is_selected, |row| row.bg(chrome::divider()))
                    .when(!is_selected, |row| row.children(guides))
                    .text_color(text)
                    .whitespace_nowrap()
                    .child(
                        div()
                            .flex_shrink_0()
                            .size(px(13.0))
                            .children(arrow.map(|arrow| arrow.draw_sized(chrome::hint_text(), 13.0))),
                    )
                    .child(div().flex_1().overflow_hidden().child(entry.name.clone()))
                    // The git letter or dot, at the right edge.
                    .when_some(decoration, |row, (color, letter)| {
                        row.child(
                            div()
                                .flex_shrink_0()
                                .pl_2()
                                .text_color(color)
                                .child(letter.to_string()),
                        )
                    })
                    // Dragged onto a terminal, it pastes the path there (as
                    // a file from another program does).
                    .on_drag(ExternalPaths([entry.path.clone()].into_iter().collect()), move |_, _, _, cx| {
                        cx.new(|_| TabTooltip(name.clone()))
                    })
                    // A click selects the row and opens/toggles it.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.select(index, cx);
                        this.activate_row(index, cx);
                    }))
                    // Right-click: the file commands for this row.
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            window.focus(&this.focus_handle, cx);
                            this.open_menu(Some(index), event.position, cx);
                        }),
                    )
                    .into_any_element()
            })
            .collect()
    }
}

impl Render for FileTreeView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let changed_count = self
            .git
            .as_ref()
            .map(GitStatus::changed_count)
            .filter(|count| *count > 0);

        // While a menu, name or question is up, keys go there: a different
        // key context turns the tree's own bindings (j, k, Enter) off.
        let mut view = div()
            .key_context(crate::line_input::key_context(
                self.prompt.is_some().then_some("FileTreeInput"),
                if self.is_busy() { "FileTreeInput" } else { "FileTree" },
            ))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            // Typing a name: Ctrl+V pastes.
            .on_action(cx.listener(|this, _: &crate::actions::Paste, _, cx| {
                if let Some(prompt) = &mut this.prompt
                    && let Some(line) = crate::line_input::clipboard_line(cx)
                {
                    prompt.text.insert(&line);
                    cx.notify();
                }
            }))
            // Right-click on empty space: commands for the project folder.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.open_menu(None, event.position, cx);
                }),
            )
            .flex()
            .flex_col()
            .size_full()
            .bg(chrome::bar_background())
            .text_xs()
            .on_action(cx.listener(|this, _: &crate::actions::CopyFilePath, _, cx| {
                if let Some(path) = this.target() {
                    this.run(menu::TreeOp::CopyPath(path), cx);
                }
            }))
            .on_action(cx.listener(|this, _: &crate::actions::CopyRelativeFilePath, _, cx| {
                if let Some(path) = this.target() {
                    this.run(menu::TreeOp::CopyRelativePath(path), cx);
                }
            }))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::activate))
            .on_action(cx.listener(Self::expand))
            .on_action(cx.listener(Self::collapse))
            .on_action(cx.listener(Self::dismiss))
            // Header: "Files" and "Changes" (Tab switches).
            .child({
                let tab = |id: &'static str, label: String, active: bool, changes: bool| {
                    div()
                        .id(id)
                        .flex()
                        .items_center()
                        .h_full()
                        .px_2()
                        .cursor_pointer()
                        .border_b_2()
                        .border_color(if active { chrome::accent() } else { chrome::bar_background() })
                        .text_color(if active { chrome::text() } else { chrome::hint_text() })
                        .hover(|style| style.text_color(chrome::bar_text()))
                        .child(label)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.show_changes(changes, cx);
                        }))
                };
                div()
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .h(chrome::TITLE_BAR_HEIGHT)
                    .px_1()
                    .mb_1()
                    .child(tab("tree-files-tab", "Files".into(), !self.changes_mode, false))
                    .child(tab(
                        "tree-changes-tab",
                        match changed_count {
                            Some(count) => format!("Changes {count}"),
                            None => "Changes".into(),
                        },
                        self.changes_mode,
                        true,
                    ))
                    .child(div().flex_1())
                    .when(self.changes_mode, |header| {
                        header.child(div().px_1().text_color(chrome::hint_text()).child("Enter open · = diff"))
                    })
            });

        view = view.children(self.render_status());
        if let Some(error) = &self.error {
            view = view.child(
                div()
                    .p_2()
                    .text_color(chrome::error_text())
                    .child(error.clone()),
            );
        }

        if self.changes_mode {
            return view.child(self.render_changes(cx)).children(self.render_menu(cx));
        }
        view.child(
            uniform_list(
                "file-tree",
                self.row_count(),
                cx.processor(Self::render_rows),
            )
            .px(px(4.0))
            .track_scroll(&self.scroll)
            .flex_1(),
        )
        .children(self.render_menu(cx))
    }
}

/// The branch checked out in the repository holding `folder`, or the short
/// commit id when detached; `None` outside a repository (or without git).
fn current_branch(folder: &Path) -> Option<String> {
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git").arg("-C").arg(folder).args(args).output().ok()?;
        let text = String::from_utf8(output.stdout).ok()?.trim().to_string();
        (output.status.success() && !text.is_empty()).then_some(text)
    };
    git(&["symbolic-ref", "--short", "-q", "HEAD"]).or_else(|| git(&["rev-parse", "--short", "HEAD"]))
}
