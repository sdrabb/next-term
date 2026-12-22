//! Pull requests, as the history shows them: a merged one leaves its
//! number in a commit's message, in the website's own words.
//!
//! - Azure DevOps: `Merged PR 1234: title` (or `Merge pull request 1234
//!   from ...`);
//! - GitHub: `Merge pull request #12 from ...`, or `title (#12)` when
//!   squashed or rebased. Gitea and Forgejo squash the same way.
//!
//! Open pull requests aren't in the history, but the website offers their
//! commits to git under a name with the number in it (`refs/pull/12/head`):
//! [`Repository::fetch_pull_request`] gets them, to read here. Nothing in
//! the repository points to them: no branch is made or changed.

use anyhow::{Context as _, bail};

use crate::Repository;
use crate::log::CommitDetails;
use crate::web_link::{Host, repository_page};

/// A pattern for `git log --grep` (a basic regular expression, matched
/// ignoring case) that finds merged pull requests: every one, or only
/// `number`.
pub fn message_pattern(number: Option<u64>) -> String {
    let (start, whole, end) = match number {
        // Not 12 in 123.
        Some(number) => (number.to_string(), number.to_string(), r"\([^0-9]\|$\)"),
        None => ("[0-9]".to_string(), "[0-9][0-9]*".to_string(), ""),
    };
    format!(r"^Merged PR {start}{end}\|^Merge pull request #\{{0,1\}}{start}{end}\|(#{whole})$")
}

/// The pull request a commit's subject names, in the words of `host`.
fn number_in(subject: &str, host: Host) -> Option<u64> {
    let leading = |text: &str| {
        let digits = text.bytes().take_while(u8::is_ascii_digit).count();
        text[..digits].parse().ok()
    };
    let after = |prefix: &str| subject.strip_prefix(prefix).and_then(leading);
    match host {
        Host::Azure => after("Merged PR ").or_else(|| after("Merge pull request ")),
        Host::GitHub | Host::Gitea => after("Merge pull request #").or_else(|| {
            let (_, number) = subject.trim_end().strip_suffix(')')?.rsplit_once("(#")?;
            number.parse().ok()
        }),
        Host::GitLab | Host::Bitbucket => None,
    }
}

/// The number and web page of the pull request `subject` names, for a
/// repository with this remote.
fn page(remote: &str, subject: &str) -> Option<(u64, String)> {
    let (host, base) = repository_page(remote).ok()?;
    let number = number_in(subject, host)?;
    Some((number, address(host, &base, number)?))
}

/// The web page of pull request `number` of the repository at `base`.
fn address(host: Host, base: &str, number: u64) -> Option<String> {
    Some(match host {
        Host::Azure => format!("{base}/pullrequest/{number}"),
        // A site that isn't known to be GitHub is linked as one, but its
        // "(#12)" may be about another site's pull requests.
        Host::GitHub if base.contains("github") => format!("{base}/pull/{number}"),
        Host::Gitea => format!("{base}/pulls/{number}"),
        Host::GitLab => format!("{base}/-/merge_requests/{number}"),
        _ => return None,
    })
}

/// A pull request, fetched to be read here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequest {
    pub number: u64,
    /// Where it leaves the branch it goes to, and its last commit.
    pub base: String,
    pub head: String,
    /// The branch it goes to ("origin/main"), if that's known.
    pub target: Option<String>,
    pub url: Option<String>,
    /// Everything it changes, as if it were one commit.
    pub changes: CommitDetails,
}

/// What names a pull request in `text`: its number (`12`, `#12`, `!12`) or
/// its web page, then the branch it goes to, if it's given.
pub fn parse_pull_request(text: &str) -> Option<(u64, Option<String>)> {
    let mut words = text.split_whitespace().filter(|word| !word.eq_ignore_ascii_case("pr"));
    let first = words.next()?;
    let number = match ["/pull/", "/pulls/", "/pullrequest/", "/merge_requests/", "/pull-requests/"]
        .iter()
        .find_map(|part| first.split_once(part))
    {
        // Its page may go on: ".../pull/12/files?w=1".
        Some((_, rest)) => &rest[..rest.bytes().take_while(u8::is_ascii_digit).count()],
        None => first.trim_start_matches(['#', '!']),
    };
    let number = number.parse().ok().filter(|number| *number > 0)?;
    let target = words.next().map(str::to_string);
    words.next().is_none().then_some((number, target))
}

