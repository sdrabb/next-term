//! A notes page: always ready to type in, and shown as it reads. The
//! markup is hidden, except around the cursor, where it's faint.
//! (What the keys do to the text is in `page_text.rs`.)
//!
//! Every line is a piece of text that wraps, with its own size and marks.
//! When one is drawn, where its letters are is remembered ([`Row`]): that's
//! how a click, or ↑ / ↓, finds its place in the text.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ops::Range;
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Bounds, ClipboardEntry, ClipboardItem, Context, EventEmitter, FocusHandle, Focusable, FontStyle,
    FontWeight, HighlightStyle, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, Render, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    StrikethroughStyle, Styled as _, StyledImage as _, StyledText, TextLayout, UnderlineStyle, Window, canvas, div, fill, point,
    px, size,
};

use super::page_text::{PageText, Place};
use crate::actions::{Copy, Cut, InsertDateTime, MoveLineDown, MoveLineUp, Paste, Redo, SelectAll, TickBox, Undo};
use crate::icons::Icon;
use crate::notebook::Notebook;
use crate::scrollbar::{self, HScroll};
use crate::zim_markup::{self, Check, Kind, Marker, Shown, Style};
use crate::{chrome, syntax_theme};

const TEXT_SIZE: f32 = 15.0;
const LINE_HEIGHT: f32 = 25.0;
/// The width of a narrow page, and the space at any page's sides.
const NARROW_WIDTH: f32 = 760.0;
const SIDE: f32 = 32.0;
/// The size of code, and the space at a block's sides.
const CODE_SIZE: f32 = 13.0;
const CODE_SIDE: f32 = 14.0;
/// How far a step of indentation is.
const INDENT: f32 = 24.0;
/// The cursor stays this far from the page's top and bottom.
const MARGIN: f32 = 30.0;

pub enum PageEvent {
    Focused,
    Changed,
    /// The cursor moved, maybe to another line.
    Moved,
    /// A click on a link, with its target.
    Link(String),
    PasteImage(gpui::Image),
    ContextMenu(Point<Pixels>),
    /// Escape, with nothing here to close.
    Leave,
}

/// A block of code. Its lines don't wrap: it scrolls sideways.
struct CodeBlock {
    lines: Range<usize>,
    scroll: HScroll,
}

/// A line of text, as it was drawn.
struct Row {
    layout: TextLayout,
    shown: Rc<Shown>,
}

pub struct PageEditor {
    text: PageText,
    /// Where the pictures are: the notebook, and the page in it.
    notebook: Notebook,
    page: Option<String>,
    mono: SharedString,
    /// The font has no bold of its own.
    fake_bold: bool,
    focus_handle: FocusHandle,
    scroll: ScrollHandle,
    /// A narrow column in the middle, not as wide as the window.
    narrow: bool,
    code: Vec<CodeBlock>,
    /// Where the scrollbar was grabbed.
    scroll_grab: scrollbar::Grab,
    /// The lines drawn, and of which version of the text.
    rows: Rc<RefCell<BTreeMap<usize, Row>>>,
    rows_version: u64,
    /// Scroll to the cursor when it's drawn.
    follow: Rc<Cell<bool>>,
    /// Where the cursor is, for the markup that shows around it.
    revealed: Option<Place>,
    /// Where ↑ and ↓ try to stay.
    goal: Option<Pixels>,
    /// The left button is down (selecting), maybe on a link.
    dragging: bool,
    pressed_link: Option<String>,
    /// The words looked for, marked.
    marks: Vec<String>,
}

impl EventEmitter<PageEvent> for PageEditor {}

impl Focusable for PageEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl PageEditor {
    pub fn new(text: &str, notebook: Notebook, page: Option<String>, mono: SharedString, cx: &mut Context<Self>) -> Self {
        Self {
            text: PageText::new(text),
            notebook,
            page,
            mono,
            fake_bold: false,
            focus_handle: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            narrow: false,
            code: Vec::new(),
            scroll_grab: Default::default(),
            rows: Rc::default(),
            rows_version: 0,
            follow: Rc::default(),
            revealed: None,
            goal: None,
            dragging: false,
            pressed_link: None,
            marks: Vec::new(),
        }
    }

    pub fn text(&self) -> &PageText {
        &self.text
    }

    pub fn set_narrow(&mut self, narrow: bool, cx: &mut Context<Self>) {
        self.narrow = narrow;
        cx.notify();
    }

    /// The page has this name now.
    pub fn set_page(&mut self, page: String) {
        self.page = Some(page);
    }

