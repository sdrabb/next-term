//! Scrollbars. [`scrollbar`]: a vertical one for a `uniform_list`, laid
//! over its right edge. [`horizontal_scrollbar`]: one along the bottom for
//! content scrolled sideways by the view itself ([`HScroll`]).
//!
//! The vertical one:
//! the thumb shows which part of the content is on screen and can be
//! dragged; a click elsewhere on the track jumps there. Marks along the
//! track (changed lines, the cursor, ...) show where things are in the
//! whole file, as VS Code's overview ruler does.
//!
//! The bar reads and sets the list's scroll position through its
//! `UniformListScrollHandle`, so it needs no state of its own besides
//! where on the thumb the mouse grabbed it.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    Pixels, Rgba, StatefulInteractiveElement as _, Styled as _, UniformListScrollHandle, Window,
    canvas, div, fill, point, px, size,
};

use crate::chrome;

/// Width of the track.
pub const WIDTH: f32 = 14.0;
/// The thumb is never shorter than this.
const MIN_THUMB: f32 = 24.0;

/// Something to show on the track, at a fraction (0..1) of the content.
#[derive(Debug, Clone, Copy)]
pub struct Mark {
    /// Where, as a fraction of the content's height (0: top, 1: bottom).
    pub at: f32,
    /// How much of the content it covers (at least a couple of pixels
    /// are drawn).
    pub length: f32,
    pub color: Rgba,
    /// Drawn across the whole track (the cursor) instead of the left half.
    pub wide: bool,
}

/// What is dragged when the thumb is dragged; `0` tells the scrollbars
/// of different lists apart.
struct ThumbDrag(usize);

/// Where the mouse grabbed the thumb (pixels below its top), shared by a
/// list's bar between frames.
#[derive(Clone, Default)]
pub struct Grab(Rc<Cell<f32>>);

/// The list's scroll geometry: viewport height, the most it scrolls, and
/// how far it's scrolled (all positive).
fn geometry(handle: &UniformListScrollHandle) -> (f32, f32, f32) {
    let state = handle.0.borrow();
    let base = &state.base_handle;
    let viewport = f32::from(base.bounds().size.height);
    let max = f32::from(base.max_offset().y).max(0.0);
    let scrolled = (-f32::from(base.offset().y)).clamp(0.0, max);
    (viewport, max, scrolled)
}

/// Thumb height and top for a track as tall as the viewport.
fn thumb(viewport: f32, max: f32, scrolled: f32) -> (f32, f32) {
    let content = viewport + max;
    let height = (viewport * viewport / content).max(MIN_THUMB).min(viewport);
    let top = if max > 0.0 { scrolled / max * (viewport - height) } else { 0.0 };
    (height, top)
}

/// Scrolls so the thumb's top is at `top` pixels down the track.
fn scroll_thumb_to(handle: &UniformListScrollHandle, top: f32) {
    let (viewport, max, scrolled) = geometry(handle);
    let (height, _) = thumb(viewport, max, scrolled);
    let room = (viewport - height).max(1.0);
    let offset = (top / room).clamp(0.0, 1.0) * max;
    handle.0.borrow().base_handle.set_offset(point(px(0.0), px(-offset)));
}

/// What fraction of the content is scrolled past and visible: (start,
/// end), for a "you are here" in a status line. `None` before the list
/// was laid out.
pub fn visible_range(handle: &UniformListScrollHandle) -> Option<(f32, f32)> {
    let (viewport, max, scrolled) = geometry(handle);
    if viewport <= 0.0 {
        return None;
    }
    let content = viewport + max;
    Some((scrolled / content, (scrolled + viewport) / content))
}

