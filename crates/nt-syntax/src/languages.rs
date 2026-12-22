//! The languages next-term can highlight, and how to recognise them.
//!
//! Each [`LanguageSpec`] bundles a tree-sitter grammar with its queries:
//! - *highlights*: which syntax nodes are keywords, strings, ...;
//! - *injections*: where another language is embedded (e.g. the shell code
//!   inside a BitBake task, highlighted as Bash).
//!
//! [`detect`] picks a language from a file's name, and [`detect_with_text`]
//! from its first lines too: a script often has no extension, only
//! `#!/bin/bash` at the top. Yocto files get special
//! care: `.bb`, `.bbappend`, `.bbclass` and `.inc` are BitBake, and so are
//! `.conf` files inside a `conf/` folder (`local.conf`, `layer.conf`,
//! machine and distro configs), which share BitBake's syntax.

use std::path::Path;

use tree_sitter_language::LanguageFn;

/// A language: its grammar and highlighting queries.
pub struct LanguageSpec {
    /// Short name, e.g. "rust". Also used to resolve injections.
    pub name: &'static str,
    /// The grammar.
    pub(crate) grammar: Grammar,
    /// Highlight queries, joined in order (some languages build on others,
    /// e.g. C++ on C).
    pub(crate) highlights: &'static [&'static str],
    /// Injection query: where other languages are embedded.
    pub(crate) injections: &'static str,
}

/// How a language is parsed.
pub(crate) enum Grammar {
    /// A tree-sitter grammar, with the spec's queries.
    TreeSitter(LanguageFn),
    /// Logs: line by line, with patterns (see `log.rs`).
    Log,
    /// Assembly (see `asm.rs`).
    Asm,
    /// Zim wiki pages (see `zim.rs`).
    Zim,
    /// Line by line, with patterns: every other language (see `more.rs`).
    Patterns(&'static syntect::parsing::SyntaxReference),
}

impl std::fmt::Debug for LanguageSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LanguageSpec")
            .field("name", &self.name)
            .finish()
    }
}

// The vendored BitBake grammar, compiled by build.rs.
unsafe extern "C" {
    fn tree_sitter_bitbake() -> *const ();
}

/// SAFETY: `tree_sitter_bitbake` is the grammar's generated entry point and
/// returns a pointer to a static `TSLanguage`, as `LanguageFn` requires.
const BITBAKE: LanguageFn = unsafe { LanguageFn::from_raw(tree_sitter_bitbake) };

/// Our own highlight rules for diff/patch files: the grammar's default
/// rules colour removed lines like keywords; we want red and green.
const DIFF_HIGHLIGHTS: &str = include_str!("../queries/diff-highlights.scm");

/// Our rules for device tree files: the grammar's own, adjusted (see the
/// file's header for what changed and why).
const DEVICETREE_HIGHLIGHTS: &str = include_str!("../queries/devicetree-highlights.scm");

/// Our additions to the Bash grammar's rules.
const BASH_HIGHLIGHTS: &str = include_str!("../queries/bash-highlights.scm");

