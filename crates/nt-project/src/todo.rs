//! The TODO view's data: TODOs written in the project's code, and the tasks
//! of a `TODO.md` (one list for every project, in the settings folder),
//! with dates.
//!
//! **In the code**: comments with `TODO`, `FIXME`, `HACK`, `XXX` or `BUG`
//! (after a comment marker such as `//`, `#`, `/*`, `--`, `;`, `<!--`).
//! Who wrote each line and when comes from `git blame`. A due date can be
//! written in the comment: `TODO(2026-12-20): ...` or `... due:2026-12-20`.
//!
//! **TODO.md**: Markdown task lines, the rest of the file is kept as is:
//!
//! ```text
//! - [ ] flash the new image #yocto  due:2026-12-19  created:2026-12-16
//! - [x] answer the review  created:2026-12-10  done:2026-12-16
//! ```
//!
//! `created:` is written when a task is added from the TODO view.
//!
//! Dates are typed as `2026-12-20`, `today`, `tomorrow`, a weekday (`fri`,
//! the next one), or `+3d` / `+2w` / `+1m`; they're stored as
//! `YYYY-MM-DD`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use ignore::WalkState;
use jiff::civil::{Date, Weekday};
use regex::Regex;

use crate::files::{to_slash_path, walker};

/// The tags looked for in code comments.
pub const TAGS: [&str; 5] = ["TODO", "FIXME", "HACK", "XXX", "BUG"];
/// The tasks file's name.
pub const TASKS_FILE: &str = "TODO.md";
/// At most this many code TODOs are listed.
const MAX_CODE_TODOS: usize = 5000;
/// Files bigger than this aren't scanned.
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// Today, in the local time zone.
pub fn today() -> Date {
    jiff::Zoned::now().date()
}

// ----- Dates -----------------------------------------------------------------

/// Reads a typed date (see the module docs), relative to `today`.
pub fn parse_date(text: &str, today: Date) -> Option<Date> {
    let text = text.trim().to_lowercase();
    if let Ok(date) = text.parse::<Date>() {
        return Some(date);
    }
    match text.as_str() {
        "today" | "tod" => return Some(today),
        "tomorrow" | "tom" => return today.tomorrow().ok(),
        "yesterday" => return today.yesterday().ok(),
        _ => {}
    }
    if let Some(weekday) = weekday(&text) {
        // The next one (a week on if it's today).
        let mut date = today.tomorrow().ok()?;
        while date.weekday() != weekday {
            date = date.tomorrow().ok()?;
        }
        return Some(date);
    }
    let number: String = text.trim_start_matches('+').chars().take_while(char::is_ascii_digit).collect();
    let unit = text.trim_start_matches('+')[number.len()..].to_string();
    let count: i64 = number.parse().ok()?;
    let span = match unit.as_str() {
        "d" | "day" | "days" => jiff::Span::new().days(count),
        "w" | "week" | "weeks" => jiff::Span::new().weeks(count),
        "m" | "mo" | "month" | "months" => jiff::Span::new().months(count),
        "y" | "year" | "years" => jiff::Span::new().years(count),
        _ => return None,
    };
    today.checked_add(span).ok()
}

fn weekday(text: &str) -> Option<Weekday> {
    let days = [
        ("mon", Weekday::Monday),
        ("tue", Weekday::Tuesday),
        ("wed", Weekday::Wednesday),
        ("thu", Weekday::Thursday),
        ("fri", Weekday::Friday),
        ("sat", Weekday::Saturday),
        ("sun", Weekday::Sunday),
    ];
    days.iter()
        .find(|(short, _)| text.len() >= 3 && text.starts_with(short))
        .map(|(_, day)| *day)
}

/// When something is due, compared with today.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Due {
    Overdue,
    Today,
    /// Within 7 days.
    ThisWeek,
    Later,
    NoDate,
}

