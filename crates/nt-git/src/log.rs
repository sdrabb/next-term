//! The commit history, for the History view (like gitk).
//!
//! - [`Repository::log`] reads commits with `git log --topo-order` (every
//!   branch, tag and remote with `all`, like `gitk --all`), optionally only
//!   those touching one file.
//! - [`graph`] lays the commits out in lanes, so the view can draw the
//!   branch and merge lines itself (rather than parsing `--graph`'s ASCII).
//! - [`Repository::commit_details`], [`Repository::commit_file_diff`]: one
//!   commit's message, files and per-file diff (against its first parent).

use std::collections::HashMap;

use anyhow::Context as _;

use crate::{FileDiff, Repository};

/// Separates fields and records in the log format (unit / record
/// separators: they never appear in names or messages).
const FIELD: char = '\u{1f}';
const RECORD: char = '\u{1e}';

/// What kind of name points at a commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RefKind {
    /// Where `HEAD` is (the branch checked out, or a detached `HEAD`).
    Head,
    Branch,
    Tag,
    Remote,
    Stash,
}

/// A branch, tag, ... pointing at a commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefLabel {
    pub kind: RefKind,
    /// Short name: "main", "origin/main", "v0.1.1".
    pub name: String,
}

/// One commit of the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub id: String,
    pub parents: Vec<String>,
    pub refs: Vec<RefLabel>,
    pub author: String,
    pub email: String,
    /// Author time, seconds since 1970.
    pub time: i64,
    pub subject: String,
}

impl Commit {
    /// The abbreviated id shown in lists.
    pub fn short_id(&self) -> &str {
        &self.id[..self.id.len().min(8)]
    }
}

/// Which commits [`Repository::log`] reads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogOptions {
    /// Every branch, tag, remote branch and stash (`--all`); otherwise
    /// only what `HEAD` can reach.
    pub all: bool,
    /// Only the commits the second one has and the first one hasn't (a pull
    /// request's), whatever `all` says.
    pub range: Option<(String, String)>,
    /// Only commits that changed this path (relative to the repository;
    /// earlier names after a rename aren't followed).
    pub path: Option<String>,
    /// At most this many commits (0: no limit).
    pub limit: usize,
    /// Which commits to keep (by author, message, date, ...).
    pub filter: LogFilter,
}

/// Keeps only some commits, with git's own `log` options. Text fields are
/// regular expressions, matched ignoring case.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogFilter {
    /// `--author`: the author's name or email.
    pub author: Option<String>,
    /// `--committer`.
    pub committer: Option<String>,
    /// `--grep`, each: words in the message (all must match).
    pub message: Vec<String>,
    /// `--since` / `--until`: dates as git reads them ("2 weeks ago",
    /// "2026-01-31", "yesterday").
    pub since: Option<String>,
    pub until: Option<String>,
    /// `-S`: commits adding or removing this text.
    pub changes: Option<String>,
    /// `Some(false)`: no merges (`--no-merges`); `Some(true)`: only merges.
    pub merges: Option<bool>,
}

impl LogOptions {
    /// Where the log starts, for git.
    fn from(&self) -> String {
        match &self.range {
            Some((base, head)) => format!("{base}..{head}"),
            None if self.all => "--all".into(),
            None => "HEAD".into(),
        }
    }
}

impl LogFilter {
    /// Whether it keeps only some commits.
    pub fn is_active(&self) -> bool {
        *self != LogFilter::default()
    }

    /// The `git log` arguments.
    fn args(&self) -> Vec<String> {
        let mut args = Vec::new();
        if let Some(author) = &self.author {
            args.push(format!("--author={author}"));
        }
        if let Some(committer) = &self.committer {
            args.push(format!("--committer={committer}"));
        }
        for words in &self.message {
            args.push(format!("--grep={words}"));
        }
        if self.message.len() > 1 {
            args.push("--all-match".into());
        }
        if self.author.is_some() || self.committer.is_some() || !self.message.is_empty() {
            args.push("--regexp-ignore-case".into());
        }
        if let Some(since) = &self.since {
            args.push(format!("--since={since}"));
        }
        if let Some(until) = &self.until {
            args.push(format!("--until={until}"));
        }
        if let Some(text) = &self.changes {
            args.push(format!("-S{text}"));
        }
        match self.merges {
            Some(false) => args.push("--no-merges".into()),
            Some(true) => args.push("--merges".into()),
            None => {}
        }
        args
    }
}

