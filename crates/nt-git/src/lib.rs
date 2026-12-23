//! Git operations for next-term's Changes view (like git-cola).
//!
//! Everything goes through the `git` command line, as git-cola does, so
//! the user's configuration, hooks and commit signing apply unchanged, and
//! there's no library to keep in step with git.
//!
//! - [`Repository`]: one working tree; runs git commands in it.
//! - [`status`]: which files changed, split into staged and unstaged.
//! - [`diff`]: one file's diff, split into hunks that can be staged or
//!   unstaged one at a time.
//! - [`blame`]: which commit each line of a file comes from.
//! - [`log`]: the commit history and its graph, for the History view.
//! - [`pull_request`]: pull requests: the merged ones in it, and fetching one
//!   by its number.
//!
//! Staging a hunk sends a patch holding just that hunk to
//! `git apply --cached` (unstaging: the same, reversed); staging some
//! lines sends a hunk rewritten to hold only those changes. Discarding
//! applies the reversed patch to the working tree instead of the index.
//!
//! Push, pull and fetch run git's own commands too. They never prompt:
//! credentials must come from an SSH agent or a credential helper (with no
//! terminal to type a password into, git would otherwise wait forever).
//!
//! No UI code lives in this crate.

pub mod blame;
pub mod diff;
pub mod log;
pub mod ops;
pub mod pull_request;
pub mod status;
pub mod web_link;

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context as _, bail};

pub use blame::{Blame, BlameCommit, BlameLine};
pub use diff::{DiffLine, FileDiff, Hunk, LineKind};
pub use log::{
    Commit, CommitDetails, CommitFile, GraphLine, GraphRow, LogFilter, LogOptions, RefKind, RefLabel, graph,
};
pub use ops::ResetMode;
pub use pull_request::{PullRequest, parse_pull_request};
pub use status::{ChangeKind, FileEntry, Status};
pub use web_link::WebLink;

/// A git working tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repository {
    /// The top folder of the working tree.
    root: PathBuf,
}

impl Repository {
    /// The repository containing `folder`, if any (and if git is installed).
    pub fn discover(folder: &Path) -> Option<Self> {
        let output = Command::new("git")
            .arg("-C")
            .arg(folder)
            .args(["rev-parse", "--show-toplevel"])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let root = String::from_utf8(output.stdout).ok()?;
        Some(Self {
            root: PathBuf::from(root.trim_end()),
        })
    }

    /// The repository `path` is in, and the file's path in it, as git writes
    /// it.
    pub fn of_file(path: &Path) -> anyhow::Result<(Self, String)> {
        let repo = Self::discover(path.parent().unwrap_or(path)).context("not in a git repository")?;
        let relative = path.strip_prefix(repo.root()).ok().context("outside the repository")?;
        let relative = relative.to_string_lossy().replace('\\', "/");
        Ok((repo, relative))
    }

    /// The top folder of the working tree.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The current branch's name, or a short commit id when detached.
    pub fn branch(&self) -> String {
        self.git(&["rev-parse", "--abbrev-ref", "HEAD"])
            .map(|name| name.trim().to_string())
            .ok()
            .filter(|name| name != "HEAD")
            .or_else(|| {
                self.git(&["rev-parse", "--short", "HEAD"])
                    .ok()
                    .map(|id| format!("detached at {}", id.trim()))
            })
            // A new repository has no commit yet.
            .unwrap_or_else(|| "no commits yet".to_string())
    }

    /// Which files changed (see [`status`]).
    pub fn status(&self) -> anyhow::Result<Status> {
        let output =
            self.git_bytes(&["status", "--porcelain=v1", "-z", "--untracked-files=all"])?;
        Ok(Status::parse(&output))
    }

    /// The diff of `entry`: its unstaged changes (`staged` false: working
    /// tree vs index) or staged ones (`staged` true: index vs HEAD).
    pub fn diff(&self, entry: &FileEntry, staged: bool) -> anyhow::Result<FileDiff> {
        let text = if entry.kind == ChangeKind::Untracked {
            // Not in the index yet: show it whole, as added lines. (`git
            // diff --no-index` exits with 1 when files differ: expected.)
            self.git_allowing_exit_1(&["diff", "--no-index", "--", "/dev/null", &entry.path])?
        } else if staged {
            self.git(&["diff", "--cached", "--", &entry.path])?
        } else {
            self.git(&["diff", "--", &entry.path])?
        };
        Ok(FileDiff::parse(&text))
    }