impl Due {
    pub fn of(date: Option<Date>, today: Date) -> Self {
        let Some(date) = date else { return Due::NoDate };
        let days = (date - today).get_days();
        match days {
            ..0 => Due::Overdue,
            0 => Due::Today,
            1..=7 => Due::ThisWeek,
            _ => Due::Later,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Due::Overdue => "Overdue",
            Due::Today => "Today",
            Due::ThisWeek => "This week",
            Due::Later => "Later",
            Due::NoDate => "No date",
        }
    }
}

/// "in 3 days", "2 days late", "today".
pub fn countdown(date: Date, today: Date) -> String {
    let days = (date - today).get_days();
    match days {
        0 => "today".into(),
        1 => "tomorrow".into(),
        -1 => "1 day late".into(),
        d if d < 0 => format!("{} days late", -d),
        d => format!("in {d} days"),
    }
}

/// "today", "yesterday", "3 days ago": how long ago `date` was.
pub fn days_ago(date: Date, today: Date) -> String {
    match (today - date).get_days() {
        ..=0 => "today".into(),
        1 => "yesterday".into(),
        days => age(days as i64 * 86_400),
    }
}

/// "3 weeks ago", for blame times.
pub fn age(seconds_ago: i64) -> String {
    let minutes = seconds_ago / 60;
    let hours = minutes / 60;
    let days = hours / 24;
    match () {
        _ if minutes < 1 => "just now".into(),
        _ if hours < 1 => plural(minutes, "minute"),
        _ if days < 1 => plural(hours, "hour"),
        _ if days < 14 => plural(days, "day"),
        _ if days < 60 => plural(days / 7, "week"),
        _ if days < 730 => plural(days / 30, "month"),
        _ => plural(days / 365, "year"),
    }
}

fn plural(count: i64, word: &str) -> String {
    format!("{count} {word}{} ago", if count == 1 { "" } else { "s" })
}

/// `due:<date>` (or `@<date>`) in `text`: the date and `text` without it.
fn take_due(text: &str, today: Date) -> (Option<Date>, String) {
    let mut due = None;
    let mut rest = Vec::new();
    for word in text.split_whitespace() {
        let value = word.strip_prefix("due:").or_else(|| word.strip_prefix('@'));
        match value.and_then(|value| parse_date(value, today)) {
            Some(date) if due.is_none() => due = Some(date),
            _ => rest.push(word),
        }
    }
    (due, rest.join(" "))
}

// ----- TODOs in the code -------------------------------------------------------

/// A TODO comment in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeTodo {
    /// Relative to the project, `/`-separated.
    pub path: String,
    /// From 0.
    pub line: usize,
    pub tag: String,
    /// What follows the tag (a due date taken out).
    pub text: String,
    pub due: Option<Date>,
    /// From `git blame`: who wrote the line, their email, and when (Unix
    /// seconds); `None` outside git or not committed yet.
    pub author: Option<String>,
    pub email: Option<String>,
    pub time: Option<i64>,
}

fn todo_regex() -> Regex {
    // A comment marker, then (anything, then) a tag as a whole word, an
    // optional "(...)", an optional ":", and the text.
    Regex::new(r"(?://|#|/\*|\*|--|;|<!--)[^\n]*?\b(TODO|FIXME|HACK|XXX|BUG)\b(?:\(([^)]*)\))?:?\s*(.*)")
        .expect("valid regex")
}

/// The TODO on one line, if any.
fn todo_in_line(regex: &Regex, line: &str, today: Date) -> Option<(String, String, Option<Date>)> {
    let captures = regex.captures(line)?;
    let tag = captures.get(1)?.as_str().to_string();
    let inside = captures.get(2).map(|m| m.as_str());
    let text = captures.get(3).map_or("", |m| m.as_str());
    let text = text.trim_end_matches("*/").trim_end_matches("-->").trim();
    let (mut due, text) = take_due(text, today);
    if due.is_none() {
        due = inside.and_then(|inside| parse_date(inside, today));
    }
    Some((tag, text, due))
}

