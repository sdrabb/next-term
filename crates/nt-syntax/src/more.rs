//! The languages without a tree-sitter grammar here: Java, C#, PHP, Ruby,
//! Swift, Kotlin, Lua, Perl, SQL, Dockerfiles and some 150 more, from the
//! Sublime Text definitions `bat` uses (the `two-face` crate).
//!
//! These read a file line by line with patterns: slower than parsing, so
//! only files up to [`MAX_BYTES`] are coloured. They label text with *scopes*
//! like `string.quoted.double.java`, which [`kind_of_scope`] maps onto our
//! [`HighlightKind`]s, once for every language.

use std::collections::HashMap;
use std::sync::LazyLock;

use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};

use crate::highlight::{HighlightKind, HighlightSpan};
use crate::languages::{Grammar, LANGUAGES, LanguageSpec};

/// Bigger files are shown plain.
const MAX_BYTES: usize = 1024 * 1024;
/// So are longer lines (minified code), which patterns are very slow on.
const MAX_LINE: usize = 10_000;

/// Loading takes a couple of milliseconds, the first time it's needed.
static DEFINITIONS: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

/// Not languages, or handled by `languages.rs`.
const LEFT_OUT: &[&str] = &[
    "Plain Text", "Highlight non-printables", "Command Help", "log", "syslog", "dir", "NAnt Build File",
    "Bourne Again Shell (bash)", "Makefile", "C++",
];

/// Extensions these definitions claim that usually mean something else.
const NOT_THEIRS: &[&str] =
    &["1", "2", "3", "4", "5", "6", "7", "8", "9", "build", "cgi", "conf", "help", "l", "tab", "wks"];

/// Their languages, named in lower case ("java", "c#").
static LANGUAGES_OF_IT: LazyLock<Vec<LanguageSpec>> = LazyLock::new(|| {
    DEFINITIONS
        .syntaxes()
        .iter()
        .filter(|syntax| !syntax.hidden && !LEFT_OUT.contains(&syntax.name.as_str()))
        .map(|syntax| LanguageSpec {
            // Made once, and kept as long as the program runs.
            name: syntax.name.to_lowercase().leak(),
            grammar: Grammar::Patterns(syntax),
            highlights: &[],
            injections: "",
        })
        .collect()
});

/// The language called `name` (in lower case).
pub(crate) fn by_name(name: &str) -> Option<&'static LanguageSpec> {
    LANGUAGES_OF_IT.iter().find(|language| language.name == name)
}

/// The language of files called `file_name`: by all of it (`Gemfile`), or by
/// what follows a dot, the longest first (`html.erb`, then `erb`).
pub(crate) fn by_file_name(file_name: &str) -> Option<&'static LanguageSpec> {
    let after_dots = file_name.match_indices('.').map(|(at, _)| &file_name[at + 1..]);
    std::iter::once(file_name).chain(after_dots).filter(|part| !NOT_THEIRS.contains(part)).find_map(|part| {
        let find = |same: &dyn Fn(&str) -> bool| {
            LANGUAGES_OF_IT.iter().find(|language| match language.grammar {
                Grammar::Patterns(syntax) => syntax.file_extensions.iter().any(|extension| same(extension)),
                _ => false,
            })
        };
        let found = find(&|extension| extension == part).or_else(|| find(&|extension| extension.eq_ignore_ascii_case(part)))?;
        // The same language, if there's a grammar for it.
        Some(LANGUAGES.iter().find(|language| language.name == found.name).unwrap_or(found))
    })
}

/// Highlights `source` with these patterns.
pub(crate) fn highlight(syntax: &SyntaxReference, source: &str) -> Vec<HighlightSpan> {
    if source.len() > MAX_BYTES {
        return Vec::new();
    }
    let mut state = ParseState::new(syntax);
    let mut scopes = ScopeStack::new();
    // Each scope's kind, looked up once: it's made from its name.
    let mut kinds: HashMap<Scope, Look> = HashMap::new();
    let mut spans: Vec<HighlightSpan> = Vec::new();
    let mut line_start = 0;
    for line in source.split_inclusive('\n') {
        let start = line_start;
        line_start += line.len();
        if line.len() > MAX_LINE {
            continue;
        }
        let changes = match state.parse_line(line, &DEFINITIONS) {
            Ok(changes) => changes,
            Err(error) => {
                log::warn!("highlighting stopped early: {error}");
                break;
            }
        };
        let mut from = 0;
        let end = [(line.len(), None)];
        for (at, change) in changes.iter().map(|(at, change)| (*at, Some(change))).chain(end) {
            if at > from {
                if let Some(kind) = kind_of(&scopes, &mut kinds) {
                    match spans.last_mut() {
                        Some(last) if last.kind == kind && last.range.end == start + from => last.range.end = start + at,
                        _ => spans.push(HighlightSpan { range: start + from..start + at, kind }),
                    }
                }
                from = at;
            }
            if let Some(change) = change
                && scopes.apply(change).is_err()
            {
                return spans;
            }
        }
    }
    spans
}

