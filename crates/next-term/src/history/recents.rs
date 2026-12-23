//! Resume a local PR review only after its latest commits, files and diff have loaded.
use gpui::{AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    ScrollStrategy, StatefulInteractiveElement as _, Styled as _, div, px};
use nt_session::recent_reviews::{self as store, Place, RecentReview};
use nt_session::review_comments::DiffLine;

use super::text::{TextRow, TextStyle};
use super::{EVERYTHING, Focus, HistoryView, ago};
use crate::chrome;

fn now() -> i64 {
    jiff::Timestamp::now().as_second()
}

fn line_at(row: &TextRow) -> Option<DiffLine> {
    Some(DiffLine { number: row.line?, removed: row.style == TextStyle::Removed })
}

fn same_file_version(place: &Place, version: &str, base: Option<&String>) -> bool {
    place.version.as_deref() == Some(version)
        && (!place.line.as_ref().is_some_and(|line| line.removed) || place.base.as_ref() == base)
}

impl HistoryView {
    /// Called by autosave, on close and before switching reviews.
    pub fn save_review_place(&mut self) {
        let (Some(review), Some(repo), Some(details)) = (&self.review, &self.repo, &self.details) else { return };
        if !self.visible || review.unlisted || review.resume.is_some() || self.load_task.is_some() || self.details_task.is_some() {
            return;
        }
        let file = details.files.get(self.file);
        let line = if self.diff_task.is_none() {
            let height = f32::from(self.font.row_height()).max(1.0);
            let first = self.first_row();
            let panel = self.diff_scroll.0.borrow().base_handle.bounds().size.height;
            let visible = (f32::from(panel) / height).ceil() as usize;
            self.selection.and_then(|(_, (row, _))| {
                (row >= first && row <= first.saturating_add(visible)).then(|| self.text.get(row)).flatten()
            }).and_then(line_at).or_else(|| self.text.get(first).and_then(line_at))
        } else { None };
        let files = &review.pr.changes.files;
        let mut entry = RecentReview {
            number: review.pr.number, target: review.target.clone(),
            files: files.len(), reviewed: files.iter().filter(|f| review.reviewed.contains(&f.path, &f.version)).count(),
            comments: review.comments.open_count(),
            place: Place {
                commit: (!review.whole).then(|| details.id.clone()), file: file.map(|f| f.path.clone()),
                version: file.map(|f| f.version.clone()), base: details.parents.first().cloned(), line,
            },
            visited: review.last_saved.as_ref().map_or(0, |r| r.visited),
        };
        if review.last_saved.as_ref() == Some(&entry) { return; }
        entry.visited = now();
        match store::path(repo.root()).and_then(|p| store::update(&p, entry.number, Some(&entry))) {
            Ok(entries) => {
                self.review.as_mut().unwrap().last_saved = Some(entry);
                if self.recent_list.is_some() { self.recent_list = Some(entries); }
            }
            Err(e) => self.message = Some((format!("Couldn't save recent review: {e}"), true)),
        }
    }

    pub(super) fn toggle_recent_reviews(&mut self, cx: &mut Context<Self>) {
        if self.recent_list.take().is_none() {
            self.save_review_place();
            let Some(repo) = &self.repo else { return };
            match store::path(repo.root()).and_then(|p| store::load(&p)) {
                Ok(list) => self.recent_list = Some(list),
                Err(e) => self.message = Some((format!("Couldn't load recent reviews: {e}"), true)),
            }
        }
        cx.notify();
    }

    fn forget_review(&mut self, number: u64, cx: &mut Context<Self>) {
        let Some(repo) = &self.repo else { return };
        match store::path(repo.root()).and_then(|p| store::update(&p, number, None)) {
            Ok(list) => {
                self.recent_list = Some(list);
                if let Some(r) = self.review.as_mut().filter(|r| r.pr.number == number) { r.unlisted = true; }
            }
            Err(e) => self.message = Some((format!("Couldn't remove recent review: {e}"), true)),
        }
        cx.notify();
    }

