//! Review comments, kept on this computer and shown in the pull request's
//! diff, under the lines they're about.
//!
//! The diff's rows all have the same height, so a comment takes whole rows
//! between the lines ([`HistoryView::place_cards`] puts them there): its text
//! is wrapped to the panel here, not by the UI. The one being written gets
//! empty rows, with the text box drawn over them. When its lines aren't on
//! screen (another file is shown), the box is at the bottom instead.
use std::ops::Range;
use std::path::{Path, PathBuf};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClipboardItem, Context, Div, Entity, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels, Point, ScrollStrategy,
    StatefulInteractiveElement as _, Styled as _, Subscription, UniformListDecoration, Window, div, px,
};
use nt_git::{CommitDetails, PullRequest};
use nt_session::review_comments::{self as store, Anchor, Comment, DiffLine};

use super::text::{Card, CardPart, TextPosition, TextRow, TextStyle, ordered};
use super::{Focus, HistoryEvent, HistoryView};
use crate::chrome;
use crate::font::CellMetrics;
use crate::text_area::{TextArea, TextAreaEvent};

/// Columns before a line's text: its numbers and sign.
const GUTTER: usize = 13;
/// Columns a card leaves free around its text.
const CARD_MARGIN: usize = 6;
/// Lines of the original code shown when it isn't there any more.
const EXCERPT_LINES: usize = 3;

/// The comment being written.
struct Draft {
    /// The one it changes; `None` for a new one.
    index: Option<usize>,
    anchor: Anchor,
    input: Entity<TextArea>,
    /// What's typed so far, to know how many rows it needs.
    text: String,
    _events: [Subscription; 2],
}

#[derive(Default)]
pub(super) struct Comments {
    path: Option<PathBuf>,
    entries: Vec<Comment>,
    pub error: Option<String>,
    pub shown: bool,
    active: Option<usize>,
    /// The comment whose Delete was clicked once.
    confirm_delete: Option<usize>,
    pending: Option<Anchor>,
    draft: Option<Draft>,
}

impl Comments {
    pub fn load(root: &Path, pr: &PullRequest) -> Self {
        match store::path(root, pr.number, pr.url.as_deref()).and_then(|path| Ok((store::load(&path)?, path))) {
            Ok((entries, path)) => Self { entries, path: Some(path), ..Default::default() },
            Err(e) => Self { error: Some(format!("Couldn't load review comments: {e}")), ..Default::default() },
        }
    }

    pub fn open_count(&self) -> usize {
        self.entries.iter().filter(|c| !c.resolved).count()
    }

    pub fn restore_panel(&mut self, previous: Self, cx: &Context<HistoryView>) {
        self.shown = previous.shown;
        let find = |i: usize| previous.entries.get(i).and_then(|c| self.entries.iter().position(|e| e == c));
        self.active = previous.active.and_then(find);
        if let Some(mut draft) = previous.draft {
            if let Some(i) = draft.index {
                draft.index = find(i);
                if draft.index.is_none() && !draft.input.read(cx).text().is_empty() {
                    self.error = Some("The original comment changed; saving this draft will add a new comment.".into());
                }
            }
            self.draft = Some(draft);
        }
    }

    fn update(&mut self, change: impl FnOnce(&mut Vec<Comment>)) -> bool {
        let Some(path) = &self.path else { return false };
        let mut next = self.entries.clone();
        change(&mut next);
        match store::save(path, &self.entries, &next) {
            Ok(()) => {
                self.entries = next;
                self.error = None;
                true
            }
            Err(e) => {
                self.error = Some(format!("Couldn't save comments: {e}"));
                false
            }
        }
    }
}

fn diff_line(row: &TextRow) -> Option<DiffLine> {
    Some(DiffLine { number: row.line?, removed: row.style == TextStyle::Removed })
}

/// Whether the line numbers of `anchor` still mean the same lines: those of
/// this `version` of the file, or for removed ones, of the `base`. (Other
/// files may have changed since: that doesn't matter.)
fn fits(anchor: &Anchor, version: &str, base: Option<&String>) -> bool {
    [&anchor.first, &anchor.last]
        .iter()
        .all(|line| if line.removed { anchor.base.as_ref() == base } else { anchor.version == version })
}

