//! Turning source text into coloured spans.
//!
//! tree-sitter parses the text and the language's *highlight query* labels
//! syntax nodes with names like `keyword`, `string.escape` or
//! `function.builtin`. Grammars use many different names (some use
//! Neovim's, like `@conditional` or `@repeat`), so we map every name we know
//! onto a small, fixed set of [`HighlightKind`]s. The UI gives each kind a
//! colour; this crate never deals with colours.
//!
//! Building a language's query takes a few milliseconds, so it is done once,
//! the first time that language is needed, and cached in [`SyntaxSet`].

use std::ops::Range;
use std::sync::OnceLock;

use tree_sitter_highlight::{HighlightConfiguration, HighlightEvent, Highlighter};

use crate::languages::{Grammar, LANGUAGES, LanguageSpec, by_name};

/// Files larger than this are shown without highlighting, to keep editing
/// responsive (highlighting re-reads the whole file).
pub const MAX_HIGHLIGHT_BYTES: usize = 4 * 1024 * 1024;

/// The same for logs, which are highlighted line by line with a few
/// patterns, much faster than parsing: big logs are what they're read in.
pub const MAX_LOG_HIGHLIGHT_BYTES: usize = 200 * 1024 * 1024;

/// The kinds of syntax the UI colours differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HighlightKind {
    Keyword,
    Function,
    Macro,
    Type,
    String,
    StringSpecial,
    Escape,
    Number,
    Constant,
    Comment,
    Property,
    Parameter,
    BuiltinVariable,
    Module,
    Attribute,
    Tag,
    Label,
    Operator,
    Punctuation,
    Heading,
    Link,
    DiffAdded,
    DiffRemoved,
    /// Log lines: errors, warnings, and good news ("Started ...").
    LogError,
    LogWarning,
    LogSuccess,
}

/// Capture names we recognise, and the kind each maps to. A capture like
/// `keyword.return` matches its longest known prefix (`keyword`).
const CAPTURE_KINDS: &[(&str, HighlightKind)] = &[
    ("attribute", HighlightKind::Attribute),
    ("boolean", HighlightKind::Constant),
    ("character", HighlightKind::String),
    ("comment", HighlightKind::Comment),
    ("conditional", HighlightKind::Keyword),
    ("constant", HighlightKind::Constant),
    ("constructor", HighlightKind::Type),
    ("diff.minus", HighlightKind::DiffRemoved),
    ("diff.plus", HighlightKind::DiffAdded),
    ("escape", HighlightKind::Escape),
    ("exception", HighlightKind::Keyword),
    ("field", HighlightKind::Property),
    ("float", HighlightKind::Number),
    ("function", HighlightKind::Function),
    ("function.macro", HighlightKind::Macro),
    ("include", HighlightKind::Keyword),
    ("keyword", HighlightKind::Keyword),
    ("label", HighlightKind::Label),
    ("markup.heading", HighlightKind::Heading),
    ("markup.link", HighlightKind::Link),
    ("markup.raw", HighlightKind::String),
    ("method", HighlightKind::Function),
    ("module", HighlightKind::Module),
    ("namespace", HighlightKind::Module),
    ("number", HighlightKind::Number),
    ("operator", HighlightKind::Operator),
    ("parameter", HighlightKind::Parameter),
    ("property", HighlightKind::Property),
    ("punctuation", HighlightKind::Punctuation),
    ("repeat", HighlightKind::Keyword),
    ("storageclass", HighlightKind::Keyword),
    ("string", HighlightKind::String),
    ("string.escape", HighlightKind::Escape),
    ("string.special", HighlightKind::StringSpecial),
    ("tag", HighlightKind::Tag),
    ("text.literal", HighlightKind::String),
    ("text.title", HighlightKind::Heading),
    ("text.uri", HighlightKind::Link),
    ("type", HighlightKind::Type),
    ("variable.builtin", HighlightKind::BuiltinVariable),
    ("variable.parameter", HighlightKind::Parameter),
];

/// A highlighted stretch of the source, as byte offsets into it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HighlightSpan {
    pub range: Range<usize>,
    pub kind: HighlightKind,
}

/// A highlighted stretch within one line, as byte offsets into that line
/// (without its line ending).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineSpan {
    pub range: Range<usize>,
    pub kind: HighlightKind,
}

