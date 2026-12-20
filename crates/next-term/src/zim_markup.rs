//! Zim's wiki markup, parsed for showing a page as Zim does (see the
//! rendered view in `notes_view.rs`).
//!
//! A page is lines; each becomes a [`Block`]: headings (`====== Title
//! ======` down to `== Small ==`), bullets (`*`, `1.`, `a.`), checkboxes
//! (`[ ]`, `[*]` done, `[x]` dropped, `[>]` moved, `[<]` scheduled), verbatim
//! blocks between `'''` lines, pictures (`{{./a.png}}` alone on a line),
//! horizontal lines (`-----`), and text. Inside a line ([`Inline`]):
//! **bold**, //italic//, __marked__, ~~struck~~, ''verbatim'', [[links]]
//! (`[[Page|label]]`), web addresses, @tags, ^{sup} and _{sub}.

use std::ops::Range;
use std::sync::OnceLock;

use regex::Regex;

/// A line's text without the markup, and the styled parts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inline {
    pub text: String,
    pub spans: Vec<(Range<usize>, Style)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Style {
    Bold,
    Italic,
    Mark,
    Strike,
    Code,
    /// A `[[link]]`, with its target.
    Link(String),
    Url(String),
    Tag,
    Sup,
    Sub,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    Open,
    Done,
    Dropped,
    Moved,
    Scheduled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Marker {
    Bullet,
    /// `1.`, `a.`: shown as written.
    Number(String),
    Box(Check),
}

/// One thing shown; `line` is where it starts in the file (0-based).
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    /// Level 1 (the title) to 5.
    Heading { line: usize, level: u8, text: Inline },
    /// "Created Friday 18 December 2026", under the title.
    Created { line: usize, text: String },
    Text { line: usize, indent: usize, text: Inline },
    Item { line: usize, indent: usize, marker: Marker, text: Inline },
    Verbatim { line: usize, text: String },
    /// A picture: its link (`./a.png`) and the width asked for, if any.
    Image { line: usize, link: String, width: Option<f32> },
    Rule { line: usize },
    Blank { line: usize },
}

impl Block {
    pub fn line(&self) -> usize {
        match self {
            Block::Heading { line, .. }
            | Block::Created { line, .. }
            | Block::Text { line, .. }
            | Block::Item { line, .. }
            | Block::Verbatim { line, .. }
            | Block::Image { line, .. }
            | Block::Rule { line }
            | Block::Blank { line } => *line,
        }
    }
}

struct Patterns {
    heading: Regex,
    item: Regex,
    image: Regex,
    inline: Regex,
}

fn patterns() -> &'static Patterns {
    static PATTERNS: OnceLock<Patterns> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        let regex = |pattern: &str| Regex::new(pattern).expect("valid zim pattern");
        Patterns {
            heading: regex(r"^(={2,6})\s+(.*?)\s+={2,6}\s*$"),
            item: regex(r"^([\t ]*)(\*|\d+\.|[a-zA-Z]\.|\[[ *x<>]\])\s+(.*)$"),
            image: regex(r"^\{\{([^}]+)\}\}$"),
            inline: regex(
                r#"\*\*(?P<bold>.+?)\*\*|''(?P<code>.+?)''|(?P<url>\b(?:https?|ftp|file)://[^\s"'<>\]]+)|//(?P<italic>.+?)//|__(?P<mark>.+?)__|~~(?P<strike>.+?)~~|\[\[(?P<link>.+?)\]\]|\^\{(?P<sup>[^}]*)\}|_\{(?P<sub>[^}]*)\}|(?P<tag>(?:^|\s)@\w+)"#,
            ),
        }
    })
}