fn row_of(rows: &[TextRow], line: &DiffLine) -> Option<usize> {
    rows.iter().position(|row| diff_line(row).as_ref() == Some(line))
}

/// `text` in lines of at most `columns` chars, broken between words where
/// that's possible.
fn wrap(text: &str, columns: usize) -> Vec<String> {
    let columns = columns.max(1);
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line: Vec<char> = Vec::new();
        for word in paragraph.split_inclusive(' ') {
            let mut word: Vec<char> = word.chars().collect();
            let length = word.iter().rposition(|c| *c != ' ').map_or(0, |last| last + 1);
            if !line.is_empty() && line.len() + length > columns {
                lines.push(std::mem::take(&mut line).into_iter().collect::<String>().trim_end().to_string());
            }
            let whole = word.len();
            while word.len() > columns {
                lines.push(word.drain(..columns).collect());
            }
            // Of a broken word, not only the space after it.
            if word.len() == whole || word.iter().any(|c| *c != ' ') {
                line.extend(word);
            }
        }
        lines.push(line.into_iter().collect::<String>().trim_end().to_string());
    }
    lines
}

fn lines_named(anchor: &Anchor) -> String {
    let name = |line: &DiffLine| format!("{}{}", line.number, if line.removed { " (removed)" } else { "" });
    if anchor.first == anchor.last {
        format!("line {}", name(&anchor.first))
    } else {
        format!("lines {} to {}", name(&anchor.first), name(&anchor.last))
    }
}

/// The rows of comment `index`.
fn card_rows(index: usize, comment: &Comment, earlier: bool, columns: usize) -> Vec<TextRow> {
    let row = |part, text: &str, style| TextRow {
        card: Some(Card { comment: Some(index), part }),
        ..TextRow::new(" ".repeat(GUTTER), text, style)
    };
    let place = lines_named(&comment.anchor);
    let head = if earlier { format!("Your comment · {place} of an earlier version") } else { format!("Your comment · {place}") };
    let mut rows = vec![row(CardPart::Head, &head, TextStyle::Hint)];
    if earlier {
        rows.extend(comment.anchor.excerpt.lines().take(EXCERPT_LINES).map(|line| row(CardPart::Body, line, TextStyle::Hint)));
    }
    rows.extend(wrap(&comment.body, columns).iter().map(|line| row(CardPart::Body, line, TextStyle::Plain)));
    rows.push(row(CardPart::Body, "", TextStyle::Plain));
    rows.push(row(CardPart::Buttons, "", TextStyle::Plain));
    rows.push(row(CardPart::Foot, "", TextStyle::Plain));
    rows.push(row(CardPart::Gap, "", TextStyle::Plain));
    rows
}

/// Puts `cards` (each before a row of `rows`) between the rows, and says
/// where row `n` of `rows` has gone.
fn insert_cards(rows: Vec<TextRow>, mut cards: Vec<(usize, Vec<TextRow>)>) -> (Vec<TextRow>, impl Fn(usize) -> usize) {
    cards.sort_by_key(|(at, _)| *at);
    let places: Vec<(usize, usize)> = cards.iter().map(|(at, rows)| (*at, rows.len())).collect();
    let mut all = Vec::with_capacity(rows.len());
    let mut cards = cards.into_iter().peekable();
    for (index, row) in rows.into_iter().enumerate() {
        while let Some((_, card)) = cards.next_if(|(at, _)| *at <= index) {
            all.extend(card);
        }
        all.push(row);
    }
    all.extend(cards.flat_map(|(_, card)| card));
    let moved = move |row: usize| row + places.iter().filter(|(at, _)| *at <= row).map(|(_, count)| count).sum::<usize>();
    (all, moved)
}

/// The rows a new comment is about: the selected ones if `clicked` is among
/// them, else that one. `None` if they aren't all lines of code.
fn comment_rows(rows: &[TextRow], clicked: usize, selection: Option<(TextPosition, TextPosition)>) -> Option<Vec<&TextRow>> {
    diff_line(rows.get(clicked)?)?;
    let (from, to) = selection.map(|(a, b)| ordered(a, b)).and_then(|(a, b)| {
        let last = b.0 - usize::from(b.1 == 0 && b.0 > a.0);
        (a.0 <= clicked && clicked <= last).then_some((a.0, last))
    }).unwrap_or((clicked, clicked));
    let selected: Vec<&TextRow> = rows.get(from..=to)?.iter().filter(|row| row.card.is_none()).collect();
    selected.iter().all(|row| row.line.is_some()).then_some(selected)
}