/// The languages with a grammar (`more.rs` has the others). Order matters
/// only for readability.
pub static LANGUAGES: &[LanguageSpec] = &[
    LanguageSpec {
        // Assembly, for any processor: .s, .S.
        name: "asm",
        grammar: Grammar::Asm,
        highlights: &[],
        injections: "",
    },
    LanguageSpec {
        name: "bash",
        grammar: Grammar::TreeSitter(tree_sitter_bash::LANGUAGE),
        highlights: &[tree_sitter_bash::HIGHLIGHT_QUERY, BASH_HIGHLIGHTS],
        injections: "",
    },
    LanguageSpec {
        name: "bitbake",
        grammar: Grammar::TreeSitter(BITBAKE),
        highlights: &[include_str!(
            "../vendor/tree-sitter-bitbake/queries/highlights.scm"
        )],
        injections: include_str!("../vendor/tree-sitter-bitbake/queries/injections.scm"),
    },
    LanguageSpec {
        name: "c",
        grammar: Grammar::TreeSitter(tree_sitter_c::LANGUAGE),
        highlights: &[tree_sitter_c::HIGHLIGHT_QUERY],
        injections: "",
    },
    LanguageSpec {
        name: "cmake",
        grammar: Grammar::TreeSitter(tree_sitter_cmake::LANGUAGE),
        highlights: &[tree_sitter_cmake::HIGHLIGHTS_QUERY],
        injections: "",
    },
    LanguageSpec {
        name: "cpp",
        grammar: Grammar::TreeSitter(tree_sitter_cpp::LANGUAGE),
        // C++ rules first, then the C rules it builds on.
        highlights: &[
            tree_sitter_cpp::HIGHLIGHT_QUERY,
            tree_sitter_c::HIGHLIGHT_QUERY,
        ],
        injections: "",
    },
    LanguageSpec {
        name: "css",
        grammar: Grammar::TreeSitter(tree_sitter_css::LANGUAGE),
        highlights: &[tree_sitter_css::HIGHLIGHTS_QUERY],
        injections: "",
    },
    LanguageSpec {
        // Linux / Zephyr / U-Boot device trees: .dts, .dtsi, .overlay.
        name: "devicetree",
        grammar: Grammar::TreeSitter(tree_sitter_devicetree::LANGUAGE),
        highlights: &[DEVICETREE_HIGHLIGHTS],
        injections: "",
    },
    LanguageSpec {
        name: "diff",
        grammar: Grammar::TreeSitter(tree_sitter_diff::LANGUAGE),
        highlights: &[DIFF_HIGHLIGHTS],
        injections: "",
    },
    LanguageSpec {
        name: "go",
        grammar: Grammar::TreeSitter(tree_sitter_go::LANGUAGE),
        highlights: &[tree_sitter_go::HIGHLIGHTS_QUERY],
        injections: "",
    },
    LanguageSpec {
        name: "html",
        grammar: Grammar::TreeSitter(tree_sitter_html::LANGUAGE),
        highlights: &[tree_sitter_html::HIGHLIGHTS_QUERY],
        injections: tree_sitter_html::INJECTIONS_QUERY,
    },
    LanguageSpec {
        name: "javascript",
        grammar: Grammar::TreeSitter(tree_sitter_javascript::LANGUAGE),
        highlights: &[
            tree_sitter_javascript::HIGHLIGHT_QUERY,
            tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
        ],
        injections: tree_sitter_javascript::INJECTIONS_QUERY,
    },
    LanguageSpec {
        name: "json",
        grammar: Grammar::TreeSitter(tree_sitter_json::LANGUAGE),
        highlights: &[tree_sitter_json::HIGHLIGHTS_QUERY],
        injections: "",
    },
    LanguageSpec {
        // journalctl output, syslog, dmesg, BitBake and other logs.
        name: "log",
        grammar: Grammar::Log,
        highlights: &[],
        injections: "",
    },
    LanguageSpec {
        // The pages of a Zim notebook.
        name: "zim",
        grammar: Grammar::Zim,
        highlights: &[],
        injections: "",
    },
    LanguageSpec {
        // Linux, U-Boot and Zephyr configuration menus.
        name: "kconfig",
        grammar: Grammar::TreeSitter(tree_sitter_kconfig::LANGUAGE),
        highlights: &[tree_sitter_kconfig::HIGHLIGHTS_QUERY],
        injections: "",
    },
    LanguageSpec {
        name: "make",
        grammar: Grammar::TreeSitter(tree_sitter_make::LANGUAGE),
        highlights: &[tree_sitter_make::HIGHLIGHTS_QUERY],
        injections: "",
    },
    LanguageSpec {
        name: "markdown",
        grammar: Grammar::TreeSitter(tree_sitter_md::LANGUAGE),
        highlights: &[tree_sitter_md::HIGHLIGHT_QUERY_BLOCK],
        // The code in ``` blocks, as its language.
        injections: tree_sitter_md::INJECTION_QUERY_BLOCK,
    },
    LanguageSpec {
        name: "powershell",
        grammar: Grammar::TreeSitter(tree_sitter_powershell::LANGUAGE),
        highlights: &[tree_sitter_powershell::HIGHLIGHTS_QUERY],
        injections: "",
    },
    LanguageSpec {
        name: "python",
        grammar: Grammar::TreeSitter(tree_sitter_python::LANGUAGE),
        highlights: &[tree_sitter_python::HIGHLIGHTS_QUERY],
        injections: "",
    },
    LanguageSpec {
        name: "rust",
        grammar: Grammar::TreeSitter(tree_sitter_rust::LANGUAGE),
        highlights: &[tree_sitter_rust::HIGHLIGHTS_QUERY],
        injections: tree_sitter_rust::INJECTIONS_QUERY,
    },
    LanguageSpec {
        name: "toml",
        grammar: Grammar::TreeSitter(tree_sitter_toml_ng::LANGUAGE),
        highlights: &[tree_sitter_toml_ng::HIGHLIGHTS_QUERY],
        injections: "",
    },
    LanguageSpec {
        name: "typescript",
        grammar: Grammar::TreeSitter(tree_sitter_typescript::LANGUAGE_TYPESCRIPT),
        // TypeScript builds on JavaScript.
        highlights: &[
            tree_sitter_typescript::HIGHLIGHTS_QUERY,
            tree_sitter_javascript::HIGHLIGHT_QUERY,
        ],
        injections: "",
    },
    LanguageSpec {
        name: "tsx",
        grammar: Grammar::TreeSitter(tree_sitter_typescript::LANGUAGE_TSX),
        highlights: &[
            tree_sitter_typescript::HIGHLIGHTS_QUERY,
            tree_sitter_javascript::HIGHLIGHT_QUERY,
            tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
        ],
        injections: "",
    },
    LanguageSpec {
        name: "yaml",
        grammar: Grammar::TreeSitter(tree_sitter_yaml::LANGUAGE),
        highlights: &[tree_sitter_yaml::HIGHLIGHTS_QUERY],
        injections: "",
    },
];