/// What a remote has for a pull request.
#[derive(Debug, Default, PartialEq, Eq)]
struct Offered {
    /// Its last commit: the name to fetch, and the commit.
    head: Option<(String, String)>,
    /// It merged into its target, as the website tries it.
    merge: Option<(String, String)>,
    /// The remote's main branch.
    default: Option<String>,
}

/// Reads `git ls-remote --symref`. Each website has its own names: GitHub
/// and Gitea `refs/pull/12/head` (GitHub `/merge` too, while it merges
/// cleanly), Azure DevOps `refs/pull/12/merge` only, GitLab
/// `refs/merge-requests/12/head`, Bitbucket's server
/// `refs/pull-requests/12/from`.
fn parse_offered(listing: &str) -> Offered {
    let mut offered = Offered::default();
    for line in listing.lines() {
        let Some((id, name)) = line.split_once('\t') else { continue };
        if let Some(branch) = id.strip_prefix("ref: refs/heads/") {
            offered.default = Some(branch.to_string());
        } else if name.ends_with("/head") || name.ends_with("/from") {
            offered.head = Some((name.to_string(), id.to_string()));
        } else if name.ends_with("/merge") {
            offered.merge = Some((name.to_string(), id.to_string()));
        }
    }
    offered
}

impl Repository {
    /// The number and web page of the pull request that a commit with this
    /// subject merged, if it names one.
    pub fn pull_request(&self, subject: &str) -> Option<(u64, String)> {
        page(&self.remote_url().ok()?, subject)
    }

    /// Fetches pull request `number`, to read its commits here. `target` is
    /// the branch it goes to: without it, what the website says, or else
    /// the remote's main branch.
    ///
    /// No branch is made or changed, except that the target's remote branch
    /// is brought up to date (as any fetch does).
    pub fn fetch_pull_request(&self, number: u64, target: Option<&str>) -> anyhow::Result<PullRequest> {
        let names = self.git(&["remote"])?;
        // A fork's own remote has no such number: the next one may.
        let mut remotes: Vec<&str> = names.lines().collect();
        remotes.sort_by_key(|name| *name != "origin");
        let mut trouble = None;
        for remote in remotes {
            let patterns = ["pull", "merge-requests", "pull-requests"].map(|kind| format!("refs/{kind}/{number}/*"));
            let mut args = vec!["ls-remote", "--symref", remote, "HEAD"];
            args.extend(patterns.iter().map(String::as_str));
            match self.git(&args) {
                Ok(listing) => {
                    let offered = parse_offered(&listing);
                    if offered.head.is_some() || offered.merge.is_some() {
                        return self.read_pull_request(number, remote, offered, target);
                    }
                }
                Err(error) => trouble = trouble.or(Some(error)),
            }
        }
        // Gone from the website, or it can't be reached: merged here?
        if let Some(found) = self.merged_pull_request(number)? {
            return Ok(found);
        }
        match trouble {
            Some(error) => Err(error.context(format!("couldn't look for PR {number}"))),
            None if names.trim().is_empty() => bail!("This repository has no remote to get PR {number} from"),
            None => bail!("There's no PR {number}, or its website doesn't offer it to git"),
        }
    }