fn markdown(entries: &[Comment]) -> String {
    let mut open: Vec<_> = entries.iter().filter(|c| !c.resolved).collect();
    open.sort_by_key(|c| (&c.anchor.path, c.anchor.first.number));
    open.into_iter().map(|c| {
        format!("### {} ({})\n\n{}", c.anchor.location(), c.anchor.head.chars().take(8).collect::<String>(), c.body)
    }).collect::<Vec<_>>().join("\n\n")
}

impl HistoryView {
    /// How many open comments file `path` has.
    pub(super) fn open_comments(&self, path: &str) -> usize {
        let Some(review) = &self.review else { return 0 };
        review.comments.entries.iter().filter(|c| !c.resolved && c.anchor.path == path).count()
    }

    // ----- Between the lines --------------------------------------------------------------

    /// Puts the comments on the file shown under their lines, again: after
    /// the text, a comment or the panel's width changed. What's selected
    /// stays so.
    pub(super) fn place_cards(&mut self) {
        let without = |row: usize| self.text.iter().take(row).filter(|row| row.card.is_none()).count();
        let selection = self.selection.map(|(a, b)| ((without(a.0), a.1), (without(b.0), b.1)));
        let mut rows = std::mem::take(&mut self.text);
        rows.retain(|row| row.card.is_none());
        let cards = self.cards(&rows);
        let (rows, moved) = insert_cards(rows, cards);
        self.text = rows;
        self.selection = selection.map(|(a, b)| ((moved(a.0), a.1), (moved(b.0), b.1)));
    }

    /// The comments on the file shown, each with the row it goes before.
    fn cards(&self, rows: &[TextRow]) -> Vec<(usize, Vec<TextRow>)> {
        let (Some(review), Some(details)) = (&self.review, &self.details) else { return Vec::new() };
        let Some(file) = details.files.get(self.file) else { return Vec::new() };
        // Its diff isn't there yet.
        if !rows.iter().any(|row| row.line.is_some()) {
            return Vec::new();
        }
        let notes = &review.comments;
        // Those whose lines are gone are above the whole diff; one commit's
        // changes needn't have them.
        let place = |anchor: &Anchor| {
            let row = fits(anchor, &file.version, details.parents.first()).then(|| row_of(rows, &anchor.last)).flatten();
            match row {
                Some(row) => Some((row + 1, false)),
                None => review.whole.then_some((0, true)),
            }
        };
        let edited = notes.draft.as_ref().and_then(|draft| draft.index);
        let mut cards: Vec<_> = notes
            .entries
            .iter()
            .enumerate()
            .filter(|(index, comment)| !comment.resolved && comment.anchor.path == file.path && edited != Some(*index))
            .filter_map(|(index, comment)| {
                let (at, earlier) = place(&comment.anchor)?;
                Some((at, card_rows(index, comment, earlier, self.card_columns)))
            })
            .collect();
        if let Some(draft) = notes.draft.as_ref().filter(|draft| draft.anchor.path == file.path)
            && let Some((at, _)) = place(&draft.anchor)
        {
            let row = TextRow { card: Some(Card { comment: None, part: CardPart::Draft }), ..TextRow::new("", "", TextStyle::Plain) };
            cards.push((at, vec![row; self.draft_rows(draft)]));
        }
        cards
    }

    /// How many rows the text box needs, with what's around it.
    fn draft_rows(&self, draft: &Draft) -> usize {
        let height = f32::from(self.font.row_height()).max(1.0);
        let lines = wrap(&draft.text, self.card_columns.saturating_sub(4)).len().max(2);
        // Two rows for the label and the buttons, then paddings and borders.
        let needed = (lines as f32 + 2.0) * height.max(18.0) + 62.0;
        (needed / height).ceil() as usize + 1
    }

    /// Called when drawing: how many columns fit, for the cards' text.
    pub(super) fn set_card_columns(&mut self, columns: usize) {
        let columns = columns.saturating_sub(GUTTER + CARD_MARGIN).clamp(20, 110);
        if columns != self.card_columns {
            self.card_columns = columns;
            self.place_cards();
        }
    }

