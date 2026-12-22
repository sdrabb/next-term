//! A quick note: Ctrl+Alt+N (`SPC n q`) opens a small box over whatever
//! you're doing. What's typed goes to the note "To do", as a checkbox, or
//! at the end of the last note, or of another (Tab goes through them).
//! From a file in Code, a link to its line can go with it.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement as _, KeyDownEvent, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};

use super::notes::tilde;
use super::{PaneView, Workspace};
use crate::actions::QuickNote;
use crate::chrome;
use crate::icons::Icon;
use crate::notebook::leaf;
use crate::notes_view::TODO;
use crate::picker::PickerKind;
use crate::text_area::{TextArea, TextAreaEvent};
use crate::toast::Toast;

/// Where the note goes.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    ToDo,
    Page(String),
    /// Asked when it's saved.
    Other,
}

impl Target {
    fn label(&self) -> &str {
        match self {
            Target::ToDo => TODO,
            Target::Page(name) => leaf(name),
            Target::Other => "Other…",
        }
    }
}

/// A line of a file: how it's called, and Zim's link to it.
struct FileLink {
    label: String,
    markup: String,
}

pub(super) struct QuickNoteBox {
    input: Entity<TextArea>,
    targets: Vec<Target>,
    target: usize,
    link: Option<FileLink>,
    with_link: bool,
    _events: Subscription,
}

impl Workspace {
    pub(super) fn open_quick_note(&mut self, _: &QuickNote, window: &mut Window, cx: &mut Context<Self>) {
        // Again: closes it.
        if self.quick_note.is_some() {
            return self.close_quick_note(window, cx);
        }
        // Without a notebook, Notes helps to make one.
        if !self.notes.read(cx).notebook().root().is_dir() {
            return self.show_notes(window, cx);
        }
        let last = self.notes.update(cx, |notes, cx| {
            notes.refresh(cx);
            notes.last_page()
        });
        let mut targets = vec![Target::ToDo];
        targets.extend(last.map(Target::Page));
        targets.push(Target::Other);
        let link = self.line_link(cx);
        let input = cx.new(|cx| TextArea::for_question("Write a note", cx));
        let events = cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
            TextAreaEvent::Submit => this.save_quick_note(window, cx),
            TextAreaEvent::Cancel => this.close_quick_note(window, cx),
        });
        window.focus(&input.focus_handle(cx), cx);
        self.quick_note = Some(QuickNoteBox { input, targets, target: 0, link, with_link: false, _events: events });
        cx.notify();
    }

    /// The line you're on, if it's in a file in Code.
    fn line_link(&self, cx: &Context<Self>) -> Option<FileLink> {
        if self.in_full_view() {
            return None;
        }
        let pane = self.panes.get(&self.views.focused_pane()?)?;
        let PaneView::Editor(editor) = &pane.view else { return None };
        let editor = editor.read(cx);
        let line = editor.excerpt()?.first;
        let name = editor.path().file_name()?.to_string_lossy().into_owned();
        let markup = format!("[[{}:{line}|{name}:{line}]]", tilde(editor.path()));
        Some(FileLink { label: format!("{name}, line {line}"), markup })
    }

    fn close_quick_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.quick_note = None;
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    fn save_quick_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = &self.quick_note else { return };
        let text = note.input.read(cx).text().trim().to_string();
        if text.is_empty() {
            return self.close_quick_note(window, cx);
        }
        let link = note.link.as_ref().filter(|_| note.with_link).map(|link| link.markup.clone());
        let text = with_link(&text, link.as_deref());
        let target = note.targets[note.target].clone();
        self.close_quick_note(window, cx);
        let saved = match &target {
            Target::ToDo => self.notes.update(cx, |notes, cx| notes.add_to_do(&[(false, text)], cx)),
            Target::Page(page) => self.notes.update(cx, |notes, cx| notes.append(page, &text, cx)).map(|_| ()),
            Target::Other => {
                let lines = text.lines().count();
                self.pending_note = Some((text, lines));
                return self.show_notes_pages(PickerKind::NotesPages, window, cx);
            }
        };
        let toast = match saved {
            Ok(()) => Toast::done(format!("Added to “{}”", target.label())),
            Err(error) => Toast::failed(format!("Could not add the note: {error:#}")),
        };
        self.show_toast(toast, cx);
    }

    fn quick_note_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = self.quick_note.as_mut().filter(|_| event.keystroke.key == "tab") else { return };
        let count = note.targets.len();
        let step = if event.keystroke.modifiers.shift { count - 1 } else { 1 };
        note.target = (note.target + step) % count;
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn render_quick_note(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let note = self.quick_note.as_ref()?;
        let targets = note.targets.iter().enumerate().map(|(index, target)| {
            let chosen = index == note.target;
            div()
                .id(("quick-note-target", index))
                .flex_shrink_0()
                .max_w(px(180.0))
                .truncate()
                .px_2()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .when(chosen, |button| button.bg(chrome::divider()).text_color(chrome::text()))
                .when(!chosen, |button| button.text_color(chrome::hint_text()))
                .child(target.label().to_string())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(note) = &mut this.quick_note {
                        note.target = index;
                    }
                    cx.notify();
                }))
        });
        let link = note.link.as_ref().map(|link| {
            div()
                .id("quick-note-link")
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .text_color(chrome::bar_text())
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .size(px(16.0))
                        .rounded(px(4.0))
                        .border_1()
                        .border_color(chrome::hint_text())
                        .when(note.with_link, |square| square.child(Icon::Check.draw_sized(chrome::text(), 11.0))),
                )
                .child(div().min_w_0().truncate().child(format!("With a link to {}", link.label)))
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(note) = &mut this.quick_note {
                        note.with_link = !note.with_link;
                    }
                    cx.notify();
                }))
        });
        let card = div()
            .id("quick-note")
            .capture_key_down(cx.listener(Self::quick_note_key))
            .w(px(520.0))
            .max_w_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .rounded(chrome::PANE_RADIUS)
            .bg(chrome::bar_background())
            .shadow_lg()
            .text_sm()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(note.input.clone())
            .children(link)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(div().pr_1().text_color(chrome::hint_text()).child("Add to"))
                    .children(targets)
                    .child(chrome::key("Tab"))
                    .child(div().flex_1())
                    .child(
                        chrome::primary_button("quick-note-save", "Save")
                            .h(px(28.0))
                            .gap_2()
                            .child(div().text_xs().child("Enter"))
                            .on_click(cx.listener(|this, _, window, cx| this.save_quick_note(window, cx))),
                    ),
            );
        Some(
            div()
                .id("quick-note-veil")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .pt(px(110.0))
                .px_4()
                .flex()
                .justify_center()
                .items_start()
                .bg(gpui::black().opacity(0.45))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.close_quick_note(window, cx)))
                .child(card)
                .into_any_element(),
        )
    }
}

/// `text` with the link after its first line.
fn with_link(text: &str, link: Option<&str>) -> String {
    let Some(link) = link else { return text.to_string() };
    match text.split_once('\n') {
        Some((first, rest)) => format!("{first} {link}\n{rest}"),
        None => format!("{text} {link}"),
    }
}

#[cfg(test)]
mod tests {
    use super::with_link;

    #[test]
    fn links_go_after_the_first_line() {
        assert_eq!(with_link("a\nb", Some("[[f:1]]")), "a [[f:1]]\nb");
        assert_eq!(with_link("a", Some("[[f:1]]")), "a [[f:1]]");
        assert_eq!(with_link("a\nb", None), "a\nb");
    }
}