    fn read_pull_request(&self, number: u64, remote: &str, offered: Offered, target: Option<&str>) -> anyhow::Result<PullRequest> {
        let refs: Vec<&str> = [&offered.head, &offered.merge].into_iter().flatten().map(|(name, _)| name.as_str()).collect();
        self.fetch_only(remote, &refs).with_context(|| format!("couldn't fetch PR {number}"))?;
        // The merge the website tried: onto the target, of the last commit.
        let merge = offered.merge.and_then(|(_, id)| {
            let parents = self.git(&["rev-parse", &format!("{id}^1"), &format!("{id}^2")]).ok()?;
            let (onto, head) = parents.trim().split_once('\n')?;
            Some((onto.to_string(), head.to_string()))
        });
        let head = match (&offered.head, &merge) {
            (Some((_, id)), _) => id.clone(),
            (None, Some((_, head))) => head.clone(),
            (None, None) => bail!("PR {number} has no commits to read"),
        };
        // An old try, from before the last push, may be onto another branch.
        let merge = merge.filter(|(_, merged)| *merged == head);
        let (base, target) = match (target, merge) {
            (None, Some((onto, _))) => (self.merge_base(&onto, &head)?, self.branch_with(&onto, remote, offered.default.as_deref())),
            (target, _) => {
                let branch = match target {
                    Some(target) => target.strip_prefix(&format!("{remote}/")).unwrap_or(target).to_string(),
                    None => offered.default.context("couldn't tell which branch it goes to: write it after the number")?,
                };
                self.fetch_only(remote, &[&format!("+refs/heads/{branch}:refs/remotes/{remote}/{branch}")])
                    .with_context(|| format!("couldn't fetch {branch}, the branch PR {number} goes to"))?;
                (self.where_it_began(&format!("refs/remotes/{remote}/{branch}"), &head)?, Some(format!("{remote}/{branch}")))
            }
        };
        self.pull_request_between(number, base, head, target, Some(remote))
    }

    /// Fetches only `refs`: no tags, and nothing said in `FETCH_HEAD`, which
    /// may be in use.
    fn fetch_only(&self, remote: &str, refs: &[&str]) -> anyhow::Result<()> {
        let mut args = vec!["fetch", "--quiet", "--no-tags", "--no-write-fetch-head", "--recurse-submodules=no", remote];
        args.extend(refs);
        self.git(&args).map(drop)
    }

    fn merge_base(&self, one: &str, other: &str) -> anyhow::Result<String> {
        let base = self.git(&["merge-base", one, other]).ok().filter(|base| !base.trim().is_empty());
        Ok(base.context("it has nothing in common with the branch it goes to")?.trim().to_string())
    }

    /// The commit a branch ending at `head` left `target` at. If it's merged
    /// already, that's from before the merge.
    fn where_it_began(&self, target: &str, head: &str) -> anyhow::Result<String> {
        let base = self.merge_base(target, head)?;
        if base != head {
            return Ok(base);
        }
        let range = format!("{head}..{target}");
        let merges = self.git(&["rev-list", "--merges", "--ancestry-path", "--reverse", "--parents", &range])?;
        let onto = merges.lines().find_map(|line| {
            let mut ids = line.split(' ').skip(1);
            let first = ids.next()?;
            ids.any(|id| id == head).then_some(first)
        });
        match onto {
            Some(onto) => self.merge_base(onto, head),
            None => bail!("it's in {} already, with nothing to tell where it began", target.trim_start_matches("refs/remotes/")),
        }
    }

    /// The remote branch that has commit `id`: the main one, if it does.
    fn branch_with(&self, id: &str, remote: &str, default: Option<&str>) -> Option<String> {
        let prefix = format!("refs/remotes/{remote}/");
        let list = self.git(&["for-each-ref", "--contains", id, "--format=%(refname) %(symref)", &prefix]).ok()?;
        let names: Vec<&str> = list.lines().filter_map(|line| line.strip_suffix(' ')?.strip_prefix(&prefix)).collect();
        let name = names.iter().find(|name| Some(**name) == default).or(names.first())?;
        Some(format!("{remote}/{name}"))
    }

    /// Pull request `number` as the history here has it, if it's merged.
    fn merged_pull_request(&self, number: u64) -> anyhow::Result<Option<PullRequest>> {
        let grep = format!("--grep={}", message_pattern(Some(number)));
        let found = self.git(&["log", "--all", "--regexp-ignore-case", "--max-count=1", "--format=%H %P", &grep])?;
        let ids: Vec<&str> = found.split_whitespace().collect();
        let (base, head) = match ids[..] {
            [_, onto, head] => (self.merge_base(onto, head)?, head),
            // Squashed: one commit.
            [commit, parent] => (parent.to_string(), commit),
            _ => return Ok(None),
        };
        self.pull_request_between(number, base, head.to_string(), None, None).map(Some)
    }