    fn draft_row(&self) -> Option<usize> {
        self.text.iter().position(|row| row.card.is_some_and(|card| card.part == CardPart::Draft))
    }

    /// Whether comment `index` is between the lines now.
    fn has_card(&self, index: usize) -> bool {
        self.text.iter().any(|row| row.card.is_some_and(|card| card.comment == Some(index)))
    }

    /// Row `index` of the text, which belongs to `card`.
    pub(super) fn render_card_row(&self, index: usize, row: &TextRow, card: Card, cell: Pixels, cx: &mut Context<Self>) -> Div {
        let height = self.font.row_height();
        let line = div().w_full().flex().h(height).line_height(height).whitespace_nowrap();
        let Some(comment) = card.comment.filter(|_| card.part != CardPart::Gap) else { return line };
        let line = line.child(div().flex_shrink_0().w(cell * GUTTER as f32));
        let inside = div()
            .w(cell * (self.card_columns + 4) as f32)
            .h_full()
            .flex()
            .items_center()
            .gap_1()
            .px(cell)
            .overflow_hidden()
            .bg(chrome::bar_background())
            .border_color(chrome::divider())
            .border_l_1()
            .border_r_1()
            .text_color(if row.style == TextStyle::Hint { chrome::hint_text() } else { chrome::bar_text() });
        let inside = match card.part {
            CardPart::Head => inside.border_t_1().rounded_t_md().child(row.text.clone()),
            CardPart::Buttons => inside.children(self.card_buttons(index, comment, cx)),
            // Half a row of room under the buttons.
            CardPart::Foot => inside.h(height / 2.0).border_b_1().rounded_b_md(),
            _ => inside.child(row.text.clone()),
        };
        line.child(inside)
    }

    fn card_buttons(&self, row: usize, index: usize, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(notes) = self.review.as_ref().map(|review| &review.comments) else { return Vec::new() };
        let Some(comment) = notes.entries.get(index) else { return Vec::new() };
        let height = self.font.row_height();
        let deleting = notes.confirm_delete == Some(index);
        // The lines are above it: the agent can be asked about them.
        let lines = row_of(&self.text[..row], &comment.anchor.first).zip(row_of(&self.text[..row], &comment.anchor.last));
        let buttons = [
            Some(chrome::button(("card-edit", index), "Edit").on_click(cx.listener(move |this, _, window, cx| {
                this.edit_comment(index, window, cx);
            }))),
            Some(chrome::button(("card-resolve", index), "Resolve").on_click(cx.listener(move |this, _, _, cx| {
                this.resolve_comment(index, cx);
            }))),
            lines.map(|(first, last)| {
                chrome::button(("card-ask", index), "Ask the agent").on_click(cx.listener(move |this, _, _, cx| {
                    this.ask_about_comment(index, first, last, cx);
                }))
            }),
            Some(
                chrome::quiet_button(("card-delete", index), if deleting { "Really delete" } else { "Delete" })
                    .when(deleting, |button| button.text_color(chrome::error_text()))
                    .on_click(cx.listener(move |this, _, _, cx| this.delete_comment(index, cx))),
            ),
        ];
        buttons.into_iter().flatten().map(|button| button.h(height).text_xs().into_any_element()).collect()
    }

