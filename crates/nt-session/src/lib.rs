//! Saving and restoring a window between runs.
//!
//! A [`Session`] records both views (Terminals and Code), their tabs and
//! split layouts, and what each pane showed:
//! - a terminal: its folder, the name given to it, and the command to resume the AI agent that
//!   was running in it (e.g. `claude --continue`), if any;
//! - an editor: its file and cursor position.
//!
//! It's saved as JSON, one file per project folder, in the user's state
//! folder (`~/.local/state/next-term/sessions` on Linux,
//! `~/Library/Application Support/next-term/sessions` on macOS).
//!
//! This crate only converts between the live layout (`nt_workspace`) and
//! this saved form; the app decides what to save for each pane and how to
//! recreate it, through the callbacks of [`capture_tabs`] and
//! [`restore_tabs`].

use std::path::{Path, PathBuf};

mod recent;
pub mod review_comments;
pub mod recent_reviews;
pub use recent::Recent;

use anyhow::Context as _;
use nt_workspace::{Axis, Node, PaneId, PaneTree, Split, Tab, Tabs};
use serde::{Deserialize, Serialize};

/// Bumped when the format changes incompatibly; older files are ignored.
pub const FORMAT_VERSION: u32 = 1;

/// Everything restored at startup.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub version: u32,
    /// The theme chosen in the app (overrides the settings file).
    pub theme: Option<String>,
    /// The editor keymap chosen in the app ("vim" / "vscode"; overrides
    /// the settings file).
    pub keymap: Option<String>,
    /// Which view was shown.
    pub active_view: ViewState,
    /// Whether the Code view's file tree was shown.
    pub file_tree_visible: bool,
    /// Custom top-to-bottom order of the left bar's buttons.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub view_bar_order: Vec<String>,
    /// The file tree's width in pixels, if it was resized.
    pub file_tree_width: Option<f32>,
    /// The Notes view's page tree width in pixels, if it was resized.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes_tree_width: Option<f32>,
    /// The folder the file tree showed (it may have followed a terminal).
    pub tree_root: Option<PathBuf>,
    /// The AI agent's panel in the Code view, if it was used.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_panel: Option<AgentPanelState>,
    pub terminals: Option<TabsState>,
    pub code: Option<TabsState>,
}

/// The panel with the AI agents beside the code.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AgentPanelState {
    pub shown: bool,
    /// Under the code instead of at its right.
    pub below: bool,
    pub width: f32,
    pub height: f32,
}

/// Which of the two views.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewState {
    #[default]
    Terminals,
    Code,
}

/// One view's tabs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TabsState {
    /// Index of the tab that was showing.
    pub active: usize,
    pub tabs: Vec<TabState>,
}

/// One tab.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TabState {
    /// Which pane had focus: its index in reading order.
    pub focused: usize,
    /// Whether the focused pane was maximised.
    pub zoomed: bool,
    pub layout: LayoutState,
}

/// A saved split layout.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LayoutState {
    Pane {
        pane: PaneState,
    },
    Split {
        /// `horizontal`: side by side; `vertical`: stacked.
        axis: AxisState,
        ratios: Vec<f32>,
        children: Vec<LayoutState>,
    },
}

/// Split direction (mirrors `nt_workspace::Axis`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AxisState {
    Horizontal,
    Vertical,
}

/// What a pane showed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PaneState {
    Terminal {
        /// The folder it was in.
        cwd: Option<PathBuf>,
        /// Command to type into the new shell to resume what was running
        /// (only for known AI agents, e.g. `claude --continue`).
        resume: Option<String>,
        /// The name the user gave it, if any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    Editor {
        path: PathBuf,
        /// Cursor position, from 0.
        line: usize,
        column: usize,
    },
}

// ----- Live layout -> saved -------------------------------------------------------