/// The language called `name`. Also accepts common aliases, because
/// injection queries name languages in different ways ("sh", "shell", ...).
pub fn by_name(name: &str) -> Option<&'static LanguageSpec> {
    let name = name.to_ascii_lowercase();
    let canonical = match name.as_str() {
        "sh" | "shell" | "zsh" | "ksh" | "dash" | "ash" | "shell-script" | "console" => "bash",
        "js" | "jsx" | "node" => "javascript",
        "ts" => "typescript",
        "py" | "python3" => "python",
        "c++" => "cpp",
        "md" => "markdown",
        "yml" => "yaml",
        "makefile" | "gnumake" => "make",
        "bb" => "bitbake",
        "dts" | "dtsi" | "dt" => "devicetree",
        "journal" | "journalctl" | "syslog" => "log",
        "ps1" | "pwsh" => "powershell",
        "assembly" | "gas" => "asm",
        "csharp" | "cs" => "c#",
        "fsharp" => "f#",
        "docker" | "containerfile" => "dockerfile",
        "rb" => "ruby",
        "kt" => "kotlin",
        "hcl" | "tf" => "terraform",
        "vim" => "viml",
        "tex" => "latex",
        "dosini" | "systemd" | "cfg" => "ini",
        "objc" => "objective-c",
        "proto" => "protocol buffer",
        "elisp" | "emacs-lisp" | "scheme" => "lisp",
        other => other,
    };
    LANGUAGES.iter().find(|language| language.name == canonical).or_else(|| crate::more::by_name(canonical))
}

