//! Toasts: a short message in the window's bottom-right corner after
//! something happens to a file (saved, renamed, deleted, copied, ...),
//! gone after a couple of seconds. Views send them up as events; the
//! workspace shows one at a time (a new one replaces the old).

use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{IntoElement, ParentElement as _, Styled as _, div, px};

use crate::{chrome, syntax_theme};

/// A message to show briefly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    pub text: String,
    pub error: bool,
}

impl Toast {
    pub fn done(text: impl Into<String>) -> Self {
        Self { text: text.into(), error: false }
    }

    pub fn failed(text: impl Into<String>) -> Self {
        Self { text: text.into(), error: true }
    }

    /// How long it stays: errors longer, to be read.
    pub fn duration(&self) -> Duration {
        if self.error { Duration::from_secs(6) } else { Duration::from_millis(2500) }
    }

    pub fn render(&self) -> impl IntoElement {
        let color = if self.error { syntax_theme::removed() } else { syntax_theme::added() };
        div()
            .flex()
            .items_center()
            .gap_2()
            .max_w(px(560.0))
            .px_3()
            .py_2()
            .rounded_md()
            .border_1()
            .border_color(color)
            .bg(chrome::bar_background())
            .text_color(chrome::bar_text())
            .shadow_md()
            .child(div().flex_shrink_0().text_color(color).child(if self.error { "✗" } else { "✓" }))
            .child(div().min_w_0().when(true, |text| text.truncate()).child(self.text.clone()))
    }
}