/// All languages' highlighting setups, each built the first time it's
/// needed. Share one per app (it's `Sync`, so background threads can use it).
pub struct SyntaxSet {
    /// One slot per entry of [`LANGUAGES`], in the same order. `None` inside
    /// means building that language failed (logged once).
    configs: Vec<OnceLock<Option<HighlightConfiguration>>>,
}

impl Default for SyntaxSet {
    fn default() -> Self {
        Self::new()
    }
}

impl SyntaxSet {
    /// An empty cache; nothing is built until used.
    pub fn new() -> Self {
        Self {
            configs: LANGUAGES.iter().map(|_| OnceLock::new()).collect(),
        }
    }

    /// The (cached) highlighting setup for `language`.
    fn config(&self, language: &LanguageSpec) -> Option<&HighlightConfiguration> {
        let index = LANGUAGES
            .iter()
            .position(|candidate| candidate.name == language.name)?;
        self.configs[index]
            .get_or_init(|| match build_config(language) {
                Ok(config) => Some(config),
                Err(error) => {
                    log::error!(
                        "syntax highlighting for {} unavailable: {error}",
                        language.name
                    );
                    None
                }
            })
            .as_ref()
    }

    /// Highlights `source` as `language`. Returns no spans if the file is
    /// too large or the language can't be set up.
    pub fn highlight(&self, language: &LanguageSpec, source: &str) -> Vec<HighlightSpan> {
        if let Grammar::Zim = language.grammar {
            if source.len() > MAX_HIGHLIGHT_BYTES {
                return Vec::new();
            }
            return crate::zim::highlight(source);
        }
        if let Grammar::Asm = language.grammar {
            if source.len() > MAX_HIGHLIGHT_BYTES {
                return Vec::new();
            }
            return crate::asm::highlight(source);
        }
        if let Grammar::Log = language.grammar {
            if source.len() > MAX_LOG_HIGHLIGHT_BYTES {
                return Vec::new();
            }
            return crate::log::highlight(source);
        }
        if let Grammar::Patterns(syntax) = language.grammar {
            return crate::more::highlight(syntax, source);
        }
        if source.len() > MAX_HIGHLIGHT_BYTES {
            return Vec::new();
        }
        let Some(config) = self.config(language) else {
            return Vec::new();
        };

        let mut highlighter = Highlighter::new();
        // Embedded languages (e.g. Bash inside BitBake) are looked up by name.
        let injection = |name: &str| {
            let language = by_name(name).filter(|language| matches!(language.grammar, Grammar::TreeSitter(_)))?;
            self.config(language)
        };
        let events = match highlighter.highlight(config, source.as_bytes(), None, None, injection) {
            Ok(events) => events,
            Err(error) => {
                log::warn!("highlighting failed: {error}");
                return Vec::new();
            }
        };

        // Events are nested: start kind, text, end kind. The innermost
        // active kind colours each piece of text.
        let mut spans: Vec<HighlightSpan> = Vec::new();
        let mut active: Vec<HighlightKind> = Vec::new();
        for event in events {
            match event {
                Ok(HighlightEvent::HighlightStart(highlight)) => {
                    active.push(CAPTURE_KINDS[highlight.0].1);
                }
                Ok(HighlightEvent::HighlightEnd) => {
                    active.pop();
                }
                Ok(HighlightEvent::Source { start, end }) => {
                    let Some(&kind) = active.last() else { continue };
                    // Merge with the previous span if it continues it.
                    match spans.last_mut() {
                        Some(last) if last.kind == kind && last.range.end == start => {
                            last.range.end = end;
                        }
                        _ => spans.push(HighlightSpan {
                            range: start..end,
                            kind,
                        }),
                    }
                }
                Err(error) => {
                    log::warn!("highlighting stopped early: {error}");
                    break;
                }
            }
        }
        spans
    }
}

/// Builds a language's highlighting setup from its grammar and queries.
fn build_config(language: &LanguageSpec) -> Result<HighlightConfiguration, String> {
    let Grammar::TreeSitter(grammar) = language.grammar else {
        return Err("not a tree-sitter language".into());
    };
    let highlights = language.highlights.join("\n");
    let mut config = HighlightConfiguration::new(
        grammar.into(),
        language.name,
        &highlights,
        language.injections,
        "", // Locals queries (scope tracking) aren't needed for colouring.
    )
    .map_err(|error| error.to_string())?;
    let names: Vec<&str> = CAPTURE_KINDS.iter().map(|(name, _)| *name).collect();
    config.configure(&names);
    Ok(config)
}