    /// Stages the whole file (`git add`, which also records deletions).
    pub fn stage_file(&self, path: &str) -> anyhow::Result<()> {
        self.git(&["add", "--all", "--", path]).map(drop)
    }

    /// Unstages the whole file, keeping its changes in the working tree.
    pub fn unstage_file(&self, path: &str) -> anyhow::Result<()> {
        if self.git(&["rev-parse", "--verify", "-q", "HEAD"]).is_ok() {
            self.git(&["reset", "-q", "HEAD", "--", path]).map(drop)
        } else {
            // No commit yet: there's nothing to reset to; drop the entry.
            self.git(&["rm", "--cached", "-q", "--", path]).map(drop)
        }
    }

    /// Stages the unstaged changes of `path` (relative to the repository)
    /// that touch its lines `first..=last` (1-based; for a deletion, the
    /// line after it). Returns how many hunks were staged.
    pub fn stage_lines_of_file(&self, path: &str, first: usize, last: usize) -> anyhow::Result<usize> {
        let status = self.status()?;
        let Some(entry) = status.unstaged.iter().find(|entry| entry.path == path) else {
            anyhow::bail!("{path} has no unstaged changes (already staged?)");
        };
        if entry.kind == ChangeKind::Untracked {
            self.stage_file(path)?;
            return Ok(1);
        }
        let diff = self.diff(entry, false)?;
        // The hunks touching the lines (their new side, or for a deletion
        // the line after it).
        let touching: Vec<usize> = diff
            .hunks
            .iter()
            .enumerate()
            .filter(|(_, hunk)| {
                let numbers: Vec<usize> = hunk
                    .lines
                    .iter()
                    .filter(|line| line.kind != LineKind::Context)
                    .filter_map(|line| line.new_line)
                    .collect();
                let changed_after = hunk
                    .lines
                    .iter()
                    .skip_while(|line| line.kind != LineKind::Removed)
                    .find_map(|line| line.new_line);
                let range = first..=last.max(first);
                numbers.iter().any(|n| range.contains(n))
                    || changed_after.is_some_and(|n| range.contains(&n))
            })
            .map(|(index, _)| index)
            .collect();
        if touching.is_empty() {
            anyhow::bail!("this change is already staged (or not saved)");
        }
        // Apply from the bottom, so earlier hunks' line numbers still hold.
        for &index in touching.iter().rev() {
            let fresh = self.diff(entry, false)?;
            let Some(position) = fresh.hunks.iter().position(|hunk| *hunk == diff.hunks[index]) else {
                continue;
            };
            self.stage_hunk(&fresh, position)?;
        }
        Ok(touching.len())
    }

    /// Stages one hunk of `diff` (an unstaged diff).
    pub fn stage_hunk(&self, diff: &FileDiff, hunk: usize) -> anyhow::Result<()> {
        self.apply_to_index(&diff.patch_for(hunk)?, false)
    }

    /// Unstages one hunk of `diff` (a staged diff).
    pub fn unstage_hunk(&self, diff: &FileDiff, hunk: usize) -> anyhow::Result<()> {
        self.apply_to_index(&diff.patch_for(hunk)?, true)
    }

    /// Stages the chosen `lines` of hunk `hunk` of `diff` (an unstaged
    /// diff); see [`FileDiff::patch_for_lines`].
    pub fn stage_lines(&self, diff: &FileDiff, hunk: usize, lines: &[usize]) -> anyhow::Result<()> {
        self.apply_to_index(&diff.patch_for_lines(hunk, lines, false)?, false)
    }

    /// Unstages the chosen `lines` of hunk `hunk` of `diff` (a staged diff).
    pub fn unstage_lines(
        &self,
        diff: &FileDiff,
        hunk: usize,
        lines: &[usize],
    ) -> anyhow::Result<()> {
        self.apply_to_index(&diff.patch_for_lines(hunk, lines, true)?, true)
    }

    /// Throws away hunk `hunk` of `diff` (an unstaged diff) from the
    /// working tree: the file goes back to its staged content there.
    pub fn discard_hunk(&self, diff: &FileDiff, hunk: usize) -> anyhow::Result<()> {
        self.apply_to_worktree_reversed(&diff.patch_for(hunk)?)
    }