/// Saves a view's tabs. `pane_state` describes each pane; panes it returns
/// `None` for are left out (and tabs left empty are dropped). `None` if
/// nothing is left.
pub fn capture_tabs(
    tabs: &Tabs,
    mut pane_state: impl FnMut(PaneId) -> Option<PaneState>,
) -> Option<TabsState> {
    let mut saved = Vec::new();
    let mut active = 0;
    for (index, tab) in tabs.iter().enumerate() {
        let mut order = Vec::new();
        let Some(layout) = capture_node(tab.tree.root(), &mut pane_state, &mut order) else {
            continue;
        };
        if index == tabs.active_index() {
            active = saved.len();
        }
        let focused = order
            .iter()
            .position(|id| *id == tab.focused())
            .unwrap_or(0);
        saved.push(TabState {
            focused,
            zoomed: tab.zoomed,
            layout,
        });
    }
    (!saved.is_empty()).then_some(TabsState {
        active,
        tabs: saved,
    })
}

/// Saves one node; `order` collects the saved panes in reading order.
fn capture_node(
    node: &Node,
    pane_state: &mut impl FnMut(PaneId) -> Option<PaneState>,
    order: &mut Vec<PaneId>,
) -> Option<LayoutState> {
    match node {
        Node::Pane(id) => {
            let pane = pane_state(*id)?;
            order.push(*id);
            Some(LayoutState::Pane { pane })
        }
        Node::Split(split) => {
            let mut children = Vec::new();
            let mut ratios = Vec::new();
            for (child, ratio) in split.children.iter().zip(&split.ratios) {
                if let Some(child) = capture_node(child, pane_state, order) {
                    children.push(child);
                    ratios.push(*ratio);
                }
            }
            match children.len() {
                0 => None,
                1 => children.pop(),
                _ => Some(LayoutState::Split {
                    axis: match split.axis {
                        Axis::Horizontal => AxisState::Horizontal,
                        Axis::Vertical => AxisState::Vertical,
                    },
                    ratios,
                    children,
                }),
            }
        }
    }
}

// ----- Saved -> live layout -------------------------------------------------------

/// Recreates a view's tabs. `create` makes the pane for each saved one and
/// returns its id, or `None` if it can't (e.g. the file is gone); such
/// panes are left out. `None` if no pane could be created.
pub fn restore_tabs(
    saved: &TabsState,
    mut create: impl FnMut(&PaneState) -> Option<PaneId>,
) -> Option<Tabs> {
    let mut tabs = Vec::new();
    let mut active = 0;
    for (index, tab) in saved.tabs.iter().enumerate() {
        let mut order = Vec::new();
        let Some(tree) =
            restore_node(&tab.layout, &mut create, &mut order).and_then(PaneTree::from_root)
        else {
            continue;
        };
        if index == saved.active {
            active = tabs.len();
        }
        let focused = order.get(tab.focused).copied().unwrap_or(order[0]);
        tabs.push(Tab::from_tree(tree, focused, tab.zoomed));
    }
    Tabs::from_tabs(tabs, active)
}

fn restore_node(
    layout: &LayoutState,
    create: &mut impl FnMut(&PaneState) -> Option<PaneId>,
    order: &mut Vec<PaneId>,
) -> Option<Node> {
    match layout {
        LayoutState::Pane { pane } => {
            let id = create(pane)?;
            order.push(id);
            Some(Node::Pane(id))
        }
        LayoutState::Split {
            axis,
            ratios,
            children,
        } => {
            let mut nodes = Vec::new();
            let mut kept_ratios = Vec::new();
            for (index, child) in children.iter().enumerate() {
                if let Some(node) = restore_node(child, create, order) {
                    nodes.push(node);
                    kept_ratios.push(ratios.get(index).copied().unwrap_or(1.0));
                }
            }
            // `PaneTree::from_root` tidies single-child splits and ratios.
            Some(Node::Split(Split {
                axis: match axis {
                    AxisState::Horizontal => Axis::Horizontal,
                    AxisState::Vertical => Axis::Vertical,
                },
                children: nodes,
                ratios: kept_ratios,
            }))
        }
    }
}

// ----- Files ------------------------------------------------------------------------

