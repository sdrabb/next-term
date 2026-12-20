//! User settings for next-term.
//!
//! Settings are read from a TOML file, by default
//! `~/.config/next-term/config.toml`. Every field is optional: anything the
//! file leaves out falls back to the defaults defined in this module, and a
//! missing file simply means "use all defaults".
//!
//! Example file:
//!
//! ```toml
//! [font]
//! family = "JetBrains Mono"
//! size = 14.0
//!
//! [terminal]
//! shell = "/bin/zsh"
//! scrollback_lines = 20000
//! option_as_meta = false
//! ```
//!
//! This crate only describes and loads settings; it never touches the UI.

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use serde::Deserialize;

/// All of next-term's settings.
///
/// `#[serde(default)]` on each struct means a partial file is fine: missing
/// fields take their value from the struct's `Default` implementation.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Font used for terminals and the editor.
    pub font: FontConfig,
    /// Settings for terminal panes.
    pub terminal: TerminalConfig,
    /// Settings for the code editor.
    pub editor: EditorConfig,
}

/// Settings for the code editor.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EditorConfig {
    /// Show spaces as `·` and tabs as `→`, faintly, like VS Code's
    /// "render whitespace". Toggle while editing with `SPC t w`.
    pub render_whitespace: bool,
}

impl Default for EditorConfig {
    fn default() -> Self {
        Self {
            render_whitespace: true,
        }
    }
}

/// Which font to draw text with.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FontConfig {
    /// Font family name as the operating system knows it, e.g. "Menlo".
    pub family: String,
    /// Font size in points.
    pub size: f32,
    /// Line height as a multiple of the font size (1.0 = tight).
    pub line_height: f32,
}

impl Default for FontConfig {
    fn default() -> Self {
        Self {
            family: default_monospace_family().to_string(),
            size: 13.0,
            line_height: 1.25,
        }
    }
}

/// Settings for terminal panes.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TerminalConfig {
    /// Program to run. `None` means the user's login shell (`$SHELL`).
    pub shell: Option<String>,
    /// Arguments passed to `shell`.
    pub shell_args: Vec<String>,
    /// How many lines of history each terminal keeps for scrolling back.
    pub scrollback_lines: usize,
    /// Make Option (macOS) / Alt send `ESC` + key, as shells and Emacs
    /// expect for word movement. Off by default on macOS, because there
    /// Option types characters like `@`, `#` and `[` on many keyboards.
    pub option_as_meta: bool,
}

impl Default for TerminalConfig {
    fn default() -> Self {
        Self {
            shell: None,
            shell_args: Vec::new(),
            scrollback_lines: 10_000,
            option_as_meta: !cfg!(target_os = "macos"),
        }
    }
}

impl Config {
    /// Where the settings file lives by default:
    /// `$XDG_CONFIG_HOME/next-term/config.toml`, falling back to
    /// `~/.config/next-term/config.toml` (on macOS too, as most terminal
    /// users expect, rather than `~/Library/Application Support`).
    pub fn default_path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| dirs::home_dir().map(|home| home.join(".config")))?;
        Some(base.join("next-term").join("config.toml"))
    }

    /// Loads settings from the default path.
    ///
    /// Never fails: if the file is missing we use defaults silently, and if
    /// it can't be read or parsed we log the error and use defaults, so a
    /// typo in the settings file never stops the app from starting.
    pub fn load_or_default() -> Self {
        let Some(path) = Self::default_path() else {
            return Self::default();
        };
        if !path.exists() {
            return Self::default();
        }
        match Self::load(&path) {
            Ok(config) => config,
            Err(error) => {
                log::error!("ignoring settings file: {error:#}");
                Self::default()
            }
        }
    }

    /// Loads settings from a specific file, returning an error if it can't be
    /// read or isn't valid.
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        Self::parse(&text).with_context(|| format!("parsing {}", path.display()))
    }

    /// Parses settings from TOML text.
    pub fn parse(text: &str) -> anyhow::Result<Self> {
        Ok(toml::from_str(text)?)
    }
}

/// A monospace font that ships with the operating system, so the app looks
/// right before the user configures anything.
fn default_monospace_family() -> &'static str {
    if cfg!(target_os = "macos") {
        "Menlo"
    } else {
        "DejaVu Sans Mono"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_gives_defaults() {
        let config = Config::parse("").unwrap();
        assert_eq!(config.font.size, 13.0);
        assert_eq!(config.terminal.scrollback_lines, 10_000);
        assert!(config.terminal.shell.is_none());
    }

    #[test]
    fn partial_file_keeps_other_defaults() {
        let config = Config::parse("[font]\nsize = 16.0\n").unwrap();
        assert_eq!(config.font.size, 16.0);
        // Not set in the file, so still the default.
        assert_eq!(config.font.line_height, 1.25);
        assert!(config.editor.render_whitespace);
    }

    #[test]
    fn whitespace_rendering_can_be_turned_off() {
        let config = Config::parse("[editor]\nrender_whitespace = false\n").unwrap();
        assert!(!config.editor.render_whitespace);
    }

    #[test]
    fn unknown_keys_are_rejected() {
        // Catches typos like `sise = 14` instead of silently ignoring them.
        assert!(Config::parse("[font]\nsise = 14.0\n").is_err());
    }
}