    /// Throws away the chosen `lines` of hunk `hunk` of `diff` (an
    /// unstaged diff) from the working tree.
    pub fn discard_lines(
        &self,
        diff: &FileDiff,
        hunk: usize,
        lines: &[usize],
    ) -> anyhow::Result<()> {
        self.apply_to_worktree_reversed(&diff.patch_for_lines(hunk, lines, true)?)
    }

    /// Throws away the unstaged changes of `entry`: the working tree file
    /// goes back to its staged content. An untracked file is deleted.
    pub fn discard_unstaged(&self, entry: &FileEntry) -> anyhow::Result<()> {
        if entry.kind == ChangeKind::Untracked {
            self.git(&["clean", "-f", "-q", "--", &entry.path])
                .map(drop)
        } else {
            self.git(&["checkout", "-q", "--", &entry.path]).map(drop)
        }
    }

    /// Resets `entry` (a staged change) to the last commit: staged and
    /// unstaged changes are both thrown away. A file added since the last
    /// commit is deleted; a renamed file gets its old name back.
    pub fn reset_to_head(&self, entry: &FileEntry) -> anyhow::Result<()> {
        let mut paths = vec![entry.path.as_str()];
        paths.extend(entry.old_path.as_deref());
        for path in paths {
            // First the index, then the working tree, back to HEAD.
            self.unstage_file(path)?;
            let in_head = self
                .git(&["cat-file", "-e", &format!("HEAD:{path}")])
                .is_ok();
            if in_head {
                self.git(&["checkout", "-q", "--", path])?;
            } else if self.root.join(path).exists() {
                // Not in the last commit: now untracked, so delete it.
                self.git(&["clean", "-f", "-q", "--", path])?;
            }
        }
        Ok(())
    }

    /// How many commits the branch is ahead of / behind its upstream, or
    /// `None` if it has no upstream (as of the last fetch).
    pub fn ahead_behind(&self) -> Option<(usize, usize)> {
        let text = self
            .git(&["rev-list", "--left-right", "--count", "HEAD...@{upstream}"])
            .ok()?;
        let mut numbers = text.split_whitespace().map(str::parse);
        Some((numbers.next()?.ok()?, numbers.next()?.ok()?))
    }

    /// Pushes the branch. A branch with no upstream yet is pushed to the
    /// first remote ("origin" if there is one) and tracks it from then on.
    /// Returns what git said.
    pub fn push(&self) -> anyhow::Result<String> {
        let has_upstream = self
            .git(&["rev-parse", "--abbrev-ref", "@{upstream}"])
            .is_ok();
        if has_upstream {
            return self.network(&["push"]);
        }
        let remotes = self.git(&["remote"])?;
        let remote = remotes
            .lines()
            .find(|name| *name == "origin")
            .or_else(|| remotes.lines().next())
            .context("this repository has no remote to push to")?
            .to_string();
        self.network(&["push", "--set-upstream", &remote, "HEAD"])
    }

    /// Force-pushes the branch (after an amend or a rebase), safely:
    /// `--force-with-lease` refuses if the remote branch has commits this
    /// repository hasn't fetched (someone else pushed), so nothing of
    /// theirs is lost. Sets the upstream if there is none, as [`push`].
    ///
    /// [`push`]: Repository::push
    pub fn force_push(&self) -> anyhow::Result<String> {
        let has_upstream = self
            .git(&["rev-parse", "--abbrev-ref", "@{upstream}"])
            .is_ok();
        if has_upstream {
            return self.network(&["push", "--force-with-lease"]);
        }
        let remotes = self.git(&["remote"])?;
        let remote = remotes
            .lines()
            .find(|name| *name == "origin")
            .or_else(|| remotes.lines().next())
            .context("this repository has no remote to push to")?
            .to_string();
        self.network(&["push", "--force-with-lease", "--set-upstream", &remote, "HEAD"])
    }

    /// Whether a push failed because the remote has commits the branch
    /// doesn't (a force push would overwrite them).
    pub fn is_rejected_push(error: &str) -> bool {
        // ("stale info" is a force push's lease failing: not offered again.)
        !error.contains("stale info")
            && ["non-fast-forward", "fetch first", "[rejected]", "Updates were rejected"]
                .iter()
                .any(|sign| error.contains(sign))
    }

    /// Pulls the branch's upstream (merging, without opening an editor).
    pub fn pull(&self) -> anyhow::Result<String> {
        self.network(&["pull", "--no-edit"])
    }

