//! Zim's wiki markup, line by line, for the page editor (`notes_view/`).
//!
//! A page is lines, each of one [`Kind`]: headings (`====== Title ======`
//! down to `== Small ==`), bullets (`*`, `1.`, `a.`), checkboxes (`[ ]`,
//! `[*]` done, `[x]` dropped, `[>]` moved, `[<]` scheduled), verbatim blocks
//! between `'''` lines, pictures (`{{./a.png}}` alone on a line),
//! horizontal lines (`-----`), and text. Inside a line ([`show`]): **bold**,
//! //italic//, __marked__, ~~struck~~, ''verbatim'', [[links]]
//! (`[[Page|label]]`), web addresses, @tags, ^{sup} and _{sub}.

use std::ops::Range;
use std::sync::OnceLock;

use regex::Regex;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

/// What a line is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Text,
    /// Level 1 (the title) to 5.
    Heading(u8),
    Item(Marker),
    /// A `'''` line, around a verbatim block.
    Fence,
    /// A line of a verbatim block.
    Code,
    /// Pictures alone on their line.
    Images,
    Rule,
}

/// A line's kind, and which part of it is its text (the rest is markup or
/// indentation), in bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub kind: Kind,
    pub indent: usize,
    pub text: Range<usize>,
}

impl Line {
    pub fn is_box(&self) -> bool {
        matches!(self.kind, Kind::Item(Marker::Box(_)))
    }
}

struct Patterns {
    item: Regex,
    inline: Regex,
}

fn patterns() -> &'static Patterns {
    static PATTERNS: OnceLock<Patterns> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        let regex = |pattern: &str| Regex::new(pattern).expect("valid zim pattern");
        Patterns {
            item: regex(r"^([\t ]*)(\*|\d+\.|[a-zA-Z]\.|\[[ *x<>]\])[\t ]"),
            inline: regex(
                r#"\*\*(?P<bold>.+?)\*\*|''(?P<code>.+?)''|(?P<url>\b(?:https?|ftp|file)://[^\s"'<>\]]+)|//(?P<italic>.+?)//|__(?P<mark>.+?)__|~~(?P<strike>.+?)~~|\[\[(?P<link>.+?)\]\]|\^\{(?P<sup>[^}]*)\}|_\{(?P<sub>[^}]*)\}|(?P<tag>(?:^|\s)@\w+)"#,
            ),
        }
    })
}

/// What `line` is; `verbatim`: it's in a verbatim block.
pub fn parse_line(line: &str, verbatim: bool) -> Line {
    let whole = |kind| Line { kind, indent: 0, text: 0..line.len() };
    let trimmed = line.trim();
    if trimmed == "'''" {
        return whole(Kind::Fence);
    }
    if verbatim {
        return whole(Kind::Code);
    }
    if let Some((level, text)) = heading(line) {
        return Line { kind: Kind::Heading(level), indent: 0, text };
    }
    if trimmed.len() >= 4 && trimmed.chars().all(|c| c == '-') {
        return whole(Kind::Rule);
    }
    if !images(trimmed).is_empty() {
        return whole(Kind::Images);
    }
    // A tab, or two spaces, is one step.
    let indent_of = |space: &str| space.matches('\t').count() + space.matches(' ').count() / 2;
    if let Some(captures) = patterns().item.captures(line) {
        let marker = match &captures[2] {
            "*" => Marker::Bullet,
            "[ ]" => Marker::Box(Check::Open),
            "[*]" => Marker::Box(Check::Done),
            "[x]" => Marker::Box(Check::Dropped),
            "[>]" => Marker::Box(Check::Moved),
            "[<]" => Marker::Box(Check::Scheduled),
            number => Marker::Number(number.to_string()),
        };
        return Line { kind: Kind::Item(marker), indent: indent_of(&captures[1]), text: captures[0].len()..line.len() };
    }
    let space = line.len() - line.trim_start_matches([' ', '\t']).len();
    Line { kind: Kind::Text, indent: indent_of(&line[..space]), text: space..line.len() }
}

/// `=== Title ===`: its level, and where the title is.
fn heading(line: &str) -> Option<(u8, Range<usize>)> {
    let end = line.trim_end().len();
    let before = line.len() - line.trim_start_matches('=').len();
    let after = end - line[..end].trim_end_matches('=').len();
    if !(2..=6).contains(&before) || after < 2 || before + after + 2 > end {
        return None;
    }
    let middle = &line[before..end - after];
    let spaced = middle.starts_with([' ', '\t']) && middle.ends_with([' ', '\t']);
    spaced.then_some((7 - before as u8, before + 1..end - after - 1))
}

/// The pictures of a line that is only pictures: (link, width asked for).
pub fn images(line: &str) -> Vec<(String, Option<f32>)> {
    let mut found = Vec::new();
    let mut rest = line.trim();
    while !rest.is_empty() {
        let Some((inside, after)) = rest.strip_prefix("{{").and_then(|rest| rest.split_once("}}")) else {
            return Vec::new();
        };
        found.push(image_link(inside));
        rest = after.trim_start();
    }
    found
}

