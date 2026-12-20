//! Tabs, each holding a split layout, plus which pane has focus.
//!
//! [`Tab`] adds focus and "maximised" state to a [`PaneTree`]; [`Tabs`] is
//! the ordered list of tabs in a window and which one is showing.

use crate::pane_tree::{Axis, Direction, PaneId, PaneTree};

/// How much one "resize" keystroke moves a divider (5% of the split).
pub const RESIZE_STEP: f32 = 0.05;

/// One tab: a split layout and which of its panes is focused.
#[derive(Debug, Clone)]
pub struct Tab {
    /// How the tab's panes are arranged.
    pub tree: PaneTree,
    /// The pane that receives keyboard input. Always in `tree`.
    focused: PaneId,
    /// When true, only the focused pane is shown, filling the tab
    /// (Terminator's "maximise").
    pub zoomed: bool,
}

impl Tab {
    /// A tab with a single pane, focused.
    pub fn new(first: PaneId) -> Self {
        Self {
            tree: PaneTree::new(first),
            focused: first,
            zoomed: false,
        }
    }

    /// A tab from a saved layout. `focused` falls back to the first pane
    /// if it isn't in the tree.
    pub fn from_tree(tree: PaneTree, focused: PaneId, zoomed: bool) -> Self {
        let focused = if tree.contains(focused) {
            focused
        } else {
            tree.panes()[0]
        };
        Self {
            tree,
            focused,
            zoomed,
        }
    }

    /// The focused pane.
    pub fn focused(&self) -> PaneId {
        self.focused
    }

    /// Focuses `pane` if it belongs to this tab. Returns whether it does.
    pub fn focus(&mut self, pane: PaneId) -> bool {
        let found = self.tree.contains(pane);
        if found {
            self.focused = pane;
        }
        found
    }

    /// Splits the focused pane and focuses the new one. Un-maximises, since
    /// a split you can't see would be confusing.
    pub fn split_focused(&mut self, axis: Axis, new_pane: PaneId) {
        self.tree.split(self.focused, axis, new_pane);
        self.focused = new_pane;
        self.zoomed = false;
    }

    /// Removes `pane`. If it was focused, focus moves to the pane before it
    /// (or after, if it was first).
    ///
    /// Returns false if `pane` is the tab's last pane: the caller should
    /// close the whole tab instead.
    pub fn remove(&mut self, pane: PaneId) -> bool {
        let panes = self.tree.panes();
        let Some(index) = panes.iter().position(|&id| id == pane) else {
            return true; // Not in this tab: nothing to do.
        };
        if panes.len() == 1 {
            return false;
        }
        if self.focused == pane {
            self.focused = if index > 0 {
                panes[index - 1]
            } else {
                panes[1]
            };
        }
        self.tree.remove(pane);
        if self.tree.panes().len() == 1 {
            self.zoomed = false;
        }
        true
    }

    /// Moves focus to the neighbouring pane in `direction`, if there is one.
    pub fn focus_direction(&mut self, direction: Direction) -> bool {
        match self.tree.neighbor(self.focused, direction) {
            Some(pane) => {
                self.focused = pane;
                true
            }
            None => false,
        }
    }

    /// Moves focus to the next pane in reading order, wrapping around.
    pub fn focus_next(&mut self) {
        self.focus_step(1);
    }

    /// Moves focus to the previous pane in reading order, wrapping around.
    pub fn focus_previous(&mut self) {
        self.focus_step(-1);
    }

    fn focus_step(&mut self, step: isize) {
        let panes = self.tree.panes();
        if let Some(index) = panes.iter().position(|&id| id == self.focused) {
            let next = (index as isize + step).rem_euclid(panes.len() as isize);
            self.focused = panes[next as usize];
        }
    }

    /// Moves a divider next to the focused pane one step in `direction`.
    pub fn resize_focused(&mut self, direction: Direction) -> bool {
        self.tree.resize(self.focused, direction, RESIZE_STEP)
    }
}