/// Finds the TODO comments under `root` (skipping ignored and binary
/// files, and `TODO.md`), with their blame.
pub fn scan_code(root: &Path, today: Date) -> Vec<CodeTodo> {
    let regex = todo_regex();
    let found = Mutex::new(Vec::new());
    walker(root).build_parallel().run(|| {
        let (found, regex) = (&found, &regex);
        Box::new(move |entry| {
            let Ok(entry) = entry else { return WalkState::Continue };
            let is_file = entry.file_type().is_some_and(|kind| kind.is_file())
                && entry.metadata().is_ok_and(|meta| meta.len() <= MAX_FILE_BYTES);
            if !is_file || entry.file_name() == TASKS_FILE {
                return WalkState::Continue;
            }
            let Ok(bytes) = std::fs::read(entry.path()) else { return WalkState::Continue };
            if bytes[..bytes.len().min(8192)].contains(&0) {
                return WalkState::Continue;
            }
            let text = String::from_utf8_lossy(&bytes);
            // Quick check before going line by line.
            if !TAGS.iter().any(|tag| text.contains(tag)) {
                return WalkState::Continue;
            }
            let path = to_slash_path(entry.path().strip_prefix(root).unwrap_or(entry.path()));
            let todos: Vec<CodeTodo> = text
                .lines()
                .enumerate()
                .filter_map(|(line, content)| {
                    let (tag, text, due) = todo_in_line(regex, content, today)?;
                    Some(CodeTodo { path: path.clone(), line, tag, text, due, author: None, email: None, time: None })
                })
                .collect();
            let mut found = found.lock().unwrap_or_else(|poison| poison.into_inner());
            found.extend(todos);
            if found.len() >= MAX_CODE_TODOS {
                WalkState::Quit
            } else {
                WalkState::Continue
            }
        })
    });
    let mut todos = found.into_inner().unwrap_or_else(|poison| poison.into_inner());
    todos.truncate(MAX_CODE_TODOS);
    todos.sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
    add_blame(root, &mut todos);
    todos
}

/// Fills in author and time from `git blame`, one run per file.
fn add_blame(root: &Path, todos: &mut [CodeTodo]) {
    let mut start = 0;
    while start < todos.len() {
        let path = todos[start].path.clone();
        let end = start + todos[start..].iter().take_while(|todo| todo.path == path).count();
        let mut args = vec!["blame".to_string(), "--line-porcelain".to_string()];
        for todo in &todos[start..end] {
            args.push("-L".into());
            args.push(format!("{0},{0}", todo.line + 1));
        }
        args.push("--".into());
        args.push(path);
        let output = Command::new("git").arg("-C").arg(root).args(&args).output();
        if let Ok(output) = output
            && output.status.success()
        {
            let blamed = parse_blame(&String::from_utf8_lossy(&output.stdout));
            for todo in &mut todos[start..end] {
                if let Some((author, email, time)) = blamed.get(&(todo.line + 1)) {
                    // Lines not committed yet have an all-zero author.
                    if email != "not.committed.yet" {
                        todo.author = Some(author.clone());
                        todo.email = Some(email.clone());
                        todo.time = Some(*time);
                    }
                }
            }
        }
        start = end;
    }
}

/// `git blame --line-porcelain` output: line number → (author, email, time).
fn parse_blame(text: &str) -> std::collections::HashMap<usize, (String, String, i64)> {
    let mut lines = std::collections::HashMap::new();
    let (mut number, mut author, mut email, mut time) = (0, String::new(), String::new(), 0);
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("author ") {
            author = rest.to_string();
        } else if let Some(rest) = line.strip_prefix("author-mail ") {
            email = rest.trim_matches(['<', '>']).to_string();
        } else if let Some(rest) = line.strip_prefix("author-time ") {
            time = rest.parse().unwrap_or(0);
        } else if line.starts_with('\t') {
            lines.insert(number, (author.clone(), email.clone(), time));
        } else {
            // "<sha> <orig line> <final line> [<count>]"
            let mut parts = line.split(' ');
            if parts.next().is_some_and(|sha| sha.len() == 40)
                && let Some(final_line) = parts.nth(1).and_then(|n| n.parse().ok())
            {
                number = final_line;
            }
        }
    }
    lines
}