/// The blocks of a page's `text` (Zim's header left out).
pub fn parse(text: &str) -> Vec<Block> {
    let patterns = patterns();
    let mut blocks = Vec::new();
    let mut lines = text.lines().enumerate().skip(crate::notebook::body_start(text)).peekable();
    let mut after_title = false;
    while let Some((line, content)) = lines.next() {
        // A verbatim block, up to its closing `'''`.
        if content.trim() == "'''" {
            let mut body = Vec::new();
            for (_, inner) in lines.by_ref() {
                if inner.trim() == "'''" {
                    break;
                }
                body.push(inner);
            }
            blocks.push(Block::Verbatim { line, text: body.join("\n") });
            after_title = false;
            continue;
        }
        if after_title && content.starts_with("Created ") {
            blocks.push(Block::Created { line, text: content.to_string() });
            after_title = false;
            continue;
        }
        after_title = false;
        let trimmed = content.trim();
        if trimmed.is_empty() {
            blocks.push(Block::Blank { line });
            continue;
        }
        if let Some(captures) = patterns.heading.captures(content) {
            let level = 7 - captures[1].len() as u8;
            after_title = level == 1;
            blocks.push(Block::Heading { line, level, text: inline(&captures[2]) });
            continue;
        }
        if trimmed.len() >= 4 && trimmed.chars().all(|c| c == '-') {
            blocks.push(Block::Rule { line });
            continue;
        }
        // Pictures alone on their line (one or several).
        let pictures: Vec<(String, Option<f32>)> = trimmed
            .split("}}")
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(|part| format!("{part}}}}}"))
            .map_while(|part| patterns.image.captures(&part).map(|captures| image_link(&captures[1])))
            .collect();
        if !pictures.is_empty() && pictures.len() == trimmed.matches("{{").count() && trimmed.starts_with("{{") {
            for (link, width) in pictures {
                blocks.push(Block::Image { line, link, width });
            }
            continue;
        }
        let indent_of = |space: &str| space.chars().map(|c| if c == '\t' { 1 } else { 0 }).sum::<usize>() + space.matches("  ").count() / 2;
        if let Some(captures) = patterns.item.captures(content) {
            let marker = match &captures[2] {
                "*" => Marker::Bullet,
                "[ ]" => Marker::Box(Check::Open),
                "[*]" => Marker::Box(Check::Done),
                "[x]" => Marker::Box(Check::Dropped),
                "[>]" => Marker::Box(Check::Moved),
                "[<]" => Marker::Box(Check::Scheduled),
                number => Marker::Number(number.to_string()),
            };
            blocks.push(Block::Item { line, indent: indent_of(&captures[1]), marker, text: inline(&captures[3]) });
            continue;
        }
        let space = &content[..content.len() - content.trim_start().len()];
        blocks.push(Block::Text { line, indent: indent_of(space), text: inline(trimmed) });
    }
    blocks
}

/// `./a.png?width=300` → ("./a.png", Some(300)).
fn image_link(raw: &str) -> (String, Option<f32>) {
    let (link, options) = raw.split_once('?').unwrap_or((raw, ""));
    let width = options
        .split('&')
        .find_map(|option| option.strip_prefix("width="))
        .and_then(|width| width.parse().ok());
    (link.trim().to_string(), width)
}

/// A line's markup, parsed.
pub fn inline(source: &str) -> Inline {
    let mut text = String::new();
    let mut spans = Vec::new();
    let mut last = 0;
    for captures in patterns().inline.captures_iter(source) {
        let whole = captures.get(0).expect("the whole match");
        text.push_str(&source[last..whole.start()]);
        last = whole.end();
        let (name, inner) = ["bold", "code", "url", "italic", "mark", "strike", "link", "sup", "sub", "tag"]
            .into_iter()
            .find_map(|name| captures.name(name).map(|inner| (name, inner.as_str())))
            .expect("one group matched");
        // A tag's match may start with the space before it.
        let (shown, style) = match name {
            "bold" => (inner.to_string(), Style::Bold),
            "code" => (inner.to_string(), Style::Code),
            "url" => (inner.to_string(), Style::Url(inner.to_string())),
            "italic" => (inner.to_string(), Style::Italic),
            "mark" => (inner.to_string(), Style::Mark),
            "strike" => (inner.to_string(), Style::Strike),
            "link" => {
                let (target, label) = inner.split_once('|').unwrap_or((inner, inner));
                let label = if label.trim().is_empty() { target } else { label };
                (label.trim().to_string(), Style::Link(target.trim().to_string()))
            }
            "sup" => (inner.to_string(), Style::Sup),
            "sub" => (inner.to_string(), Style::Sub),
            _ => {
                let space = &inner[..inner.len() - inner.trim_start().len()];
                text.push_str(space);
                (inner.trim_start().to_string(), Style::Tag)
            }
        };
        let start = text.len();
        text.push_str(&shown);
        spans.push((start..text.len(), style));
    }
    text.push_str(&source[last..]);
    Inline { text, spans }
}

/// Where a link of page `page` goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    Page(String),
    Url(String),
    File(String),
}