/// What a scope says about how its text looks.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Look {
    Kind(HighlightKind),
    /// As plain text, whatever it's in: code inside a string.
    Plain,
    /// Nothing: as what it's in.
    AsAround,
}

/// The innermost scope that says something decides.
fn kind_of(scopes: &ScopeStack, kinds: &mut HashMap<Scope, Look>) -> Option<HighlightKind> {
    for scope in scopes.as_slice().iter().rev() {
        match *kinds.entry(*scope).or_insert_with(|| look_of_scope(&scope.build_string())) {
            Look::Kind(kind) => return Some(kind),
            Look::Plain => return None,
            Look::AsAround => {}
        }
    }
    None
}

/// Scopes and what they mean: the first that begins the name.
const SCOPES: &[(&str, Look)] = {
    use HighlightKind::*;
    use Look::{AsAround, Kind, Plain};
    &[
        ("comment", Kind(Comment)),
        ("constant.character.escape", Kind(Escape)),
        ("constant.numeric", Kind(Number)),
        ("constant", Kind(Constant)),
        ("entity.name.class", Kind(Type)),
        ("entity.name.constant", Kind(Constant)),
        ("entity.name.enum", Kind(Type)),
        ("entity.name.interface", Kind(Type)),
        ("entity.name.label", Kind(Label)),
        ("entity.name.namespace", Kind(Module)),
        ("entity.name.package", Kind(Module)),
        ("entity.name.section", Kind(Heading)),
        ("entity.name.struct", Kind(Type)),
        ("entity.name.tag", Kind(Tag)),
        ("entity.name.trait", Kind(Type)),
        ("entity.name.type", Kind(Type)),
        ("entity.name", Kind(Function)),
        ("entity.other.attribute-name", Kind(Attribute)),
        ("entity.other.inherited-class", Kind(Type)),
        ("keyword.operator", Kind(Operator)),
        ("keyword", Kind(Keyword)),
        ("markup.deleted", Kind(DiffRemoved)),
        ("markup.heading", Kind(Heading)),
        ("markup.inserted", Kind(DiffAdded)),
        ("markup.raw", Kind(String)),
        ("markup.underline.link", Kind(Link)),
        ("meta.embedded", Plain),
        ("meta.interpolation", Plain),
        ("punctuation.accessor", Kind(Punctuation)),
        ("punctuation.section", Kind(Punctuation)),
        ("punctuation.separator", Kind(Punctuation)),
        ("punctuation.terminator", Kind(Punctuation)),
        // A string's quotes, a comment's marker, a tag's brackets.
        ("punctuation", AsAround),
        ("source", Plain),
        ("storage", Kind(Keyword)),
        ("string.regexp", Kind(StringSpecial)),
        ("string", Kind(String)),
        ("support.class", Kind(Type)),
        ("support.constant", Kind(Constant)),
        ("support.function", Kind(Function)),
        ("support.type.property-name", Kind(Property)),
        ("support.type", Kind(Type)),
        ("support.variable", Kind(BuiltinVariable)),
        ("variable.annotation", Kind(Attribute)),
        ("variable.function", Kind(Function)),
        ("variable.language", Kind(BuiltinVariable)),
        ("variable.other.constant", Kind(Constant)),
        ("variable.parameter", Kind(Parameter)),
        ("variable", Kind(Property)),
    ]
};