// ----- TODO.md -----------------------------------------------------------------

/// A task line of `TODO.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    /// Which line of the file (from 0).
    pub line: usize,
    pub done: bool,
    /// The text without the date fields (tags kept).
    pub text: String,
    pub due: Option<Date>,
    /// When it was added.
    pub created: Option<Date>,
    pub done_on: Option<Date>,
    pub tags: Vec<String>,
}

/// The tasks file in the folder `root`.
pub fn tasks_path(root: &Path) -> PathBuf {
    root.join(TASKS_FILE)
}

/// The task lines of a `TODO.md` text.
pub fn parse_tasks(text: &str, today: Date) -> Vec<Task> {
    text.lines()
        .enumerate()
        .filter_map(|(line, content)| {
            let trimmed = content.trim_start();
            let rest = trimmed.strip_prefix("- [").or_else(|| trimmed.strip_prefix("* ["))?;
            let (mark, rest) = rest.split_once(']')?;
            let done = match mark {
                " " => false,
                "x" | "X" => true,
                _ => return None,
            };
            let (mut done_on, mut created) = (None, None);
            let mut words = Vec::new();
            for word in rest.split_whitespace() {
                if let Some(date) = word.strip_prefix("done:").and_then(|value| parse_date(value, today)) {
                    done_on = Some(date);
                } else if let Some(date) = word.strip_prefix("created:").and_then(|value| value.parse().ok()) {
                    created = Some(date);
                } else {
                    words.push(word);
                }
            }
            let (due, text) = take_due(&words.join(" "), today);
            let tags = text
                .split_whitespace()
                .filter_map(|word| word.strip_prefix('#'))
                .filter(|tag| !tag.is_empty())
                .map(str::to_string)
                .collect();
            Some(Task { line, done, text, due, created, done_on, tags })
        })
        .collect()
}

/// A task as a `TODO.md` line.
fn task_line(done: bool, text: &str, due: Option<Date>, created: Option<Date>, done_on: Option<Date>) -> String {
    let mut line = format!("- [{}] {}", if done { "x" } else { " " }, text.trim());
    if let Some(due) = due {
        line.push_str(&format!("  due:{due}"));
    }
    if let Some(created) = created {
        line.push_str(&format!("  created:{created}"));
    }
    if let Some(done_on) = done_on {
        line.push_str(&format!("  done:{done_on}"));
    }
    line
}

/// Reads `TODO.md` in `root` (empty if there's none).
pub fn read_tasks(root: &Path, today: Date) -> (String, Vec<Task>) {
    let text = std::fs::read_to_string(tasks_path(root)).unwrap_or_default();
    let tasks = parse_tasks(&text, today);
    (text, tasks)
}

/// Changes one line of `TODO.md` (or adds / removes one) and writes it.
fn rewrite(root: &Path, change: impl FnOnce(&mut Vec<String>)) -> anyhow::Result<()> {
    let path = tasks_path(root);
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    change(&mut lines);
    let mut text = lines.join("\n");
    text.push('\n');
    // The first task may come before the folder exists.
    std::fs::create_dir_all(root).map_err(|error| anyhow::anyhow!("couldn't create {}: {error}", root.display()))?;
    std::fs::write(&path, text).map_err(|error| anyhow::anyhow!("couldn't write {}: {error}", path.display()))
}

/// Adds a task: `text` may hold `due:<date>` (see the module docs).
/// Creates `TODO.md` if needed.
pub fn add_task(root: &Path, text: &str, today: Date) -> anyhow::Result<()> {
    let (due, text) = take_due(text, today);
    if text.trim().is_empty() {
        anyhow::bail!("type what to do first");
    }
    rewrite(root, |lines| {
        if lines.iter().all(|line| line.trim().is_empty()) {
            lines.clear();
            lines.push("# TODO".into());
            lines.push(String::new());
        }
        // After the last task, or at the end.
        let at = parse_tasks(&lines.join("\n"), today).last().map_or(lines.len(), |task| task.line + 1);
        lines.insert(at, task_line(false, &text, due, Some(today), None));
    })
}