/// `./a.png?width=300` → ("./a.png", Some(300)).
fn image_link(raw: &str) -> (String, Option<f32>) {
    let (link, options) = raw.split_once('?').unwrap_or((raw, ""));
    let width = options.split('&').find_map(|option| option.strip_prefix("width=")).and_then(|width| width.parse().ok());
    (link.trim().to_string(), width)
}

/// A line's text as it's shown: without its markup, or with (faint, while
/// it's being edited).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shown {
    pub text: String,
    pub spans: Vec<(Range<usize>, Style)>,
    /// The markup, if shown.
    pub faint: Vec<Range<usize>>,
    /// Which parts of the line are shown: (where in `text`, where in the
    /// line, how long).
    pieces: Vec<(usize, usize, usize)>,
}

impl Shown {
    fn push(&mut self, line: &str, part: Range<usize>) -> Range<usize> {
        let start = self.text.len();
        self.text.push_str(&line[part.clone()]);
        if !part.is_empty() {
            self.pieces.push((start, part.start, part.len()));
        }
        start..self.text.len()
    }

    /// Where position `index` of the line is in the text shown.
    pub fn from_line(&self, index: usize) -> usize {
        for &(shown, line, length) in &self.pieces {
            if index <= line + length {
                return shown + index.saturating_sub(line);
            }
        }
        self.text.len()
    }

    /// Where position `index` of the text shown is in the line (`end`: of
    /// the line's text, for a line with nothing).
    pub fn to_line(&self, index: usize, end: usize) -> usize {
        for &(shown, line, length) in &self.pieces {
            if index <= shown + length {
                return line + index.saturating_sub(shown);
            }
        }
        self.pieces.last().map_or(end, |&(_, line, length)| line + length)
    }

    /// The link at `index` of the text shown, unless the cursor is in it.
    pub fn link_at(&self, index: usize, cursor: Option<usize>) -> Option<&str> {
        let edited = |range: &Range<usize>| cursor.is_some_and(|cursor| (range.start..=range.end).contains(&cursor));
        self.spans.iter().find_map(|(range, style)| match style {
            Style::Link(target) | Style::Url(target) if range.contains(&index) && !edited(range) => Some(target.as_str()),
            _ => None,
        })
    }
}

/// How part `text` of `line` is shown. The markup around the `cursor`, if
/// it's in the line, is shown too.
pub fn show(line: &str, text: Range<usize>, cursor: Option<usize>) -> Shown {
    let mut shown = Shown::default();
    let source = &line[text.clone()];
    let mut last = text.start;
    for captures in patterns().inline.captures_iter(source) {
        let whole = captures.get(0).expect("the whole match");
        let (name, inner) = ["bold", "code", "url", "italic", "mark", "strike", "link", "sup", "sub", "tag"]
            .into_iter()
            .find_map(|name| captures.name(name).map(|inner| (name, inner)))
            .expect("one group matched");
        let mut part = text.start + inner.start()..text.start + inner.end();
        let whole = text.start + whole.start()..text.start + whole.end();
        shown.push(line, last..whole.start);
        last = whole.end;
        let raw = inner.as_str();
        let style = match name {
            "bold" => Style::Bold,
            "code" => Style::Code,
            "url" => Style::Url(raw.to_string()),
            "italic" => Style::Italic,
            "mark" => Style::Mark,
            "strike" => Style::Strike,
            "sup" => Style::Sup,
            "sub" => Style::Sub,
            "link" => {
                // Its label, else the page's own name.
                let (target, label) = raw.split_once('|').unwrap_or((raw, ""));
                part.start += if label.trim().is_empty() {
                    let page = !target.contains('/');
                    target.rfind([':', '+']).filter(|_| page).map_or(0, |at| at + 1)
                } else {
                    target.len() + 1 + label.len() - label.trim_start().len()
                };
                part.end = part.start + line[part.clone()].trim_end().trim_end_matches('|').len();
                Style::Link(target.trim().to_string())
            }
            // A tag's match may start with the space before it.
            _ => {
                part.start += raw.len() - raw.trim_start().len();
                shown.push(line, whole.start..part.start);
                Style::Tag
            }
        };
        let tag = style == Style::Tag;
        let markup = cursor.is_some_and(|cursor| (whole.start..=whole.end).contains(&cursor));
        if markup && !tag {
            let before = shown.push(line, whole.start..part.start);
            shown.faint.push(before);
        }
        let range = shown.push(line, part.clone());
        shown.spans.push((range, style));
        if markup && !tag {
            let after = shown.push(line, part.end..whole.end);
            shown.faint.push(after);
        }
    }
    shown.push(line, last..text.end);
    shown.faint.retain(|range| !range.is_empty());
    shown
}

/// A verbatim line: as it is.
pub fn show_plain(line: &str) -> Shown {
    let mut shown = Shown::default();
    shown.push(line, 0..line.len());
    shown
}

