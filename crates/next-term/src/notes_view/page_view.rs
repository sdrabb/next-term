//! A notes page shown as Zim shows it: headings, bullets and checkboxes,
//! bold / italic / marked / struck text, verbatim blocks, pictures in
//! place, and links that open (pages, web addresses, files).
//!
//! Ctrl+E (or the bar's View / Edit) switches to the source in the editor
//! and back; `e` or a double-click on a line edits there. Keys while
//! viewing: `j` / `k` scroll, Space / Page Down a page, `g` / `G` top /
//! bottom. Pasting a picture adds it at the end of the page.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, Focusable as _, FontStyle, FontWeight, HighlightStyle, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, StatefulInteractiveElement as _, StrikethroughStyle, Styled as _,
    StyledImage as _, StyledText, UnderlineStyle, Window, div, point, px,
};
use nt_editor::Position;

use super::{NotesEvent, NotesView};
use crate::actions::{Paste, ToggleNotesEdit};
use crate::toast::Toast;
use crate::zim_markup::{self, Block, Check, Inline, LinkTarget, Marker, Style};
use crate::{chrome, syntax_theme};

/// How far `j` / `k` scroll.
const SCROLL_STEP: f32 = 48.0;

impl NotesView {
    /// Gives the page the keyboard: the editor while editing, else the
    /// rendered view.
    pub(super) fn focus_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        self.page_focused = true;
        if self.editing {
            window.focus(&editor.focus_handle(cx), cx);
        } else {
            window.focus(&self.view_focus, cx);
        }
        cx.notify();
    }

    /// Edits the page's source, at `line` if given.
    pub(super) fn edit_at(&mut self, line: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone() else { return };
        self.editing = true;
        if let Some(line) = line {
            editor.update(cx, |editor, cx| editor.go_to(Position::new(line, 0), cx));
        }
        self.focus_page(window, cx);
    }

    /// Back to the rendered page (saved), around the line edited.
    pub(super) fn show_rendered(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save(cx);
        self.editing = false;
        self.scroll_to_line = self.editor.as_ref().map(|editor| editor.read(cx).cursor().line);
        self.focus_page(window, cx);
    }

    /// Ctrl+E: edit / view.
    pub(super) fn toggle_edit(&mut self, _: &ToggleNotesEdit, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing {
            self.show_rendered(window, cx);
        } else {
            self.edit_at(None, window, cx);
        }
    }

    /// A click on link `target` of the open page.
    fn follow_link(&mut self, target: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.page.clone() else { return };
        let names: Vec<String> = self.pages.iter().map(|entry| entry.name.clone()).collect();
        match zim_markup::resolve(&page, target, &names) {
            LinkTarget::Page(name) => self.open_page(&name, None, window, cx),
            LinkTarget::Url(url) => crate::editor_view::open_in_browser(&url),
            LinkTarget::File(file) => {
                let path = self.notebook.image_path(&page, &file);
                crate::editor_view::open_in_browser(&path.to_string_lossy());
            }
        }
    }

    fn on_view_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if modifiers.control || modifiers.platform || modifiers.alt {
            return;
        }
        let key = if keystroke.key.chars().count() > 1 {
            keystroke.key.as_str()
        } else {
            keystroke.key_char.as_deref().unwrap_or(keystroke.key.as_str())
        };
        let page = f32::from(self.view_scroll.bounds().size.height) - SCROLL_STEP;
        let step = match key {
            "j" | "down" => SCROLL_STEP,
            "k" | "up" => -SCROLL_STEP,
            "space" | " " | "pagedown" => page,
            "pageup" => -page,
            "g" | "home" => f32::MIN,
            "G" | "end" => f32::MAX,
            "e" | "i" | "a" | "enter" => {
                cx.stop_propagation();
                return self.edit_at(None, window, cx);
            }
            "escape" => {
                // Back to the tree.
                cx.stop_propagation();
                window.focus(&self.focus_handle, cx);
                self.page_focused = false;
                return cx.notify();
            }
            _ => return,
        };
        cx.stop_propagation();
        let max = f32::from(self.view_scroll.max_offset().y);
        let y = (-f32::from(self.view_scroll.offset().y) + step).clamp(0.0, max);
        self.view_scroll.set_offset(point(px(0.0), px(-y)));
        cx.notify();
    }

    /// Paste while viewing: a picture goes at the end of the page.
    fn view_paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else { return };
        let image = item.entries().iter().find_map(|entry| match entry {
            gpui::ClipboardEntry::Image(image) => Some(image.clone()),
            _ => None,
        });
        let (Some(image), Some(editor), Some(page)) = (image, self.editor.clone(), self.page.clone()) else {
            return cx.emit(NotesEvent::Toast(Toast::failed("To paste text, edit the page (Ctrl+E)")));
        };
        match self.notebook.save_image(&page, &image.bytes, image.format.extension()) {
            Ok(link) => match editor.update(cx, |editor, cx| editor.append_and_save(&format!("\n{link}\n"), cx)) {
                Ok(()) => {
                    self.refresh_images(cx);
                    self.view_scroll.scroll_to_bottom();
                    cx.emit(NotesEvent::Toast(Toast::done(format!("Pasted the picture as {link}"))));
                }
                Err(error) => cx.emit(NotesEvent::Toast(Toast::failed(format!("{error:#}")))),
            },
            Err(error) => cx.emit(NotesEvent::Toast(Toast::failed(format!("Could not paste the picture: {error:#}")))),
        }
        cx.notify();
    }

    /// The bar above the page: where it is, and View / Edit.
    pub(super) fn render_page_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let path = self.page.as_deref().unwrap_or_default().replace(':', " › ");
        let toggle = |id: &'static str, label: &'static str, on: bool, edit: bool| {
            div()
                .id(id)
                .px_2()
                .rounded_sm()
                .cursor_pointer()
                .when(on, |button| button.bg(chrome::view_active()).text_color(chrome::text_on_accent()))
                .when(!on, |button| button.text_color(chrome::bar_text()))
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if edit != this.editing {
                        if edit { this.edit_at(None, window, cx) } else { this.show_rendered(window, cx) }
                    }
                }))
        };
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .px_3()
            .h(px(28.0))
            .border_b_1()
            .border_color(chrome::divider())
            .bg(chrome::bar_background())
            .text_sm()
            .child(div().flex_1().min_w_0().truncate().text_color(chrome::hint_text()).child(path))
            .child(toggle("notes-view-mode", "View", !self.editing, false))
            .child(toggle("notes-edit-mode", "Edit", self.editing, true))
            .child(div().text_xs().text_color(chrome::hint_text()).child("Ctrl+E"))
            .into_any_element()
    }

    /// The page, rendered.
    pub(super) fn render_view(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = &self.editor else { return div().into_any_element() };
        let Some(text) = editor.read(cx).text() else {
            return div().p_4().text_color(chrome::hint_text()).child("Loading…").into_any_element();
        };
        let blocks = zim_markup::parse(&text);
        // Scroll to a line asked for (a search result, the line edited).
        if let Some(line) = self.scroll_to_line.take() {
            let index = blocks.iter().rposition(|block| block.line() <= line).unwrap_or(0);
            self.view_scroll.scroll_to_top_of_item(index);
        }
        let page = self.page.clone().unwrap_or_default();
        let children: Vec<AnyElement> =
            blocks.iter().enumerate().map(|(index, block)| self.render_block(index, block, &page, cx)).collect();
        div()
            .id("notes-rendered")
            .key_context("NotesView")
            .track_focus(&self.view_focus)
            .on_key_down(cx.listener(Self::on_view_key_down))
            .on_action(cx.listener(Self::view_paste))
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, window, cx| {
                window.focus(&this.view_focus, cx);
                this.page_focused = true;
            }))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.view_scroll)
            .px_6()
            .py_4()
            .text_color(syntax_theme::text())
            .children(children)
            .into_any_element()
    }

    fn render_block(&self, index: usize, block: &Block, page: &str, cx: &mut Context<Self>) -> AnyElement {
        let line = block.line();
        let base = div()
            .id(("notes-block", index))
            .w_full()
            // A double-click edits the page there.
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if event.click_count() == 2 {
                    this.edit_at(Some(line), window, cx);
                }
            }));
        match block {
            Block::Heading { level, text, .. } => {
                let size = match level {
                    1 => 26.0,
                    2 => 21.0,
                    3 => 18.0,
                    4 => 16.0,
                    _ => 14.0,
                };
                base.pt(px(if *level == 1 { 0.0 } else { 10.0 }))
                    .pb_1()
                    .text_size(px(size))
                    .font_weight(FontWeight::BOLD)
                    .text_color(syntax_theme::color(nt_syntax::HighlightKind::Heading))
                    .child(self.inline(index, text, cx))
                    .into_any_element()
            }
            Block::Created { text, .. } => {
                base.pb_2().text_sm().italic().text_color(chrome::hint_text()).child(text.clone()).into_any_element()
            }
            Block::Text { indent, text, .. } => {
                base.pl(px(24.0 * *indent as f32)).child(self.inline(index, text, cx)).into_any_element()
            }
            Block::Item { indent, marker, text, .. } => {
                let (mark, done) = match marker {
                    Marker::Bullet => ("•".to_string(), false),
                    Marker::Number(number) => (number.clone(), false),
                    Marker::Box(Check::Open) => ("☐".to_string(), false),
                    Marker::Box(Check::Done) => ("☑".to_string(), true),
                    Marker::Box(Check::Dropped) => ("☒".to_string(), true),
                    Marker::Box(Check::Moved) => ("▷".to_string(), true),
                    Marker::Box(Check::Scheduled) => ("◁".to_string(), true),
                };
                base.flex()
                    .gap_2()
                    .pl(px(24.0 * *indent as f32))
                    .child(div().flex_shrink_0().min_w(px(16.0)).text_color(chrome::accent()).child(mark))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .when(done, |text| text.text_color(chrome::hint_text()))
                            .child(self.inline(index, text, cx)),
                    )
                    .into_any_element()
            }
            Block::Verbatim { text, .. } => base
                .my_1()
                .p_2()
                .rounded_sm()
                .bg(chrome::bar_background())
                .border_1()
                .border_color(chrome::divider())
                .font_family(self.settings.font.family.clone())
                .text_sm()
                .overflow_hidden()
                .children(text.lines().map(|line| {
                    div().whitespace_nowrap().child(if line.is_empty() { " ".to_string() } else { line.to_string() })
                }))
                .into_any_element(),
            Block::Image { link, width, .. } => {
                let path = self.notebook.image_path(page, link);
                let open = path.clone();
                let picture = gpui::img(path)
                    .max_w_full()
                    .when_some(*width, |picture, width| picture.w(px(width)))
                    .object_fit(gpui::ObjectFit::Contain)
                    .with_fallback({
                        let link = link.clone();
                        move || div().text_color(chrome::error_text()).child(format!("can't show {link}")).into_any_element()
                    });
                base.py_1()
                    .cursor_pointer()
                    .child(picture)
                    // A click opens it full size.
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        if event.click_count() == 1 {
                            crate::editor_view::open_in_browser(&open.to_string_lossy());
                        } else {
                            this.edit_at(Some(line), window, cx);
                        }
                    }))
                    .into_any_element()
            }
            Block::Rule { .. } => base.my_2().h(px(1.0)).bg(chrome::divider()).into_any_element(),
            Block::Blank { .. } => base.h(px(10.0)).into_any_element(),
        }
    }

    /// A line of text with its styles; links can be clicked.
    fn inline(&self, index: usize, inline: &Inline, cx: &mut Context<Self>) -> AnyElement {
        if inline.text.is_empty() {
            return div().child(" ").into_any_element();
        }
        let link_color: gpui::Hsla = chrome::accent().into();
        let highlights = inline.spans.iter().map(|(range, style)| {
            let mut highlight = HighlightStyle::default();
            match style {
                Style::Bold => highlight.font_weight = Some(FontWeight::BOLD),
                Style::Italic => highlight.font_style = Some(FontStyle::Italic),
                Style::Mark => highlight.background_color = Some(gpui::Hsla::from(syntax_theme::modified()).opacity(0.35)),
                Style::Strike => {
                    highlight.strikethrough = Some(StrikethroughStyle { thickness: px(1.0), color: None });
                }
                Style::Code => {
                    highlight.color = Some(syntax_theme::color(nt_syntax::HighlightKind::String).into());
                    highlight.background_color = Some(gpui::Hsla::from(chrome::bar_background()));
                }
                Style::Link(_) | Style::Url(_) => {
                    highlight.color = Some(link_color);
                    highlight.underline = Some(UnderlineStyle { thickness: px(1.0), color: Some(link_color), wavy: false });
                }
                Style::Tag => highlight.color = Some(syntax_theme::color(nt_syntax::HighlightKind::Label).into()),
                Style::Sup | Style::Sub => highlight.fade_out = Some(0.3),
            }
            (range.clone(), highlight)
        });
        let styled = StyledText::new(inline.text.clone()).with_highlights(highlights.collect::<Vec<_>>());
        let links: Vec<(std::ops::Range<usize>, String)> = inline
            .spans
            .iter()
            .filter_map(|(range, style)| match style {
                Style::Link(target) | Style::Url(target) => Some((range.clone(), target.clone())),
                _ => None,
            })
            .collect();
        if links.is_empty() {
            return div().child(styled).into_any_element();
        }
        let view = cx.entity().downgrade();
        let ranges = links.iter().map(|(range, _)| range.clone()).collect();
        let targets: Vec<String> = links.into_iter().map(|(_, target)| target).collect();
        gpui::InteractiveText::new(("notes-text", index), styled)
            .on_click(ranges, move |clicked, window, cx| {
                let Some(target) = targets.get(clicked).cloned() else { return };
                view.update(cx, |view, cx| view.follow_link(&target, window, cx)).ok();
            })
            .into_any_element()
    }
}