    /// The file changed elsewhere: `text` is what it has now.
    pub fn reload(&mut self, text: &str, cx: &mut Context<Self>) {
        self.text.set_text(text);
        self.revealed = None;
        cx.notify();
    }

    /// Changes the text with `change`, as a key does.
    pub fn edit(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut PageText)) {
        let (version, cursor) = (self.text.version(), self.text.cursor());
        change(&mut self.text);
        self.goal = None;
        self.follow.set(true);
        if self.text.version() != version {
            self.marks.clear();
            cx.emit(PageEvent::Changed);
        } else if self.text.cursor() != cursor {
            cx.emit(PageEvent::Moved);
        }
        cx.notify();
    }

    /// Marks `words`; the cursor goes to the first.
    pub fn mark(&mut self, words: Vec<String>, cx: &mut Context<Self>) {
        if let Some(place) = self.text.find(&words) {
            self.text.set_cursor(place, false);
            self.follow.set(true);
        }
        self.marks = words;
        cx.notify();
    }

    /// The cursor goes to line `line` of the file.
    pub fn go_to_line(&mut self, line: usize, cx: &mut Context<Self>) {
        let line = self.text.line_of_file(line);
        self.edit(cx, |text| text.set_cursor(Place::new(line, 0), false));
    }

    pub fn set_mono(&mut self, mono: SharedString, cx: &mut Context<Self>) {
        self.mono = mono;
        cx.notify();
    }

    // ----- Keys -----------------------------------------------------------------------------

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        let (shift, main) = (modifiers.shift, modifiers.secondary(cx));
        // By word: Ctrl on Linux, Alt (Option) on macOS.
        let word = if cfg!(target_os = "macos") { modifiers.alt } else { modifiers.control };
        match keystroke.key.as_str() {
            "enter" if main => self.edit(cx, PageText::toggle_box),
            "enter" => self.edit(cx, PageText::enter),
            "backspace" => self.edit(cx, |text| text.backspace(word)),
            "delete" => self.edit(cx, |text| text.delete(word)),
            "tab" if !main => self.edit(cx, |text| text.indent(!shift)),
            "left" if modifiers.platform => self.edit(cx, |text| text.home(shift)),
            "right" if modifiers.platform => self.edit(cx, |text| text.end(shift)),
            "up" if modifiers.platform => self.edit(cx, |text| text.top(shift)),
            "down" if modifiers.platform => self.edit(cx, |text| text.bottom(shift)),
            "left" => self.edit(cx, |text| text.left(word, shift)),
            "right" => self.edit(cx, |text| text.right(word, shift)),
            "up" => self.move_up_or_down(-LINE_HEIGHT, shift, cx),
            "down" => self.move_up_or_down(LINE_HEIGHT, shift, cx),
            "pageup" if !main => self.move_up_or_down(-self.page_height(), shift, cx),
            "pagedown" if !main => self.move_up_or_down(self.page_height(), shift, cx),
            "home" if main => self.edit(cx, |text| text.top(shift)),
            "end" if main => self.edit(cx, |text| text.bottom(shift)),
            "home" => self.edit(cx, |text| text.home(shift)),
            "end" => self.edit(cx, |text| text.end(shift)),
            "b" if main => self.edit(cx, |text| text.surround("**")),
            "i" if main => self.edit(cx, |text| text.surround("//")),
            "escape" => {
                if self.text.selection().is_some() {
                    let cursor = self.text.cursor();
                    self.edit(cx, |text| text.set_cursor(cursor, false));
                } else {
                    cx.emit(PageEvent::Leave);
                }
            }
            _ if modifiers.control || modifiers.platform => return,
            _ => match keystroke.key_char.as_deref() {
                Some(typed) if !typed.chars().any(char::is_control) => self.edit(cx, |text| text.type_text(typed)),
                _ => return,
            },
        }
        cx.stop_propagation();
    }

    fn page_height(&self) -> f32 {
        (f32::from(self.scroll.bounds().size.height) - 2.0 * LINE_HEIGHT).max(LINE_HEIGHT)
    }

    /// The cursor's place in the window, and the height of its line.
    fn cursor_position(&self) -> Option<(Point<Pixels>, Pixels)> {
        let cursor = self.text.cursor();
        let rows = self.rows.borrow();
        let row = rows.get(&cursor.line).filter(|_| self.rows_version == self.text.version())?;
        Some((position_of(&row.layout, &row.shown.text, row.shown.from_line(cursor.at))?, row.layout.line_height()))
    }

    /// ↑ ↓ (one line of the screen) and Page Up / Down.
    fn move_up_or_down(&mut self, distance: f32, select: bool, cx: &mut Context<Self>) {
        let cursor = self.text.cursor();
        let Some((position, height)) = self.cursor_position() else {
            // Not drawn since it changed: by the text's lines.
            let lines = (distance / LINE_HEIGHT).round() as isize;
            let line = cursor.line.saturating_add_signed(lines).min(self.text.line_count() - 1);
            return self.edit(cx, |text| text.set_cursor(Place::new(line, cursor.at), select));
        };
        let x = self.goal.unwrap_or(position.x);
        let middle = position.y + height / 2.0;
        let one = distance.abs() <= LINE_HEIGHT;
        let place = {
            let rows = self.rows.borrow();
            let bounds = rows[&cursor.line].layout.bounds();
            let y = middle + if one { height * distance.signum() } else { px(distance) };
            if one && !(bounds.top()..bounds.bottom()).contains(&y) {
                // The next line that has text, at its near side.
                let next = if distance < 0.0 {
                    rows.range(..cursor.line).next_back()
                } else {
                    rows.range(cursor.line + 1..).next()
                };
                next.map(|(line, row)| {
                    let bounds = row.layout.bounds();
                    let y = if distance < 0.0 { bounds.bottom() - px(3.0) } else { bounds.top() + px(3.0) };
                    self.place_in(*line, row, point(x, y))
                })
            } else {
                self.nearest(&rows, point(x, y))
            }
        };
        let place = place.unwrap_or(if distance < 0.0 { Place::default() } else { Place::new(cursor.line, usize::MAX) });
        self.edit(cx, |text| text.set_cursor(place, select));
        self.goal = Some(x);
    }

    // ----- The mouse ---------------------------------------------------------------------------

    /// The place of line `line` nearest to `position`.
    fn place_in(&self, line: usize, row: &Row, position: Point<Pixels>) -> Place {
        let bounds = row.layout.bounds();
        let inside = point(
            position.x.max(bounds.left()),
            position.y.clamp(bounds.top() + px(1.0), (bounds.bottom() - px(1.0)).max(bounds.top() + px(1.0))),
        );
        let index = match row.layout.index_for_position(inside) {
            Ok(index) | Err(index) => index,
        };
        Place::new(line, row.shown.to_line(index, self.text.line(line).1.text.end))
    }

    /// The place nearest to `position`.
    fn nearest(&self, rows: &BTreeMap<usize, Row>, position: Point<Pixels>) -> Option<Place> {
        let distance = |row: &Row| {
            let bounds = row.layout.bounds();
            (bounds.top() - position.y).max(position.y - bounds.bottom()).max(px(0.0))
        };
        let (line, row) = rows.iter().min_by(|(_, a), (_, b)| f32::from(distance(a)).total_cmp(&f32::from(distance(b))))?;
        (*line < self.text.line_count()).then(|| self.place_in(*line, row, position))
    }

    fn place_at(&self, position: Point<Pixels>) -> Option<Place> {
        self.nearest(&self.rows.borrow(), position)
    }

    /// The link under the mouse (`any`: the one being edited too).
    fn link_at(&self, position: Point<Pixels>, any: bool) -> Option<String> {
        self.rows.borrow().iter().find_map(|(line, row)| {
            if !row.layout.bounds().contains(&position) {
                return None;
            }
            let edited = self.revealed.filter(|place| place.line == *line && !any).map(|place| row.shown.from_line(place.at));
            row.shown.link_at(row.layout.index_for_position(position).ok()?, edited).map(str::to_string)
        })
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        cx.emit(PageEvent::Focused);
        let Some(place) = self.place_at(event.position) else { return cx.notify() };
        self.pressed_link = self.link_at(event.position, event.modifiers.secondary(cx)).filter(|_| event.click_count == 1);
        self.dragging = true;
        // The line stays as it is while the button is down.
        self.goal = None;
        match event.click_count {
            _ if self.pressed_link.is_some() => {}
            1 => self.text.set_cursor(place, event.modifiers.shift),
            2 => self.text.select_word(place),
            _ => self.text.select_line(place.line),
        }
        cx.emit(PageEvent::Moved);
        cx.notify();
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.dragging {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            return self.end_drag(cx);
        }
        let Some(place) = self.place_at(event.position) else { return };
        // On a link: only once it moves is it a selection.
        if self.pressed_link.is_some() {
            if self.link_at(event.position, true) == self.pressed_link {
                return;
            }
            self.pressed_link = None;
            self.text.set_cursor(place, false);
        }
        if place != self.text.cursor() {
            self.text.set_cursor(place, true);
            self.follow.set(true);
            cx.notify();
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(link) = self.pressed_link.take() {
            cx.emit(PageEvent::Link(link));
        }
        self.end_drag(cx);
    }

    fn end_drag(&mut self, cx: &mut Context<Self>) {
        if self.dragging {
            self.dragging = false;
            self.pressed_link = None;
            crate::primary::set(self.text.selected_text(), cx);
            cx.notify();
        }
    }

    // ----- The clipboard ---------------------------------------------------------------------------

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.text.selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if self.text.selection().is_some() {
            self.copy(&Copy, window, cx);
            self.edit(cx, |text| text.delete(false));
        }
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else { return };
        if let Some(text) = item.text().filter(|text| !text.is_empty()) {
            return self.edit(cx, |page| page.paste(&text));
        }
        let image = item.entries().iter().find_map(|entry| match entry {
            ClipboardEntry::Image(image) => Some(image.clone()),
            _ => None,
        });
        if let Some(image) = image {
            cx.emit(PageEvent::PasteImage(image));
        }
    }

    fn insert_date_time(&mut self, _: &InsertDateTime, _: &mut Window, cx: &mut Context<Self>) {
        let now = jiff::Zoned::now().strftime("%Y-%m-%d %H:%M").to_string();
        self.edit(cx, |text| text.paste(&now));
    }

    // ----- Drawing ------------------------------------------------------------------------------------

    /// How the parts of a line look: its styles, its faint markup, and the
    /// words marked.
    fn highlights(&self, shown: &Shown, done: bool, code: bool) -> Vec<(Range<usize>, HighlightStyle)> {
        let marks: Vec<Range<usize>> =
            self.marks.iter().flat_map(|word| zim_markup::find_word(&shown.text, word)).collect();
        let mut cuts: Vec<usize> = vec![0, shown.text.len()];
        let ranges = shown.spans.iter().map(|(range, _)| range).chain(&shown.faint).chain(&marks);
        cuts.extend(ranges.flat_map(|range| [range.start, range.end]));
        cuts.sort_unstable();
        cuts.dedup();
        let accent: Hsla = chrome::accent().into();
        let inside = |ranges: &[Range<usize>], at: usize| ranges.iter().any(|range| range.contains(&at));
        cuts.windows(2)
            .map(|cut| {
                let mut look = HighlightStyle::default();
                if done {
                    look.strikethrough = Some(StrikethroughStyle { thickness: px(1.0), color: None });
                }
                for (_, style) in shown.spans.iter().filter(|(range, _)| range.contains(&cut[0])) {
                    match style {
                        Style::Bold => {
                            look.font_weight = Some(FontWeight::BOLD);
                            look.color = (!done).then(|| chrome::text().into());
                        }
                        Style::Italic => look.font_style = Some(FontStyle::Italic),
                        Style::Mark => look.background_color = Some(Hsla::from(syntax_theme::modified()).opacity(0.35)),
                        Style::Strike => look.strikethrough = Some(StrikethroughStyle { thickness: px(1.0), color: None }),
                        Style::Code => {
                            look.color = Some(chrome::text().into());
                            look.background_color = Some(chrome::ground().into());
                        }
                        Style::Link(_) | Style::Url(_) => {
                            look.color = Some(accent);
                            look.underline = Some(UnderlineStyle { thickness: px(1.0), color: Some(accent), wavy: false });
                        }
                        Style::Tag => look.color = Some(syntax_theme::color(nt_syntax::HighlightKind::Label).into()),
                        Style::Sup | Style::Sub => look.fade_out = Some(0.3),
                    }
                }
                if inside(&shown.faint, cut[0]) {
                    look.color = Some(Hsla::from(chrome::hint_text()).opacity(0.7));
                }
                if inside(&marks, cut[0]) {
                    look.color = Some(chrome::text().into());
                    look.background_color = Some(accent.opacity(0.35));
                } else if code {
                    look.background_color = None;
                }
                (cut[0]..cut[1], look)
            })
            .collect()
    }

    /// The text of line `line`, with the selection under it and the cursor
    /// over it.
    fn render_text(&self, line: usize, shown: Shown, done: bool, focused: bool) -> AnyElement {
        let code = matches!(self.text.line(line).1.kind, Kind::Code | Kind::Fence);
        let end = shown.text.len();
        let highlights = self.highlights(&shown, done, code);
        let families: Vec<(Range<usize>, SharedString)> = shown
            .spans
            .iter()
            .filter(|(_, style)| *style == Style::Code)
            .map(|(range, _)| (range.clone(), self.mono.clone()))
            .collect();
        let (highlights_again, families_again) = (highlights.clone(), families.clone());
        // An empty line has the height of one.
        let text = if end == 0 {
            StyledText::new(" ")
        } else {
            StyledText::new(shown.text.clone()).with_highlights(highlights).with_font_family_overrides(families)
        };
        let layout = text.layout().clone();
        // Bold in a font that has none: the same letters again, beside
        // themselves. The others are there too, for their width, unseen.
        let bold = shown.spans.iter().any(|(_, style)| *style == Style::Bold);
        let again = (self.fake_bold && bold).then(|| {
            let looks = highlights_again.into_iter().map(|(range, look)| {
                let color = look.font_weight.map(|_| look.color.unwrap_or(chrome::hint_text().into()));
                (range, HighlightStyle { color, font_style: look.font_style, ..Default::default() })
            });
            let text = StyledText::new(shown.text.clone()).with_highlights(looks).with_font_family_overrides(families_again);
            div().absolute().top_0().left(px(0.6)).w_full().text_color(gpui::transparent_black()).child(text)
        });
        let selected = self.text.selection().filter(|(from, to)| (from.line..=to.line).contains(&line)).map(|(from, to)| {
            let start = if from.line == line { shown.from_line(from.at) } else { 0 };
            // The line's end is selected too: shown as a bit more.
            (start, if to.line == line { shown.from_line(to.at) } else { end }, to.line != line)
        });
        let cursor = (self.text.cursor().line == line).then(|| shown.from_line(self.text.cursor().at));
        let (rows, follow, scroll) = (self.rows.clone(), self.follow.clone(), self.scroll.clone());
        let under = layout.clone();
        let over = layout.clone();
        let shown = Rc::new(shown);
        let (under_text, over_text) = (shown.clone(), shown.clone());
        let row = Row { layout, shown };
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .child(
                canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        let Some((start, to, more)) = selected else { return };
                        for bounds in selected_bounds(&under, &under_text.text, start, to, more) {
                            window.paint_quad(fill(bounds, syntax_theme::selection()).corner_radii(px(2.0)));
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .child(text)
            .children(again)
            .child(
                canvas(
                    // The text beside it has its place now.
                    move |_, window, _| {
                        rows.borrow_mut().insert(line, row);
                        let at = position_of(&over, &over_text.text, cursor?)?;
                        let height = over.line_height();
                        if follow.replace(false) {
                            let view = scroll.bounds();
                            let above = view.top() + px(MARGIN) - at.y;
                            let below = at.y + height + px(MARGIN) - view.bottom();
                            let offset = scroll.offset();
                            let moved = if above > px(0.0) { above.min(-offset.y) } else { -below.max(px(0.0)) };
                            if moved != px(0.0) {
                                scroll.set_offset(point(offset.x, offset.y + moved));
                                window.on_next_frame(|window, _| window.refresh());
                            }
                        }
                        Some(Bounds::new(at + point(px(-1.0), px(3.0)), size(px(2.0), height - px(6.0))))
                    },
                    move |_, cursor, window, _| {
                        if let Some(cursor) = cursor.filter(|_| focused) {
                            window.paint_quad(fill(cursor, chrome::accent()));
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .into_any_element()
    }

    fn render_line(&self, line: usize, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let (raw, parsed) = self.text.line(line);
        let edited = self.revealed.filter(|place| place.line == line);
        let revealed = edited.is_some();
        let content = || zim_markup::show(raw, parsed.text.clone(), edited.map(|place| place.at));
        let base = div().id(("page-line", line)).w_full().flex();
        match &parsed.kind {
            Kind::Heading(_) if self.text.done_section().is_some_and(|section| section.start == line) && !revealed => {
                self.render_done(base, content(), cx)
            }
            Kind::Heading(level) => {
                let (text_size, height, above) = match level {
                    1 => (27.0, 36.0, 0.0),
                    2 => (19.0, 28.0, 14.0),
                    3 => (17.0, 26.0, 12.0),
                    _ => (15.0, LINE_HEIGHT, 10.0),
                };
                let empty = parsed.text.is_empty();
                base.relative()
                    .pt(px(above))
                    .pb(px(if *level == 1 { 10.0 } else { 4.0 }))
                    .text_size(px(text_size))
                    .line_height(px(height))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(chrome::text())
                    .when(empty, |row| {
                        let hint = if *level == 1 { "Title" } else { "Heading" };
                        row.child(div().absolute().left(px(2.0)).text_color(Hsla::from(chrome::hint_text()).opacity(0.6)).child(hint))
                    })
                    .child(self.render_text(line, content(), false, focused))
                    .into_any_element()
            }
            Kind::Text => base
                .pl(px(INDENT * parsed.indent as f32))
                .when(line == 1 && raw.starts_with("Created "), |row| row.text_sm().text_color(chrome::hint_text()))
                .child(self.render_text(line, content(), false, focused))
                .into_any_element(),
            Kind::Item(marker) => {
                let ticked = matches!(marker, Marker::Box(check) if *check != Check::Open);
                let mark = match marker {
                    Marker::Bullet => div().text_color(chrome::hint_text()).child("•").into_any_element(),
                    Marker::Number(number) => div().text_color(chrome::hint_text()).child(number.clone()).into_any_element(),
                    Marker::Box(check) => self.render_box(line, *check, cx),
                };
                base.items_start()
                    .gap(px(10.0))
                    .pl(px(INDENT * parsed.indent as f32))
                    .when(marker_is_box(marker), |row| row.py(px(3.0)))
                    .text_color(if ticked { chrome::hint_text() } else { chrome::text() })
                    .child(div().flex().flex_shrink_0().items_center().justify_center().min_w(px(18.0)).h(px(LINE_HEIGHT)).child(mark))
                    .child(self.render_text(line, content(), ticked, focused))
                    .into_any_element()
            }
            Kind::Fence if !revealed => {
                // The block's edge.
                let opens = line + 1 < self.text.line_count() && self.text.line(line + 1).1.kind == Kind::Code;
                let base = base.h(px(9.0)).bg(chrome::ground());
                if opens { base.mt_1().rounded_t(px(8.0)) } else { base.mb_2().rounded_b(px(8.0)) }.into_any_element()
            }
            Kind::Fence | Kind::Code => {
                let block = self.code.iter().find(|block| block.lines.contains(&line));
                let text = self.render_text(line, zim_markup::show_plain(raw), false, focused);
                base.flex_col()
                    .bg(chrome::ground())
                    .font_family(self.mono.clone())
                    .text_size(px(CODE_SIZE))
                    .line_height(px(21.0))
                    .text_color(if parsed.kind == Kind::Fence { chrome::hint_text() } else { chrome::text() })
                    .child(match block {
                        Some(block) => self.render_code(text, &block.scroll, cx),
                        None => div().flex().px(px(CODE_SIDE)).child(text).into_any_element(),
                    })
                    // The bar, under the block's last line.
                    .children(block.filter(|block| block.lines.end == line + 1).and_then(|block| {
                        let side = px(CODE_SIDE);
                        let bar = scrollbar::horizontal_scrollbar("code-scrollbar", &block.scroll, side, side)?;
                        Some(div().relative().h(px(scrollbar::HEIGHT)).child(bar))
                    }))
                    .into_any_element()
            }
            Kind::Images => base
                .flex_col()
                .gap_2()
                .py_1()
                .children(self.render_images(line, raw, cx))
                .when(revealed, |row| {
                    row.child(div().flex().text_color(chrome::hint_text()).child(self.render_text(
                        line,
                        zim_markup::show_plain(raw),
                        false,
                        focused,
                    )))
                })
                .into_any_element(),
            Kind::Rule if !revealed => base
                .h(px(LINE_HEIGHT))
                .items_center()
                .child(div().h(px(1.0)).w_full().bg(chrome::divider()))
                .on_mouse_down(MouseButton::Left, self.goes_to(line, cx))
                .into_any_element(),
            Kind::Rule => base
                .text_color(chrome::hint_text())
                .child(self.render_text(line, zim_markup::show_plain(raw), false, focused))
                .into_any_element(),
        }
    }

    /// A line of code, as far to the left as its block is scrolled.
    fn render_code(&self, text: AnyElement, scroll: &HScroll, cx: &mut Context<Self>) -> AnyElement {
        let sideways = scroll.clone();
        div()
            // The cursor at a line's start is a bit left of it.
            .mx(px(CODE_SIDE - 2.0))
            .px(px(2.0))
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .ml(px(-scroll.offset()))
                    .w(px(scroll.content()))
                    .min_w_full()
                    .whitespace_nowrap()
                    .child(text),
            )
            // A touchpad swipe, or Shift + the wheel.
            .on_scroll(cx.listener(move |_, event: &gpui::ScrollEvent, window, cx| {
                let before = sideways.offset();
                sideways.scroll_by(-f32::from(event.delta.pixel_delta(window.line_height()).x));
                if sideways.offset() != before {
                    cx.notify();
                }
            }))
            .into_any_element()
    }

    /// Finds the blocks of code, and how wide they are. While the cursor is
    /// followed, its block scrolls to it.
    fn measure_code(&mut self, window: &Window) {
        let count = self.text.line_count();
        let mut found = Vec::new();
        let mut line = 0;
        while line < count {
            let start = line;
            while line < count && self.text.line(line).1.kind == Kind::Code {
                line += 1;
            }
            if line > start {
                found.push(start..line);
            }
            line += 1;
        }
        // A block keeps its place when others change: by its number.
        self.code.truncate(found.len());
        for (index, lines) in found.into_iter().enumerate() {
            match self.code.get_mut(index) {
                Some(block) => block.lines = lines,
                None => self.code.push(CodeBlock { lines, scroll: HScroll::default() }),
            }
        }
        let page = f32::from(self.scroll.bounds().size.width);
        let page = if self.narrow { page.min(NARROW_WIDTH) } else { page };
        let viewport = page - 2.0 * (SIDE + CODE_SIDE);
        let font = gpui::Font { family: self.mono.clone(), ..window.text_style().font() };
        let shape = |line: usize| {
            let text = self.text.line(line).0.to_string();
            let run = gpui::TextRun {
                len: text.len(),
                font: font.clone(),
                color: chrome::text().into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            window.text_system().shape_line(text.into(), px(CODE_SIZE), &[run], None)
        };
        let cursor = self.text.cursor();
        for block in &self.code {
            let widest = block.lines.clone().map(|line| f32::from(shape(line).width())).fold(0.0, f32::max);
            // With room for the cursor at the end.
            block.scroll.set_sizes(viewport, if widest > viewport { widest + 4.0 } else { 0.0 });
            if self.follow.get() && block.lines.contains(&cursor.line) {
                let x = f32::from(shape(cursor.line).x_for_index(cursor.at));
                block.scroll.reveal(x, 2.0, 40.0);
            }
        }
    }

    /// A click puts the cursor on `line`, which has no text to click.
    fn goes_to(&self, line: usize, cx: &mut Context<Self>) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            window.focus(&this.focus_handle, cx);
            cx.emit(PageEvent::Focused);
            this.edit(cx, |text| text.set_cursor(Place::new(line, usize::MAX), false));
        })
    }

    fn render_box(&self, line: usize, check: Check, cx: &mut Context<Self>) -> AnyElement {
        let sign = match check {
            Check::Open => None,
            Check::Done => Some(Icon::Check),
            Check::Dropped => Some(Icon::Close),
            Check::Moved | Check::Scheduled => Some(Icon::ChevronRight),
        };
        div()
            .id(("page-box", line))
            .flex()
            .items_center()
            .justify_center()
            .size(px(18.0))
            .rounded(px(5.0))
            .cursor_pointer()
            .map(|square| match sign {
                Some(sign) => square.bg(chrome::divider()).child(sign.draw_sized(chrome::bar_text(), 12.0)),
                None => square.border_1().border_color(chrome::hint_text()).hover(|square| square.border_color(chrome::accent())),
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.edit(cx, |text| text.tick(line));
                // The page stays where it is.
                this.follow.set(false);
            }))
            .into_any_element()
    }

    /// The "Done" heading: a click shows, or folds, what's under it.
    fn render_done(&self, base: gpui::Stateful<gpui::Div>, shown: Shown, cx: &mut Context<Self>) -> AnyElement {
        let folded = self.text.is_folded();
        let icon = if folded { Icon::ChevronRight } else { Icon::ChevronDown };
        base.mt_2()
            .items_center()
            .gap(px(10.0))
            .h(px(34.0))
            .text_color(chrome::bar_text())
            .cursor_pointer()
            .child(div().w(px(18.0)).flex().justify_center().child(icon.draw_sized(chrome::hint_text(), 13.0)))
            .child(format!("{}, {}", shown.text.trim(), self.text.done_count()))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.text.fold_done(!folded);
                cx.notify();
            }))
            .into_any_element()
    }

    /// The pictures of a line: a double-click opens one full size.
    fn render_images(&self, line: usize, raw: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(page) = &self.page else { return Vec::new() };
        zim_markup::images(raw)
            .into_iter()
            .enumerate()
            .map(|(index, (link, width))| {
                let path = self.notebook.image_path(page, &link);
                let open = path.clone();
                let goes_to = self.goes_to(line, cx);
                div()
                    .id(("page-image", line * 100 + index))
                    .cursor_pointer()
                    .child(
                        gpui::img(path)
                            .max_w_full()
                            .when_some(width, |picture, width| picture.w(px(width)))
                            .object_fit(gpui::ObjectFit::Contain)
                            .with_fallback(move || {
                                div().text_color(chrome::error_text()).child(format!("Can't show {link}")).into_any_element()
                            }),
                    )
                    .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                        if event.click_count == 2 {
                            crate::editor_view::open_in_browser(&open.to_string_lossy());
                        }
                        goes_to(event, window, cx);
                    })
                    .into_any_element()
            })
            .collect()
    }
}