/// Where `word` (any case) is in `text`.
pub fn find_word(text: &str, word: &str) -> Vec<Range<usize>> {
    let lower = |c: char| c.to_lowercase().next().unwrap_or(c);
    let word: Vec<char> = word.chars().map(lower).collect();
    let mut found: Vec<Range<usize>> = Vec::new();
    if word.is_empty() {
        return found;
    }
    for (start, _) in text.char_indices() {
        if found.last().is_some_and(|last| start < last.end) {
            continue;
        }
        let mut chars = text[start..].char_indices();
        if word.iter().all(|expected| chars.next().is_some_and(|(_, c)| lower(c) == *expected)) {
            let end = chars.next().map_or(text.len(), |(offset, _)| start + offset);
            found.push(start..end);
        }
    }
    found
}

/// `text` with the targets of its `[[links]]` changed: `change` gives the
/// new one, or `None` to leave it.
pub fn change_links(text: &str, change: impl Fn(&str) -> Option<String>) -> String {
    static LINK: OnceLock<Regex> = OnceLock::new();
    let link = LINK.get_or_init(|| Regex::new(r"\[\[([^\]|\n]+)(\|[^\]\n]*)?\]\]").expect("a valid pattern"));
    link.replace_all(text, |captures: &regex::Captures| match change(&captures[1]) {
        Some(target) => format!("[[{target}{}]]", captures.get(2).map_or("", |label| label.as_str())),
        None => captures[0].to_string(),
    })
    .into_owned()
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

    fn whole(line: &str, cursor: Option<usize>) -> Shown {
        show(line, 0..line.len(), cursor)
    }

    #[test]
    fn inline_markup() {
        let shown = whole("a **b** //c// see [[Other:Page|there]] and https://x.org/a ''code'' @todo", None);
        assert_eq!(shown.text, "a b c see there and https://x.org/a code @todo");
        let styled: Vec<(&str, Style)> =
            shown.spans.iter().map(|(range, style)| (&shown.text[range.clone()], style.clone())).collect();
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
        assert_eq!(whole("[[Work:Page]]", None).text, "Page");
        assert_eq!(whole("[[Page|]]", None).text, "Page");
        assert_eq!(whole("[[./a/b.pdf]]", None).text, "./a/b.pdf");
    }

    #[test]
    fn markup_shows_while_editing() {
        // Only what the cursor is in, or at the edge of.
        let line = "a **b** [[Page|c]]";
        for cursor in [2, 7] {
            let shown = whole(line, Some(cursor));
            assert_eq!(shown.text, "a **b** c");
            assert_eq!(shown.faint, [2..4, 5..7]);
            assert_eq!(shown.spans[0], (4..5, Style::Bold));
        }
        assert_eq!(whole(line, Some(10)).text, "a b [[Page|c]]");
        assert_eq!(whole(line, Some(0)).text, "a b c");
    }

    #[test]
    fn positions_go_both_ways() {
        let line = "a **bold** z";
        let shown = whole(line, None);
        assert_eq!(shown.text, "a bold z");
        // Before "z", in "bold", and at the ends.
        assert_eq!(shown.from_line(11), 7);
        assert_eq!(shown.to_line(7, 0), 11);
        assert_eq!(shown.to_line(4, 0), 6);
        assert_eq!(shown.from_line(6), 4);
        assert_eq!((shown.from_line(12), shown.to_line(8, 0)), (8, 12));
        assert_eq!(Shown::default().to_line(0, 3), 3);
    }

    #[test]
    fn kinds_of_lines() {
        let line = |text: &str| {
            let line = parse_line(text, false);
            (line.kind.clone(), line.indent, text[line.text].to_string())
        };
        let item = Kind::Item;
        assert_eq!(line("====== Rust ======"), (Kind::Heading(1), 0, "Rust".into()));
        assert_eq!(line("== a == b =="), (Kind::Heading(5), 0, "a == b".into()));
        assert_eq!(line("======  ======"), (Kind::Heading(1), 0, "".into()));
        assert_eq!(line("==========").0, Kind::Text);
        assert_eq!(line("* one"), (item(Marker::Bullet), 0, "one".into()));
        assert_eq!(line("\t[*] done"), (item(Marker::Box(Check::Done)), 1, "done".into()));
        assert_eq!(line("[ ] "), (item(Marker::Box(Check::Open)), 0, "".into()));
        assert_eq!(line("12. x"), (item(Marker::Number("12.".into())), 0, "x".into()));
        assert_eq!(line("\t\tdeep"), (Kind::Text, 2, "deep".into()));
        assert_eq!(line("-----").0, Kind::Rule);
        assert_eq!(line("{{./a.png?width=300}} {{b.png}}").0, Kind::Images);
        assert_eq!(line("see {{./a.png}}").0, Kind::Text);
        assert_eq!(images("{{./a.png?width=300}}"), [("./a.png".to_string(), Some(300.0))]);
        assert_eq!(line("'''").0, Kind::Fence);
        assert_eq!(parse_line("* x", true).kind, Kind::Code);
    }

    #[test]
    fn words_are_found_in_any_case() {
        assert_eq!(find_word("USB usb", "usb"), [0..3, 4..7]);
        assert_eq!(find_word("Il caffè È qui", "è"), [7..9, 10..12]);
        assert!(find_word("abc", "").is_empty());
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