/// The bar for the list behind `handle`, or nothing if everything fits.
/// Put it in a `relative()` parent around the list.
pub fn scrollbar(
    id: &'static str,
    handle: &UniformListScrollHandle,
    grab: &Grab,
    marks: Vec<Mark>,
) -> Option<AnyElement> {
    let (viewport, max, scrolled) = geometry(handle);
    if max <= 0.5 || viewport <= 0.0 {
        return None;
    }
    let (thumb_height, thumb_top) = thumb(viewport, max, scrolled);
    let key = Rc::as_ptr(&handle.0) as usize;

    let marks_layer = canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, _, window: &mut Window, _: &mut App| {
            let height = f32::from(bounds.size.height);
            let width = f32::from(bounds.size.width);
            for mark in &marks {
                let top = mark.at.clamp(0.0, 1.0) * height;
                let length = (mark.length * height).max(if mark.wide { 2.0 } else { 3.0 });
                // Changes on the left two thirds, as VS Code; the cursor
                // and selection across.
                let (x, w) = if mark.wide { (0.0, width) } else { (1.0, width * 2.0 / 3.0) };
                window.paint_quad(fill(
                    Bounds::new(
                        bounds.origin + point(px(x), px(top)),
                        size(px(w), px(length.min(height - top).max(1.0))),
                    ),
                    mark.color,
                ));
            }
        },
    )
    .absolute()
    .size_full();

    let grab_on_start = grab.0.clone();
    let thumb_element = div()
        .id("scrollbar-thumb")
        .absolute()
        .left(px(2.0))
        .right(px(2.0))
        .top(px(thumb_top))
        .h(px(thumb_height))
        .rounded_sm()
        .bg(thumb_color(false))
        .hover(|style| style.bg(thumb_color(true)))
        .on_drag(ThumbDrag(key), move |_, offset, _, cx| {
            grab_on_start.set(f32::from(offset.y));
            cx.stop_propagation();
            cx.new(|_| gpui::Empty)
        });

    let grab_on_move = grab.0.clone();
    let drag_handle = handle.clone();
    let click_handle = handle.clone();
    Some(
        div()
            .id(id)
            .absolute()
            .top_0()
            .right_0()
            .bottom_0()
            .w(px(WIDTH))
            .bg(track_color())
            // A click on the track (not the thumb) jumps there, centring
            // the thumb on the mouse.
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                cx.stop_propagation();
                let (viewport, max, scrolled) = geometry(&click_handle);
                let (height, top) = thumb(viewport, max, scrolled);
                let state = click_handle.0.borrow();
                let y = f32::from(event.position.y - state.base_handle.bounds().origin.y);
                drop(state);
                if y < top || y > top + height {
                    scroll_thumb_to(&click_handle, y - height / 2.0);
                    window.refresh();
                }
            })
            .on_drag_move(move |event: &gpui::DragMoveEvent<ThumbDrag>, window, cx| {
                if event.drag(cx).0 != key {
                    return; // Another list's bar.
                }
                let y = f32::from(event.event.position.y - event.bounds.origin.y);
                scroll_thumb_to(&drag_handle, y - grab_on_move.get());
                window.refresh();
            })
            // The marks over the (see-through) thumb, so they always show.
            .child(thumb_element)
            .child(marks_layer)
            .into_any_element(),
    )
}

/// Height of the horizontal track.
pub const HEIGHT: f32 = 12.0;

/// A sideways scroll position shared by a view and its horizontal bar:
/// the view sets how wide the visible part and the content are, and reads
/// the offset; the bar (and the mouse wheel) change it.
#[derive(Clone, Default)]
pub struct HScroll(Rc<HScrollState>);

#[derive(Default)]
struct HScrollState {
    offset: Cell<f32>,
    viewport: Cell<f32>,
    content: Cell<f32>,
    /// Where the mouse grabbed the thumb (pixels right of its left edge).
    grab: Cell<f32>,
    /// The track's left edge in the window, for clicks on it.
    track_left: Cell<f32>,
}

impl HScroll {
    /// How far it's scrolled right, in pixels.
    pub fn offset(&self) -> f32 {
        self.0.offset.get()
    }

    fn max(&self) -> f32 {
        (self.0.content.get() - self.0.viewport.get()).max(0.0)
    }

    pub fn set_offset(&self, offset: f32) {
        self.0.offset.set(offset.clamp(0.0, self.max()));
    }

    pub fn scroll_by(&self, delta: f32) {
        self.set_offset(self.offset() + delta);
    }

    /// The visible width and the content's.
    pub fn set_sizes(&self, viewport: f32, content: f32) {
        self.0.viewport.set(viewport.max(0.0));
        self.0.content.set(content.max(0.0));
        self.set_offset(self.offset());
    }

    /// Scrolls the least so `x..x + width` is visible, with `margin` room
    /// at the sides when it scrolls.
    pub fn reveal(&self, x: f32, width: f32, margin: f32) {
        let viewport = self.0.viewport.get();
        if viewport <= 0.0 {
            return;
        }
        let offset = self.offset();
        if x < offset {
            self.set_offset(x - margin);
        } else if x + width > offset + viewport {
            self.set_offset(x + width - viewport + margin);
        }
    }
}

