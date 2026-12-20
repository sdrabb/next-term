//! The History view's filter line (`f`): which commits to show, typed as
//! words and `key:value` pairs, e.g.
//!
//! ```text
//! author:alberto since:2w fix crash
//! a:"Ann Lee" until:2026-01-31 merges:no
//! changes:parse_refs path:crates/nt-git
//! ```
//!
//! - plain words, `message:` / `m:` — in the commit message (all must be
//!   there; any case);
//! - `pr` — only merged pull requests, `pr:1234` — that one (as Azure
//!   DevOps and GitHub name them in the message);
//! - `author:` / `a:`, `committer:` / `c:` — name or email (any case);
//! - `since:` / `after:`, `until:` / `before:` — a date git understands
//!   ("2026-01-31", "yesterday") or short: `3h`, `2d`, `2w`, `6mo`, `1y`;
//! - `changes:` / `s:` — commits adding or removing that text (`-S`);
//! - `path:` / `file:` — only commits touching that path;
//! - `merges:no` (or `no-merges`), `merges:only`.
//!
//! Quotes keep spaces in a value. The values of `author`, `committer` and
//! the message words are regular expressions, as in `git log`.

use nt_git::LogFilter;
use nt_git::pull_request::message_pattern;

use crate::analyze::split_args;

/// What a filter line asks for: the commit filter, and a path if given.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct ParsedFilter {
    pub filter: LogFilter,
    pub path: Option<String>,
}

/// Reads a filter line.
pub(super) fn parse(text: &str) -> Result<ParsedFilter, String> {
    let mut parsed = ParsedFilter::default();
    for word in split_args(text)? {
        match word.as_str() {
            "no-merges" | "-merges" => {
                parsed.filter.merges = Some(false);
                continue;
            }
            "merges" => {
                parsed.filter.merges = Some(true);
                continue;
            }
            "pr" | "PR" => {
                parsed.filter.message.push(message_pattern(None));
                continue;
            }
            _ => {}
        }
        let Some((key, value)) = word.split_once(':').filter(|(key, _)| is_key(key)) else {
            // A plain word (a "word:with:colons" that isn't a key too).
            parsed.filter.message.push(word);
            continue;
        };
        if value.is_empty() {
            return Err(format!("{key}: needs a value"));
        }
        let value = value.to_string();
        let filter = &mut parsed.filter;
        match key.to_lowercase().as_str() {
            "author" | "a" => filter.author = Some(value),
            "committer" | "c" => filter.committer = Some(value),
            "message" | "m" | "grep" => filter.message.push(value),
            "since" | "after" | "from" => filter.since = Some(date(&value)),
            "until" | "before" | "to" => filter.until = Some(date(&value)),
            "changes" | "s" => filter.changes = Some(value),
            "path" | "file" | "p" => parsed.path = Some(value.trim_start_matches("./").to_string()),
            "pr" => {
                let number = value.trim_start_matches(['#', '!']).parse();
                let number = number.map_err(|_| "pr: takes a number, like pr:1234")?;
                filter.message.push(message_pattern(Some(number)));
            }
            "merges" => {
                filter.merges = match value.as_str() {
                    "no" | "none" | "false" => Some(false),
                    "only" | "yes" | "true" => Some(true),
                    _ => return Err("merges: takes no or only".into()),
                }
            }
            _ => unreachable!("checked by is_key"),
        }
    }
    Ok(parsed)
}

/// Whether `key` (before a `:`) names a filter.
fn is_key(key: &str) -> bool {
    matches!(
        key.to_lowercase().as_str(),
        "author"
            | "a"
            | "committer"
            | "c"
            | "message"
            | "m"
            | "grep"
            | "since"
            | "after"
            | "from"
            | "until"
            | "before"
            | "to"
            | "changes"
            | "s"
            | "path"
            | "file"
            | "p"
            | "merges"
            | "pr"
    )
}

/// A short age ("2w") as git's words ("2 weeks ago"); anything else as is.
fn date(value: &str) -> String {
    let digits: String = value.chars().take_while(char::is_ascii_digit).collect();
    let unit = &value[digits.len()..];
    let word = match unit {
        "h" => "hours",
        "d" => "days",
        "w" => "weeks",
        "mo" => "months",
        "y" => "years",
        _ => return value.to_string(),
    };
    if digits.is_empty() {
        return value.to_string();
    }
    format!("{digits} {word} ago")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_keys_and_words() {
        let parsed = parse(r#"author:"Ann Lee" since:2w fix crash merges:no path:./src"#).unwrap();
        let filter = &parsed.filter;
        assert_eq!(filter.author.as_deref(), Some("Ann Lee"));
        assert_eq!(filter.since.as_deref(), Some("2 weeks ago"));
        assert_eq!(filter.message, ["fix", "crash"]);
        assert_eq!(filter.merges, Some(false));
        assert_eq!(parsed.path.as_deref(), Some("src"));
    }

    #[test]
    fn pull_requests() {
        let parsed = parse("pr a:ann fota").unwrap();
        assert_eq!(parsed.filter.message, [message_pattern(None), "fota".into()]);
        assert_eq!(parsed.filter.author.as_deref(), Some("ann"));
        assert_eq!(parse("pr:#12").unwrap().filter.message, [message_pattern(Some(12))]);
        assert!(parse("pr:abc").is_err());
    }

    #[test]
    fn short_keys_and_dates() {
        let parsed = parse("a:bob c:ci until:2026-01-31 s:TODO m:release since:6mo").unwrap();
        let filter = &parsed.filter;
        assert_eq!(filter.author.as_deref(), Some("bob"));
        assert_eq!(filter.committer.as_deref(), Some("ci"));
        assert_eq!(filter.until.as_deref(), Some("2026-01-31"));
        assert_eq!(filter.since.as_deref(), Some("6 months ago"));
        assert_eq!(filter.changes.as_deref(), Some("TODO"));
        assert_eq!(filter.message, ["release"]);
    }

    #[test]
    fn mistakes_are_reported() {
        assert!(parse("author:").is_err());
        assert!(parse("merges:maybe").is_err());
        assert!(parse("\"open").is_err());
        // Not a key: a message word.
        assert_eq!(parse("http://x").unwrap().filter.message, ["http://x"]);
        assert!(!parse("").unwrap().filter.is_active());
    }
}
