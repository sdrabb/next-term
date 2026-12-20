//! Links to a file's lines on the repository's website (a "permalink"),
//! as VS Code's "Open on GitHub" / "Copy permalink": GitHub, GitLab,
//! Bitbucket, Azure DevOps, and Gitea / Forgejo-style hosts.
//!
//! The link points at the commit you're on when it's pushed (so it keeps
//! showing the same lines later); otherwise at the branch, which may show
//! different lines than yours until you push.

use anyhow::{Context as _, bail};

use crate::Repository;

/// A link to some lines of a file on the website.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebLink {
    pub url: String,
    /// False when HEAD isn't pushed: the link uses the branch's name and
    /// the website may show other lines.
    pub pinned: bool,
}

/// Which website a remote is on, by the kind of links it takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Host {
    GitHub,
    GitLab,
    Bitbucket,
    Azure,
    /// Gitea, Forgejo, Codeberg: `/src/commit/...`.
    Gitea,
}

impl Repository {
    /// The link to lines `first..=last` (1-based) of `path` (relative to
    /// the repository, `/`-separated) on the website of the `origin`
    /// remote (or the first remote).
    pub fn web_link(&self, path: &str, first: usize, last: usize) -> anyhow::Result<WebLink> {
        let remote_url = self.remote_url()?;
        let commit = self.git(&["rev-parse", "HEAD"])?.trim().to_string();
        // Pushed if some remote branch has it.
        let pushed = self
            .git(&["branch", "-r", "--contains", &commit])
            .is_ok_and(|branches| !branches.trim().is_empty());
        let version = if pushed {
            commit
        } else {
            let branch = self.branch();
            if branch.is_empty() || branch == "HEAD" {
                bail!("this commit isn't pushed and there's no branch to link to: push first");
            }
            branch
        };
        let url = web_url(&remote_url, &version, path, first, last)?;
        Ok(WebLink { url, pinned: pushed })
    }

    /// The URL of the `origin` remote (or the first remote).
    pub(crate) fn remote_url(&self) -> anyhow::Result<String> {
        let remotes = self.git(&["remote"])?;
        let remote = remotes
            .lines()
            .find(|name| *name == "origin")
            .or_else(|| remotes.lines().next())
            .context("this repository has no remote: nothing to link to")?;
        Ok(self.git(&["remote", "get-url", remote])?.trim().to_string())
    }
}

/// The kind of website `remote` (as `git remote get-url` gives it) is on,
/// and the repository's page there.
pub(crate) fn repository_page(remote: &str) -> anyhow::Result<(Host, String)> {
    let (host, repo_path) = split_remote(remote)
        .with_context(|| format!("can't tell the website of the remote {remote}"))?;
    // Azure DevOps: dev.azure.com/{org}/{project}/_git/{repo}, from
    // https://org@dev.azure.com/org/project/_git/repo,
    // git@ssh.dev.azure.com:v3/org/project/repo or
    // https://org.visualstudio.com/project/_git/repo.
    if host.ends_with(".visualstudio.com") {
        return Ok((Host::Azure, format!("https://{host}/{repo_path}")));
    }
    if host == "ssh.dev.azure.com" || host == "dev.azure.com" {
        let parts: Vec<&str> = repo_path
            .trim_start_matches("v3/")
            .split('/')
            .filter(|part| *part != "_git")
            .collect();
        let [org, project, repo] = parts[..] else {
            bail!("unexpected Azure DevOps remote {remote}");
        };
        return Ok((Host::Azure, format!("https://dev.azure.com/{org}/{project}/_git/{repo}")));
    }
    Ok((kind_of(&host), format!("https://{host}/{}", repo_path.trim_end_matches(".git"))))
}

/// The website link for `remote` (as `git remote get-url` gives it) at
/// `version` (a commit or branch), file `path`, lines `first..=last`.
pub(crate) fn web_url(remote: &str, version: &str, path: &str, first: usize, last: usize) -> anyhow::Result<String> {
    let (host, base) = repository_page(remote)?;
    let path = path.trim_start_matches('/');
    let (first, last) = (first.min(last).max(1), last.max(first).max(1));
    let lines = |single: String, range: String| if first == last { single } else { range };

    if host == Host::Azure {
        let version_kind = if looks_like_commit(version) { "GC" } else { "GB" };
        return Ok(format!(
            "{base}?path=/{}&version={version_kind}{}&line={first}&lineEnd={}&lineStartColumn=1&lineEndColumn=1&lineStyle=plain&_a=contents",
            encode(path),
            encode(version),
            last + 1
        ));
    }

    let path = encode(path);
    let version = encode(version);
    Ok(match host {
        Host::GitHub => format!(
            "{base}/blob/{version}/{path}#{}",
            lines(format!("L{first}"), format!("L{first}-L{last}"))
        ),
        Host::GitLab => format!(
            "{base}/-/blob/{version}/{path}#{}",
            lines(format!("L{first}"), format!("L{first}-{last}"))
        ),
        Host::Bitbucket => format!(
            "{base}/src/{version}/{path}#lines-{}",
            lines(first.to_string(), format!("{first}:{last}"))
        ),
        Host::Gitea => format!(
            "{base}/src/{}/{version}/{path}#{}",
            if looks_like_commit(&version) { "commit" } else { "branch" },
            lines(format!("L{first}"), format!("L{first}-L{last}"))
        ),
        Host::Azure => unreachable!("handled above"),
    })
}

