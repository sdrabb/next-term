//! The split layout of one tab.
//!
//! A tab's panes are arranged as a tree:
//! - a **leaf** is a pane (identified by a [`PaneId`]);
//! - a **split** divides its space between two or more children, either
//!   side by side ([`Axis::Horizontal`]) or stacked ([`Axis::Vertical`]),
//!   with each child getting a share (`ratio`) of the space.
//!
//! ```text
//!  ┌──────┬──────┐      Split(Horizontal)
//!  │      │  2   │      ├── Pane 1        (ratio 0.5)
//!  │  1   ├──────┤      └── Split(Vertical) (ratio 0.5)
//!  │      │  3   │          ├── Pane 2
//!  └──────┴──────┘          └── Pane 3
//! ```
//!
//! All geometry here is in a unit square (0..1 on both axes). The UI scales
//! it to pixels; this module never deals with pixels or drawing.

/// Identifies a pane. The UI hands these out and maps them to its views.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PaneId(pub u64);

/// How a split arranges its children.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    /// Side by side, left to right (a vertical divider between them).
    Horizontal,
    /// Stacked, top to bottom (a horizontal divider between them).
    Vertical,
}

/// A direction on screen, for moving focus and resizing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Direction {
    /// The axis this direction moves along.
    pub fn axis(self) -> Axis {
        match self {
            Direction::Left | Direction::Right => Axis::Horizontal,
            Direction::Up | Direction::Down => Axis::Vertical,
        }
    }

    /// True for Right and Down: towards higher child indices in a split.
    fn is_forward(self) -> bool {
        matches!(self, Direction::Right | Direction::Down)
    }
}

/// A node of the layout tree.
#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    /// A single pane filling the node's space.
    Pane(PaneId),
    /// Space divided between children.
    Split(Split),
}

/// Space divided between two or more children.
#[derive(Debug, Clone, PartialEq)]
pub struct Split {
    /// Side by side or stacked.
    pub axis: Axis,
    /// The children, left to right or top to bottom.
    pub children: Vec<Node>,
    /// Each child's share of the space, in the same order. Sums to 1.
    pub ratios: Vec<f32>,
}

/// Makes a saved tree valid (see [`PaneTree::from_root`]).
fn tidy(node: Node) -> Option<Node> {
    let Node::Split(split) = node else {
        return Some(node);
    };
    let ratios_fit =
        split.ratios.len() == split.children.len() && split.ratios.iter().all(|r| *r > 0.0);
    let mut children = Vec::new();
    let mut ratios = Vec::new();
    for (index, child) in split.children.into_iter().enumerate() {
        if let Some(child) = tidy(child) {
            children.push(child);
            ratios.push(if ratios_fit { split.ratios[index] } else { 1.0 });
        }
    }
    match children.len() {
        0 => None,
        1 => children.pop(),
        _ => {
            let total: f32 = ratios.iter().sum();
            Some(Node::Split(Split {
                axis: split.axis,
                children,
                ratios: ratios.into_iter().map(|ratio| ratio / total).collect(),
            }))
        }
    }
}

/// A rectangle in the unit square: `x` and `y` are the top-left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    /// The whole unit square.
    pub const UNIT: Rect = Rect {
        x: 0.0,
        y: 0.0,
        width: 1.0,
        height: 1.0,
    };

    fn right(&self) -> f32 {
        self.x + self.width
    }

    fn bottom(&self) -> f32 {
        self.y + self.height
    }
}

/// No pane can be resized below this share of its split.
const MIN_RATIO: f32 = 0.05;

/// Tolerance for comparing edges computed with floating-point maths.
const EPSILON: f32 = 1e-4;

/// The split layout of one tab. Always holds at least one pane.
#[derive(Debug, Clone, PartialEq)]
pub struct PaneTree {
    root: Node,
}

impl PaneTree {
    /// A layout with a single pane.
    pub fn new(first: PaneId) -> Self {
        Self {
            root: Node::Pane(first),
        }
    }

    /// A layout from a saved tree (see the `nt-session` crate). The tree is
    /// tidied: splits with one child are replaced by that child, and ratios
    /// that don't fit (wrong count, zero, negative) are made equal.
    /// `None` if it has no panes.
    pub fn from_root(root: Node) -> Option<Self> {
        tidy(root).map(|root| Self { root })
    }

