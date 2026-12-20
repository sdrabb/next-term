//! The languages next-term can highlight, and how to recognise them.
//!
//! Each [`LanguageSpec`] bundles a tree-sitter grammar with its queries:
//! - *highlights*: which syntax nodes are keywords, strings, ...;
//! - *injections*: where another language is embedded (e.g. the shell code
//!   inside a BitBake task, highlighted as Bash).
//!
//! [`detect`] picks a language from a file's name. Yocto files get special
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
    pub(crate) grammar: LanguageFn,
    /// Highlight queries, joined in order (some languages build on others,
    /// e.g. C++ on C).
    pub(crate) highlights: &'static [&'static str],
    /// Injection query: where other languages are embedded.
    pub(crate) injections: &'static str,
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

/// Every supported language. Order matters only for readability.
pub static LANGUAGES: &[LanguageSpec] = &[
    LanguageSpec {
        name: "bash",
        grammar: tree_sitter_bash::LANGUAGE,
        highlights: &[tree_sitter_bash::HIGHLIGHT_QUERY],
        injections: "",
    },
    LanguageSpec {
        name: "bitbake",
        grammar: BITBAKE,
        highlights: &[include_str!(
            "../vendor/tree-sitter-bitbake/queries/highlights.scm"
        )],
        injections: include_str!("../vendor/tree-sitter-bitbake/queries/injections.scm"),
    },
    LanguageSpec {
        name: "c",
        grammar: tree_sitter_c::LANGUAGE,
        highlights: &[tree_sitter_c::HIGHLIGHT_QUERY],
        injections: "",
    },
    LanguageSpec {
        name: "cmake",
        grammar: tree_sitter_cmake::LANGUAGE,
        highlights: &[tree_sitter_cmake::HIGHLIGHTS_QUERY],
        injections: "",
    },
    LanguageSpec {
        name: "cpp",
        grammar: tree_sitter_cpp::LANGUAGE,
        // C++ rules first, then the C rules it builds on.
        highlights: &[
            tree_sitter_cpp::HIGHLIGHT_QUERY,
            tree_sitter_c::HIGHLIGHT_QUERY,
        ],
        injections: "",
    },
    LanguageSpec {
        name: "css",
        grammar: tree_sitter_css::LANGUAGE,
        highlights: &[tree_sitter_css::HIGHLIGHTS_QUERY],
        injections: "",
    },
    LanguageSpec {
        // Linux / Zephyr / U-Boot device trees: .dts, .dtsi, .overlay.
        name: "devicetree",
        grammar: tree_sitter_devicetree::LANGUAGE,
        highlights: &[DEVICETREE_HIGHLIGHTS],
        injections: "",
    },
    LanguageSpec {
        name: "diff",
        grammar: tree_sitter_diff::LANGUAGE,
        highlights: &[DIFF_HIGHLIGHTS],
        injections: "",
    },
    LanguageSpec {
        name: "go",
        grammar: tree_sitter_go::LANGUAGE,
        highlights: &[tree_sitter_go::HIGHLIGHTS_QUERY],
        injections: "",
    },
    LanguageSpec {
        name: "html",
        grammar: tree_sitter_html::LANGUAGE,
        highlights: &[tree_sitter_html::HIGHLIGHTS_QUERY],
        injections: tree_sitter_html::INJECTIONS_QUERY,
    },
    LanguageSpec {
        name: "javascript",
        grammar: tree_sitter_javascript::LANGUAGE,
        highlights: &[
            tree_sitter_javascript::HIGHLIGHT_QUERY,
            tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
        ],
        injections: tree_sitter_javascript::INJECTIONS_QUERY,
    },
    LanguageSpec {
        name: "json",
        grammar: tree_sitter_json::LANGUAGE,
        highlights: &[tree_sitter_json::HIGHLIGHTS_QUERY],
        injections: "",
    },
    LanguageSpec {
        name: "make",
        grammar: tree_sitter_make::LANGUAGE,
        highlights: &[tree_sitter_make::HIGHLIGHTS_QUERY],
        injections: "",
    },
    LanguageSpec {
        name: "markdown",
        grammar: tree_sitter_md::LANGUAGE,
        highlights: &[tree_sitter_md::HIGHLIGHT_QUERY_BLOCK],
        injections: "",
    },
    LanguageSpec {
        name: "python",
        grammar: tree_sitter_python::LANGUAGE,
        highlights: &[tree_sitter_python::HIGHLIGHTS_QUERY],
        injections: "",
    },
    LanguageSpec {
        name: "rust",
        grammar: tree_sitter_rust::LANGUAGE,
        highlights: &[tree_sitter_rust::HIGHLIGHTS_QUERY],
        injections: tree_sitter_rust::INJECTIONS_QUERY,
    },
    LanguageSpec {
        name: "toml",
        grammar: tree_sitter_toml_ng::LANGUAGE,
        highlights: &[tree_sitter_toml_ng::HIGHLIGHTS_QUERY],
        injections: "",
    },
    LanguageSpec {
        name: "typescript",
        grammar: tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
        // TypeScript builds on JavaScript.
        highlights: &[
            tree_sitter_typescript::HIGHLIGHTS_QUERY,
            tree_sitter_javascript::HIGHLIGHT_QUERY,
        ],
        injections: "",
    },
    LanguageSpec {
        name: "tsx",
        grammar: tree_sitter_typescript::LANGUAGE_TSX,
        highlights: &[
            tree_sitter_typescript::HIGHLIGHTS_QUERY,
            tree_sitter_javascript::HIGHLIGHT_QUERY,
            tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
        ],
        injections: "",
    },
    LanguageSpec {
        name: "yaml",
        grammar: tree_sitter_yaml::LANGUAGE,
        highlights: &[tree_sitter_yaml::HIGHLIGHTS_QUERY],
        injections: "",
    },
];

