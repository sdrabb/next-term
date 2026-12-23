//! Which commit each line of a file comes from (`git blame`).
//!
//! It's always the committed file that's read (`HEAD`), not the one being
//! edited: the editor knows which lines were changed since, and this way
//! git doesn't have to run again on every key.

use std::collections::HashMap;

use crate::Repository;

/// A commit some lines come from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BlameCommit {
    pub id: String,
    pub author: String,
    /// When it was written, in seconds since 1970.
    pub time: i64,
    /// The first line of its message.
    pub summary: String,
    /// The file's path in that commit (it may have been renamed since).
    pub path: String,
}

/// Where a line comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlameLine {
    /// Index into [`Blame::commits`].
    pub commit: usize,
    /// Its number in the file as that commit left it (from 1).
    pub line: usize,
}

/// The origin of the lines of a file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Blame {
    pub commits: Vec<BlameCommit>,
    /// One for each line asked for, in order.
    pub lines: Vec<BlameLine>,
}

impl Repository {
    /// The origin of the lines of `path` (relative to the repository) in the
    /// last commit: of all of them, or only of line `line` (from 1).
    pub fn blame(&self, path: &str, line: Option<usize>) -> anyhow::Result<Blame> {
        let range = line.map(|line| format!("-L{line},{line}"));
        let mut args = vec!["blame", "--porcelain"];
        args.extend(range.as_deref());
        args.extend(["HEAD", "--", path]);
        Ok(parse(&self.git(&args)?))
    }

    /// The id of the commit checked out, if there's one.
    pub fn head_id(&self) -> Option<String> {
        self.git(&["rev-parse", "--verify", "-q", "HEAD"]).ok().map(|id| id.trim().to_string())
    }
}

/// Parses `git blame --porcelain`: for each line "id line-there line-here
/// [count]", then what's known of the commit (only the first time it comes
/// up), then a tab and the line's text.
fn parse(text: &str) -> Blame {
    let mut blame = Blame::default();
    let mut indices: HashMap<&str, usize> = HashMap::new();
    let mut current = None;
    for row in text.split('\n') {
        if row.starts_with('\t') {
            blame.lines.extend(current.take());
            continue;
        }
        let (word, rest) = row.split_once(' ').unwrap_or((row, ""));
        let Some(BlameLine { commit, .. }) = current else {
            let Some(line) = rest.split(' ').next().and_then(|line| line.parse().ok()) else { continue };
            let commit = *indices.entry(word).or_insert_with(|| {
                blame.commits.push(BlameCommit { id: word.to_string(), ..BlameCommit::default() });
                blame.commits.len() - 1
            });
            current = Some(BlameLine { commit, line });
            continue;
        };
        let commit = &mut blame.commits[commit];
        match word {
            "author" => commit.author = rest.to_string(),
            "author-time" => commit.time = rest.parse().unwrap_or(0),
            "summary" => commit.summary = rest.to_string(),
            "filename" => commit.path = rest.to_string(),
            _ => {}
        }
    }
    blame
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_which_commit_wrote_each_line() {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let output = std::process::Command::new("git")
                .arg("-C")
                .arg(dir.path())
                .args(["-c", "user.name=Ann Lee", "-c", "user.email=t@x", "-c", "commit.gpgsign=false"])
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
        };
        git(&["init", "-q"]);
        // Lines that look like git's own headers are only text.
        std::fs::write(dir.path().join("old.txt"), "one\nauthor Nobody\n\nfour\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "first"]);
        git(&["mv", "old.txt", "new.txt"]);
        git(&["commit", "-q", "-m", "renamed"]);
        std::fs::write(dir.path().join("new.txt"), "zero\none\nauthor Nobody\n\n4\n").unwrap();
        git(&["commit", "-q", "-am", "second"]);
        // Not committed: not seen.
        std::fs::write(dir.path().join("new.txt"), "x\n").unwrap();

        let (repo, path) = Repository::of_file(&dir.path().canonicalize().unwrap().join("new.txt")).unwrap();
        let blame = repo.blame(&path, None).unwrap();
        let origins: Vec<(&str, usize)> =
            blame.lines.iter().map(|line| (blame.commits[line.commit].summary.as_str(), line.line)).collect();
        assert_eq!(origins, [("second", 1), ("first", 1), ("first", 2), ("first", 3), ("second", 5)]);
        let first = blame.commits.iter().find(|commit| commit.summary == "first").unwrap();
        assert_eq!((first.author.as_str(), first.path.as_str()), ("Ann Lee", "old.txt"));
        assert!(first.time > 0);
        let second = blame.commits.iter().find(|commit| commit.summary == "second").unwrap();
        assert_eq!(second.path, "new.txt");
        assert_eq!(repo.head_id().as_ref(), Some(&second.id));

        let one = repo.blame(&path, Some(3)).unwrap();
        assert_eq!(one.lines, [BlameLine { commit: 0, line: 2 }]);
        assert_eq!(one.commits, [first.clone()]);
        assert!(repo.blame("nothing.txt", None).is_err());
    }
}