/// The tabs of one window, in order, and which one is showing.
#[derive(Debug, Clone)]
pub struct Tabs {
    tabs: Vec<Tab>,
    active: usize,
}

impl Tabs {
    /// One tab holding one pane.
    pub fn new(first: PaneId) -> Self {
        Self {
            tabs: vec![Tab::new(first)],
            active: 0,
        }
    }

    /// Tabs from a saved session; `active` is clamped. `None` if empty.
    pub fn from_tabs(tabs: Vec<Tab>, active: usize) -> Option<Self> {
        if tabs.is_empty() {
            return None;
        }
        let active = active.min(tabs.len() - 1);
        Some(Self { tabs, active })
    }

    /// All tabs, in order.
    pub fn iter(&self) -> impl Iterator<Item = &Tab> {
        self.tabs.iter()
    }

    /// Number of tabs.
    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    /// Always false: there is at least one tab. (Clippy wants `is_empty`
    /// next to `len`.)
    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    /// Index of the showing tab.
    pub fn active_index(&self) -> usize {
        self.active
    }

    /// The showing tab.
    pub fn active(&self) -> &Tab {
        &self.tabs[self.active]
    }

    /// The showing tab, for changes.
    pub fn active_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    /// Adds a tab holding `first` after the current one and shows it.
    pub fn open(&mut self, first: PaneId) {
        self.active += 1;
        self.tabs.insert(self.active, Tab::new(first));
    }

    /// Shows the tab at `index` (ignored if out of range).
    pub fn select(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active = index;
        }
    }

    /// Shows the next tab, wrapping around.
    pub fn select_next(&mut self) {
        self.active = (self.active + 1) % self.tabs.len();
    }

    /// Shows the previous tab, wrapping around.
    pub fn select_previous(&mut self) {
        self.active = (self.active + self.tabs.len() - 1) % self.tabs.len();
    }

    /// The index of the tab containing `pane`.
    pub fn tab_of(&self, pane: PaneId) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.tree.contains(pane))
    }

    /// Every pane in every tab.
    pub fn all_panes(&self) -> Vec<PaneId> {
        self.tabs.iter().flat_map(|tab| tab.tree.panes()).collect()
    }

    /// Removes `pane` from whichever tab holds it; if that was the tab's
    /// last pane, the tab closes too.
    ///
    /// Returns false if that was the last pane of the last tab: the window
    /// has nothing left to show and the caller should close it.
    pub fn remove_pane(&mut self, pane: PaneId) -> bool {
        let Some(index) = self.tab_of(pane) else {
            return true;
        };
        if self.tabs[index].remove(pane) {
            return true;
        }
        // It was the tab's last pane: close the tab.
        if self.tabs.len() == 1 {
            return false;
        }
        self.tabs.remove(index);
        if self.active > index || self.active == self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_the_focused_pane_focuses_its_predecessor() {
        let mut tab = Tab::new(PaneId(1));
        tab.split_focused(Axis::Horizontal, PaneId(2));
        tab.split_focused(Axis::Horizontal, PaneId(3));
        assert_eq!(tab.focused(), PaneId(3));
        assert!(tab.remove(PaneId(3)));
        assert_eq!(tab.focused(), PaneId(2));
    }

    #[test]
    fn focus_next_wraps_around() {
        let mut tab = Tab::new(PaneId(1));
        tab.split_focused(Axis::Vertical, PaneId(2));
        tab.focus_next();
        assert_eq!(tab.focused(), PaneId(1));
        tab.focus_previous();
        assert_eq!(tab.focused(), PaneId(2));
    }

    #[test]
    fn closing_a_tabs_last_pane_closes_the_tab() {
        let mut tabs = Tabs::new(PaneId(1));
        tabs.open(PaneId(2));
        assert_eq!(tabs.active_index(), 1);
        assert!(tabs.remove_pane(PaneId(2)));
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs.active_index(), 0);
        // Now it's the very last pane.
        assert!(!tabs.remove_pane(PaneId(1)));
    }
}