/// Marks the task on line `line` done (with today's date) or not done.
pub fn toggle_task(root: &Path, line: usize, today: Date) -> anyhow::Result<()> {
    let (_, tasks) = read_tasks(root, today);
    let task = tasks.into_iter().find(|task| task.line == line).ok_or_else(|| anyhow::anyhow!("the task moved: refresh"))?;
    let done = !task.done;
    let new_line = task_line(done, &task.text, task.due, task.created, done.then_some(today));
    rewrite(root, |lines| replace_keeping_indent(lines, line, new_line))
}

/// Replaces the task on line `line` with `text` (which may hold `due:`).
pub fn edit_task(root: &Path, line: usize, text: &str, today: Date) -> anyhow::Result<()> {
    let (_, tasks) = read_tasks(root, today);
    let task = tasks.into_iter().find(|task| task.line == line).ok_or_else(|| anyhow::anyhow!("the task moved: refresh"))?;
    let (due, text) = take_due(text, today);
    let new_line = task_line(task.done, &text, due, task.created, task.done_on);
    rewrite(root, |lines| replace_keeping_indent(lines, line, new_line))
}

/// Removes the task on line `line`.
pub fn delete_task(root: &Path, line: usize) -> anyhow::Result<()> {
    rewrite(root, |lines| {
        if line < lines.len() {
            lines.remove(line);
        }
    })
}

/// The task as text to edit: its words with `due:` back in.
pub fn editable(task: &Task) -> String {
    match task.due {
        Some(due) => format!("{}  due:{due}", task.text),
        None => task.text.clone(),
    }
}