/// A file a commit changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitFile {
    /// `A`dded, `M`odified, `D`eleted, `R`enamed, `C`opied, `T`ype change.
    pub status: char,
    pub path: String,
    /// The path before a rename or copy.
    pub old_path: Option<String>,
    /// Resulting Git mode and object ID (both zero for a deletion).
    pub version: String,
    /// Lines added and removed, once counted (see
    /// [`Repository::count_lines`]); `None` for a binary file too.
    pub lines: Option<(usize, usize)>,
}

/// Everything shown about one commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitDetails {
    pub id: String,
    pub parents: Vec<String>,
    pub author: String,
    pub email: String,
    pub author_time: i64,
    /// Author date as text, in the commit's own time zone.
    pub author_date: String,
    pub committer: String,
    pub commit_time: i64,
    pub commit_date: String,
    /// The whole message.
    pub message: String,
    /// Files changed, against the first parent.
    pub files: Vec<CommitFile>,
}

impl Repository {
    /// Reads the history, newest first, parents after all their children.
    pub fn log(&self, options: &LogOptions) -> anyhow::Result<Vec<Commit>> {
        let format = format!("--format=%H{FIELD}%P{FIELD}%D{FIELD}%an{FIELD}%ae{FIELD}%at{FIELD}%s{RECORD}");
        let limit = format!("--max-count={}", options.limit);
        let mut args = vec!["log", "--topo-order", "--decorate=full", format.as_str()];
        if options.limit > 0 {
            args.push(&limit);
        }
        let filter_args = options.filter.args();
        args.extend(filter_args.iter().map(String::as_str));
        let from = options.from();
        args.push(&from);
        if let Some(path) = &options.path {
            // Parents rewritten to the commits that touched the path, so
            // the graph still connects.
            args.push("--parents");
            args.push("--");
            args.push(path);
        }
        match self.git(&args) {
            Ok(text) => Ok(parse_log(&text)),
            // A repository without commits has no history (not an error).
            Err(_) if self.git(&["rev-parse", "--verify", "-q", "HEAD"]).is_err() && !options.all => {
                Ok(Vec::new())
            }
            Err(error) => Err(error),
        }
    }

    /// Ids of the commits (among those `options` reads) that add or remove
    /// `text` (`git log -S`, gitk's "containing" search).
    pub fn log_pickaxe(&self, options: &LogOptions, text: &str) -> anyhow::Result<Vec<String>> {
        let pickaxe = format!("-S{text}");
        let from = options.from();
        let mut args = vec!["log", "--format=%H", pickaxe.as_str(), from.as_str()];
        if let Some(path) = &options.path {
            args.push("--");
            args.push(path);
        }
        Ok(self
            .git(&args)?
            .lines()
            .map(|line| line.trim().to_string())
            .filter(|line| !line.is_empty())
            .collect())
    }

    /// One commit's message, authorship and files.
    pub fn commit_details(&self, id: &str) -> anyhow::Result<CommitDetails> {
        let format = format!(
            "--format=%H{FIELD}%P{FIELD}%an{FIELD}%ae{FIELD}%at{FIELD}%ad{FIELD}%cn{FIELD}%ct{FIELD}%cd{FIELD}%B"
        );
        let text = self.git(&["show", "-s", "--date=format:%Y-%m-%d %H:%M %z", &format, id])?;
        let mut fields = text.splitn(10, FIELD);
        let mut next = || fields.next().unwrap_or_default().to_string();
        let (id, parents, author, email, author_time, author_date) =
            (next(), next(), next(), next(), next(), next());
        let (committer, commit_time, commit_date, message) = (next(), next(), next(), next());
        let parents: Vec<String> = parents.split_whitespace().map(str::to_string).collect();

        // Files against the first parent (all files, for a root commit).
        Ok(CommitDetails {
            files: self.changed_files(parents.first().map(String::as_str), &id)?,
            id,
            parents,
            author,
            email,
            author_time: author_time.trim().parse().unwrap_or(0),
            author_date,
            committer,
            commit_time: commit_time.trim().parse().unwrap_or(0),
            commit_date,
            message: message.trim_end().to_string(),
        })
    }