/// Resolves link `target` of page `page`, as Zim does: `:Top:Page` from
/// the top, `+Child` under this page, `./file` / `~/file` / `/file` a
/// file, else the page of that name nearest to this one (beside it, then
/// beside each of its parents) among `pages`, or beside it if there's none.
pub fn resolve(page: &str, target: &str, pages: &[String]) -> LinkTarget {
    let target = target.trim();
    if target.contains("://") || target.starts_with("mailto:") {
        return LinkTarget::Url(target.to_string());
    }
    if target.starts_with("./") || target.starts_with("../") || target.starts_with('~') || target.starts_with('/') {
        return LinkTarget::File(target.to_string());
    }
    if let Some(absolute) = target.strip_prefix(':') {
        return LinkTarget::Page(absolute.to_string());
    }
    if let Some(child) = target.strip_prefix('+') {
        return LinkTarget::Page(format!("{page}:{child}"));
    }
    // Beside this page, then beside each parent, up to the top.
    let mut parent = page.rsplit_once(':').map(|(parent, _)| parent.to_string());
    let beside = |parent: &Option<String>| match parent {
        Some(parent) => format!("{parent}:{target}"),
        None => target.to_string(),
    };
    let first = beside(&parent);
    loop {
        let candidate = beside(&parent);
        if pages.iter().any(|name| name.eq_ignore_ascii_case(&candidate)) {
            return LinkTarget::Page(candidate);
        }
        match parent {
            Some(current) => parent = current.rsplit_once(':').map(|(up, _)| up.to_string()),
            None => return LinkTarget::Page(first),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_markup() {
        let parsed = inline("a **b** //c// see [[Other:Page|there]] and https://x.org/a ''code'' @todo");
        assert_eq!(parsed.text, "a b c see there and https://x.org/a code @todo");
        let styled: Vec<(&str, Style)> = parsed.spans.iter().map(|(range, style)| (&parsed.text[range.clone()], style.clone())).collect();
        assert_eq!(
            styled,
            [
                ("b", Style::Bold),
                ("c", Style::Italic),
                ("there", Style::Link("Other:Page".into())),
                ("https://x.org/a", Style::Url("https://x.org/a".into())),
                ("code", Style::Code),
                ("@todo", Style::Tag),
            ]
        );
        assert_eq!(inline("[[Page]]").spans, [(0..4, Style::Link("Page".into()))]);
    }

    #[test]
    fn blocks() {
        let page = "Content-Type: text/x-zim-wiki\nWiki-Format: zim 0.6\n\n====== Rust ======\nCreated Friday 18 December 2026\n\n==== Async ====\n* one\n\t[*] done\n1. first\n'''\nfn main() {}\n  x\n'''\n{{./pasted_image.png?width=300}}\n-----\nplain **text**\n";
        let blocks = parse(page);
        assert_eq!(blocks[0], Block::Heading { line: 3, level: 1, text: inline("Rust") });
        assert_eq!(blocks[1], Block::Created { line: 4, text: "Created Friday 18 December 2026".into() });
        assert_eq!(blocks[2], Block::Blank { line: 5 });
        assert_eq!(blocks[3], Block::Heading { line: 6, level: 3, text: inline("Async") });
        assert_eq!(blocks[4], Block::Item { line: 7, indent: 0, marker: Marker::Bullet, text: inline("one") });
        assert_eq!(blocks[5], Block::Item { line: 8, indent: 1, marker: Marker::Box(Check::Done), text: inline("done") });
        assert_eq!(blocks[6], Block::Item { line: 9, indent: 0, marker: Marker::Number("1.".into()), text: inline("first") });
        assert_eq!(blocks[7], Block::Verbatim { line: 10, text: "fn main() {}\n  x".into() });
        assert_eq!(blocks[8], Block::Image { line: 14, link: "./pasted_image.png".into(), width: Some(300.0) });
        assert_eq!(blocks[9], Block::Rule { line: 15 });
        assert_eq!(blocks[10], Block::Text { line: 16, indent: 0, text: inline("plain **text**") });
    }

    #[test]
    fn links_resolve_as_in_zim() {
        let pages: Vec<String> = ["A", "A:B", "A:B:C", "A:D", "E"].into_iter().map(String::from).collect();
        assert_eq!(resolve("A:B:C", "D", &pages), LinkTarget::Page("A:D".into()));
        assert_eq!(resolve("A:B", "C", &pages), LinkTarget::Page("A:C".into()));
        assert_eq!(resolve("A:B", "+C", &pages), LinkTarget::Page("A:B:C".into()));
        assert_eq!(resolve("A:B", "E", &pages), LinkTarget::Page("E".into()));
        assert_eq!(resolve("A:B", ":E", &pages), LinkTarget::Page("E".into()));
        assert_eq!(resolve("A:B", "New", &pages), LinkTarget::Page("A:New".into()));
        assert_eq!(resolve("A", "https://x.org", &pages), LinkTarget::Url("https://x.org".into()));
        assert_eq!(resolve("A", "./doc.pdf", &pages), LinkTarget::File("./doc.pdf".into()));
    }
}