    fn resume_review(&mut self, number: u64, cx: &mut Context<Self>) {
        if let Some(entry) = self.recent_list.iter().flatten().find(|r| r.number == number).cloned() {
            self.open_review(number, entry.target, Some(entry.place), cx);
        }
    }

    pub(super) fn restore_recent_commit(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(review) = &mut self.review else { return false };
        let Some(place) = &mut review.resume else { return false };
        let Some(id) = &place.commit else { return false };
        if let Some(index) = self.commits.iter().position(|c| c.id == *id) {
            review.whole = false;
            self.selected = index;
        } else if self.commits.len() >= self.limit && self.limit < EVERYTHING {
            self.limit = EVERYTHING;
            self.reload(cx);
            return true;
        } else {
            place.commit = None;
            place.line = None;
            self.message = Some(("Saved commit is no longer in this PR; showing All changes".into(), false));
        }
        false
    }

    pub(super) fn restore_recent_file(&mut self) {
        let Some(review) = &mut self.review else { return };
        let Some(place) = &mut review.resume else { return };
        let Some(path) = &place.file else { review.resume = None; return };
        let Some(details) = &self.details else { return };
        if let Some((index, file)) = details.files.iter().enumerate().find(|(_, f)| f.path == *path) {
            self.file = index;
            self.focus = Focus::Files;
            if !same_file_version(place, &file.version, details.parents.first()) {
                self.message = Some((format!("{path} changed; showing its diff from the start"), false));
                review.resume = None;
            }
        } else {
            self.message = Some((format!("{path} is no longer in this diff; showing the available changes"), false));
            review.resume = None;
        }
    }

    pub(super) fn restore_recent_line(&mut self) {
        let Some(place) = self.review.as_mut().and_then(|r| r.resume.take()) else { return };
        let Some(line) = place.line else { return };
        if let Some(row) = self.text.iter().position(|r| line_at(r).as_ref() == Some(&line)) {
            self.focus = Focus::Diff;
            self.diff_top = row;
            self.diff_scroll.scroll_to_item(row, ScrollStrategy::Top);
            self.selection = Some(((row, 0), (row, self.text[row].len())));
        } else {
            self.message = Some(("Saved line is no longer in the diff; showing the file from the start".into(), false));
        }
    }

    pub(super) fn render_recent_reviews(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let list = self.recent_list.as_ref()?;
        let mut panel = div().id("recent-review-list").flex().flex_col().gap_1().px_2()
            .max_h(px(240.0)).overflow_y_scroll().bg(chrome::bar_background());
        let Some(first) = list.first() else {
            return Some(panel.child("No recent reviews in this repository. Use Review PR… to start one.").into_any_element());
        };
        let last = first.number;
        panel = panel.child(chrome::button("resume-last-pr", format!("Resume last review · PR #{last}"))
            .on_click(cx.listener(move |this, _, _, cx| this.resume_review(last, cx))));
        let time = now();
        for (index, entry) in list.iter().enumerate() {
            let number = entry.number;
            let label = format!("PR #{number} · {}/{} files reviewed · {} open comments · {}",
                entry.reviewed, entry.files, entry.comments, ago(entry.visited, time));
            panel = panel.child(div().flex().items_center().gap_2().child(
                chrome::button(("recent-review", index), label).on_click(cx.listener(move |this, _, _, cx| this.resume_review(number, cx))))
                .child(chrome::button(("forget-review", index), "Remove").on_click(cx.listener(move |this, _, _, cx| this.forget_review(number, cx)))));
        }
        Some(panel.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resuming_does_not_reuse_a_line_on_a_changed_side() {
        let mut place = Place { version: Some("100644:abc".into()), base: Some("old".into()),
            line: Some(DiffLine { number: 7, removed: false }), ..Default::default() };
        assert!(same_file_version(&place, "100644:abc", None));
        assert!(!same_file_version(&place, "100644:def", place.base.as_ref()));
        place.line.as_mut().unwrap().removed = true;
        assert!(!same_file_version(&place, "100644:abc", None));
        assert!(same_file_version(&place, "100644:abc", place.base.as_ref()));
    }
}