    /// Everything that changed from commit `base` to `head`, as if it were one
    /// commit: `head`'s authorship and message, on `base`.
    pub(crate) fn changes_between(&self, base: &str, head: &str) -> anyhow::Result<CommitDetails> {
        let details = self.commit_details(head)?;
        let mut details =
            CommitDetails { files: self.changed_files(Some(base), head)?, parents: vec![base.to_string()], ..details };
        self.count_lines(&mut details)?;
        Ok(details)
    }

    fn changed_files(&self, base: Option<&str>, head: &str) -> anyhow::Result<Vec<CommitFile>> {
        let mut args = vec!["diff-tree", "-r", "-M", "--raw", "--no-abbrev", "--no-commit-id", "-z"];
        args.push(base.unwrap_or("--root"));
        args.push(head);
        Ok(parse_raw_files(&self.git(&args)?))
    }

    /// Counts the lines added and removed in each file of `details`. Not part
    /// of [`Self::commit_details`]: git has to compare every file for it.
    pub fn count_lines(&self, details: &mut CommitDetails) -> anyhow::Result<()> {
        let mut args = vec!["diff-tree", "-r", "-M", "--numstat", "--no-commit-id", "-z"];
        args.push(details.parents.first().map_or("--root", String::as_str));
        args.push(&details.id);
        let counts = parse_line_counts(&self.git(&args)?);
        for file in &mut details.files {
            file.lines = counts.get(&file.path).copied();
        }
        Ok(())
    }

    /// The diff of one file in a commit, against its first parent.
    pub fn commit_file_diff(&self, details: &CommitDetails, file: &CommitFile) -> anyhow::Result<FileDiff> {
        let mut paths = vec![file.path.as_str()];
        if let Some(old) = &file.old_path {
            paths.push(old);
        }
        let mut args = match details.parents.first() {
            Some(parent) => vec!["diff", "-M", parent.as_str(), details.id.as_str(), "--"],
            None => vec!["diff-tree", "-p", "--root", "--no-commit-id", details.id.as_str(), "--"],
        };
        args.extend(paths);
        let text = self
            .git(&args)
            .with_context(|| format!("couldn't read the diff of {}", file.path))?;
        Ok(FileDiff::parse(&text))
    }
}

/// Parses the log format of [`Repository::log`].
fn parse_log(text: &str) -> Vec<Commit> {
    text.split(RECORD)
        .filter_map(|record| {
            let record = record.trim_start_matches('\n');
            if record.is_empty() {
                return None;
            }
            let fields: Vec<&str> = record.splitn(7, FIELD).collect();
            if fields.len() < 7 {
                return None;
            }
            // With `--parents`, %H is followed by the parents too.
            let id = fields[0].split_whitespace().next()?.to_string();
            Some(Commit {
                id,
                parents: fields[1].split_whitespace().map(str::to_string).collect(),
                refs: parse_refs(fields[2]),
                author: fields[3].to_string(),
                email: fields[4].to_string(),
                time: fields[5].trim().parse().unwrap_or(0),
                subject: fields[6].trim_end().to_string(),
            })
        })
        .collect()
}