fn marker_is_box(marker: &Marker) -> bool {
    matches!(marker, Marker::Box(_))
}

/// Where the cursor is drawn at `index`. Where a line wraps, that's at the
/// start of the next row (GPUI says the end of the one before).
fn position_of(layout: &TextLayout, text: &str, index: usize) -> Option<Point<Pixels>> {
    let position = layout.position_for_index(index)?;
    let next = text[index..].chars().next().and_then(|c| layout.position_for_index(index + c.len_utf8()));
    let wraps = next.is_some_and(|next| next.y > position.y);
    Some(if wraps { point(layout.bounds().left(), position.y + layout.line_height()) } else { position })
}

/// Where the text from `start` to `end` is: one part for each line of the
/// screen it's on. `more`: the selection goes on below.
fn selected_bounds(layout: &TextLayout, text: &str, start: usize, end: usize, more: bool) -> Vec<Bounds<Pixels>> {
    let (Some(from), Some(to)) = (position_of(layout, text, start), layout.position_for_index(end)) else {
        return Vec::new();
    };
    let (bounds, height) = (layout.bounds(), layout.line_height());
    let mut parts = Vec::new();
    let mut y = from.y;
    while y <= to.y + px(1.0) {
        let left = if y <= from.y + px(1.0) { from.x } else { bounds.left() };
        let last = y >= to.y - px(1.0);
        let right = if last { to.x + px(if more { 6.0 } else { 0.0 }) } else { bounds.right() };
        parts.push(Bounds::from_corners(point(left, y), point(right.max(left), y + height)));
        y += height;
    }
    parts
}