    /// Gives every split's children equal shares (Spacemacs' "balance
    /// windows").
    pub fn equalize(&mut self) {
        fn equalize(node: &mut Node) {
            if let Node::Split(split) = node {
                let share = 1.0 / split.children.len() as f32;
                split.ratios.iter_mut().for_each(|ratio| *ratio = share);
                split.children.iter_mut().for_each(equalize);
            }
        }
        equalize(&mut self.root);
    }

    /// Moves a divider, e.g. dragged with the mouse. `path` picks the split:
    /// the child index to follow at each level from the root (empty: the
    /// root). `divider` is between children `divider` and `divider + 1`;
    /// `position` is where it should be, as a share of the split's size
    /// (0 = its start, 1 = its end). Only those two children change, and
    /// neither gets smaller than the minimum. Returns false if there's no
    /// such split or divider.
    pub fn set_divider(&mut self, path: &[usize], divider: usize, position: f32) -> bool {
        let mut node = &mut self.root;
        for &index in path {
            let Node::Split(split) = node else { return false };
            let Some(child) = split.children.get_mut(index) else {
                return false;
            };
            node = child;
        }
        let Node::Split(split) = node else { return false };
        if divider + 1 >= split.ratios.len() {
            return false;
        }
        let before: f32 = split.ratios[..divider].iter().sum();
        let pair = split.ratios[divider] + split.ratios[divider + 1];
        if pair <= 2.0 * MIN_RATIO {
            return false;
        }
        let first = (position - before).clamp(MIN_RATIO, pair - MIN_RATIO);
        split.ratios[divider] = first;
        split.ratios[divider + 1] = pair - first;
        true
    }

    /// The root node, for the UI to render recursively.
    pub fn root(&self) -> &Node {
        &self.root
    }

    /// All panes, in reading order (left to right, top to bottom within
    /// each split). Used for "next/previous pane".
    pub fn panes(&self) -> Vec<PaneId> {
        let mut panes = Vec::new();
        collect_panes(&self.root, &mut panes);
        panes
    }

    /// Whether `pane` is in this layout.
    pub fn contains(&self, pane: PaneId) -> bool {
        self.panes().contains(&pane)
    }

    /// Splits `target`, putting `new_pane` after it (to the right for
    /// [`Axis::Horizontal`], below for [`Axis::Vertical`]).
    ///
    /// If `target` already sits in a split running the same way, the new
    /// pane joins that split and the two share `target`'s space, instead of
    /// nesting a new split. Returns false if `target` isn't in the layout.
    pub fn split(&mut self, target: PaneId, axis: Axis, new_pane: PaneId) -> bool {
        split_node(&mut self.root, target, axis, new_pane)
    }

    /// Removes `pane`. Its space goes to its siblings, and a split left with
    /// one child is replaced by that child.
    ///
    /// Returns false if `pane` isn't found or is the only pane (a layout is
    /// never empty: the owner closes the whole tab instead).
    pub fn remove(&mut self, pane: PaneId) -> bool {
        if matches!(self.root, Node::Pane(_)) {
            return false;
        }
        remove_from(&mut self.root, pane)
    }

    /// Where each pane sits in the unit square.
    pub fn layout(&self) -> Vec<(PaneId, Rect)> {
        let mut out = Vec::new();
        layout_node(&self.root, Rect::UNIT, &mut out);
        out
    }

    /// The pane next to `from` in `direction`, if any.
    ///
    /// A candidate must touch `from`'s edge on that side. If several do,
    /// we pick the one sharing the longest stretch of that edge, and on a
    /// tie the top or left one.
    pub fn neighbor(&self, from: PaneId, direction: Direction) -> Option<PaneId> {
        let layout = self.layout();
        let (_, a) = *layout.iter().find(|(id, _)| *id == from)?;

        layout
            .iter()
            .filter(|(id, _)| *id != from)
            .filter_map(|&(id, b)| {
                let touches = match direction {
                    Direction::Left => (b.right() - a.x).abs() < EPSILON,
                    Direction::Right => (b.x - a.right()).abs() < EPSILON,
                    Direction::Up => (b.bottom() - a.y).abs() < EPSILON,
                    Direction::Down => (b.y - a.bottom()).abs() < EPSILON,
                };
                if !touches {
                    return None;
                }
                // How much of the shared edge they have in common.
                let shared = match direction.axis() {
                    Axis::Horizontal => overlap(a.y, a.bottom(), b.y, b.bottom()),
                    Axis::Vertical => overlap(a.x, a.right(), b.x, b.right()),
                };
                (shared > EPSILON).then_some((id, shared))
            })
            // On a tie keep the earlier candidate, i.e. the top or left one
            // (`max_by` would keep the last).
            .fold(None, |best: Option<(PaneId, f32)>, candidate| match best {
                Some(best) if best.1 + EPSILON >= candidate.1 => Some(best),
                _ => Some(candidate),
            })
            .map(|(id, _)| id)
    }

