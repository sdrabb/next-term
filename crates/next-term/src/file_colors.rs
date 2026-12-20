//! Colours for file names in the file tree, by file type.
//!
//! Each kind of file maps to a colour *role* of the active theme (keyword,
//! string, ...), so the tree looks right in every theme. Kinds are grouped
//! loosely, like editor file icons:
//! - source code by language family;
//! - Yocto/BitBake recipes get their own colour;
//! - config/data, docs, build files, media, and generated/lock files
//!   (faint, since you rarely open them).

use gpui::{Rgba, rgb};

/// A family of file types that share a colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Folder,
    Rust,
    CFamily,
    Python,
    Web,
    Go,
    Shell,
    Yocto,
    Config,
    Docs,
    Build,
    Media,
    Generated,
    Hidden,
    Other,
}

/// The kind of a file or folder named `name`.
pub fn kind_of(name: &str, is_folder: bool) -> FileKind {
    if is_folder {
        return FileKind::Folder;
    }
    let lower = name.to_ascii_lowercase();
    // Whole names first: they say more than extensions.
    match lower.as_str() {
        "makefile" | "cmakelists.txt" | "dockerfile" | "justfile" | "meson.build" | "build.rs"
        | "cargo.toml" | "package.json" | "go.mod" | "pyproject.toml" => {
            return FileKind::Build;
        }
        "readme" | "license" | "copying" | "changelog" => return FileKind::Docs,
        "cargo.lock" | "package-lock.json" | "yarn.lock" | "pnpm-lock.yaml" | "go.sum"
        | "poetry.lock" => return FileKind::Generated,
        _ => {}
    }
    let extension = lower
        .rsplit_once('.')
        .map_or("", |(_, extension)| extension);
    match extension {
        "rs" => FileKind::Rust,
        "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" | "m" | "mm" => FileKind::CFamily,
        "py" | "pyi" => FileKind::Python,
        "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "html" | "htm" | "css" | "scss" | "vue"
        | "svelte" => FileKind::Web,
        "go" => FileKind::Go,
        "sh" | "bash" | "zsh" | "fish" => FileKind::Shell,
        // Yocto recipes, and device trees (board support, same colour).
        "bb" | "bbappend" | "bbclass" | "inc" | "dts" | "dtsi" | "dtso" | "overlay" => {
            FileKind::Yocto
        }
        "json" | "toml" | "yaml" | "yml" | "ini" | "conf" | "cfg" | "xml" | "env" => {
            FileKind::Config
        }
        "md" | "markdown" | "rst" | "txt" | "adoc" | "org" => FileKind::Docs,
        "cmake" | "mk" | "mak" | "gradle" => FileKind::Build,
        "png" | "jpg" | "jpeg" | "gif" | "svg" | "ico" | "webp" | "bmp" | "mp3" | "mp4" | "wav"
        | "pdf" => FileKind::Media,
        "lock" | "o" | "a" | "so" | "dylib" | "bin" | "class" | "pyc" | "map" | "dtb" | "dtbo" => {
            FileKind::Generated
        }
        "patch" | "diff" => FileKind::Config,
        _ if lower.starts_with('.') => FileKind::Hidden,
        _ => FileKind::Other,
    }
}

/// The colour for a kind, from the active theme.
pub fn color(kind: FileKind) -> Rgba {
    let theme = nt_theme::current();
    let syntax = &theme.syntax;
    rgb(match kind {
        FileKind::Folder => theme.ui.accent,
        FileKind::Rust => syntax.constant,
        FileKind::CFamily => syntax.function,
        FileKind::Python => syntax.type_,
        FileKind::Web => syntax.special,
        FileKind::Go => syntax.operator,
        FileKind::Shell => syntax.string,
        FileKind::Yocto => syntax.keyword,
        FileKind::Config => syntax.variable,
        FileKind::Docs => theme.ui.text,
        FileKind::Build => theme.status.removed,
        FileKind::Media => theme.ui.accent_alt,
        FileKind::Generated | FileKind::Hidden => theme.ui.muted,
        FileKind::Other => theme.ui.subtext,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_by_name_and_extension() {
        assert_eq!(kind_of("src", true), FileKind::Folder);
        assert_eq!(kind_of("main.rs", false), FileKind::Rust);
        assert_eq!(kind_of("linux-yocto_6.1.bbappend", false), FileKind::Yocto);
        assert_eq!(kind_of("Makefile", false), FileKind::Build);
        assert_eq!(kind_of("Cargo.lock", false), FileKind::Generated);
        assert_eq!(kind_of(".gitignore", false), FileKind::Hidden);
        assert_eq!(kind_of("local.conf", false), FileKind::Config);
        assert_eq!(kind_of("notes", false), FileKind::Other);
    }
}