impl Render for PageEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus_handle.is_focused(window);
        let font = window.text_style().font();
        let bold = gpui::Font { weight: FontWeight::BOLD, ..font.clone() };
        let fonts = window.text_system();
        self.fake_bold = fonts.resolve_font(&font) == fonts.resolve_font(&bold);
        if !self.dragging {
            self.revealed = focused.then_some(self.text.cursor());
        }
        self.measure_code(window);
        // Filled again as the lines are drawn.
        self.rows.borrow_mut().clear();
        self.rows_version = self.text.version();
        let hidden = self.text.hidden();
        let lines: Vec<AnyElement> = (0..self.text.line_count())
            .filter(|line| !hidden.contains(line))
            .map(|line| self.render_line(line, focused, cx))
            .collect();
        let mut page = div()
            .id("page")
            .key_context("NotesPage TextArea")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::insert_date_time))
            .on_action(cx.listener(|this, _: &TickBox, _, cx| this.edit(cx, PageText::toggle_box)))
            .on_action(cx.listener(|this, _: &Undo, _, cx| this.edit(cx, PageText::undo)))
            .on_action(cx.listener(|this, _: &Redo, _, cx| this.edit(cx, PageText::redo)))
            .on_action(cx.listener(|this, _: &MoveLineUp, _, cx| this.edit(cx, |text| text.move_line(true))))
            .on_action(cx.listener(|this, _: &MoveLineDown, _, cx| this.edit(cx, |text| text.move_line(false))))
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| {
                this.text.select_all();
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    let (Some(text), Some(place)) = (crate::primary::get(cx), this.place_at(event.position)) else { return };
                    this.edit(cx, |page| {
                        page.set_cursor(place, false);
                        page.paste(&text);
                    });
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    if let Some(place) = this.place_at(event.position).filter(|_| this.text.selection().is_none()) {
                        this.text.set_cursor(place, false);
                    }
                    cx.emit(PageEvent::Focused);
                    cx.emit(PageEvent::ContextMenu(event.position));
                }),
            )
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .cursor_text()
            .text_size(px(TEXT_SIZE))
            .line_height(px(LINE_HEIGHT))
            .text_color(chrome::text())
            .child(
                div()
                    .w_full()
                    .when(self.narrow, |page| page.max_w(px(NARROW_WIDTH)).mx_auto())
                    .px(px(SIDE))
                    .pt(px(12.0))
                    .pb(px(80.0))
                    .children(lines),
            );
        // A sideways swipe scrolls a block of code, not the page.
        page.style().restrict_scroll_to_axis = Some(true);
        // Beside the page, not in it: a click on the bar isn't one in the text.
        div()
            .relative()
            .size_full()
            .child(page)
            .child(scrollbar::view_scrollbar("page-scrollbar", &self.scroll, &self.scroll_grab))
    }
}