    /// Moves a divider next to `pane` by `amount` (a share of the split,
    /// e.g. 0.05) in `direction`.
    ///
    /// The divider moved is the one on the `direction` side of the pane;
    /// if the pane is at that edge of its split, the divider on the other
    /// side moves instead. Either way the divider travels in `direction`,
    /// like tmux and Terminator. Returns false if no split runs that way.
    pub fn resize(&mut self, pane: PaneId, direction: Direction, amount: f32) -> bool {
        matches!(
            resize_node(&mut self.root, pane, direction, amount),
            ResizeOutcome::Done
        )
    }
}

/// Appends every pane under `node` to `out`, in order.
fn collect_panes(node: &Node, out: &mut Vec<PaneId>) {
    match node {
        Node::Pane(id) => out.push(*id),
        Node::Split(split) => split
            .children
            .iter()
            .for_each(|child| collect_panes(child, out)),
    }
}

/// See [`PaneTree::split`].
fn split_node(node: &mut Node, target: PaneId, axis: Axis, new_pane: PaneId) -> bool {
    // Found the pane itself: turn it into a split of [target, new].
    if matches!(node, Node::Pane(id) if *id == target) {
        *node = Node::Split(Split {
            axis,
            children: vec![Node::Pane(target), Node::Pane(new_pane)],
            ratios: vec![0.5, 0.5],
        });
        return true;
    }

    let Node::Split(split) = node else {
        return false;
    };

    // Target is a direct child of a split running the same way: insert the
    // new pane right after it and let the two share target's space.
    if split.axis == axis
        && let Some(index) = split
            .children
            .iter()
            .position(|child| matches!(child, Node::Pane(id) if *id == target))
    {
        let half = split.ratios[index] / 2.0;
        split.ratios[index] = half;
        split.children.insert(index + 1, Node::Pane(new_pane));
        split.ratios.insert(index + 1, half);
        return true;
    }

    split
        .children
        .iter_mut()
        .any(|child| split_node(child, target, axis, new_pane))
}

/// See [`PaneTree::remove`].
fn remove_from(node: &mut Node, pane: PaneId) -> bool {
    let Node::Split(split) = node else {
        return false;
    };

    let Some(index) = split
        .children
        .iter()
        .position(|child| matches!(child, Node::Pane(id) if *id == pane))
    else {
        // Not a direct child: look deeper.
        return split
            .children
            .iter_mut()
            .any(|child| remove_from(child, pane));
    };

    split.children.remove(index);
    let freed = split.ratios.remove(index);

    // Share the freed space among the others, keeping their proportions.
    let remaining: f32 = split.ratios.iter().sum();
    for ratio in &mut split.ratios {
        *ratio += freed * (*ratio / remaining);
    }

    // A split with a single child is pointless: replace it by the child.
    if split.children.len() == 1 {
        let only_child = split.children.pop().expect("one child left");
        *node = only_child;
    }
    true
}

/// See [`PaneTree::layout`]: places `node` in `rect`.
fn layout_node(node: &Node, rect: Rect, out: &mut Vec<(PaneId, Rect)>) {
    match node {
        Node::Pane(id) => out.push((*id, rect)),
        Node::Split(split) => {
            // `offset` is how far along the split we are, as a share.
            let mut offset = 0.0;
            for (child, &ratio) in split.children.iter().zip(&split.ratios) {
                let child_rect = match split.axis {
                    Axis::Horizontal => Rect {
                        x: rect.x + rect.width * offset,
                        width: rect.width * ratio,
                        ..rect
                    },
                    Axis::Vertical => Rect {
                        y: rect.y + rect.height * offset,
                        height: rect.height * ratio,
                        ..rect
                    },
                };
                layout_node(child, child_rect, out);
                offset += ratio;
            }
        }
    }
}

