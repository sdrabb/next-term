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
//!
//! Staging a hunk sends a patch holding just that hunk to
//! `git apply --cached` (unstaging: the same, reversed).
//!
//! No UI code lives in this crate.

pub mod diff;
pub mod status;

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context as _, bail};

pub use diff::{DiffLine, FileDiff, Hunk, LineKind};
pub use status::{ChangeKind, FileEntry, Status};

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

    /// Stages one hunk of `diff` (an unstaged diff).
    pub fn stage_hunk(&self, diff: &FileDiff, hunk: usize) -> anyhow::Result<()> {
        self.apply_to_index(&diff.patch_for(hunk)?, false)
    }

    /// Unstages one hunk of `diff` (a staged diff).
    pub fn unstage_hunk(&self, diff: &FileDiff, hunk: usize) -> anyhow::Result<()> {
        self.apply_to_index(&diff.patch_for(hunk)?, true)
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
}