    /// Fetches every remote (to see how far behind the branch is).
    pub fn fetch(&self) -> anyhow::Result<String> {
        self.network(&["fetch", "--all", "--prune"])
    }

    /// Fetches every remote, and says what came: "3 new commits: origin/main,
    /// origin/fix (new)". A remote that can't be reached doesn't stop the
    /// others: the error names it, with what came from them.
    pub fn fetch_all(&self) -> anyhow::Result<String> {
        if self.git(&["remote"])?.trim().is_empty() {
            bail!("This repository has no remote to fetch from");
        }
        let before = self.remote_refs()?;
        let result = self.fetch();
        let news = self.what_came(&before, &self.remote_refs()?)?;
        let Err(error) = result else {
            return Ok(news.unwrap_or_else(|| "Fetched: nothing new".into()));
        };
        let error = fetch_error(&format!("{error:#}"));
        match news {
            Some(news) => bail!("{error} · {news}"),
            None => bail!("{error}"),
        }
    }

    /// The remote branches and the tags: name, and the commit (or tag) id.
    fn remote_refs(&self) -> anyhow::Result<BTreeMap<String, String>> {
        // `origin/HEAD` only points to another one.
        let format = "--format=%(objectname) %(refname) %(symref)";
        let text = self.git(&["for-each-ref", format, "refs/remotes", "refs/tags"])?;
        Ok(text
            .lines()
            .filter_map(|line| {
                let mut parts = line.split(' ');
                let (id, name, symref) = (parts.next()?, parts.next()?, parts.next().unwrap_or_default());
                let name = match name.strip_prefix("refs/tags/") {
                    Some(tag) => format!("tag {tag}"),
                    None => name.strip_prefix("refs/remotes/")?.to_string(),
                };
                symref.is_empty().then(|| (name, id.to_string()))
            })
            .collect())
    }

    /// What's different between two [`Repository::remote_refs`], in words;
    /// `None` if nothing is.
    fn what_came(&self, before: &BTreeMap<String, String>, after: &BTreeMap<String, String>) -> anyhow::Result<Option<String>> {
        let mut names: Vec<String> = Vec::new();
        let mut ids = String::new();
        for (name, id) in after {
            match before.get(name) {
                Some(old) if old == id => continue,
                Some(_) => names.push(name.clone()),
                None => names.push(format!("{name} (new)")),
            }
            ids.push_str(&format!("{id}\n"));
        }
        names.extend(before.keys().filter(|name| !after.contains_key(*name)).map(|name| format!("{name} (gone)")));
        if names.is_empty() {
            return Ok(None);
        }
        let count: usize = if ids.is_empty() {
            0
        } else {
            // On standard input: there may be thousands.
            ids.extend(before.values().map(|id| format!("^{id}\n")));
            // The local branches' commits aren't new either (just pushed
            // from here, by another program).
            let args = ["rev-list", "--count", "--stdin", "--not", "--branches"];
            self.git_with_input(&args, ids.as_bytes())?.trim().parse().unwrap_or(0)
        };
        const NAMED: usize = 4;
        let more = names.len().saturating_sub(NAMED);
        names.truncate(NAMED);
        let mut list = names.join(", ");
        if more > 0 {
            list.push_str(&format!(" and {more} more"));
        }
        Ok(Some(match count {
            0 => format!("Fetched: {list}"),
            1 => format!("1 new commit: {list}"),
            count => format!("{count} new commits: {list}"),
        }))
    }

    /// The last commit's message (to edit when amending).
    pub fn last_commit_message(&self) -> Option<String> {
        self.git(&["log", "-1", "--format=%B"])
            .ok()
            .map(|message| message.trim_end().to_string())
    }

    /// Commits the staged changes with `message` (`amend`: replaces the
    /// last commit). Returns git's summary line, e.g. "[main 1a2b3c4] Fix".
    pub fn commit(&self, message: &str, amend: bool) -> anyhow::Result<String> {
        if message.trim().is_empty() {
            bail!("Write a commit message first");
        }
        let mut args = vec!["commit", "--file", "-"];
        if amend {
            args.push("--amend");
        }
        let output = self.git_with_input(&args, message.as_bytes())?;
        Ok(output.lines().next().unwrap_or_default().to_string())
    }

    // ----- Running git ------------------------------------------------------------