/// Picks the language for a file from its name, or `None` for plain text.
pub fn detect(path: &Path) -> Option<&'static LanguageSpec> {
    let file_name = path.file_name()?.to_str()?;

    // Files recognised by their whole name.
    let starts = |start: &str| file_name.starts_with(start);
    let by_file_name = match file_name {
        "Makefile" | "makefile" | "GNUmakefile" | "Kbuild" | "justfile" | "Justfile" => Some("make"),
        _ if starts("Makefile.") || starts("Kbuild.") => Some("make"),
        "CMakeLists.txt" => Some("cmake"),
        "Cargo.lock" => Some("toml"),
        ".bashrc" | ".bash_profile" | ".bash_aliases" | ".bash_login" | ".bash_logout" | ".profile" | ".zshrc"
        | ".zprofile" | ".zshenv" | ".zlogin" | ".kshrc" | ".xinitrc" | ".xprofile" | "bashrc" | "bash.bashrc"
        | "profile" | "PKGBUILD" | "APKBUILD" | ".envrc" | "configure.ac" | "oe-init-build-env" => Some("bash"),
        // A Yocto SDK's.
        _ if starts("environment-setup-") => Some("bash"),
        _ if starts("Kconfig") || matches!(file_name, "Config.in" | "Config.in.host") => Some("kconfig"),
        // The kernel's settings.
        ".config" | "defconfig" => Some("ini"),
        _ if file_name.ends_with("_defconfig") => Some("ini"),
        "Containerfile" => Some("dockerfile"),
        _ if starts("Dockerfile.") || starts("Containerfile.") => Some("dockerfile"),
        // Bazel's and Meson's are close to Python.
        "BUILD" | "WORKSPACE" | "meson.build" | "meson_options.txt" => Some("python"),
        ".dockerignore" | ".npmignore" | ".prettierignore" | ".eslintignore" | ".hgignore" | ".ignore" => Some("git ignore"),
        ".babelrc" | ".eslintrc" | ".prettierrc" => Some("json"),
        "nginx.conf" => Some("nginx"),
        // System logs (/var/log), and BitBake's task logs (log.do_compile).
        "syslog" | "messages" | "dmesg" | "kern.log" | "auth.log" | "boot.log" => Some("log"),
        _ if starts("log.do_") || starts("log.task_") => Some("log"),
        // Rotated logs: app.log.1, syslog.2.
        _ if is_rotated_log(file_name) => Some("log"),
        _ => None,
    };
    if let Some(name) = by_file_name {
        return by_name(name);
    }

    let extension = path.extension().and_then(|extension| extension.to_str()).unwrap_or_default();
    let name = match extension.to_ascii_lowercase().as_str() {
        "rs" => "rust",
        "c" | "h" | "y" | "l" => "c",
        "cc" | "cpp" | "cxx" | "c++" | "hpp" | "hh" | "hxx" | "h++" | "ipp" | "inl" | "tpp" | "ino" | "cu" | "cuh" => "cpp",
        "py" | "pyi" | "pyw" => "python",
        "sh" | "bash" | "zsh" | "ksh" | "ash" | "dash" | "csh" | "tcsh" | "bats" | "ebuild" | "eclass" | "m4" => "bash",
        // An image's partitions, for Yocto's wic.
        "wks" => "bash",
        "js" | "mjs" | "cjs" | "jsx" => "javascript",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "tsx",
        "go" => "go",
        "json" | "jsonc" | "json5" | "jsonl" | "geojson" | "webmanifest" => "json",
        "toml" => "toml",
        "yml" | "yaml" => "yaml",
        "md" | "markdown" | "mdx" => "markdown",
        "html" | "htm" => "html",
        "css" => "css",
        "cmake" => "cmake",
        "mk" | "mak" => "make",
        "diff" | "patch" | "rej" => "diff",
        "log" => "log",
        "s" => "asm",
        "ps1" | "psm1" | "psd1" => "powershell",
        // A linker's script: its comments, numbers and #includes are C's.
        "ld" | "lds" => "c",
        // Device trees (Linux, U-Boot, Zephyr): sources, includes, Zephyr
        // board overlays, and compiled-then-decompiled `.dts` alike.
        "dts" | "dtsi" | "dtso" | "overlay" => "devicetree",
        // Yocto / BitBake recipes, appends, classes and include files.
        "bb" | "bbappend" | "bbclass" | "inc" => "bitbake",
        // Yocto configuration: conf/local.conf, conf/layer.conf,
        // conf/machine/*.conf, conf/distro/*.conf, ...
        "conf" if is_in_folder(path, "conf") => "bitbake",
        "conf" if is_in_folder(path, "nginx") => "nginx",
        // udev's.
        "rules" if is_in_folder(path, "rules.d") => "ini",
        "vala" | "vapi" => "c#",
        // Most others are "name = value" with # comments, as systemd's.
        "conf" | "service" | "socket" | "timer" | "mount" | "automount" | "target" | "slice" | "network" | "netdev"
        | "link" | "nmconnection" => "ini",
        "csproj" | "vbproj" | "fsproj" | "vcxproj" | "props" | "targets" | "plist" | "xsl" | "wsdl" | "qrc" | "ui"
        | "kml" | "gpx" | "urdf" | "storyboard" | "xib" => "xml",
        // Copies, and templates that another file is made from: as the
        // name says without it.
        "in" | "orig" | "bak" | "old" | "sample" | "example" | "template" | "tmpl" | "dist" => {
            return crate::more::by_file_name(file_name).or_else(|| detect(&path.with_extension("")));
        }
        _ => return crate::more::by_file_name(file_name),
    };
    by_name(name)
}