fn replace_keeping_indent(lines: &mut [String], line: usize, new_line: String) {
    if let Some(old) = lines.get_mut(line) {
        let indent: String = old.chars().take_while(|c| c.is_whitespace()).collect();
        *old = format!("{indent}{new_line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> Date {
        text.parse().unwrap()
    }

    #[test]
    fn typed_dates() {
        let today = day("2026-12-16"); // a Wednesday
        assert_eq!(parse_date("2026-12-20", today), Some(day("2026-12-20")));
        assert_eq!(parse_date("today", today), Some(today));
        assert_eq!(parse_date("tomorrow", today), Some(day("2026-12-17")));
        assert_eq!(parse_date("fri", today), Some(day("2026-12-18")));
        assert_eq!(parse_date("wed", today), Some(day("2026-12-23")), "next week's");
        assert_eq!(parse_date("+3d", today), Some(day("2026-12-19")));
        assert_eq!(parse_date("2w", today), Some(day("2026-12-30")));
        assert_eq!(parse_date("+1m", today), Some(day("2027-01-16")));
        assert_eq!(parse_date("soon", today), None);
        assert_eq!(Due::of(Some(day("2026-12-15")), today), Due::Overdue);
        assert_eq!(Due::of(Some(today), today), Due::Today);
        assert_eq!(Due::of(Some(day("2026-12-20")), today), Due::ThisWeek);
        assert_eq!(Due::of(Some(day("2027-02-01")), today), Due::Later);
        assert_eq!(countdown(day("2026-12-13"), today), "3 days late");
        assert_eq!(countdown(day("2026-12-19"), today), "in 3 days");
    }

    #[test]
    fn todos_in_comments() {
        let today = day("2026-12-16");
        let regex = todo_regex();
        let find = |line: &str| todo_in_line(&regex, line, today);
        assert_eq!(find("    // TODO: cache this"), Some(("TODO".into(), "cache this".into(), None)));
        assert_eq!(
            find("# FIXME(2026-12-20): bump the version"),
            Some(("FIXME".into(), "bump the version".into(), Some(day("2026-12-20"))))
        );
        assert_eq!(
            find("/* HACK until upstream fixes it due:fri */"),
            Some(("HACK".into(), "until upstream fixes it".into(), Some(day("2026-12-18"))))
        );
        assert_eq!(find("<!-- TODO(alberto) docs -->").map(|t| t.1), Some("docs".into()));
        // Not in a comment, or part of a word: no.
        assert_eq!(find("let TODO = 1;"), None);
        assert_eq!(find("// TODOS are fine"), None);
        assert_eq!(find("println!(\"TODO\")"), None);
    }

    #[test]
    fn tasks_file_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        // The folder is created with the first task.
        let root = &dir.path().join("next-term");
        let today = day("2026-12-16");
        add_task(root, "flash the board due:fri #yocto", today).unwrap();
        add_task(root, "answer review", today).unwrap();
        let text = std::fs::read_to_string(tasks_path(root)).unwrap();
        assert_eq!(
            text,
            "# TODO\n\n- [ ] flash the board #yocto  due:2026-12-18  created:2026-12-16\n\
             - [ ] answer review  created:2026-12-16\n"
        );
        let (_, tasks) = read_tasks(root, today);
        assert_eq!(tasks.len(), 2);
        assert_eq!(tasks[0].due, Some(day("2026-12-18")));
        assert_eq!(tasks[0].tags, ["yocto"]);
        assert_eq!(tasks[0].created, Some(today), "the date it was added");
        assert_eq!(tasks[0].text, "flash the board #yocto");

        toggle_task(root, tasks[1].line, today).unwrap();
        let (text, tasks) = read_tasks(root, today);
        assert!(text.contains("- [x] answer review  created:2026-12-16  done:2026-12-16"), "{text}");
        assert!(tasks[1].done);
        toggle_task(root, tasks[1].line, today).unwrap();
        assert!(!read_tasks(root, today).1[1].done);

        edit_task(root, tasks[0].line, "flash both boards due:2026-12-24", today).unwrap();
        let (_, tasks) = read_tasks(root, today);
        assert_eq!(tasks[0].text, "flash both boards");
        assert_eq!(tasks[0].due, Some(day("2026-12-24")));
        assert_eq!(tasks[0].created, Some(today), "kept when editing");
        assert_eq!(days_ago(day("2026-12-13"), today), "3 days ago");
        assert_eq!(editable(&tasks[0]), "flash both boards  due:2026-12-24");

        delete_task(root, tasks[0].line).unwrap();
        let (text, tasks) = read_tasks(root, today);
        assert_eq!(tasks.len(), 1);
        assert!(text.starts_with("# TODO\n"), "other lines are kept");
        assert!(add_task(root, "  due:fri ", today).is_err());
    }

    #[test]
    fn scans_code_with_blame() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("a.rs"), "fn a() {}\n// TODO: first\nlet x = 1; // FIXME(2026-01-01) late\n").unwrap();
        std::fs::write(root.join(TASKS_FILE), "- [ ] TODO not code\n").unwrap();
        let git = |args: &[&str]| Command::new("git").arg("-C").arg(root).args(args).output();
        let in_git = git(&["init", "-q"]).is_ok_and(|output| output.status.success());
        if in_git {
            git(&["-c", "user.name=Ann", "-c", "user.email=ann@x.org", "add", "."]).unwrap();
            git(&["-c", "user.name=Ann", "-c", "user.email=ann@x.org", "-c", "commit.gpgsign=false", "commit", "-qm", "c"]).unwrap();
        }
        let todos = scan_code(root, day("2026-12-16"));
        assert_eq!(todos.len(), 2, "{todos:?}");
        assert_eq!((todos[0].line, todos[0].tag.as_str(), todos[0].text.as_str()), (1, "TODO", "first"));
        assert_eq!(todos[1].due, Some(day("2026-01-01")));
        if in_git {
            assert_eq!(todos[0].author.as_deref(), Some("Ann"));
            assert_eq!(todos[0].email.as_deref(), Some("ann@x.org"));
            assert!(todos[0].time.is_some());
        }
    }
}