/// Splits whole-text spans into per-line spans, for drawing line by line.
///
/// Returns one entry per line of `source` (as split by `\n`); offsets in
/// each [`LineSpan`] are relative to the start of its line, and a trailing
/// `\r` is treated as part of the line ending.
pub fn spans_by_line(source: &str, spans: &[HighlightSpan]) -> Vec<Vec<LineSpan>> {
    // Byte range of each line's content (without "\n" or "\r\n").
    let mut lines: Vec<Range<usize>> = Vec::new();
    let mut start = 0;
    for (index, byte) in source.bytes().enumerate() {
        if byte == b'\n' {
            let end = if index > start && source.as_bytes()[index - 1] == b'\r' {
                index - 1
            } else {
                index
            };
            lines.push(start..end);
            start = index + 1;
        }
    }
    lines.push(start..source.len());

    let mut result: Vec<Vec<LineSpan>> = vec![Vec::new(); lines.len()];
    // Spans come in order, so the first line to look at only moves forward.
    let mut first_line = 0;
    for span in spans {
        // Skip lines that end before this span starts.
        while first_line < lines.len() && lines[first_line].end < span.range.start {
            first_line += 1;
        }
        // A span can cover several lines (e.g. a block comment): add the
        // part that falls on each line it touches.
        let mut line = first_line;
        while line < lines.len() && lines[line].start < span.range.end {
            let bounds = &lines[line];
            let from = span.range.start.max(bounds.start);
            let to = span.range.end.min(bounds.end);
            if from < to {
                result[line].push(LineSpan {
                    range: from - bounds.start..to - bounds.start,
                    kind: span.kind,
                });
            }
            line += 1;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::languages::by_name;

    /// The kinds covering `needle` in `source`, for readable assertions.
    fn kind_of(spans: &[HighlightSpan], source: &str, needle: &str) -> Option<HighlightKind> {
        let start = source.find(needle)?;
        spans
            .iter()
            .find(|span| span.range.start <= start && start < span.range.end)
            .map(|span| span.kind)
    }

    #[test]
    fn big_logs_are_highlighted_but_not_big_code() {
        let set = SyntaxSet::new();
        let line = "Dec 18 02:31:37.199116 box unit[1]: request failed\n";
        let log = line.repeat(MAX_HIGHLIGHT_BYTES / line.len() + 1);
        let spans = set.highlight(by_name("log").unwrap(), &log);
        assert_eq!(kind_of(&spans, &log, "request"), Some(HighlightKind::LogError));
        let code = "fn a() {}\n".repeat(MAX_HIGHLIGHT_BYTES / 10 + 1);
        assert!(set.highlight(by_name("rust").unwrap(), &code).is_empty());
        let huge = " ".repeat(MAX_LOG_HIGHLIGHT_BYTES + 1);
        assert!(set.highlight(by_name("log").unwrap(), &huge).is_empty());
    }

    #[test]
    fn every_language_builds() {
        let syntax = SyntaxSet::new();
        // (Logs have no tree-sitter grammar.)
        for language in LANGUAGES.iter().filter(|language| matches!(language.grammar, Grammar::TreeSitter(_))) {
            assert!(
                syntax.config(language).is_some(),
                "{} failed to build",
                language.name
            );
        }
    }

    #[test]
    fn rust_keywords_and_strings() {
        let syntax = SyntaxSet::new();
        let source = "fn main() { let s = \"hi\"; }";
        let spans = syntax.highlight(by_name("rust").unwrap(), source);
        assert_eq!(kind_of(&spans, source, "fn"), Some(HighlightKind::Keyword));
        assert_eq!(
            kind_of(&spans, source, "\"hi\""),
            Some(HighlightKind::String)
        );
    }

    #[test]
    fn bash_scripts() {
        let syntax = SyntaxSet::new();
        let source = "#!/bin/bash\nset -e\nlocal n=5\nif [[ -f \"$HOME/a\" ]] || [ $# -gt 1 ]; then\n  echo \"hi ${name}\" 'raw' $1\n  exit 3\nfi\n";
        let spans = syntax.highlight(by_name("bash").unwrap(), source);
        for (needle, kind) in [
            ("#!/bin", HighlightKind::Comment),
            ("set", HighlightKind::Keyword),
            ("local", HighlightKind::Keyword),
            ("if", HighlightKind::Keyword),
            ("-f", HighlightKind::Operator),
            ("HOME", HighlightKind::Property),
            ("/a", HighlightKind::String),
            ("||", HighlightKind::Operator),
            ("# -gt", HighlightKind::BuiltinVariable),
            ("-gt", HighlightKind::Operator),
            ("echo", HighlightKind::Function),
            ("name}", HighlightKind::Property),
            ("'raw'", HighlightKind::String),
            ("1\n  exit", HighlightKind::BuiltinVariable),
            ("exit", HighlightKind::Keyword),
            ("3", HighlightKind::Number),
        ] {
            assert_eq!(kind_of(&spans, source, needle), Some(kind), "{needle}");
        }
    }

    #[test]
    fn code_in_markdown() {
        let syntax = SyntaxSet::new();
        let source = "# Title\n\n```sh\nif true; then ls; fi\n```\n\n```java\nint a;\n```\n";
        let spans = syntax.highlight(by_name("markdown").unwrap(), source);
        assert_eq!(kind_of(&spans, source, "if true"), Some(HighlightKind::Keyword));
    }

    #[test]
    fn bitbake_recipe_and_embedded_shell() {
        let syntax = SyntaxSet::new();
        let source = "SUMMARY = \"Hello\"\ninherit cmake\n\ndo_install() {\n    install -d ${D}${bindir}\n}\n";
        let spans = syntax.highlight(by_name("bitbake").unwrap(), source);
        assert_eq!(
            kind_of(&spans, source, "\"Hello\""),
            Some(HighlightKind::String)
        );
        assert_eq!(
            kind_of(&spans, source, "inherit"),
            Some(HighlightKind::Keyword)
        );
        // Something inside the shell task is highlighted too (by Bash).
        let body = source.find("install -d").unwrap();
        assert!(spans.iter().any(|span| span.range.start >= body));
    }

    #[test]
    fn device_tree_nodes_properties_and_values() {
        let syntax = SyntaxSet::new();
        let source = "/dts-v1/;\n#include \"soc.dtsi\"\n/ {\n\tuart0: serial@4000 {\n\t\tcompatible = \"ns16550a\";\n\t\treg = <0x4000 0x100>;\n\t\tclocks = <&clk>;\n\t};\n};\n";
        let spans = syntax.highlight(by_name("devicetree").unwrap(), source);
        let kind = |needle| kind_of(&spans, source, needle);
        assert_eq!(kind("/dts-v1/"), Some(HighlightKind::Keyword));
        assert_eq!(kind("\"ns16550a\""), Some(HighlightKind::String));
        assert_eq!(kind("0x4000"), Some(HighlightKind::Number));
        assert_eq!(kind("compatible"), Some(HighlightKind::Property));
        assert_eq!(kind("uart0"), Some(HighlightKind::Label));
        assert_eq!(kind("serial"), Some(HighlightKind::Type));
        assert!(kind("&clk").is_some(), "references are coloured");
    }

    #[test]
    fn diff_lines_are_added_or_removed() {
        let syntax = SyntaxSet::new();
        let source = "--- a/x\n+++ b/x\n@@ -1 +1 @@\n-old\n+new\n";
        let spans = syntax.highlight(by_name("diff").unwrap(), source);
        assert_eq!(
            kind_of(&spans, source, "-old"),
            Some(HighlightKind::DiffRemoved)
        );
        assert_eq!(
            kind_of(&spans, source, "+new"),
            Some(HighlightKind::DiffAdded)
        );
    }

    #[test]
    fn spans_are_split_per_line() {
        let source = "ab\r\ncd\nef";
        // Bytes: a0 b1 \r2 \n3 c4 d5 \n6 e7 f8. One span from "b" to "e"
        // (inclusive), crossing two line breaks.
        let spans = [HighlightSpan {
            range: 1..8,
            kind: HighlightKind::Comment,
        }];
        let lines = spans_by_line(source, &spans);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0][0].range, 1..2); // "b"
        assert_eq!(lines[1][0].range, 0..2); // "cd"
        assert_eq!(lines[2][0].range, 0..1); // "e"
    }
}
