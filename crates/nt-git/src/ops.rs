//! Acting on commits, for the History view's right-click menu: check out,
//! branch, tag, cherry-pick, revert, reset, merge, rebase.
//!
//! Each runs git's own command, never interactively: an editor git would
//! open (for a revert's or merge's message) is skipped with `--no-edit`,
//! and `GIT_EDITOR` is set to do nothing in case one is opened anyway.
//! When git stops (a conflict), its message is returned as the error, and
//! the repository is left as git left it, to finish in a terminal or the
//! Changes view.

use anyhow::bail;

use crate::Repository;

/// How `git reset` moves the branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResetMode {
    /// Keep the changes staged.
    Soft,
    /// Keep the changes, unstaged.
    Mixed,
    /// Throw the changes away.
    Hard,
}

impl ResetMode {
    fn flag(self) -> &'static str {
        match self {
            ResetMode::Soft => "--soft",
            ResetMode::Mixed => "--mixed",
            ResetMode::Hard => "--hard",
        }
    }
}

impl Repository {
    /// Checks out `target`: a branch name, or a commit (detached `HEAD`).
    pub fn checkout(&self, target: &str) -> anyhow::Result<String> {
        self.act(&["checkout", target])
    }

    /// Creates branch `name` at `commit`, and checks it out if `switch`.
    pub fn create_branch(&self, name: &str, commit: &str, switch: bool) -> anyhow::Result<String> {
        check_name(name)?;
        if switch {
            self.act(&["checkout", "-b", name, commit])
        } else {
            self.act(&["branch", name, commit])
        }
    }

    /// Creates a lightweight tag `name` at `commit`.
    pub fn create_tag(&self, name: &str, commit: &str) -> anyhow::Result<String> {
        check_name(name)?;
        self.act(&["tag", name, commit])
    }

    /// Deletes local branch `name` (`force`: even if it isn't merged).
    pub fn delete_branch(&self, name: &str, force: bool) -> anyhow::Result<String> {
        self.act(&["branch", if force { "-D" } else { "-d" }, name])
    }

    /// Deletes tag `name`.
    pub fn delete_tag(&self, name: &str) -> anyhow::Result<String> {
        self.act(&["tag", "-d", name])
    }

    /// Applies `commit`'s changes on top of `HEAD` as a new commit.
    pub fn cherry_pick(&self, commit: &str) -> anyhow::Result<String> {
        self.act(&["cherry-pick", commit])
    }

    /// Adds a commit undoing `commit` (a merge is undone against its first
    /// parent).
    pub fn revert(&self, commit: &str, is_merge: bool) -> anyhow::Result<String> {
        if is_merge {
            self.act(&["revert", "--no-edit", "-m", "1", commit])
        } else {
            self.act(&["revert", "--no-edit", commit])
        }
    }

    /// Moves the current branch to `commit`.
    pub fn reset(&self, commit: &str, mode: ResetMode) -> anyhow::Result<String> {
        self.act(&["reset", mode.flag(), commit])
    }

    /// Merges `target` (a branch or commit) into the current branch.
    pub fn merge(&self, target: &str) -> anyhow::Result<String> {
        self.act(&["merge", "--no-edit", target])
    }

    /// Replays the current branch's own commits on top of `onto`.
    pub fn rebase(&self, onto: &str) -> anyhow::Result<String> {
        self.act(&["rebase", onto])
    }

    /// Runs a command that changes the repository. Returns the last lines
    /// git printed (it reports on both outputs), or its error.
    fn act(&self, args: &[&str]) -> anyhow::Result<String> {
        let output = self
            .command(args)
            .env("GIT_EDITOR", "true")
            .output()
            .map_err(|error| anyhow::anyhow!("couldn't run git (is it installed?): {error}"))?;
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.push('\n');
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        let lines: Vec<&str> = text.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
        let summary = lines[lines.len().saturating_sub(2)..].join("  ");
        if !output.status.success() {
            bail!("{}", if summary.is_empty() { "git failed".to_string() } else { summary });
        }
        Ok(summary)
    }
}

/// Refuses names git would reject (or that would read as an option).
fn check_name(name: &str) -> anyhow::Result<()> {
    if name.trim().is_empty() {
        bail!("Type a name first");
    }
    if name.starts_with('-') || name.contains(char::is_whitespace) {
        bail!("A name can't start with '-' or contain spaces");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LogOptions;

    #[test]
    fn branches_tags_reset_and_revert() {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let output = std::process::Command::new("git")
                .arg("-C")
                .arg(dir.path())
                .args(["-c", "user.name=T", "-c", "user.email=t@x", "-c", "commit.gpgsign=false"])
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "user.name", "T"]);
        git(&["config", "user.email", "t@x"]);
        git(&["config", "commit.gpgsign", "false"]);
        std::fs::write(dir.path().join("a.txt"), "one\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "first"]);
        std::fs::write(dir.path().join("a.txt"), "two\n").unwrap();
        git(&["commit", "-q", "-am", "second"]);

        let repo = Repository::discover(dir.path()).unwrap();
        let log = repo.log(&LogOptions::default()).unwrap();
        let (second, first) = (log[0].id.clone(), log[1].id.clone());

        repo.create_branch("side", &first, false).unwrap();
        repo.create_tag("v1", &first).unwrap();
        assert!(repo.create_branch("bad name", &first, false).is_err());
        let all = repo.log(&LogOptions { all: true, ..LogOptions::default() }).unwrap();
        let names: Vec<_> = all[1].refs.iter().map(|r| r.name.as_str()).collect();
        assert!(names.contains(&"side") && names.contains(&"v1"), "{names:?}");

        repo.revert(&second, false).unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join("a.txt")).unwrap(), "one\n");
        repo.reset(&second, ResetMode::Hard).unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join("a.txt")).unwrap(), "two\n");

        repo.checkout("side").unwrap();
        assert_eq!(repo.branch(), "side");
        repo.checkout("main").unwrap();
        repo.delete_branch("side", false).unwrap();
        repo.delete_tag("v1").unwrap();
        // A failing command reports git's message.
        assert!(repo.checkout("no-such-branch").is_err());
    }
}
