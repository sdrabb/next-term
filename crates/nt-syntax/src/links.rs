//! Finding the web address (or other link) under the mouse in a line of
//! text, for Ctrl+click.

use std::sync::OnceLock;

use regex::Regex;

/// The link that `index` (a byte of `line`) is part of, if any. Punctuation
/// that ends a sentence around it isn't part of it: in `(see
/// https://a.org/x).` the link is `https://a.org/x`.
pub fn link_at(line: &str, index: usize) -> Option<String> {
    static LINK: OnceLock<Regex> = OnceLock::new();
    let link = LINK.get_or_init(|| {
        Regex::new(r#"\b(?:https?|ftp|file)://[^\s"'<>`]+|\bwww\.[\w-]+\.[^\s"'<>`]+"#).expect("valid link pattern")
    });
    link.find_iter(line).find_map(|found| {
        let text = trim_end(found.as_str());
        let range = found.start()..found.start() + text.len();
        range.contains(&index).then(|| {
            if text.starts_with("www.") { format!("https://{text}") } else { text.to_string() }
        })
    })
}

/// `link` without the punctuation after it: a full stop, a comma, quotes,
/// and closing brackets it didn't open (`https://en.wikipedia.org/wiki/A_(b)`
/// keeps its own).
fn trim_end(mut link: &str) -> &str {
    loop {
        let Some(last) = link.chars().last() else { return link };
        let unopened = |open: char| link.matches(open).count() < link.matches(last).count();
        let drop = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '*' => true,
            ')' => unopened('('),
            ']' => unopened('['),
            '}' => unopened('{'),
            _ => false,
        };
        if !drop {
            return link;
        }
        link = &link[..link.len() - last.len_utf8()];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The link under the first `^` of `marks`, in `line`.
    fn at(line: &str, marks: &str) -> Option<String> {
        link_at(line, marks.find('^').unwrap())
    }

    #[test]
    fn links_under_the_mouse() {
        let line = "see https://example.org/a?b=1#c for more";
        assert_eq!(at(line, "    ^").as_deref(), Some("https://example.org/a?b=1#c"));
        assert_eq!(at(line, "                          ^").as_deref(), Some("https://example.org/a?b=1#c"));
        assert_eq!(at(line, "                                ^"), None);
        assert_eq!(at(line, "^"), None);
        assert_eq!(at("go to www.rust-lang.org now", "       ^").as_deref(), Some("https://www.rust-lang.org"));
        assert_eq!(at("file:///tmp/a.txt", "^").as_deref(), Some("file:///tmp/a.txt"));
    }

    #[test]
    fn punctuation_around_links_is_left_out() {
        assert_eq!(at("(see https://a.org/x).", "      ^").as_deref(), Some("https://a.org/x"));
        assert_eq!(at("https://a.org/x.", "               ^"), None);
        assert_eq!(at("[https://a.org/x], ok", " ^").as_deref(), Some("https://a.org/x"));
        assert_eq!(at("\"https://a.org/x\"", " ^").as_deref(), Some("https://a.org/x"));
        assert_eq!(at("https://en.wikipedia.org/wiki/A_(b)", "^").as_deref(), Some("https://en.wikipedia.org/wiki/A_(b)"));
        assert_eq!(at("<https://a.org/x>", " ^").as_deref(), Some("https://a.org/x"));
        assert_eq!(at("**https://a.org/x**", "  ^").as_deref(), Some("https://a.org/x"));
    }

    #[test]
    fn several_links_on_a_line() {
        let line = "https://a.org and https://b.org";
        assert_eq!(at(line, "                  ^").as_deref(), Some("https://b.org"));
        assert_eq!(at(line, "^").as_deref(), Some("https://a.org"));
    }
}