    /// The text box, what it's about and its buttons.
    fn render_draft(&self, draft: &Draft, cx: &mut Context<Self>) -> Div {
        let title = if draft.index.is_some() { "Change your comment" } else { "Comment" };
        // Another file's: which one.
        let place = if self.draft_row().is_some() { lines_named(&draft.anchor) } else { draft.anchor.location() };
        let height = self.font.row_height();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .bg(chrome::bar_background())
            .text_color(chrome::bar_text())
            .line_height(height)
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .gap_2()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(div().font_weight(FontWeight::BOLD).child(title))
                    .child(div().text_color(chrome::hint_text()).child(format!("{place} · only on this computer"))),
            )
            .child(div().flex_1().min_h_0().child(draft.input.clone()))
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .gap_2()
                    .child(
                        chrome::primary_button("pr-save", "Save (Ctrl+Enter)")
                            .h(height + px(5.0))
                            .on_click(cx.listener(|this, _, window, cx| this.finish_comment(true, window, cx))),
                    )
                    .child(
                        chrome::quiet_button("pr-cancel", "Cancel (Esc)")
                            .h(height + px(5.0))
                            .on_click(cx.listener(|this, _, window, cx| this.finish_comment(false, window, cx))),
                    ),
            )
    }

    // ----- Writing and changing them ------------------------------------------------------

    /// `c`: a comment on the selected lines, or the cursor's.
    pub(super) fn comment_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row = self.selection.map(|(a, b)| ordered(a, b).0.0);
        match row.and_then(|row| self.comment_anchor(row)) {
            Some(anchor) => self.compose_comment(anchor, None, window, cx),
            None => {
                let what = "Go to a line of code first (click it, or j / k in the diff), or select lines of one change";
                self.message = Some((what.into(), true));
                cx.notify();
            }
        }
    }

    /// Saves a change to the comments; says so if that failed.
    fn change_comments(&mut self, change: impl FnOnce(&mut Vec<Comment>), cx: &mut Context<Self>) -> bool {
        let Some(notes) = self.review.as_mut().map(|review| &mut review.comments) else { return false };
        let saved = notes.update(change);
        notes.confirm_delete = None;
        if !saved {
            let error = notes.error.clone().unwrap_or_else(|| "Couldn't save comments: no local state directory".into());
            self.message = Some((error, true));
        }
        self.place_cards();
        cx.notify();
        saved
    }

    fn edit_comment(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let anchor = self.review.as_ref().and_then(|review| review.comments.entries.get(index)).map(|c| c.anchor.clone());
        if let Some(anchor) = anchor {
            self.compose_comment(anchor, Some(index), window, cx);
        }
    }

    fn resolve_comment(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.change_comments(|comments| comments[index].resolved = !comments[index].resolved, cx) {
            let resolved = self.review.as_ref().is_some_and(|review| review.comments.entries[index].resolved);
            let says = if resolved { "Resolved: it's still in the list under Comments" } else { "Open again" };
            self.message = Some((says.into(), false));
        }
    }

    /// The first click asks, the second one deletes.
    fn delete_comment(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(notes) = self.review.as_mut().map(|review| &mut review.comments) else { return };
        if notes.confirm_delete != Some(index) {
            notes.confirm_delete = Some(index);
            return cx.notify();
        }
        if notes.draft.as_ref().is_some_and(|draft| draft.index.is_some()) {
            // It names its comment by number, which would change.
            self.message = Some(("Save or cancel the comment you're changing first".into(), true));
            return cx.notify();
        }
        if self.change_comments(|comments| { comments.remove(index); }, cx)
            && let Some(review) = &mut self.review
        {
            review.comments.active = None;
        }
    }

    fn ask_about_comment(&mut self, index: usize, first: usize, last: usize, cx: &mut Context<Self>) {
        let Some(comment) = self.review.as_ref().and_then(|review| review.comments.entries.get(index)) else { return };
        let question = Some(comment.body.clone());
        self.selection = Some(((first, 0), (last, self.text[last].len())));
        cx.emit(HistoryEvent::WantsAgent { review: false, question });
        cx.notify();
    }

    pub(super) fn comment_anchor(&self, clicked: usize) -> Option<Anchor> {
        let review = self.review.as_ref()?;
        let details = self.details.as_ref()?;
        if self.details_task.is_some() || self.load_task.is_some() || self.diff_task.is_some() {
            return None;
        }
        let file = details.files.get(self.file)?;
        let rows = comment_rows(&self.text, clicked, self.selection)?;
        Some(Anchor {
            path: file.path.clone(), version: file.version.clone(), head: details.id.clone(),
            base: details.parents.first().cloned(), whole: review.whole,
            first: diff_line(rows.first()?)?, last: diff_line(rows.last()?)?,
            excerpt: rows.iter().map(|row| row.as_diff()).collect::<Vec<_>>().join("\n"),
        })
    }

    pub(super) fn compose_comment(&mut self, anchor: Anchor, index: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(notes) = self.review.as_mut().map(|r| &mut r.comments) else { return };
        // One at a time: what's typed isn't thrown away.
        if let Some(draft) = notes.draft.as_ref().filter(|draft| !draft.text.trim().is_empty()) {
            window.focus(&draft.input.focus_handle(cx), cx);
            self.message = Some(("Save or cancel this comment first".into(), true));
            self.scroll_to_draft();
            return cx.notify();
        }
        let text = index.and_then(|i| notes.entries.get(i)).map(|c| c.body.clone()).unwrap_or_default();
        let input = cx.new(|cx| {
            let mut input = TextArea::new("What should change here?", cx);
            input.set_text(text.clone(), cx);
            input
        });
        let events = cx.subscribe_in(&input, window, |this, _, event, window, cx| {
            this.finish_comment(matches!(event, TextAreaEvent::Submit), window, cx);
        });
        // The lines below make room as it grows.
        let typed = cx.observe(&input, |this, input, cx| {
            let Some(draft) = this.review.as_mut().and_then(|review| review.comments.draft.as_mut()) else { return };
            let text = input.read(cx).text();
            if draft.text != text {
                draft.text = text.to_string();
                this.place_cards();
                cx.notify();
            }
        });
        window.focus(&input.focus_handle(cx), cx);
        notes.draft = Some(Draft { index, anchor, input, text, _events: [events, typed] });
        notes.confirm_delete = None;
        self.place_cards();
        self.scroll_to_draft();
        cx.notify();
    }

    fn scroll_to_draft(&mut self) {
        if let Some(first) = self.draft_row() {
            let rows = self.text[first..].iter().take_while(|row| row.card.is_some_and(|card| card.part == CardPart::Draft));
            self.diff_scroll.scroll_to_item(first + rows.count() - 1, ScrollStrategy::Nearest);
        }
    }

    fn finish_comment(&mut self, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(notes) = self.review.as_mut().map(|r| &mut r.comments) else { return };
        let Some(draft) = &notes.draft else { return };
        if save {
            let body = draft.input.read(cx).text().trim().to_string();
            if body.is_empty() {
                return;
            }
            let (index, anchor) = (draft.index, draft.anchor.clone());
            let saved = self.change_comments(|comments| match index {
                Some(index) => comments[index].body = body,
                None => comments.push(Comment { anchor, body, resolved: false }),
            }, cx);
            if !saved {
                return;
            }
            self.message = None;
        }
        if let Some(review) = &mut self.review {
            review.comments.draft = None;
        }
        self.place_cards();
        self.focus = Focus::Diff;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// The file of `details` with the comment to show, if there's one.
    pub(super) fn comment_file(&self, details: &CommitDetails) -> Option<usize> {
        let anchor = self.review.as_ref()?.comments.pending.as_ref()?;
        details.files.iter().position(|f| f.path == anchor.path)
    }

    /// Once its file's diff is there: shows the comment gone to.
    pub(super) fn highlight_comment(&mut self) {
        let Some(notes) = self.review.as_mut().map(|r| &mut r.comments) else { return };
        let Some(anchor) = notes.pending.take() else { return };
        let Some(details) = &self.details else { return };
        let Some(file) = details.files.get(self.file).filter(|file| file.path == anchor.path) else { return };
        let fits = fits(&anchor, &file.version, details.parents.first());
        let lines = fits.then(|| row_of(&self.text, &anchor.first).zip(row_of(&self.text, &anchor.last))).flatten();
        match lines {
            Some((first, last)) => {
                self.selection = Some(((first, 0), (last, self.text[last].len())));
                self.diff_scroll.scroll_to_item(first, ScrollStrategy::Center);
                self.diff_top = first.saturating_sub(4);
            }
            // It's above the diff.
            None => self.scroll_diff(0),
        }
    }

    pub(super) fn visit_comment(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = &mut self.review else { return };
        let anchor = review.comments.entries[index].anchor.clone();
        review.comments.active = Some(index);
        review.comments.confirm_delete = None;
        cx.notify();
        let commit = (!anchor.whole).then(|| self.commits.iter().position(|c| c.id == anchor.head)).flatten();
        if commit.is_none() && !review.pr.changes.files.iter().any(|file| file.path == anchor.path) {
            return; // The saved excerpt is still in the list.
        }
        review.comments.pending = Some(anchor);
        match commit {
            Some(row) => self.select(row, cx),
            None => self.select_whole(cx),
        }
        if self.details_task.is_none()
            && let Some(file) = self.details.as_ref().and_then(|d| self.comment_file(d))
        {
            self.select_file(file, cx);
            if self.diff_task.is_none() { self.highlight_comment(); }
        }
        self.focus = Focus::Diff;
        window.focus(&self.focus_handle, cx);
    }

    /// The list of all of them, and the one being written if its lines
    /// aren't shown.
    pub(super) fn render_comments(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let review = self.review.as_ref()?;
        let notes = &review.comments;
        let font = |panel: Div| panel.font_family(self.font.family.clone()).text_size(self.font.size);
        if let Some(draft) = notes.draft.as_ref().filter(|_| self.draft_row().is_none()) {
            return Some(font(self.render_draft(draft, cx)).flex_shrink_0().h(px(170.0)).into_any_element());
        }
        if !notes.shown { return None; }
        let mut panel = font(div()).id("pr-comment-panel").flex_shrink_0().flex().flex_col().gap_1().p_2()
            .max_h(px(240.0)).overflow_y_scroll().bg(chrome::bar_background()).text_color(chrome::bar_text());
        if let Some(error) = &notes.error {
            panel = panel.child(div().text_color(chrome::error_text()).child(error.clone()));
        }
        if notes.entries.is_empty() {
            return Some(panel.child("No comments yet. Point at a line of the diff and click its +, or press c on it.").into_any_element());
        }
        panel = panel.when(notes.open_count() != 0, |p| p.child(
            chrome::button("pr-copy-comments", "Copy open comments as Markdown").self_start().on_click(cx.listener(|this, _, _, cx| {
                if let Some(r) = &this.review {
                    cx.write_to_clipboard(ClipboardItem::new_string(markdown(&r.comments.entries)));
                    this.message = Some(("Copied open review comments".into(), false));
                    cx.notify();
                }
            }))
        ));
        let mut sorted: Vec<_> = notes.entries.iter().enumerate().collect();
        sorted.sort_by_key(|(_, c)| (&c.anchor.path, c.anchor.first.number));
        for (i, comment) in sorted {
            let a = &comment.anchor;
            let current = review.pr.changes.files.iter()
                .any(|file| file.path == a.path && fits(a, &file.version, review.pr.changes.parents.first()));
            let status = if current { "" } else { " · Earlier version" };
            let label = format!("{}{}{} · {}", a.location(), status, if comment.resolved { " · Resolved" } else { "" },
                comment.body.lines().next().unwrap_or_default());
            panel = panel.child(div().id(("pr-comment", i)).cursor_pointer().truncate().child(label)
                .on_click(cx.listener(move |this, _, w, cx| this.visit_comment(i, w, cx))));
            // Those in the diff have their text and buttons there.
            if notes.active != Some(i) || self.has_card(i) { continue; }
            panel = panel.child(div().pl_2().flex().flex_col().gap_1()
                .child(format!("Original diff · {} · {}", &a.head.chars().take(8).collect::<String>(), a.location()))
                .child(div().text_color(chrome::hint_text()).child(a.excerpt.clone()))
                .child(comment.body.clone())
                .child(div().flex().gap_2()
                    .child(chrome::button(("pr-edit", i), "Edit").on_click(cx.listener(move |this, _, w, cx| this.edit_comment(i, w, cx))))
                    .child(chrome::button(("pr-resolve", i), if comment.resolved { "Reopen" } else { "Resolve" })
                        .on_click(cx.listener(move |this, _, _, cx| this.resolve_comment(i, cx))))
                    .child(chrome::button(("pr-delete", i), if notes.confirm_delete == Some(i) { "Really delete" } else { "Delete" })
                        .on_click(cx.listener(move |this, _, _, cx| this.delete_comment(i, cx))))));
        }
        Some(panel.into_any_element())
    }
}