/// Length of the overlap of two ranges `[a1, a2]` and `[b1, b2]`.
fn overlap(a1: f32, a2: f32, b1: f32, b2: f32) -> f32 {
    (a2.min(b2) - a1.max(b1)).max(0.0)
}

/// Progress of a resize while walking up from the pane.
enum ResizeOutcome {
    /// The pane isn't under this node.
    NotFound,
    /// The pane is under this node, but no split running the right way
    /// has been found yet; keep looking further up.
    Pending,
    /// A divider was moved.
    Done,
}

/// See [`PaneTree::resize`]. Walks down to the pane, then acts on the
/// nearest split above it that runs along `direction`.
fn resize_node(node: &mut Node, pane: PaneId, direction: Direction, amount: f32) -> ResizeOutcome {
    let split = match node {
        Node::Pane(id) if *id == pane => return ResizeOutcome::Pending,
        Node::Pane(_) => return ResizeOutcome::NotFound,
        Node::Split(split) => split,
    };

    for index in 0..split.children.len() {
        match resize_node(&mut split.children[index], pane, direction, amount) {
            ResizeOutcome::NotFound => continue,
            ResizeOutcome::Done => return ResizeOutcome::Done,
            ResizeOutcome::Pending if split.axis != direction.axis() => {
                return ResizeOutcome::Pending;
            }
            ResizeOutcome::Pending => {
                // Divider `b` sits between children `b` and `b + 1`.
                let last = split.children.len() - 1;
                let divider = match (direction.is_forward(), index) {
                    (true, i) if i < last => i, // divider after the pane
                    (true, i) => i - 1,         // pane is last: the one before
                    (false, 0) => 0,            // pane is first: the one after
                    (false, i) => i - 1,        // divider before the pane
                };
                // Moving a divider forward grows the child before it.
                let wanted = if direction.is_forward() {
                    amount
                } else {
                    -amount
                };
                let most_shrink = (split.ratios[divider] - MIN_RATIO).max(0.0);
                let most_grow = (split.ratios[divider + 1] - MIN_RATIO).max(0.0);
                let delta = wanted.max(-most_shrink).min(most_grow);

                split.ratios[divider] += delta;
                split.ratios[divider + 1] -= delta;
                return ResizeOutcome::Done;
            }
        }
    }
    ResizeOutcome::NotFound
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: PaneId = PaneId(1);
    const B: PaneId = PaneId(2);
    const C: PaneId = PaneId(3);

    /// The layout from the module docs: A | (B over C).
    fn three_panes() -> PaneTree {
        let mut tree = PaneTree::new(A);
        tree.split(A, Axis::Horizontal, B);
        tree.split(B, Axis::Vertical, C);
        tree
    }

    fn rect_of(tree: &PaneTree, pane: PaneId) -> Rect {
        tree.layout()
            .into_iter()
            .find(|(id, _)| *id == pane)
            .unwrap()
            .1
    }

    #[test]
    fn equalize_gives_equal_shares() {
        let mut tree = PaneTree::new(PaneId(1));
        tree.split(PaneId(1), Axis::Horizontal, PaneId(2));
        tree.resize(PaneId(1), Direction::Right, 0.2);
        tree.equalize();
        let Node::Split(split) = tree.root() else {
            panic!("expected a split");
        };
        assert_eq!(split.ratios, vec![0.5, 0.5]);
    }

    #[test]
    fn saved_trees_are_tidied() {
        let saved = Node::Split(Split {
            axis: Axis::Horizontal,
            children: vec![
                Node::Pane(PaneId(1)),
                // A split left with one child collapses into it.
                Node::Split(Split {
                    axis: Axis::Vertical,
                    children: vec![Node::Pane(PaneId(2))],
                    ratios: vec![1.0],
                }),
            ],
            // Wrong count: replaced by equal shares.
            ratios: vec![1.0],
        });
        let tree = PaneTree::from_root(saved).unwrap();
        let Node::Split(split) = tree.root() else {
            panic!("expected a split");
        };
        assert_eq!(
            split.children,
            vec![Node::Pane(PaneId(1)), Node::Pane(PaneId(2))]
        );
        assert_eq!(split.ratios, vec![0.5, 0.5]);

        let empty = Node::Split(Split {
            axis: Axis::Vertical,
            children: Vec::new(),
            ratios: Vec::new(),
        });
        assert!(PaneTree::from_root(empty).is_none());
    }

    #[test]
    fn split_places_new_pane_after_target() {
        let tree = three_panes();
        assert_eq!(tree.panes(), vec![A, B, C]);
        assert_eq!(
            rect_of(&tree, A),
            Rect {
                x: 0.0,
                y: 0.0,
                width: 0.5,
                height: 1.0
            }
        );
        assert_eq!(
            rect_of(&tree, C),
            Rect {
                x: 0.5,
                y: 0.5,
                width: 0.5,
                height: 0.5
            }
        );
    }

    #[test]
    fn splitting_the_same_way_adds_a_sibling() {
        let mut tree = PaneTree::new(A);
        tree.split(A, Axis::Horizontal, B);
        tree.split(B, Axis::Horizontal, C);
        // One flat split of three, not a nested one.
        let Node::Split(split) = tree.root() else {
            panic!("expected a split")
        };
        assert_eq!(split.children.len(), 3);
        assert_eq!(split.ratios, vec![0.5, 0.25, 0.25]);
    }

    #[test]
    fn neighbors_follow_the_screen() {
        let tree = three_panes();
        assert_eq!(tree.neighbor(A, Direction::Right), Some(B));
        assert_eq!(tree.neighbor(B, Direction::Down), Some(C));
        assert_eq!(tree.neighbor(C, Direction::Up), Some(B));
        assert_eq!(tree.neighbor(C, Direction::Left), Some(A));
        assert_eq!(tree.neighbor(A, Direction::Left), None);
    }

    #[test]
    fn removing_collapses_single_child_splits() {
        let mut tree = three_panes();
        assert!(tree.remove(C));
        // B takes over C's space, and the vertical split disappears.
        assert_eq!(tree.panes(), vec![A, B]);
        assert_eq!(
            rect_of(&tree, B),
            Rect {
                x: 0.5,
                y: 0.0,
                width: 0.5,
                height: 1.0
            }
        );
    }

    #[test]
    fn the_last_pane_cannot_be_removed() {
        let mut tree = PaneTree::new(A);
        assert!(!tree.remove(A));
    }

    #[test]
    fn resize_moves_the_divider_in_the_given_direction() {
        let mut tree = three_panes();
        // From A, moving right grows A.
        assert!(tree.resize(A, Direction::Right, 0.1));
        assert!((rect_of(&tree, A).width - 0.6).abs() < EPSILON);
        // From B (right of the divider), moving left also moves the divider
        // left, growing B.
        assert!(tree.resize(B, Direction::Left, 0.2));
        assert!((rect_of(&tree, A).width - 0.4).abs() < EPSILON);
    }

    #[test]
    fn resize_stops_at_the_minimum_size() {
        let mut tree = three_panes();
        tree.resize(A, Direction::Left, 10.0);
        assert!((rect_of(&tree, A).width - MIN_RATIO).abs() < EPSILON);
    }

    #[test]
    fn resize_without_a_matching_split_does_nothing() {
        let mut tree = PaneTree::new(A);
        tree.split(A, Axis::Horizontal, B);
        assert!(!tree.resize(A, Direction::Up, 0.1));
    }

    #[test]
    fn set_divider_moves_one_divider_of_a_nested_split() {
        let mut tree = PaneTree::new(A);
        tree.split(A, Axis::Horizontal, B);
        tree.split(B, Axis::Vertical, C);
        // The root: A | (B / C). Move its divider to 30%.
        assert!(tree.set_divider(&[], 0, 0.3));
        assert!((rect_of(&tree, A).width - 0.3).abs() < EPSILON);
        assert!((rect_of(&tree, B).width - 0.7).abs() < EPSILON);
        // The nested split (child 1): B / C, divider to 80%.
        assert!(tree.set_divider(&[1], 0, 0.8));
        assert!((rect_of(&tree, B).height - 0.8).abs() < EPSILON);
        // Past the end stops at the minimum share.
        assert!(tree.set_divider(&[], 0, 1.5));
        assert!((rect_of(&tree, B).width - MIN_RATIO).abs() < EPSILON);
        // No such split or divider.
        assert!(!tree.set_divider(&[0], 0, 0.5));
        assert!(!tree.set_divider(&[], 1, 0.5));
    }

}