/// Picks the language from the file's name, else from its start (`text`):
/// - a script says what runs it (`#!/bin/bash`, `#!/usr/bin/env python3`);
/// - a line for Vim or Emacs names the language (`# vim: ft=sh`);
/// - a file whose lines start with times is a log (journalctl output saved
///   as `.txt`, a serial console capture, ...).
pub fn detect_with_text(path: &Path, text: &str) -> Option<&'static LanguageSpec> {
    detect(path)
        .or_else(|| by_interpreter(text))
        .or_else(|| by_modeline(text))
        .or_else(|| text.starts_with(crate::zim::CONTENT_TYPE).then(|| by_name("zim")).flatten())
        .or_else(|| {
            let start = text.trim_start().get(..5)?.to_ascii_lowercase();
            by_name(match start.as_str() {
                "<?xml" => "xml",
                "<?php" => "php",
                "<!doc" | "<html" => "html",
                _ => return None,
            })
        })
        .or_else(|| crate::log::looks_like_log(text).then(|| by_name("log")).flatten())
}

/// The language of a script, from its first line: `#!/bin/sh`,
/// `#!/usr/bin/env -S python3 -u`.
fn by_interpreter(text: &str) -> Option<&'static LanguageSpec> {
    let line = text.trim_start_matches('\u{feff}').lines().next()?.strip_prefix("#!")?;
    let program = |word: &str| word.rsplit('/').next().unwrap_or(word).to_string();
    let mut words = line.split_whitespace();
    let mut name = program(words.next()?);
    if name == "env" {
        // Not its options, nor the variables it sets.
        name = program(words.find(|word| !word.starts_with('-') && !word.contains('='))?);
    }
    // python3.12, lua5.4, perl5.38-x86_64-linux-gnu: without the version.
    let name = name.split(|c: char| c.is_ascii_digit()).next().unwrap_or_default().trim_end_matches('-');
    by_name(match name {
        "sh" | "bash" | "rbash" | "mksh" | "busybox" | "csh" | "tcsh" | "bats" | "nix-shell" | "openrc-run" => "bash",
        "pypy" | "ipython" | "uv" => "python",
        "nodejs" | "gjs" | "gjs-console" | "qjs" => "javascript",
        "deno" | "bun" | "ts-node" | "tsx" => "typescript",
        "gawk" | "mawk" | "nawk" => "awk",
        "tclsh" | "wish" | "expect" => "tcl",
        "luajit" | "texlua" => "lua",
        "jruby" => "ruby",
        "rscript" | "Rscript" => "r",
        "escript" => "erlang",
        "runghc" | "runhaskell" => "haskell",
        "guile" | "sbcl" | "emacs" => "lisp",
        other => other,
    })
}

/// The language a line for Vim (`vim: set ft=sh:`) or Emacs
/// (`-*- mode: sh -*-`, `-*- sh -*-`) names, near the top.
fn by_modeline(text: &str) -> Option<&'static LanguageSpec> {
    text.lines().take(5).find_map(|line| {
        let name = if let Some((_, rest)) = line.split_once("vim:").or_else(|| line.split_once("vi:")) {
            let at = ["filetype=", "syntax=", "ft=", "syn="].iter().find_map(|key| Some(rest.find(key)? + key.len()))?;
            &rest[at..]
        } else {
            let inside = line.split_once("-*-")?.1.split_once("-*-")?.0;
            inside.split_once("mode:").map_or(inside, |(_, mode)| mode).trim_start()
        };
        let end = name.find(|c: char| !(c.is_alphanumeric() || "+#-".contains(c))).unwrap_or(name.len());
        by_name(&name[..end])
    })
}