fn look_of_scope(name: &str) -> Look {
    let begins = |start: &str| name.strip_prefix(start).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'));
    SCOPES.iter().find(|(start, _)| begins(start)).map_or(Look::AsAround, |(_, look)| *look)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{detect, languages};
    use std::path::Path;

    #[test]
    fn scopes_have_kinds() {
        assert_eq!(look_of_scope("string.quoted.double.java"), Look::Kind(HighlightKind::String));
        assert_eq!(look_of_scope("entity.name.function.php"), Look::Kind(HighlightKind::Function));
        assert_eq!(look_of_scope("stringy.thing"), Look::AsAround);
        assert_eq!(look_of_scope("meta.block.c"), Look::AsAround);
    }

    /// A bit of many languages: each finds its comment, string and keyword.
    #[test]
    fn many_languages_are_coloured() {
        use HighlightKind::{Comment, Function, Keyword, String as Text, Tag};
        let set = crate::SyntaxSet::new();
        for (file, source, expected) in [
            ("A.java", "// c\npublic class A { String s = \"x\"; }\n", vec![("// c", Comment), ("public", Keyword), ("\"x\"", Text)]),
            ("a.cs", "// c\nusing System;\nvar s = \"x\";\n", vec![("// c", Comment), ("using", Keyword), ("\"x\"", Text)]),
            ("a.php", "<?php\n// c\nfunction f() { return 'x'; }\n", vec![("// c", Comment), ("return", Keyword), ("'x'", Text)]),
            ("a.rb", "# c\ndef f\n  'x'\nend\n", vec![("# c", Comment), ("def", Keyword), ("'x'", Text)]),
            ("a.swift", "// c\nfunc f() { let s = \"x\" }\n", vec![("// c", Comment), ("let", Keyword), ("\"x\"", Text)]),
            ("a.kt", "// c\nfun f() { val s = \"x\" }\n", vec![("// c", Comment), ("val", Keyword), ("\"x\"", Text)]),
            ("a.lua", "-- c\nlocal s = \"x\"\n", vec![("-- c", Comment), ("local", Keyword), ("\"x\"", Text)]),
            ("a.pl", "# c\nmy $s = 'x';\n", vec![("# c", Comment), ("my", Keyword), ("'x'", Text)]),
            ("a.sql", "-- c\nSELECT 'x' FROM t;\n", vec![("-- c", Comment), ("SELECT", Keyword), ("'x'", Text)]),
            ("a.hs", "-- c\nmodule A where\ns = \"x\"\n", vec![("-- c", Comment), ("where", Keyword), ("\"x\"", Text)]),
            ("a.zig", "// c\nconst s = \"x\";\n", vec![("// c", Comment), ("const", Keyword), ("\"x\"", Text)]),
            ("Dockerfile", "# c\nFROM debian\nCMD [\"x\"]\n", vec![("# c", Comment), ("FROM", Keyword), ("\"x\"", Text)]),
            ("a.tf", "# c\nresource \"x\" \"y\" {}\n", vec![("# c", Comment)]),
            ("a.xml", "<!-- c -->\n<a b=\"x\"/>\n", vec![("<!-- c", Comment), ("a b", Tag), ("\"x\"", Text)]),
            ("a.fish", "# c\nfunction f\n  echo 'x'\nend\n", vec![("# c", Comment), ("function", Keyword), ("'x'", Text)]),
            ("a.awk", "# c\n{ print \"x\" }\n", vec![("# c", Comment), ("\"x\"", Text)]),
            ("a.proto", "// c\nmessage A {}\nimport \"x\";\n", vec![("// c", Comment), ("message", Keyword), ("\"x\"", Text)]),
            ("a.ps1", "# c\nfunction Get-A { return \"x\" }\n", vec![("# c", Comment), ("return", Keyword), ("\"x\"", Text)]),
            ("a.S", "# c\nstart: nop\nx:\n  mov r0, #1\n", vec![("# c", Comment), ("mov", Function)]),
            ("Kconfig", "# c\nconfig USB\n\tbool \"x\"\n", vec![("# c", Comment), ("config", Keyword), ("\"x\"", Text)]),
            ("link.ld", "/* c */\nENTRY(start)\n", vec![("/* c", Comment)]),
        ] {
            let language = detect(Path::new(file)).unwrap_or_else(|| panic!("{file} isn't recognised"));
            let spans = set.highlight(language, source);
            for (needle, kind) in expected {
                let at = source.find(needle).unwrap();
                let found = spans.iter().find(|span| span.range.contains(&at)).map(|span| span.kind);
                assert_eq!(found, Some(kind), "{needle:?} in {file} ({}): {spans:?}", language.name);
            }
        }
    }

    #[test]
    fn every_definition_works() {
        let source = "# a \"b\" 'c' // d\nif (x) { return 1; }\n<a href=\"b\">\n\u{e9}\u{4e2d}\n";
        for language in LANGUAGES_OF_IT.iter() {
            let Grammar::Patterns(syntax) = language.grammar else { unreachable!() };
            let mut end = 0;
            for span in highlight(syntax, source) {
                assert!(span.range.start >= end && source.get(span.range.clone()).is_some(), "{}", language.name);
                end = span.range.end;
            }
        }
        assert!(LANGUAGES_OF_IT.len() > 150);
        assert!(languages::by_name("java").is_some());
    }

    #[test]
    fn long_lines_and_big_files_are_left() {
        let java = by_name("java").unwrap();
        let Grammar::Patterns(syntax) = java.grammar else { unreachable!() };
        let source = format!("int a;{}\nint b;\n", " ".repeat(MAX_LINE));
        assert!(highlight(syntax, &source).iter().all(|span| span.range.start > MAX_LINE));
        assert!(highlight(syntax, &"int a;\n".repeat(MAX_BYTES / 7 + 1)).is_empty());
    }
}