/// Parses `%D` with `--decorate=full`, e.g.
/// "HEAD -> refs/heads/main, refs/remotes/origin/main, tag: refs/tags/v1".
fn parse_refs(text: &str) -> Vec<RefLabel> {
    let mut refs = Vec::new();
    for part in text.split(", ").map(str::trim).filter(|part| !part.is_empty()) {
        let (head, name) = match part.strip_prefix("HEAD -> ") {
            Some(name) => (true, name),
            None => (false, part),
        };
        let name = name.strip_prefix("tag: ").unwrap_or(name);
        let label = if name == "HEAD" {
            // A detached HEAD.
            RefLabel { kind: RefKind::Head, name: "HEAD".into() }
        } else if let Some(short) = name.strip_prefix("refs/heads/") {
            let kind = if head { RefKind::Head } else { RefKind::Branch };
            RefLabel { kind, name: short.into() }
        } else if let Some(short) = name.strip_prefix("refs/tags/") {
            RefLabel { kind: RefKind::Tag, name: short.into() }
        } else if let Some(short) = name.strip_prefix("refs/remotes/") {
            // "origin/HEAD" only repeats where the remote's default is.
            if short.ends_with("/HEAD") {
                continue;
            }
            RefLabel { kind: RefKind::Remote, name: short.into() }
        } else if name == "refs/stash" {
            RefLabel { kind: RefKind::Stash, name: "stash".into() }
        } else {
            RefLabel { kind: RefKind::Branch, name: name.into() }
        };
        refs.push(label);
    }
    refs.sort_by_key(|label| label.kind);
    refs
}

/// Parses `git diff-tree --raw -z` output.
fn parse_raw_files(text: &str) -> Vec<CommitFile> {
    let mut files = Vec::new();
    let mut parts = text.split('\0').filter(|part| !part.is_empty());
    while let Some(header) = parts.next() {
        let mut fields = header.split_ascii_whitespace();
        let (Some(mode), Some(object), Some(status)) = (fields.nth(1), fields.nth(1), fields.next()) else { break };
        let Some(letter) = status.chars().next() else { break };
        let version = format!("{mode}:{object}");
        // Renames and copies are followed by the old path, then the new.
        if matches!(letter, 'R' | 'C') {
            let (Some(old), Some(new)) = (parts.next(), parts.next()) else { break };
            files.push(CommitFile {
                status: letter,
                path: new.to_string(),
                old_path: Some(old.to_string()),
                version,
                lines: None,
            });
        } else if let Some(path) = parts.next() {
            files.push(CommitFile { status: letter, path: path.to_string(), old_path: None, version, lines: None });
        }
    }
    files
}

/// Parses `git diff-tree --numstat -z` output: added, removed, path; binary
/// files (`-`) are left out. A renamed file has an empty path, then the old
/// and the new one.
fn parse_line_counts(text: &str) -> HashMap<String, (usize, usize)> {
    let mut counts = HashMap::new();
    let mut parts = text.split('\0');
    while let Some(part) = parts.next() {
        let mut fields = part.splitn(3, '\t');
        let (Some(added), Some(removed), Some(path)) = (fields.next(), fields.next(), fields.next()) else { continue };
        let path = if path.is_empty() { parts.nth(1).unwrap_or_default() } else { path };
        if let (Ok(added), Ok(removed)) = (added.parse(), removed.parse()) {
            counts.insert(path.to_string(), (added, removed));
        }
    }
    counts
}

// ----- The graph ----------------------------------------------------------------------

/// A line drawn in one row of the graph. Columns are lane numbers; the
/// line goes from the row's top edge to its middle (`top`), or from its
/// middle to its bottom edge (not `top`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphLine {
    pub from: usize,
    pub to: usize,
    pub top: bool,
    /// The lane whose colour the line takes.
    pub lane: usize,
}

/// How one commit's row of the graph is drawn.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GraphRow {
    /// The commit's dot is in this lane.
    pub column: usize,
    pub lines: Vec<GraphLine>,
    /// How many lanes wide the row is.
    pub width: usize,
}