/// What starts a comment that ends with the line, in `language`.
pub fn line_comment(language: &LanguageSpec) -> Option<&'static str> {
    Some(match language.name {
        "rust" | "c" | "cpp" | "go" | "javascript" | "typescript" | "tsx" | "devicetree" | "java" | "c#" | "f#" | "php"
        | "swift" | "kotlin" | "scala" | "dart" | "groovy" | "objective-c" | "objective-c++" | "zig" | "odin" | "d"
        | "solidity" | "verilog" | "systemverilog" | "glsl" | "wgsl" | "protocol buffer" | "scss" | "sass" | "less"
        | "stylus" | "pascal" | "qml" | "typst" | "cue" | "jsonnet" | "gomod" => "//",
        "bash" | "python" | "toml" | "yaml" | "make" | "cmake" | "bitbake" | "kconfig" | "powershell" | "ruby" | "perl"
        | "r" | "julia" | "elixir" | "crystal" | "nim" | "nix" | "fish" | "awk" | "tcl" | "dockerfile" | "terraform"
        | "coffeescript" | "puppet" | "gdscript (godot engine)" | "graphql" | "jq" | "ninja" | "nginx" | "ini" | "dotenv"
        | "git ignore" | "git config" | "git attributes" | "ssh config" | "sshd config" | "requirements.txt" | "crontab"
        | "fstab" | "apache conf" | "java properties" | "robot framework" | "rego" | "gnuplot" | "caddyfile" | "asm" => "#",
        "lua" | "sql" | "haskell" | "elm" | "ada" | "vhdl" | "applescript" | "purescript" | "idris" | "lean 4" | "cabal" => "--",
        "lisp" | "clojure" | "racket" | "x86_64 assembly" | "llvm" => ";",
        "latex" | "tex" | "erlang" | "matlab" | "bibtex" => "%",
        "viml" => "\"",
        "fortran (modern)" => "!",
        "batch file" => "REM",
        _ => return None,
    })
}

/// `app.log.1`, `syslog.2`: a rotated log (not compressed).
fn is_rotated_log(file_name: &str) -> bool {
    let Some((stem, number)) = file_name.rsplit_once('.') else { return false };
    !number.is_empty()
        && number.chars().all(|c| c.is_ascii_digit())
        && (stem.ends_with(".log") || matches!(stem, "syslog" | "messages" | "dmesg"))
}