/// The language called `name`. Also accepts common aliases, because
/// injection queries name languages in different ways ("sh", "shell", ...).
pub fn by_name(name: &str) -> Option<&'static LanguageSpec> {
    let canonical = match name.to_ascii_lowercase().as_str() {
        "sh" | "shell" | "zsh" => "bash",
        "js" | "jsx" => "javascript",
        "ts" => "typescript",
        "py" | "python3" => "python",
        "c++" => "cpp",
        "md" => "markdown",
        "yml" => "yaml",
        "makefile" => "make",
        "bb" => "bitbake",
        "dts" | "dtsi" | "dt" => "devicetree",
        other => return LANGUAGES.iter().find(|language| language.name == other),
    };
    LANGUAGES.iter().find(|language| language.name == canonical)
}

/// Picks the language for a file from its name, or `None` for plain text.
pub fn detect(path: &Path) -> Option<&'static LanguageSpec> {
    let file_name = path.file_name()?.to_str()?;

    // Files recognised by their whole name.
    let by_file_name = match file_name {
        "Makefile" | "makefile" | "GNUmakefile" => Some("make"),
        "CMakeLists.txt" => Some("cmake"),
        "Cargo.lock" => Some("toml"),
        ".bashrc" | ".bash_profile" | ".profile" | ".zshrc" | ".zprofile" => Some("bash"),
        _ => None,
    };
    if let Some(name) = by_file_name {
        return by_name(name);
    }

    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    let name = match extension.as_str() {
        "rs" => "rust",
        "c" | "h" => "c",
        "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" => "cpp",
        "py" | "pyi" => "python",
        "sh" | "bash" | "zsh" => "bash",
        "js" | "mjs" | "cjs" | "jsx" => "javascript",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "tsx",
        "go" => "go",
        "json" => "json",
        "toml" => "toml",
        "yml" | "yaml" => "yaml",
        "md" | "markdown" => "markdown",
        "html" | "htm" => "html",
        "css" => "css",
        "cmake" => "cmake",
        "mk" => "make",
        "diff" | "patch" => "diff",
        // Device trees (Linux, U-Boot, Zephyr): sources, includes, Zephyr
        // board overlays, and compiled-then-decompiled `.dts` alike.
        "dts" | "dtsi" | "dtso" | "overlay" => "devicetree",
        // Yocto / BitBake recipes, appends, classes and include files.
        "bb" | "bbappend" | "bbclass" | "inc" => "bitbake",
        // Yocto configuration: conf/local.conf, conf/layer.conf,
        // conf/machine/*.conf, conf/distro/*.conf, ...
        "conf" if is_in_conf_folder(path) => "bitbake",
        _ => return None,
    };
    by_name(name)
}

/// True if any folder in `path` is called `conf`, as in Yocto layers and
/// build folders.
fn is_in_conf_folder(path: &Path) -> bool {
    path.parent()
        .is_some_and(|parent| parent.components().any(|part| part.as_os_str() == "conf"))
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
        assert_eq!(detected("/etc/nginx/nginx.conf"), None);
    }

    #[test]
    fn aliases_resolve() {
        assert_eq!(by_name("sh").map(|language| language.name), Some("bash"));
        assert_eq!(
            by_name("Python").map(|language| language.name),
            Some("python")
        );
        assert!(by_name("regex").is_none());
    }
}