    fn pull_request_between(
        &self,
        number: u64,
        base: String,
        head: String,
        target: Option<String>,
        remote: Option<&str>,
    ) -> anyhow::Result<PullRequest> {
        let url = match remote {
            Some(remote) => self.git(&["remote", "get-url", remote]).ok(),
            None => self.remote_url().ok(),
        };
        let url = url.and_then(|url| {
            let (host, page) = repository_page(url.trim()).ok()?;
            address(host, &page, number)
        });
        let changes = self.changes_between(&base, &head)?;
        Ok(PullRequest { number, base, head, target, url, changes })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_pages_name_a_pull_request() {
        let main = |number| Some((number, None));
        assert_eq!(parse_pull_request("12"), main(12));
        assert_eq!(parse_pull_request(" PR #12 "), main(12));
        assert_eq!(parse_pull_request("!7"), main(7));
        assert_eq!(parse_pull_request("https://github.com/a/b/pull/12/files?w=1"), main(12));
        assert_eq!(parse_pull_request("https://dev.azure.com/o/p/_git/r/pullrequest/1234?_a=files"), main(1234));
        assert_eq!(parse_pull_request("https://gitlab.com/g/r/-/merge_requests/3"), main(3));
        assert_eq!(parse_pull_request("12 develop"), Some((12, Some("develop".into()))));
        for text in ["", "pr", "0", "twelve", "12 a b", "https://github.com/a/b/pull/"] {
            assert_eq!(parse_pull_request(text), None, "{text}");
        }
    }

    /// A website: a bare repository with a main branch, and `work` beside
    /// it, where the pull requests are written.
    fn website() -> Option<(tempfile::TempDir, Repository)> {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path();
        run(path, &["init", "-q", "--bare", "-b", "main", "site.git"])?;
        run(path, &["clone", "-q", "site.git", "work"])?;
        let work = path.join("work");
        run(&work, &["checkout", "-q", "-B", "main"])?;
        commit(&work, "one.txt", "First");
        run(&work, &["push", "-q", "origin", "main"])?;
        run(path, &["clone", "-q", "site.git", "mine"])?;
        // As a new clone, but without asking who you are.
        let mine = Repository::discover(&path.join("mine"))?;
        Some((folder, mine))
    }

    fn run(folder: &std::path::Path, args: &[&str]) -> Option<String> {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(folder)
            .args(["-c", "user.name=T", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .ok()?;
        assert!(output.status.success(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
        Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
    }

    fn commit(folder: &std::path::Path, file: &str, message: &str) -> String {
        std::fs::write(folder.join(file), format!("{message}\n")).unwrap();
        run(folder, &["add", "."]);
        run(folder, &["commit", "-q", "-m", message]);
        run(folder, &["rev-parse", "HEAD"]).unwrap()
    }

    fn files(found: &PullRequest) -> Vec<&str> {
        found.changes.files.iter().map(|file| file.path.as_str()).collect()
    }

    #[test]
    fn an_open_pull_request_is_read_without_a_branch() {
        let Some((folder, mine)) = website() else { return };
        let work = folder.path().join("work");
        let began = run(&work, &["rev-parse", "HEAD"]).unwrap();
        run(&work, &["checkout", "-q", "-b", "fix"]);
        commit(&work, "fix.txt", "Fix a");
        let head = commit(&work, "more.txt", "Fix b");
        run(&work, &["push", "-q", "origin", "HEAD:refs/pull/12/head"]);
        // The main branch went on meanwhile: that's not part of it.
        run(&work, &["checkout", "-q", "main"]);
        commit(&work, "two.txt", "Second");
        run(&work, &["push", "-q", "origin", "main"]);

        let refs = || mine.git(&["for-each-ref", "--format=%(refname)"]).unwrap();
        let before = refs();
        let found = mine.fetch_pull_request(12, None).unwrap();
        assert_eq!((&found.base, &found.head), (&began, &head));
        assert_eq!(found.target.as_deref(), Some("origin/main"));
        assert_eq!(files(&found), ["fix.txt", "more.txt"]);
        assert_eq!(refs(), before, "no branch is made");
        let range = Some((found.base.clone(), found.head.clone()));
        let log = mine.log(&crate::LogOptions { range, all: true, ..Default::default() }).unwrap();
        assert_eq!(log.iter().map(|commit| commit.subject.as_str()).collect::<Vec<_>>(), ["Fix b", "Fix a"]);

        let error = mine.fetch_pull_request(1, None).unwrap_err().to_string();
        assert!(error.contains("no PR 1"), "{error}");
        assert!(mine.fetch_pull_request(12, Some("nowhere")).is_err());
    }

    #[test]
    fn the_websites_own_merge_tells_the_target() {
        let Some((folder, mine)) = website() else { return };
        let work = folder.path().join("work");
        // Onto `next`, which has a commit of its own.
        run(&work, &["checkout", "-q", "-b", "next"]);
        let next = commit(&work, "next.txt", "Next");
        run(&work, &["push", "-q", "origin", "next"]);
        run(&work, &["checkout", "-q", "-b", "fix"]);
        let head = commit(&work, "fix.txt", "Fix");
        run(&work, &["checkout", "-q", "--detach", "next"]);
        run(&work, &["merge", "-q", "--no-ff", "-m", "Try", "fix"]);
        // As Azure DevOps: only the merge.
        run(&work, &["push", "-q", "origin", "HEAD:refs/pull/5/merge"]);
        let found = mine.fetch_pull_request(5, None).unwrap();
        assert_eq!((&found.base, &found.head), (&next, &head));
        assert_eq!(files(&found), ["fix.txt"]);
        // Asked for another target: all that isn't in that one.
        let found = mine.fetch_pull_request(5, Some("origin/main")).unwrap();
        assert_eq!(files(&found), ["fix.txt", "next.txt"]);
    }

    #[test]
    fn merged_pull_requests_are_read_too() {
        let Some((folder, mine)) = website() else { return };
        let work = folder.path().join("work");
        run(&work, &["checkout", "-q", "-b", "fix"]);
        let head = commit(&work, "fix.txt", "Fix");
        run(&work, &["push", "-q", "origin", "HEAD:refs/pull/3/head"]);
        run(&work, &["checkout", "-q", "main"]);
        run(&work, &["merge", "-q", "--no-ff", "-m", "Merge pull request #3 from a/fix", "fix"]);
        commit(&work, "squashed.txt", "Squashed (#4)");
        run(&work, &["push", "-q", "origin", "main"]);
        let found = mine.fetch_pull_request(3, None).unwrap();
        assert_eq!(found.head, head);
        assert_eq!(files(&found), ["fix.txt"]);
        // Only in the history.
        mine.fetch_all().unwrap();
        assert_eq!(files(&mine.fetch_pull_request(4, None).unwrap()), ["squashed.txt"]);
    }

    #[test]
    fn pages_of_merged_pull_requests() {
        let url = |remote: &str, subject: &str| page(remote, subject).map(|(_, url)| url);
        let azure = "https://org@dev.azure.com/org/Proj/_git/repo";
        let want = Some("https://dev.azure.com/org/Proj/_git/repo/pullrequest/1234".to_string());
        assert_eq!(url(azure, "Merged PR 1234: Fix it"), want);
        assert_eq!(url("git@ssh.dev.azure.com:v3/org/Proj/repo", "Merge pull request 1234 from a into b"), want);
        assert_eq!(
            url("https://org.visualstudio.com/DefaultCollection/Proj/_git/repo", "Merged PR 7: x").as_deref(),
            Some("https://org.visualstudio.com/DefaultCollection/Proj/_git/repo/pullrequest/7")
        );
        let github = "git@github.com:a/b.git";
        let want = Some("https://github.com/a/b/pull/12".to_string());
        assert_eq!(url(github, "Merge pull request #12 from c/d"), want);
        assert_eq!(url(github, "Fix the (old) thing (#12)"), want);
        assert_eq!(url("https://codeberg.org/a/b", "Fix (#3)").as_deref(), Some("https://codeberg.org/a/b/pulls/3"));
        // Nothing named, another site's words, or a site that isn't known.
        assert_eq!(url(github, "Fix it"), None);
        assert_eq!(url(github, "Merged PR 1234: Fix it"), None);
        assert_eq!(url(azure, "Fix it (#12)"), None);
        assert_eq!(url("https://git.example.org/poky", "Fix it (#12)"), None);
    }
}