/// True if any folder in `path` is called `name` (`conf`, as in Yocto
/// layers and build folders).
fn is_in_folder(path: &Path, name: &str) -> bool {
    path.parent()
        .is_some_and(|parent| parent.components().any(|part| part.as_os_str() == name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detected(path: &str) -> Option<&'static str> {
        detect(Path::new(path)).map(|language| language.name)
    }

    #[test]
    fn common_languages() {
        assert_eq!(detected("src/main.rs"), Some("rust"));
        assert_eq!(detected("include/foo.hpp"), Some("cpp"));
        assert_eq!(detected("Makefile"), Some("make"));
        assert_eq!(detected("fix-build.patch"), Some("diff"));
        assert_eq!(
            detected("arch/arm64/boot/dts/board.dts"),
            Some("devicetree")
        );
        assert_eq!(detected("soc.dtsi"), Some("devicetree"));
        assert_eq!(detected("boards/nrf52840dk.overlay"), Some("devicetree"));
        assert_eq!(detected("notes.txt"), None);
        assert_eq!(detected("build/tmp/work/x/temp/log.do_compile"), Some("log"));
        assert_eq!(detected("/var/log/syslog"), Some("log"));
        assert_eq!(detected("/var/log/syslog.1"), Some("log"));
        assert_eq!(detected("app.log.3"), Some("log"));
        assert_eq!(detected("console.log"), Some("log"));
        assert_eq!(detected("version.1"), None);
        let journal = "Dec 16 10:23:45 box a: x\nDec 16 10:23:46 box a: y\nDec 16 10:23:47 box b: z\n";
        assert_eq!(detect_with_text(Path::new("boot.txt"), journal).map(|l| l.name), Some("log"));
        assert_eq!(detect_with_text(Path::new("notes.txt"), "just\nsome\nnotes\n").map(|l| l.name), None);
    }

    #[test]
    fn yocto_files_are_bitbake() {
        assert_eq!(
            detected("meta-foo/recipes-core/busybox/busybox_1.36.bb"),
            Some("bitbake")
        );
        assert_eq!(
            detected("meta-foo/recipes-core/busybox/busybox_%.bbappend"),
            Some("bitbake")
        );
        assert_eq!(detected("meta/classes/cmake.bbclass"), Some("bitbake"));
        assert_eq!(
            detected("meta/recipes-kernel/linux/linux-yocto.inc"),
            Some("bitbake")
        );
        assert_eq!(detected("build/conf/local.conf"), Some("bitbake"));
        assert_eq!(
            detected("meta-foo/conf/machine/board.conf"),
            Some("bitbake")
        );
        // A .conf outside a conf/ folder is not assumed to be BitBake.
        assert_eq!(detected("/etc/nginx/nginx.conf"), Some("nginx"));
        assert_eq!(detected("/etc/systemd/logind.conf"), Some("ini"));
    }

    #[test]
    fn names_of_many_languages() {
        for (file, language) in [
            ("a.java", "java"), ("a.cs", "c#"), ("a.PHP", "php"), ("Gemfile", "ruby"), ("a.gradle", "groovy"),
            ("a.gradle.kts", "kotlin"), ("a.html.erb", "html (rails)"), ("Dockerfile", "dockerfile"),
            ("Dockerfile.dev", "dockerfile"), ("a.S", "asm"), ("a.ps1", "powershell"), ("a.sql", "sql"), ("a.m", "objective-c"),
            ("a.v", "systemverilog"), ("a.svg", "xml"), ("a.vue", "vue component"), ("go.mod", "gomod"), (".gitignore", "git ignore"),
            ("Kconfig.debug", "kconfig"), ("imx_v8_defconfig", "ini"), ("a.service", "ini"), ("image.wks", "bash"),
            ("Makefile.am", "make"), ("run.sh.in", "bash"), ("config.h.in", "cmake c header"), ("main.rs.orig", "rust"),
            ("vmlinux.lds.S", "asm"), ("a.ld", "c"), ("a.scss", "scss"), ("a.pyx", "python"), ("a.jsonc", "json"),
            ("CMakeLists.txt", "cmake"), ("requirements.txt", "requirements.txt"),
        ] {
            assert_eq!(detected(file), Some(language), "{file}");
        }
        for file in ["notes.txt", "README", "a.1", "image.png", "a.in", "LICENSE", "a.build"] {
            assert_eq!(detected(file), None, "{file}");
        }
    }

    #[test]
    fn scripts_say_what_runs_them() {
        let of = |text: &str| detect_with_text(Path::new("tools/run"), text).map(|language| language.name);
        for (line, language) in [
            ("#!/bin/bash", "bash"), ("#! /bin/sh -e", "bash"), ("#!/usr/bin/env zsh", "bash"), ("#!/usr/bin/python3.12", "python"),
            ("#!/usr/bin/env -S python3 -u", "python"), ("#!/usr/bin/env A=1 node", "javascript"), ("#!/usr/bin/perl -w", "perl"),
            ("#!/usr/bin/lua5.4", "lua"), ("#!/usr/bin/perl5.38-x86_64-linux-gnu", "perl"), ("#!/usr/bin/awk -f", "awk"), ("#!/usr/bin/env ruby", "ruby"), ("#!/usr/bin/fish", "fish"),
            ("#!/usr/bin/expect", "tcl"), ("#!/usr/bin/Rscript", "r"), ("#!/usr/bin/pwsh", "powershell"), ("#!/usr/bin/make -f", "make"),
            ("# vim: set ft=sh ts=4:", "bash"), ("# -*- mode: python; coding: utf-8 -*-", "python"), ("# -*- shell-script -*-", "bash"),
            ("<?xml version=\"1.0\"?>", "xml"),
        ] {
            assert_eq!(of(&format!("{line}\nx\n")), Some(language), "{line}");
        }
        assert_eq!(of("#!\n"), None);
        assert_eq!(of("#!/opt/unheard-of\n"), None);
        assert_eq!(of("# -*- coding: utf-8 -*-\n"), None);
        assert_eq!(of("caf\u{e9}s are nice\n"), None);
        // The name comes first.
        assert_eq!(detect_with_text(Path::new("a.py"), "#!/bin/sh\n").map(|language| language.name), Some("python"));
    }

    #[test]
    fn aliases_resolve() {
        assert_eq!(by_name("sh").map(|language| language.name), Some("bash"));
        assert_eq!(
            by_name("Python").map(|language| language.name),
            Some("python")
        );
        assert!(by_name("no such language").is_none());
    }
}