/// Draws the text box over the rows left free for it. The list says where
/// they are: by the time it asks, it has scrolled.
pub(super) struct DraftBox(pub Entity<HistoryView>);

impl UniformListDecoration for DraftBox {
    fn compute(
        &self,
        _visible: Range<usize>,
        _bounds: Bounds<Pixels>,
        _scroll: Point<Pixels>,
        row_height: Pixels,
        _count: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.0.update(cx, |this, cx| {
            let draft = this.review.as_ref().and_then(|review| review.comments.draft.as_ref());
            let (Some(draft), Some(row)) = (draft, this.draft_row()) else { return gpui::Empty.into_any_element() };
            let cell = CellMetrics::measure(&this.font, window).width;
            // The last row is the space under it.
            let rows = this.draft_rows(draft) - 1;
            let card = this
                .render_draft(draft, cx)
                .absolute()
                .left(cell * GUTTER as f32)
                .w(cell * (this.card_columns + 4) as f32)
                .top(row_height * row as f32)
                .h(row_height * rows as f32)
                .border_1()
                .border_color(chrome::accent())
                .rounded_md()
                // Clicks beside its buttons aren't clicks in the diff.
                .block_mouse_except_scroll()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
            div().relative().size_full().child(card).into_any_element()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comment_ranges_respect_diff_sides_and_selection_boundaries() {
        let row = |line, style| TextRow { line, ..TextRow::new("", "xyz", style) };
        let rows = [row(None, TextStyle::Header), row(Some(5), TextStyle::Removed),
            row(Some(5), TextStyle::Added), row(Some(6), TextStyle::Plain)];
        let selection = Some(((3, 0), (1, 2)));
        let selected = comment_rows(&rows, 2, selection).unwrap();
        assert_eq!(selected.len(), 2);
        assert_ne!(diff_line(selected[0]), diff_line(selected[1]));
        assert_eq!(comment_rows(&rows, 3, selection), Some(vec![&rows[3]]));
        assert!(comment_rows(&rows, 2, Some(((0, 0), (2, 1)))).is_none());
        assert!(comment_rows(&rows, 0, None).is_none());
    }

    #[test]
    fn comments_wrap_between_words() {
        assert_eq!(wrap("one two three", 7), ["one two", "three"]);
        assert_eq!(wrap("a\n\nb", 10), ["a", "", "b"]);
        assert_eq!(wrap("see abcdefghij ok", 5), ["see", "abcde", "fghij", "ok"]);
        assert_eq!(wrap("perché così", 6), ["perché", "così"], "chars, not bytes");
        assert_eq!(wrap("", 5), [""]);
    }

    #[test]
    fn cards_go_between_lines_and_the_others_move() {
        let row = |text: &str| TextRow::new("", text, TextStyle::Plain);
        let rows = vec![row("a"), row("b"), row("c")];
        let cards = vec![(3, vec![row("end")]), (1, vec![row("x"), row("y")]), (0, vec![row("top")])];
        let (rows, moved) = insert_cards(rows, cards);
        let texts: Vec<_> = rows.iter().map(|row| row.text.as_str()).collect();
        assert_eq!(texts, ["top", "a", "x", "y", "b", "c", "end"]);
        assert_eq!([moved(0), moved(1), moved(2)], [1, 4, 5]);
    }

    #[test]
    fn a_comment_stays_while_its_file_is_the_same() {
        let line = |removed| DiffLine { number: 8, removed };
        let anchor = |removed| Anchor { path: "a.rs".into(), version: "v1".into(), head: "old".into(), base: Some("b1".into()),
            whole: true, first: line(removed), last: line(removed), excerpt: String::new() };
        let (same, other) = ("b1".to_string(), "b2".to_string());
        assert!(fits(&anchor(false), "v1", Some(&other)), "new commits elsewhere, or a new base");
        assert!(!fits(&anchor(false), "v2", Some(&same)));
        assert!(fits(&anchor(true), "v1", Some(&same)));
        assert!(fits(&anchor(true), "v2", Some(&same)), "still the same lines, removed");
        let both = Anchor { last: line(false), ..anchor(true) };
        assert!(fits(&both, "v1", Some(&same)) && !fits(&both, "v2", Some(&same)) && !fits(&both, "v1", Some(&other)));
        assert!(!fits(&anchor(true), "v1", Some(&other)), "removed lines are the base's");
    }

    #[test]
    fn only_open_comments_are_shared() {
        let line = DiffLine { number: 8, removed: true };
        let anchor = Anchor { path: "a.rs".into(), version: "v".into(), head: "123456789".into(), base: None,
            whole: false, first: line.clone(), last: line, excerpt: "-old".into() };
        let open = Comment { anchor: anchor.clone(), body: "Check this".into(), resolved: false };
        let resolved = Comment { anchor, body: "Done".into(), resolved: true };
        assert_eq!(markdown(&[resolved, open]), "### a.rs:-8 (12345678)\n\nCheck this");
    }
}
