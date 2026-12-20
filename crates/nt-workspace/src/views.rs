//! The window's two views, switched with F8.
//!
//! - **Terminals**: shells and AI agent sessions (claude, pi, copilot, ...),
//!   one or more per tab.
//! - **Code**: the file tree and editors (terminals may be split in too).
//!
//! Each view has its own [`Tabs`], so switching back and forth keeps each
//! one's tabs, splits and focus. A view with no panes has no tabs at all
//! (`None`): the app then shows a hint instead.

use crate::pane_tree::PaneId;
use crate::tabs::Tabs;

/// Which of the two views.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ViewKind {
    Terminals,
    Code,
}

impl ViewKind {
    /// The other view (what F8 switches to).
    pub fn other(self) -> Self {
        match self {
            ViewKind::Terminals => ViewKind::Code,
            ViewKind::Code => ViewKind::Terminals,
        }
    }

    /// Both views, in display order.
    pub const ALL: [ViewKind; 2] = [ViewKind::Terminals, ViewKind::Code];

    /// Name shown in the view bar.
    pub fn label(self) -> &'static str {
        match self {
            ViewKind::Terminals => "Terminals",
            ViewKind::Code => "Code",
        }
    }
}

/// Both views' tabs, and which view is shown.
#[derive(Debug, Clone)]
pub struct Views {
    active: ViewKind,
    terminals: Option<Tabs>,
    code: Option<Tabs>,
}

impl Default for Views {
    fn default() -> Self {
        Self::new()
    }
}

impl Views {
    /// Two empty views, showing Terminals.
    pub fn new() -> Self {
        Self {
            active: ViewKind::Terminals,
            terminals: None,
            code: None,
        }
    }

    /// The view being shown.
    pub fn active_kind(&self) -> ViewKind {
        self.active
    }

    /// Shows `kind`.
    pub fn show(&mut self, kind: ViewKind) {
        self.active = kind;
    }

    /// Shows the other view (F8).
    pub fn toggle(&mut self) {
        self.active = self.active.other();
    }

    /// The tabs of `kind`, if it has any panes.
    pub fn tabs(&self, kind: ViewKind) -> Option<&Tabs> {
        match kind {
            ViewKind::Terminals => self.terminals.as_ref(),
            ViewKind::Code => self.code.as_ref(),
        }
    }

    /// Mutable access to the tabs of `kind`.
    pub fn tabs_mut(&mut self, kind: ViewKind) -> Option<&mut Tabs> {
        self.slot(kind).as_mut()
    }

    /// The shown view's tabs.
    pub fn active_tabs(&self) -> Option<&Tabs> {
        self.tabs(self.active)
    }

    /// Mutable access to the shown view's tabs.
    pub fn active_tabs_mut(&mut self) -> Option<&mut Tabs> {
        self.tabs_mut(self.active)
    }

    /// The focused pane of the shown view, if it has panes.
    pub fn focused_pane(&self) -> Option<PaneId> {
        self.active_tabs().map(|tabs| tabs.active().focused())
    }

    /// Opens a new tab holding `pane` in view `kind` (creating the view's
    /// tabs if it had none) and selects it.
    pub fn open_tab(&mut self, kind: ViewKind, pane: PaneId) {
        match self.slot(kind) {
            Some(tabs) => tabs.open(pane),
            slot @ None => *slot = Some(Tabs::new(pane)),
        }
    }

    /// Replaces the tabs of view `kind` (when restoring a session).
    pub fn set_tabs(&mut self, kind: ViewKind, tabs: Option<Tabs>) {
        *self.slot(kind) = tabs;
    }

    /// The view holding `pane`, if any.
    pub fn view_of(&self, pane: PaneId) -> Option<ViewKind> {
        ViewKind::ALL.into_iter().find(|&kind| {
            self.tabs(kind)
                .is_some_and(|tabs| tabs.tab_of(pane).is_some())
        })
    }

    /// Removes `pane` from whichever view holds it. A view whose last pane
    /// goes is left empty. Returns the view the pane was in.
    pub fn remove_pane(&mut self, pane: PaneId) -> Option<ViewKind> {
        let kind = self.view_of(pane)?;
        let slot = self.slot(kind);
        let still_has_panes = slot.as_mut().is_some_and(|tabs| tabs.remove_pane(pane));
        if !still_has_panes {
            *slot = None;
        }
        Some(kind)
    }

    /// True if neither view has any panes.
    pub fn is_empty(&self) -> bool {
        self.terminals.is_none() && self.code.is_none()
    }

    fn slot(&mut self, kind: ViewKind) -> &mut Option<Tabs> {
        match kind {
            ViewKind::Terminals => &mut self.terminals,
            ViewKind::Code => &mut self.code,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_view_keeps_its_own_tabs() {
        let mut views = Views::new();
        views.open_tab(ViewKind::Terminals, PaneId(1));
        views.open_tab(ViewKind::Terminals, PaneId(2));
        views.open_tab(ViewKind::Code, PaneId(3));

        assert_eq!(views.focused_pane(), Some(PaneId(2)));
        views.toggle();
        assert_eq!(views.active_kind(), ViewKind::Code);
        assert_eq!(views.focused_pane(), Some(PaneId(3)));
        views.toggle();
        assert_eq!(views.focused_pane(), Some(PaneId(2)));
        assert_eq!(views.view_of(PaneId(3)), Some(ViewKind::Code));
    }

    #[test]
    fn removing_the_last_pane_empties_the_view() {
        let mut views = Views::new();
        views.open_tab(ViewKind::Terminals, PaneId(1));
        views.open_tab(ViewKind::Code, PaneId(2));

        assert_eq!(views.remove_pane(PaneId(2)), Some(ViewKind::Code));
        assert!(views.tabs(ViewKind::Code).is_none());
        assert!(!views.is_empty());
        assert_eq!(views.remove_pane(PaneId(1)), Some(ViewKind::Terminals));
        assert!(views.is_empty());
        assert_eq!(views.remove_pane(PaneId(1)), None);
    }
}
