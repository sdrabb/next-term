//! Dragging the edge of a panel to resize it.
//!
//! What's dragged remembers the panel's size and where the mouse was when
//! the drag began; the new size always follows from those two. It must not
//! be worked out from where the edge was drawn last: the mouse moves
//! several times per frame, each move would count again, and the edge would
//! jump back and forth.

use std::cell::Cell;
use std::marker::PhantomData;

use gpui::{App, AppContext as _, Empty, Entity, Pixels, Point, Window, px};

/// How wide the strips over the edges are, about.
const STRIP: f32 = 6.0;

/// A drag of an edge. `K` says which one, so that only its own handler
/// sees it.
pub struct Resize<K> {
    /// The panel's size when the drag began.
    size: f32,
    /// Where the mouse was then.
    start: Cell<Point<Pixels>>,
    kind: PhantomData<K>,
}

impl<K: 'static> Resize<K> {
    /// For a panel that is `size` wide (or high) now.
    pub fn new(size: f32) -> Self {
        Self { size, start: Cell::default(), kind: PhantomData }
    }

    /// The drag begins: for `on_drag`. Nothing is drawn at the mouse.
    /// `offset` is where the mouse is in the strip that was grabbed.
    pub fn begin(&self, offset: Point<Pixels>, window: &mut Window, cx: &mut App) -> Entity<Empty> {
        cx.stop_propagation();
        self.start.set(grabbed_at(window.mouse_position(), offset));
        cx.new(|_| Empty)
    }

    /// The width with the mouse at `position`, for a panel left of its edge.
    pub fn width(&self, position: Point<Pixels>) -> f32 {
        self.size + f32::from(position.x - self.start.get().x)
    }

    /// The width for a panel right of its edge.
    pub fn width_from_right(&self, position: Point<Pixels>) -> f32 {
        self.size - f32::from(position.x - self.start.get().x)
    }

    /// The height for a panel below its edge.
    pub fn height_from_bottom(&self, position: Point<Pixels>) -> f32 {
        self.size - f32::from(position.y - self.start.get().y)
    }
}

/// Where the strip was grabbed. A drag only begins once the mouse moved, and
/// a fast one has left the strip by then: that way counts too.
fn grabbed_at(mouse: Point<Pixels>, offset: Point<Pixels>) -> Point<Pixels> {
    let inside = offset.map(|offset| offset.clamp(px(0.0), px(STRIP)));
    mouse - offset + inside
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::point;

    #[test]
    fn the_size_only_depends_on_where_the_mouse_is() {
        let drag = Resize::<()>::new(300.0);
        drag.start.set(point(px(310.0), px(500.0)));
        // Many moves before the next frame don't add up.
        for _ in 0..5 {
            assert_eq!(drag.width(point(px(330.0), px(0.0))), 320.0);
        }
        assert_eq!(drag.width(point(px(310.0), px(0.0))), 300.0);
        assert_eq!(drag.width_from_right(point(px(330.0), px(0.0))), 280.0);
        assert_eq!(drag.height_from_bottom(point(px(0.0), px(450.0))), 350.0);
    }

    #[test]
    fn a_fast_start_is_not_lost() {
        let at = |x: f32, offset: f32| f32::from(grabbed_at(point(px(x), px(0.0)), point(px(offset), px(0.0))).x);
        assert_eq!(at(302.0, 2.0), 302.0); // Still in the strip (from 300).
        assert_eq!(at(340.0, 40.0), 306.0);
        assert_eq!(at(280.0, -20.0), 300.0);
    }
}
