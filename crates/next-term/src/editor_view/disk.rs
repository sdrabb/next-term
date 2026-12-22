//! Following the file on disk: when another program (an AI agent, `git
//! checkout`, a formatter) writes it, the editor shows the new version
//! within a second or so, with the cursor and the scroll where they were.
//!
//! Unsaved changes are never thrown away: then a bar over the text says
//! that the file changed, and asks which version to keep. (Saving also
//! refuses, once, to overwrite the other one: see `nt_editor::Editor`.)

use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Context, IntoElement, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, Task, div, px,
};
use nt_editor::{DiskStamp, Reload, diff_rows};

use super::EditorView;
use crate::chrome;

/// How often the file's date and size are looked at.
const DISK_INTERVAL: Duration = Duration::from_secs(1);

/// The file changed while there were unsaved changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Conflict {
    /// The version on disk it's about.
    stamp: Option<DiskStamp>,
    /// The user chose to keep theirs: no more questions about this one.
    kept: bool,
}

impl EditorView {
    /// Every second, looks whether the file changed, and takes in its new
    /// version.
    pub(super) fn watch_disk(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let mut wait = DISK_INTERVAL;
            loop {
                cx.background_executor().timer(wait).await;
                wait = DISK_INTERVAL;
                let Ok(seen) = this.update(cx, |view, _| {
                    let buffer = view.editor.as_ref()?.buffer().clone();
                    // While a grep is being typed, its rows stay put.
                    let typing = view.analyze.as_ref().is_some_and(|analyze| analyze.input.is_some());
                    (!typing).then(|| (buffer, view.conflict.and_then(|conflict| conflict.stamp)))
                }) else {
                    break; // The view is gone.
                };
                let Some((buffer, asked_about)) = seen else { continue };
                let version = buffer.version();
                let started = Instant::now();
                let reload = cx
                    .background_executor()
                    .spawn(async move {
                        let now = DiskStamp::of(buffer.path());
                        // Reading is only needed when something is new.
                        let news = now.is_some() && now != buffer.disk_stamp() && now != asked_about;
                        news.then(|| Reload::read(&buffer)).flatten()
                    })
                    .await;
                // A big file that's written all the time (a log) shouldn't
                // keep the computer busy reading it.
                wait = wait.max(started.elapsed() * 10);
                let Some(reload) = reload else { continue };
                let gone = this.update(cx, |view, cx| view.on_disk_changed(reload, version, cx)).is_err();
                if gone {
                    break;
                }
            }
        })
    }

    /// The file has a new version; `version` is the buffer's that it was
    /// compared with.
    fn on_disk_changed(&mut self, reload: Reload, version: u64, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        if editor.buffer().version() != version {
            return; // Typed meanwhile: look again in a second.
        }
        if editor.buffer().is_modified() && !reload.is_same_text() {
            self.conflict = Some(Conflict { stamp: reload.stamp(), kept: false });
            return cx.notify();
        }
        self.take_reload(reload, cx);
    }

    fn take_reload(&mut self, reload: Reload, cx: &mut Context<Self>) {
        let changed = !reload.is_same_text();
        if changed {
            self.close_change(cx);
        }
        let Some(editor) = &mut self.editor else { return };
        self.conflict = None;
        let shift = reload.shift();
        editor.reload(reload);
        if changed {
            // Lines added above what's on screen don't push it down.
            let row_height = f32::from(self.row_height);
            let handle = self.scroll.0.borrow().base_handle.clone();
            let mut offset = handle.offset();
            let top = (f32::from(-offset.y) / row_height).max(0.0) as usize;
            let moved = shift.apply(top) as f32 - top as f32;
            if moved != 0.0 {
                offset.y = (offset.y - px(moved * row_height)).min(px(0.0));
                handle.set_offset(offset);
            }
            if self.diff_view.is_some() {
                let base = self.git_base.clone();
                self.diff_view = base.map(|base| diff_rows(&base, &editor.buffer().to_text()));
            }
            if self.analyze.is_some() {
                // Runs its filters again, on the new text.
                self.leave_analyze();
                self.enter_analyze(cx);
            }
        }
        let modified = self.is_modified();
        if modified != self.was_modified {
            self.was_modified = modified;
            cx.emit(super::EditorViewEvent::TitleChanged);
        }
        self.refresh_background_work(cx);
        cx.notify();
    }

    /// "Load new version": gives up the unsaved changes (undo brings
    /// them back).
    fn load_theirs(&mut self, cx: &mut Context<Self>) {
        let reload = self.editor.as_ref().and_then(|editor| Reload::read(editor.buffer()));
        match reload {
            Some(reload) => self.take_reload(reload, cx),
            None => self.set_message("The file is still being written: try again".into(), cx),
        }
    }

    /// "Keep mine": the next save overwrites the version on disk.
    fn keep_mine(&mut self, cx: &mut Context<Self>) {
        if let Some(conflict) = &mut self.conflict {
            conflict.kept = true;
        }
        if let Some(editor) = &mut self.editor {
            editor.allow_overwrite();
        }
        cx.notify();
    }

    /// The bar over the text while there are two versions.
    pub(super) fn render_conflict(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.conflict.filter(|conflict| !conflict.kept && self.is_modified())?;
        Some(
            div()
                .flex()
                .flex_shrink_0()
                // In a narrow pane the buttons go below.
                .flex_wrap()
                .items_center()
                .gap_2()
                .mx_2()
                .mb_1()
                .px_3()
                .py_1()
                .rounded_md()
                .bg(chrome::bar_background())
                .text_xs()
                .text_color(chrome::attention())
                .child(div().flex_1().min_w(px(170.0)).child("Changed on disk too, while you have unsaved changes"))
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .gap_2()
                        .child(
                            chrome::button("conflict-load", "Load new version")
                                .h(px(24.0))
                                .on_click(cx.listener(|this, _, _, cx| this.load_theirs(cx))),
                        )
                        .child(
                            chrome::button("conflict-keep", "Keep mine")
                                .h(px(24.0))
                                .on_click(cx.listener(|this, _, _, cx| this.keep_mine(cx))),
                        ),
                )
                .into_any_element(),
        )
    }
}
