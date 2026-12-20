//! Pull requests, as the history shows them: a merged one leaves its
//! number in a commit's message, in the website's own words.
//!
//! - Azure DevOps: `Merged PR 1234: title` (or `Merge pull request 1234
//!   from ...`);
//! - GitHub: `Merge pull request #12 from ...`, or `title (#12)` when
//!   squashed or rebased. Gitea and Forgejo squash the same way.
//!
//! Open pull requests aren't in the history: they're only on the website.

use crate::Repository;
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
    let url = match host {
        Host::Azure => format!("{base}/pullrequest/{number}"),
        // A site that isn't known to be GitHub is linked as one, but its
        // "(#12)" may be about another site's pull requests.
        Host::GitHub if base.contains("github") => format!("{base}/pull/{number}"),
        Host::Gitea => format!("{base}/pulls/{number}"),
        _ => return None,
    };
    Some((number, url))
}

impl Repository {
    /// The number and web page of the pull request that a commit with this
    /// subject merged, if it names one.
    pub fn pull_request(&self, subject: &str) -> Option<(u64, String)> {
        page(&self.remote_url().ok()?, subject)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