    /// Applies `patch` to the index (`reverse`: takes it out again).
    fn apply_to_index(&self, patch: &str, reverse: bool) -> anyhow::Result<()> {
        let mut args = vec!["apply", "--cached", "--whitespace=nowarn"];
        if reverse {
            args.push("--reverse");
        }
        args.push("-");
        self.git_with_input(&args, patch.as_bytes()).map(drop)
    }

    /// Applies `patch` reversed to the working tree (discarding changes).
    fn apply_to_worktree_reversed(&self, patch: &str) -> anyhow::Result<()> {
        let args = ["apply", "--reverse", "--whitespace=nowarn", "-"];
        self.git_with_input(&args, patch.as_bytes()).map(drop)
    }

    /// Runs a command that talks to a remote. Returns the last lines git
    /// printed (it reports progress on its error output).
    ///
    /// SSH runs in batch mode unless the user set up their own SSH command:
    /// with no terminal to answer a passphrase or host key question, ssh
    /// would wait forever; an SSH agent still works.
    fn network(&self, args: &[&str]) -> anyhow::Result<String> {
        let mut command = self.command(args);
        let custom_ssh = std::env::var_os("GIT_SSH_COMMAND").is_some()
            || std::env::var_os("GIT_SSH").is_some()
            || self.git(&["config", "core.sshCommand"]).is_ok();
        if !custom_ssh {
            command.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
        }
        let output = command
            .output()
            .context("couldn't run git (is it installed?)")?;
        if !output.status.success() {
            bail!("{}", error_text(&output));
        }
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        let lines: Vec<&str> = text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .collect();
        Ok(lines[lines.len().saturating_sub(2)..].join("  "))
    }