/// The kind of website a host name is.
fn kind_of(host: &str) -> Host {
    if host.contains("github") {
        Host::GitHub
    } else if host.contains("gitlab") {
        Host::GitLab
    } else if host.contains("bitbucket") {
        Host::Bitbucket
    } else if host.contains("azure") || host.contains("visualstudio") {
        Host::Azure
    } else if host.contains("gitea") || host.contains("forgejo") || host.contains("codeberg") {
        Host::Gitea
    } else {
        // Most self-hosted sites take GitHub-style links.
        Host::GitHub
    }
}

/// The host and the repository's path from a remote URL: `https://`,
/// `ssh://`, `git://` URLs, or scp-style `git@host:owner/repo.git`. An
/// SSH alias such as `github.com-work` (from ~/.ssh/config) is read as
/// the host it names.
fn split_remote(remote: &str) -> Option<(String, String)> {
    let remote = remote.trim();
    let (host, path) = if let Some((_, rest)) = remote.split_once("://") {
        let (authority, path) = rest.split_once('/')?;
        let host = authority.rsplit('@').next()?;
        // Drop a port (ssh://git@host:2222/owner/repo).
        let host = host.split(':').next()?;
        (host.to_string(), path.to_string())
    } else {
        // scp-style: [user@]host:path
        let (authority, path) = remote.split_once(':')?;
        let host = authority.rsplit('@').next()?;
        (host.to_string(), path.to_string())
    };
    // `github.com-work` (an alias for several accounts) is github.com.
    let host = ["github.com", "gitlab.com", "bitbucket.org", "codeberg.org"]
        .into_iter()
        .find(|known| host.starts_with(known))
        .map_or(host.clone(), str::to_string);
    let path = path.trim_matches('/').to_string();
    (!host.is_empty() && !path.is_empty()).then_some((host, path))
}

fn looks_like_commit(version: &str) -> bool {
    version.len() >= 7 && version.chars().all(|c| c.is_ascii_hexdigit())
}

/// Percent-encodes what can't stand in a URL path (spaces, `#`, `?`...),
/// keeping `/`.
fn encode(text: &str) -> String {
    let mut encoded = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                encoded.push(byte as char)
            }
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

    #[test]
    fn github_links_from_every_remote_form() {
        let want = format!("https://github.com/sdrabb/next-term/blob/{COMMIT}/src/main.rs#L10-L12");
        for remote in [
            "https://github.com/sdrabb/next-term.git",
            "git@github.com:sdrabb/next-term.git",
            "ssh://git@github.com/sdrabb/next-term",
            "git@github.com-next-term:sdrabb/next-term.git",
        ] {
            assert_eq!(web_url(remote, COMMIT, "src/main.rs", 10, 12).unwrap(), want, "{remote}");
        }
        assert_eq!(
            web_url("git@github.com:a/b.git", "main", "x.rs", 5, 5).unwrap(),
            "https://github.com/a/b/blob/main/x.rs#L5"
        );
    }

    #[test]
    fn other_websites() {
        assert_eq!(
            web_url("git@gitlab.com:g/sub/r.git", COMMIT, "a b.c", 3, 4).unwrap(),
            format!("https://gitlab.com/g/sub/r/-/blob/{COMMIT}/a%20b.c#L3-4")
        );
        assert_eq!(
            web_url("https://user@bitbucket.org/team/r.git", "dev", "f", 7, 9).unwrap(),
            "https://bitbucket.org/team/r/src/dev/f#lines-7:9"
        );
        assert_eq!(
            web_url("https://codeberg.org/me/r.git", COMMIT, "f", 2, 2).unwrap(),
            format!("https://codeberg.org/me/r/src/commit/{COMMIT}/f#L2")
        );
        assert_eq!(
            web_url("ssh://git@git.example.com:2222/team/r.git", "main", "f", 1, 1).unwrap(),
            "https://git.example.com/team/r/blob/main/f#L1"
        );
    }

    #[test]
    fn azure_devops() {
        let want = format!(
            "https://dev.azure.com/org/Proj/_git/repo?path=/meta/a.bb&version=GC{COMMIT}&line=4&lineEnd=7&lineStartColumn=1&lineEndColumn=1&lineStyle=plain&_a=contents"
        );
        for remote in [
            "https://org@dev.azure.com/org/Proj/_git/repo",
            "git@ssh.dev.azure.com:v3/org/Proj/repo",
        ] {
            assert_eq!(web_url(remote, COMMIT, "meta/a.bb", 4, 6).unwrap(), want, "{remote}");
        }
        assert!(
            web_url("https://org.visualstudio.com/Proj/_git/repo", "main", "f", 1, 1)
                .unwrap()
                .starts_with("https://org.visualstudio.com/Proj/_git/repo?path=/f&version=GBmain&line=1")
        );
    }

    #[test]
    fn nonsense_is_an_error() {
        assert!(web_url("/local/folder", COMMIT, "f", 1, 1).is_err());
        assert!(web_url("", COMMIT, "f", 1, 1).is_err());
    }
}