/// Where the session for `project` is stored.
pub fn session_path(project: &Path) -> Option<PathBuf> {
    let base = dirs::state_dir().or_else(dirs::data_local_dir)?;
    Some(
        base.join("next-term")
            .join("sessions")
            .join(file_name_for(project)),
    )
}

/// A file name for a project folder: the path with unusual characters
/// replaced, e.g. `/home/me/src/app` -> `home_me_src_app.json`.
fn file_name_for(project: &Path) -> String {
    let name: String = project
        .to_string_lossy()
        .trim_start_matches('/')
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '.' {
                ch
            } else {
                '_'
            }
        })
        .collect();
    format!("{name}.json")
}

/// Loads a session from `path`. `None` (logged) if it's missing, broken,
/// or from an incompatible version.
pub fn load(path: &Path) -> Option<Session> {
    let text = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str::<Session>(&text) {
        Ok(session) if session.version == FORMAT_VERSION => Some(session),
        Ok(_) => {
            log::info!("ignoring session from another version: {}", path.display());
            None
        }
        Err(error) => {
            log::warn!("ignoring unreadable session {}: {error}", path.display());
            None
        }
    }
}

/// Saves `session` to `path`. Writes a temporary file first and renames
/// it, so a crash mid-write never leaves a broken session.
pub fn save(path: &Path, session: &Session) -> anyhow::Result<()> {
    write_json(path, session)
}

fn write_json(path: &Path, value: &impl Serialize) -> anyhow::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)
            .with_context(|| format!("creating {}", folder.display()))?;
    }
    let text = serde_json::to_string_pretty(value)?;
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, text).with_context(|| format!("writing {}", temporary.display()))?;
    std::fs::rename(&temporary, path).with_context(|| format!("saving {}", path.display()))?;
    Ok(())
}

// ----- Notebooks ----------------------------------------------------------------------

/// The Notes view's notebooks, shared by every project and window: the
/// one shown, the ones chosen before, and each one's pinned and open pages.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Notebooks {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<PathBuf>,
    #[serde(default)]
    pub known: Vec<PathBuf>,
    #[serde(default)]
    pub pinned: std::collections::BTreeMap<PathBuf, Vec<String>>,
    /// Each notebook's open page.
    #[serde(default)]
    pub open: std::collections::BTreeMap<PathBuf, String>,
    /// The Notes list shows the recent notes (else the folders), and which
    /// folders of each notebook are unfolded.
    #[serde(default)]
    pub recent_notes: bool,
    #[serde(default)]
    pub unfolded: std::collections::BTreeMap<PathBuf, Vec<String>>,
    /// The note is a narrow column in the middle, not as wide as the window.
    #[serde(default)]
    pub narrow_page: bool,
    /// The tasks of the TODO view there was are in the notes now.
    #[serde(default)]
    pub tasks_copied: bool,
}

/// Where [`Notebooks`] is kept.
pub fn notebooks_path() -> Option<PathBuf> {
    let base = dirs::state_dir().or_else(dirs::data_local_dir)?;
    Some(base.join("next-term").join("notebooks.json"))
}