    /// A git command in the repository, set up for reading its output:
    /// plain paths, no colours, no pager, never prompting.
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new("git");
        command
            .arg("-C")
            .arg(&self.root)
            .args(["-c", "core.quotepath=false", "-c", "color.ui=false"])
            .arg("--no-pager")
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null());
        command
    }

    /// Runs git, returning its output as text, or its error message.
    fn git(&self, args: &[&str]) -> anyhow::Result<String> {
        Ok(String::from_utf8_lossy(&self.git_bytes(args)?).into_owned())
    }

    /// Runs git, returning its raw output, or its error message.
    fn git_bytes(&self, args: &[&str]) -> anyhow::Result<Vec<u8>> {
        let output = self
            .command(args)
            .output()
            .context("couldn't run git (is it installed?)")?;
        if !output.status.success() {
            bail!("{}", error_text(&output));
        }
        Ok(output.stdout)
    }

    /// Runs git, where exit code 1 isn't an error (`diff --no-index`).
    fn git_allowing_exit_1(&self, args: &[&str]) -> anyhow::Result<String> {
        let output = self
            .command(args)
            .output()
            .context("couldn't run git (is it installed?)")?;
        if !matches!(output.status.code(), Some(0 | 1)) {
            bail!("{}", error_text(&output));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// Runs git with `input` on its standard input.
    fn git_with_input(&self, args: &[&str], input: &[u8]) -> anyhow::Result<String> {
        let mut child = self
            .command(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("couldn't run git (is it installed?)")?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(input)?;
        } // Dropping stdin closes it, so git sees the end of the input.
        let output = child.wait_with_output()?;
        if !output.status.success() {
            bail!("{}", error_text(&output));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

/// What a failed git command said (its error output, else its output).
/// What git said when a fetch failed, in a line: which remotes, and why.
fn fetch_error(said: &str) -> String {
    let lines: Vec<&str> = said.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    let remotes: Vec<&str> =
        lines.iter().filter_map(|line| line.to_lowercase().starts_with("error: could not fetch ").then(|| &line[23..])).collect();
    // Not the lines on what came from the others.
    let why = lines.iter().find(|line| !line.starts_with("From ") && !line.contains(" -> ")).map_or("", |line| line.trim_start_matches("fatal: ").trim_start_matches("error: "));
    if remotes.is_empty() {
        format!("Couldn't fetch: {why}")
    } else {
        format!("Couldn't fetch {}: {why}", remotes.join(", "))
    }
}

fn error_text(output: &std::process::Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let text = if stderr.trim().is_empty() {
        String::from_utf8_lossy(&output.stdout)
    } else {
        stderr
    };
    text.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A repository in a temporary folder, with one committed file.
    /// `None` if git isn't installed.
    fn repository(content: &str) -> Option<(tempfile::TempDir, Repository)> {
        let folder = tempfile::tempdir().unwrap();
        let run = |args: &[&str]| {
            Command::new("git")
                .arg("-C")
                .arg(folder.path())
                .args(args)
                .output()
        };
        if !run(&["init", "-q"]).ok()?.status.success() {
            return None;
        }
        run(&["config", "user.name", "Test"]).unwrap();
        run(&["config", "user.email", "test@example.com"]).unwrap();
        run(&["config", "commit.gpgsign", "false"]).unwrap();
        std::fs::write(folder.path().join("file.txt"), content).unwrap();
        run(&["add", "file.txt"]).unwrap();
        run(&["commit", "-qm", "first"]).unwrap();
        let repository = Repository::discover(folder.path())?;
        Some((folder, repository))
    }

    #[test]
    fn stages_only_the_change_at_the_lines() {
        let Some((folder, repo)) = repository(&lines()) else { return };
        // Change line 2 and line 18 (two hunks).
        let changed = lines().replace("line 2\n", "TWO\n").replace("line 18\n", "EIGHTEEN\n");
        std::fs::write(folder.path().join("file.txt"), changed).unwrap();
        assert_eq!(repo.stage_lines_of_file("file.txt", 18, 18).unwrap(), 1);
        let staged = repo.git(&["diff", "--cached"]).unwrap();
        assert!(staged.contains("EIGHTEEN") && !staged.contains("TWO"), "{staged}");
        // Again: nothing left there.
        assert!(repo.stage_lines_of_file("file.txt", 18, 18).is_err());
        // A deletion, by the line after it.
        let removed = lines().replace("line 2\n", "TWO\n").replace("line 18\n", "EIGHTEEN\n").replace("line 10\n", "");
        std::fs::write(folder.path().join("file.txt"), removed).unwrap();
        assert_eq!(repo.stage_lines_of_file("file.txt", 10, 10).unwrap(), 1);
        let staged = repo.git(&["diff", "--cached"]).unwrap();
        assert!(staged.contains("-line 10") && !staged.contains("TWO"), "{staged}");
    }

    #[test]
    fn force_push_replaces_a_rewritten_branch() {
        let Some((folder, repo)) = repository("one\n") else { return };
        let remote = tempfile::tempdir().unwrap();
        let git = |dir: &Path, args: &[&str]| {
            Command::new("git").arg("-C").arg(dir).args(args).output().unwrap()
        };
        git(remote.path(), &["init", "-q", "--bare"]);
        git(folder.path(), &["remote", "add", "origin", remote.path().to_str().unwrap()]);
        repo.push().unwrap();
        // Rewrite the pushed commit: a plain push is rejected...
        git(folder.path(), &["commit", "-q", "--amend", "-m", "rewritten"]);
        let error = format!("{:#}", repo.push().unwrap_err());
        assert!(Repository::is_rejected_push(&error), "{error}");
        // ...a force push isn't.
        repo.force_push().unwrap();
        let remote_log = git(remote.path(), &["log", "--format=%s", "-1"]);
        assert_eq!(String::from_utf8_lossy(&remote_log.stdout).trim(), "rewritten");
        assert!(!Repository::is_rejected_push("! [rejected] main -> main (stale info)"));
    }

    #[test]
    fn web_links_pin_pushed_commits() {
        let Some((folder, repo)) = repository("one\n") else { return };
        let git = |args: &[&str]| {
            Command::new("git").arg("-C").arg(folder.path()).args(args).output().unwrap()
        };
        assert!(repo.web_link("file.txt", 1, 1).is_err(), "no remote yet");
        git(&["remote", "add", "origin", "git@github.com:me/proj.git"]);
        // Not pushed: the branch's name, not pinned.
        let branch = repo.branch();
        let link = repo.web_link("file.txt", 1, 1).unwrap();
        assert!(!link.pinned);
        assert_eq!(link.url, format!("https://github.com/me/proj/blob/{branch}/file.txt#L1"));
        // "Pushed" (a remote branch has the commit): the commit, pinned.
        git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        let commit = repo.git(&["rev-parse", "HEAD"]).unwrap();
        let link = repo.web_link("file.txt", 1, 1).unwrap();
        assert!(link.pinned);
        assert!(link.url.contains(commit.trim()), "{}", link.url);
    }

    /// Twenty numbered lines.
    fn lines() -> String {
        (1..=20).map(|n| format!("line {n}\n")).collect()
    }

    #[test]
    fn stage_one_hunk_then_unstage_it() {
        let Some((folder, repo)) = repository(&lines()) else {
            return;
        };
        // Two changes far apart: two hunks.
        let changed = lines()
            .replace("line 2\n", "line two\n")
            .replace("line 19\n", "line nineteen\n");
        std::fs::write(folder.path().join("file.txt"), changed).unwrap();

        let status = repo.status().unwrap();
        let entry = status.unstaged[0].clone();
        assert_eq!(entry.path, "file.txt");
        let diff = repo.diff(&entry, false).unwrap();
        assert_eq!(diff.hunks.len(), 2);

        repo.stage_hunk(&diff, 0).unwrap();
        let staged = repo.diff(&entry, true).unwrap();
        assert_eq!(staged.hunks.len(), 1);
        assert!(
            staged.hunks[0]
                .lines
                .iter()
                .any(|line| line.text == "line two")
        );
        // The other change is still unstaged.
        assert_eq!(repo.diff(&entry, false).unwrap().hunks.len(), 1);

        repo.unstage_hunk(&staged, 0).unwrap();
        assert!(repo.diff(&entry, true).unwrap().hunks.is_empty());
        assert_eq!(repo.diff(&entry, false).unwrap().hunks.len(), 2);
    }

    #[test]
    fn stage_files_and_commit() {
        let Some((folder, repo)) = repository("a\n") else {
            return;
        };
        std::fs::write(folder.path().join("file.txt"), "b\n").unwrap();
        std::fs::write(folder.path().join("new.txt"), "new\n").unwrap();

        let status = repo.status().unwrap();
        let untracked = status
            .unstaged
            .iter()
            .find(|entry| entry.path == "new.txt")
            .unwrap();
        assert_eq!(untracked.kind, ChangeKind::Untracked);
        // An untracked file's diff shows it whole.
        let diff = repo.diff(untracked, false).unwrap();
        assert!(diff.hunks[0].lines.iter().any(|line| line.text == "new"));

        repo.stage_file("new.txt").unwrap();
        repo.stage_file("file.txt").unwrap();
        assert_eq!(repo.status().unwrap().staged.len(), 2);
        repo.unstage_file("file.txt").unwrap();
        assert_eq!(repo.status().unwrap().staged.len(), 1);

        assert!(repo.commit("  ", false).is_err(), "an empty message");
        let summary = repo.commit("Add new.txt", false).unwrap();
        assert!(summary.contains("Add new.txt"), "{summary}");
        assert_eq!(repo.last_commit_message().as_deref(), Some("Add new.txt"));
        assert!(repo.status().unwrap().staged.is_empty());

        repo.commit("Add new.txt (amended)", true).unwrap();
        assert_eq!(
            repo.last_commit_message().as_deref(),
            Some("Add new.txt (amended)")
        );
        assert!(!repo.branch().is_empty());
    }

    #[test]
    fn stage_one_line_then_discard_the_rest() {
        let Some((folder, repo)) = repository("a\nb\nc\n") else {
            return;
        };
        // One hunk: "-b", "+B", "+B2".
        std::fs::write(folder.path().join("file.txt"), "a\nB\nB2\nc\n").unwrap();
        let entry = repo.status().unwrap().unstaged[0].clone();
        let diff = repo.diff(&entry, false).unwrap();
        let hunk = &diff.hunks[0];
        let position = |text: &str| hunk.lines.iter().position(|l| l.text == text).unwrap();

        // Stage only "+B2": the index gets a, b, B2, c.
        repo.stage_lines(&diff, 0, &[position("B2")]).unwrap();
        let index = repo.git(&["show", ":file.txt"]).unwrap();
        assert_eq!(index, "a\nb\nB2\nc\n");

        // Unstage it again.
        let staged = repo.diff(&entry, true).unwrap();
        let line = staged.hunks[0]
            .lines
            .iter()
            .position(|l| l.text == "B2")
            .unwrap();
        repo.unstage_lines(&staged, 0, &[line]).unwrap();
        assert_eq!(repo.git(&["show", ":file.txt"]).unwrap(), "a\nb\nc\n");

        // Discard only "+B" from the working tree: a, b... stays removed.
        let diff = repo.diff(&entry, false).unwrap();
        let line = diff.hunks[0]
            .lines
            .iter()
            .position(|l| l.text == "B")
            .unwrap();
        repo.discard_lines(&diff, 0, &[line]).unwrap();
        let worktree = std::fs::read_to_string(folder.path().join("file.txt")).unwrap();
        assert_eq!(worktree, "a\nB2\nc\n");

        // Discard the rest: back to the committed file.
        let diff = repo.diff(&entry, false).unwrap();
        repo.discard_hunk(&diff, 0).unwrap();
        assert!(repo.status().unwrap().is_clean());
    }

    #[test]
    fn discard_and_reset_files() {
        let Some((folder, repo)) = repository("a\n") else {
            return;
        };
        let path = |name: &str| folder.path().join(name);
        std::fs::write(path("file.txt"), "changed\n").unwrap();
        std::fs::write(path("new.txt"), "new\n").unwrap();
        let status = repo.status().unwrap();
        for entry in &status.unstaged {
            repo.discard_unstaged(entry).unwrap();
        }
        assert!(repo.status().unwrap().is_clean());
        assert!(!path("new.txt").exists(), "an untracked file is deleted");

        // Staged and unstaged changes, plus a newly added file: reset all.
        std::fs::write(path("file.txt"), "staged\n").unwrap();
        std::fs::write(path("added.txt"), "added\n").unwrap();
        repo.stage_file("file.txt").unwrap();
        repo.stage_file("added.txt").unwrap();
        std::fs::write(path("file.txt"), "staged and more\n").unwrap();
        for entry in &repo.status().unwrap().staged {
            repo.reset_to_head(entry).unwrap();
        }
        assert!(repo.status().unwrap().is_clean());
        assert_eq!(std::fs::read_to_string(path("file.txt")).unwrap(), "a\n");
        assert!(!path("added.txt").exists());
    }

    #[test]
    fn push_and_pull_with_a_local_remote() {
        let Some((folder, repo)) = repository("a\n") else {
            return;
        };
        let remote = tempfile::tempdir().unwrap();
        let bare = remote.path().join("remote.git");
        let git = |dir: &Path, args: &[&str]| {
            let output = Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success(), "{}", error_text(&output));
        };
        git(remote.path(), &["init", "-q", "--bare", "remote.git"]);
        git(
            folder.path(),
            &["remote", "add", "origin", bare.to_str().unwrap()],
        );

        // No upstream yet: the first push sets it.
        assert_eq!(repo.ahead_behind(), None);
        repo.push().unwrap();
        assert_eq!(repo.ahead_behind(), Some((0, 0)));

        std::fs::write(folder.path().join("file.txt"), "b\n").unwrap();
        repo.stage_file("file.txt").unwrap();
        repo.commit("second", false).unwrap();
        assert_eq!(repo.ahead_behind(), Some((1, 0)));
        repo.push().unwrap();
        assert_eq!(repo.ahead_behind(), Some((0, 0)));

        repo.fetch().unwrap();
        assert!(repo.pull().is_ok());

        // Someone else pushes two commits, one on a new branch, and a tag.
        assert_eq!(repo.fetch_all().unwrap(), "Fetched: nothing new");
        git(remote.path(), &["clone", "-q", "remote.git", "other"]);
        let other = remote.path().join("other");
        let commit = |name: &str| {
            git(&other, &["-c", "user.name=T", "-c", "user.email=t@x", "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", name]);
        };
        let branch = repo.branch();
        commit("third");
        git(&other, &["push", "-q", "origin", "HEAD"]);
        git(&other, &["checkout", "-q", "-b", "fix"]);
        commit("fourth");
        git(&other, &["push", "-q", "origin", "fix"]);
        git(&other, &["tag", "v1"]);
        git(&other, &["push", "-q", "origin", "v1"]);
        assert_eq!(repo.fetch_all().unwrap(), format!("2 new commits: origin/fix (new), origin/{branch}, tag v1 (new)"));
        assert_eq!(repo.ahead_behind(), Some((0, 1)));

        // A remote that isn't there doesn't stop the other.
        git(folder.path(), &["remote", "add", "bad", "/no/such/repository"]);
        git(&other, &["push", "-q", "origin", "--delete", "fix"]);
        let error = format!("{:#}", repo.fetch_all().unwrap_err());
        assert!(error.starts_with("Couldn't fetch bad: ") && error.ends_with(" · Fetched: origin/fix (gone)"), "{error}");
        assert!(!error.contains('\n') && !error.contains("From "), "{error}");
    }
}