/// Lays `commits` (in `--topo-order`) out in lanes. Each lane holds the
/// commit it's waiting for; a commit takes the lane waiting for it (the
/// leftmost, if several children wait), its first parent continues in the
/// same lane, and other parents (merges) go to free lanes or to the lane
/// already waiting for them. Freed lanes are reused, so the graph stays
/// narrow.
pub fn graph(commits: &[Commit]) -> Vec<GraphRow> {
    let mut lanes: Vec<Option<&str>> = Vec::new();
    let mut rows = Vec::with_capacity(commits.len());
    for commit in commits {
        let id = commit.id.as_str();
        let before = lanes.clone();
        let mut lines = Vec::new();

        // The commit's lane: the first waiting for it, else a free one.
        let column = before
            .iter()
            .position(|lane| *lane == Some(id))
            .or_else(|| before.iter().position(Option::is_none))
            .unwrap_or(before.len());
        if column >= lanes.len() {
            lanes.resize(column + 1, None);
        }

        // Top half: lanes waiting for this commit join its dot; the others
        // pass straight through.
        for (index, lane) in before.iter().enumerate() {
            match lane {
                Some(waiting) if *waiting == id => {
                    lines.push(GraphLine { from: index, to: column, top: true, lane: index });
                }
                Some(_) => lines.push(GraphLine { from: index, to: index, top: true, lane: index }),
                None => {}
            }
        }
        for lane in lanes.iter_mut() {
            if *lane == Some(id) {
                *lane = None;
            }
        }

        // Bottom half: the parents, then the lanes passing through.
        for (number, parent) in commit.parents.iter().enumerate() {
            let parent = parent.as_str();
            // The first parent continues straight down, even if another
            // lane waits for it too (they meet at the parent); a merge's
            // other parents join a lane already waiting for them.
            let waiting = lanes.iter().position(|lane| *lane == Some(parent));
            let target = if number == 0 && lanes[column].is_none() {
                column
            } else if let Some(waiting) = waiting {
                waiting
            } else {
                // A free lane right of the commit if possible (merges
                // branch out to the right), else any, else a new one.
                let free = (column + 1..lanes.len())
                    .find(|&index| lanes[index].is_none())
                    .or_else(|| lanes.iter().position(Option::is_none));
                match free {
                    Some(index) => index,
                    None => {
                        lanes.push(None);
                        lanes.len() - 1
                    }
                }
            };
            lanes[target] = Some(parent);
            lines.push(GraphLine { from: column, to: target, top: false, lane: target });
        }
        for (index, lane) in before.iter().enumerate() {
            if let Some(waiting) = lane
                && *waiting != id
                && lanes.get(index) == Some(lane)
            {
                lines.push(GraphLine { from: index, to: index, top: false, lane: index });
            }
        }

        while lanes.last() == Some(&None) {
            lanes.pop();
        }
        let width = lines
            .iter()
            .map(|line| line.from.max(line.to) + 1)
            .max()
            .unwrap_or(0)
            .max(column + 1);
        rows.push(GraphRow { column, lines, width });
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(id: &str, parents: &[&str]) -> Commit {
        Commit {
            id: id.into(),
            parents: parents.iter().map(|p| p.to_string()).collect(),
            refs: Vec::new(),
            author: String::new(),
            email: String::new(),
            time: 0,
            subject: String::new(),
        }
    }

    #[test]
    fn parses_log_records() {
        let text = format!(
            "aaa{FIELD}bbb ccc{FIELD}HEAD -> refs/heads/main, tag: refs/tags/v1, refs/remotes/origin/HEAD, refs/remotes/origin/main{FIELD}Ann{FIELD}ann@x{FIELD}1700000000{FIELD}Fix it{RECORD}\n\
             bbb{FIELD}{FIELD}{FIELD}Bob{FIELD}bob@x{FIELD}1600000000{FIELD}Start{RECORD}\n"
        );
        let commits = parse_log(&text);
        assert_eq!(commits.len(), 2);
        assert_eq!(commits[0].parents, ["bbb", "ccc"]);
        assert_eq!(commits[0].time, 1_700_000_000);
        let refs: Vec<_> = commits[0].refs.iter().map(|r| (r.kind, r.name.as_str())).collect();
        assert_eq!(
            refs,
            [(RefKind::Head, "main"), (RefKind::Tag, "v1"), (RefKind::Remote, "origin/main")]
        );
        assert!(commits[1].parents.is_empty());
        assert_eq!(commits[1].subject, "Start");
    }

    #[test]
    fn parses_line_counts_with_renames_and_binary_files() {
        let counts = parse_line_counts("3\t1\tsrc/a.rs\0-\t-\tlogo.png\x002\t0\t\0old.rs\0new.rs\x000\t5\tz.rs\0");
        assert_eq!(counts.get("src/a.rs"), Some(&(3, 1)));
        assert_eq!(counts.get("new.rs"), Some(&(2, 0)));
        assert_eq!(counts.get("z.rs"), Some(&(0, 5)));
        assert_eq!(counts.len(), 3);
    }

    #[test]
    fn parses_raw_versions_and_renames() {
        let files = parse_raw_files(":100644 100755 aaa aaa M\0src/a.rs\0:100644 100644 aaa aaa R100\0old.rs\0new.rs\0:000000 100644 000 bbb A\0b.rs\0");
        assert_eq!(files[0].version, "100755:aaa");
        assert_eq!(files[2].version, "100644:bbb");
        assert_eq!(files.len(), 3);
        assert_eq!(files[1].status, 'R');
        assert_eq!(files[1].path, "new.rs");
        assert_eq!(files[1].old_path.as_deref(), Some("old.rs"));
        assert_eq!(files[2].path, "b.rs");
    }

    #[test]
    fn a_straight_history_is_one_lane() {
        let rows = graph(&[commit("c", &["b"]), commit("b", &["a"]), commit("a", &[])]);
        assert!(rows.iter().all(|row| row.column == 0 && row.width == 1));
        // The middle commit: joined from above, continues below.
        assert_eq!(
            rows[1].lines,
            [
                GraphLine { from: 0, to: 0, top: true, lane: 0 },
                GraphLine { from: 0, to: 0, top: false, lane: 0 }
            ]
        );
        // The root has nothing below.
        assert!(rows[2].lines.iter().all(|line| line.top));
    }

    #[test]
    fn a_branch_and_merge_use_two_lanes() {
        // m merges b2 (a side branch) into a2; both start from a1.
        let rows = graph(&[
            commit("m", &["a2", "b2"]),
            commit("b2", &["a1"]),
            commit("a2", &["a1"]),
            commit("a1", &[]),
        ]);
        assert_eq!(rows[0].column, 0);
        assert!(rows[0].lines.contains(&GraphLine { from: 0, to: 1, top: false, lane: 1 }));
        // The side branch is in lane 1, the main line passes in lane 0.
        assert_eq!(rows[1].column, 1);
        assert_eq!(rows[2].column, 0);
        // a1: lane 1 (waiting for a1 after b2) joins it.
        assert_eq!(rows[3].column, 0);
        assert!(rows[3].lines.contains(&GraphLine { from: 1, to: 0, top: true, lane: 1 }));
        assert!(rows.iter().all(|row| row.width <= 2));
    }

    #[test]
    fn reads_this_kind_of_repository() {
        let dir = tempfile::tempdir().unwrap();
        let run = |args: &[&str]| {
            let status = std::process::Command::new("git")
                .arg("-C")
                .arg(dir.path())
                .args(["-c", "user.name=T", "-c", "user.email=t@x", "-c", "commit.gpgsign=false"])
                .args(args)
                .output()
                .unwrap();
            assert!(status.status.success(), "{:?}", status);
        };
        run(&["init", "-q", "-b", "main"]);
        std::fs::write(dir.path().join("a.txt"), "one\n").unwrap();
        run(&["add", "."]);
        run(&["commit", "-q", "-m", "first"]);
        run(&["checkout", "-q", "-b", "side"]);
        std::fs::write(dir.path().join("b.txt"), "two\n").unwrap();
        run(&["add", "."]);
        run(&["commit", "-q", "-m", "on side"]);
        run(&["checkout", "-q", "main"]);
        std::fs::write(dir.path().join("a.txt"), "one\nmore\n").unwrap();
        run(&["commit", "-q", "-am", "on main"]);

        let repo = Repository::discover(dir.path()).unwrap();
        let head = repo.log(&LogOptions::default()).unwrap();
        assert_eq!(head.len(), 2, "only main's history without --all");
        let all = repo.log(&LogOptions { all: true, ..LogOptions::default() }).unwrap();
        assert_eq!(all.len(), 3, "--all also shows the side branch");
        assert!(all.iter().any(|c| c.refs.iter().any(|r| r.name == "side")));

        let file = LogOptions { all: true, path: Some("b.txt".into()), ..LogOptions::default() };
        assert_eq!(repo.log(&file).unwrap().len(), 1);

        let details = repo.commit_details(&head[0].id).unwrap();
        assert_eq!(details.message, "on main");
        assert_eq!(details.author, "T");
        assert!(details.author_date.starts_with("20"), "{}", details.author_date);
        assert_eq!(details.files.len(), 1);
        assert_eq!(details.files[0].path, "a.txt");
        let diff = repo.commit_file_diff(&details, &details.files[0]).unwrap();
        assert_eq!(diff.hunks.len(), 1);

        // The root commit lists its files too.
        let root = repo.commit_details(&head[1].id).unwrap();
        assert_eq!(root.files.len(), 1);
        assert_eq!(repo.commit_file_diff(&root, &root.files[0]).unwrap().hunks.len(), 1);
        for (mut details, lines) in [(details, (1, 0)), (root, (1, 0))] {
            repo.count_lines(&mut details).unwrap();
            assert_eq!(details.files[0].lines, Some(lines));
        }

        let found = repo.log_pickaxe(&LogOptions { all: true, ..LogOptions::default() }, "two").unwrap();
        assert_eq!(found.len(), 1);

        // Filters: by message, author, changed text, dates.
        let only = |filter: LogFilter| {
            repo.log(&LogOptions { all: true, filter, ..LogOptions::default() })
                .unwrap()
                .into_iter()
                .map(|commit| commit.id)
                .collect::<Vec<_>>()
        };
        let by_message = only(LogFilter { message: vec!["SIDE".into()], ..LogFilter::default() });
        assert_eq!(by_message.len(), 1, "case-insensitive message match");
        assert_eq!(only(LogFilter { author: Some("t".into()), ..LogFilter::default() }).len(), 3);
        assert!(only(LogFilter { author: Some("nobody".into()), ..LogFilter::default() }).is_empty());
        assert_eq!(only(LogFilter { changes: Some("more".into()), ..LogFilter::default() }).len(), 1);
        assert!(only(LogFilter { until: Some("2000-01-01".into()), ..LogFilter::default() }).is_empty());
        assert_eq!(
            only(LogFilter { message: vec!["on".into(), "main".into()], ..LogFilter::default() }).len(),
            1,
            "all words must match"
        );
    }

    #[test]
    fn finds_merged_pull_requests() {
        use crate::pull_request::message_pattern;
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let output = std::process::Command::new("git").arg("-C").arg(dir.path()).args(args).output().unwrap();
            assert!(output.status.success(), "{output:?}");
        };
        git(&["init", "-q"]);
        let subjects = [
            "Merged PR 12: Fix fota",
            "Merged PR 123: Other",
            "Merge pull request #12 from a/b",
            "Merge pull request 12 from a into b",
            "Squashed (#12)",
            "Squashed (#123)",
            "Not one: about PR 12 and (#12) in the middle",
        ];
        for subject in subjects {
            git(&[
                "-c", "user.name=T", "-c", "user.email=t@x", "-c", "commit.gpgsign=false",
                "commit", "-q", "--allow-empty", "-m", subject,
            ]);
        }
        let repo = Repository::discover(dir.path()).unwrap();
        let count = |message: Vec<String>| {
            let filter = LogFilter { message, ..LogFilter::default() };
            repo.log(&LogOptions { filter, ..LogOptions::default() }).unwrap().len()
        };
        assert_eq!(count(vec![message_pattern(None)]), 6);
        assert_eq!(count(vec![message_pattern(Some(12))]), 4);
        assert_eq!(count(vec![message_pattern(None), "fota".into()]), 1, "with other words: both");
    }
}