/// The horizontal bar for `scroll`, or nothing if the content fits. Put it
/// in a `relative()` parent; `left` / `right` leave room (a gutter, the
/// vertical bar).
pub fn horizontal_scrollbar(id: &'static str, scroll: &HScroll, left: Pixels, right: Pixels) -> Option<AnyElement> {
    let viewport = scroll.0.viewport.get();
    let max = scroll.max();
    if max <= 0.5 || viewport <= 0.0 {
        return None;
    }
    let (thumb_width, thumb_left) = thumb(viewport, max, scroll.offset());
    let key = Rc::as_ptr(&scroll.0) as usize;
    // Thumb position (left edge) to offset.
    let to_offset = move |state: &HScroll, thumb_left: f32| {
        let room = (viewport - thumb_width).max(1.0);
        state.set_offset((thumb_left / room).clamp(0.0, 1.0) * state.max());
    };

    let on_start = scroll.clone();
    let thumb_element = div()
        .id("hscrollbar-thumb")
        .absolute()
        .top(px(2.0))
        .bottom(px(2.0))
        .left(px(thumb_left))
        .w(px(thumb_width))
        .rounded_sm()
        .bg(thumb_color(false))
        .hover(|style| style.bg(thumb_color(true)))
        .on_drag(ThumbDrag(key), move |_, offset, _, cx| {
            on_start.0.grab.set(f32::from(offset.x));
            cx.stop_propagation();
            cx.new(|_| gpui::Empty)
        });

    let on_click = scroll.clone();
    let on_move = scroll.clone();
    let track = scroll.clone();
    Some(
        div()
            .id(id)
            .absolute()
            .left(left)
            .right(right)
            .bottom_0()
            .h(px(HEIGHT))
            .bg(track_color())
            // A click on the track jumps there, centring the thumb.
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                cx.stop_propagation();
                let x = f32::from(event.position.x) - on_click.0.track_left.get();
                if x < thumb_left || x > thumb_left + thumb_width {
                    to_offset(&on_click, x - thumb_width / 2.0);
                    window.refresh();
                }
            })
            .on_drag_move(move |event: &gpui::DragMoveEvent<ThumbDrag>, window, cx| {
                if event.drag(cx).0 != key {
                    return; // Another bar.
                }
                let x = f32::from(event.event.position.x - event.bounds.origin.x);
                to_offset(&on_move, x - on_move.0.grab.get());
                window.refresh();
            })
            .child(
                canvas(move |bounds, _, _| track.0.track_left.set(f32::from(bounds.origin.x)), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(thumb_element)
            .into_any_element(),
    )
}

fn track_color() -> Rgba {
    let mut color = chrome::divider();
    color.a = 0.35;
    color
}

fn thumb_color(hovered: bool) -> Rgba {
    let mut color = chrome::hint_text();
    color.a = if hovered { 0.55 } else { 0.35 };
    color
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumb_size_and_place() {
        // A tenth visible: a tenth-high thumb, at the top, then the bottom.
        assert_eq!(thumb(500.0, 4500.0, 0.0), (50.0, 0.0));
        assert_eq!(thumb(500.0, 4500.0, 4500.0), (50.0, 450.0));
        // Huge content: never thinner than MIN_THUMB.
        assert_eq!(thumb(500.0, 1e7, 0.0).0, MIN_THUMB);
    }

    #[test]
    fn sideways_scroll_stays_in_range_and_follows_the_cursor() {
        let scroll = HScroll::default();
        scroll.set_sizes(400.0, 1000.0);
        scroll.scroll_by(-50.0);
        assert_eq!(scroll.offset(), 0.0);
        scroll.scroll_by(5000.0);
        assert_eq!(scroll.offset(), 600.0);
        // The cursor at x = 100 is off to the left: scroll back to it.
        scroll.reveal(100.0, 10.0, 20.0);
        assert_eq!(scroll.offset(), 80.0);
        // Already visible: no change.
        scroll.reveal(200.0, 10.0, 20.0);
        assert_eq!(scroll.offset(), 80.0);
        // Off to the right.
        scroll.reveal(700.0, 10.0, 20.0);
        assert_eq!(scroll.offset(), 330.0);
        // The content shrinks (lines deleted): back in range.
        scroll.set_sizes(400.0, 500.0);
        assert_eq!(scroll.offset(), 100.0);
    }
}