/// The notebooks saved at `path` (none if it's missing or broken).
pub fn load_notebooks(path: &Path) -> Notebooks {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Changes the notebooks saved at `path` (read again first, so other
/// windows' changes stay) and returns them.
pub fn update_notebooks(path: &Path, change: impl FnOnce(&mut Notebooks)) -> anyhow::Result<Notebooks> {
    let mut notebooks = load_notebooks(path);
    change(&mut notebooks);
    write_json(path, &notebooks)?;
    Ok(notebooks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notebooks_are_kept() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("state/notebooks.json");
        assert_eq!(load_notebooks(&path), Notebooks::default());
        update_notebooks(&path, |notebooks| {
            notebooks.current = Some(PathBuf::from("/n/Work"));
            notebooks.known.push(PathBuf::from("/n/Work"));
            notebooks.pinned.insert(PathBuf::from("/n/Work"), vec!["A".into(), "A:B".into()]);
        })
        .unwrap();
        let notebooks = update_notebooks(&path, |notebooks| notebooks.known.push(PathBuf::from("/n/Home"))).unwrap();
        assert_eq!(load_notebooks(&path), notebooks);
        assert_eq!(notebooks.known.len(), 2);
        assert_eq!(notebooks.pinned[Path::new("/n/Work")], ["A", "A:B"]);
    }

    fn terminal(cwd: &str) -> PaneState {
        PaneState::Terminal {
            cwd: Some(PathBuf::from(cwd)),
            resume: None,
            title: None,
        }
    }

    /// Two tabs; the second has a side-by-side split with focus on the
    /// right pane, and is the active one.
    fn sample_tabs() -> Tabs {
        let mut tabs = Tabs::new(PaneId(1));
        tabs.open(PaneId(2));
        tabs.active_mut().split_focused(Axis::Horizontal, PaneId(3));
        tabs
    }

    #[test]
    fn capture_and_restore_round_trip() {
        let tabs = sample_tabs();
        let saved = capture_tabs(&tabs, |id| Some(terminal(&format!("/dir{}", id.0)))).unwrap();
        assert_eq!(saved.active, 1);
        assert_eq!(saved.tabs[1].focused, 1);

        // Restore with new ids (100+).
        let mut next = 100;
        let mut created = Vec::new();
        let restored = restore_tabs(&saved, |pane| {
            created.push(pane.clone());
            next += 1;
            Some(PaneId(next))
        })
        .unwrap();
        assert_eq!(
            created,
            vec![terminal("/dir1"), terminal("/dir2"), terminal("/dir3")]
        );
        assert_eq!(restored.len(), 2);
        assert_eq!(restored.active_index(), 1);
        assert_eq!(restored.active().focused(), PaneId(103));
        assert_eq!(
            restored.active().tree.panes(),
            vec![PaneId(102), PaneId(103)]
        );
    }

    #[test]
    fn panes_that_cannot_be_saved_or_restored_are_dropped() {
        let tabs = sample_tabs();
        // Pane 3 isn't saved: the second tab becomes a single pane.
        let saved = capture_tabs(&tabs, |id| (id != PaneId(3)).then(|| terminal("/x"))).unwrap();
        assert!(matches!(saved.tabs[1].layout, LayoutState::Pane { .. }));

        // Nothing restorable: no tabs at all.
        assert!(restore_tabs(&saved, |_| None).is_none());
        // Only some restorable: the rest still comes back.
        let mut first = true;
        let restored = restore_tabs(&saved, |_| {
            let ok = first;
            first = false;
            ok.then_some(PaneId(7))
        })
        .unwrap();
        assert_eq!(restored.len(), 1);
    }

    #[test]
    fn terminals_saved_without_a_name_still_load() {
        let pane: PaneState =
            serde_json::from_str(r#"{"kind": "terminal", "cwd": "/x", "resume": null}"#).unwrap();
        assert_eq!(pane, terminal("/x"));
    }

    #[test]
    fn save_and_load_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/session.json");
        let session = Session {
            version: FORMAT_VERSION,
            theme: Some("nord".into()),
            keymap: Some("vscode".into()),
            active_view: ViewState::Code,
            file_tree_visible: true,
            view_bar_order: vec!["History".into(), "Code".into()],
            file_tree_width: Some(320.0),
            notes_tree_width: Some(360.0),
            tree_root: None,
            agent_panel: Some(AgentPanelState { shown: true, below: false, width: 440.0, height: 280.0 }),
            terminals: capture_tabs(&sample_tabs(), |_| {
                Some(PaneState::Terminal {
                    cwd: None,
                    resume: Some("claude --continue".into()),
                    title: Some("build".into()),
                })
            }),
            code: None,
        };
        save(&path, &session).unwrap();
        assert_eq!(load(&path), Some(session));

        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(load(&path), None);
    }

    #[test]
    fn file_names_are_safe() {
        assert_eq!(
            file_name_for(Path::new("/home/me/my app")),
            "home_me_my_app.json"
        );
    }
}
