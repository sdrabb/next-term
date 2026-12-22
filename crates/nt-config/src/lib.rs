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
//! highlight_logs = true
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
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Font used for terminals and the editor.
    pub font: FontConfig,
    /// Settings for terminal panes.
    pub terminal: TerminalConfig,
    /// Settings for the code editor.
    pub editor: EditorConfig,
    /// Colour theme, e.g. "dracula" (see the theme list with `SPC T s`).
    /// A theme picked in the app takes precedence; it's remembered in the
    /// session.
    pub theme: Option<String>,
    /// AI agent CLIs that a restored session starts again, resuming their
    /// last conversation. See [`AgentConfig`].
    pub agents: Vec<AgentConfig>,
    /// A second leader key that works everywhere, terminals included
    /// (where Space must type a space), e.g. "ctrl-space". Pressing it twice
    /// sends it to the program. Empty to turn it off.
    pub leader_key: String,
    /// The Investments view (off unless turned on). See
    /// [`InvestmentsConfig`].
    pub investments: InvestmentsConfig,
    /// The Zim notebook the Notes view shows, e.g. "~/Notebooks/Work".
    /// Default: Zim's own, `~/Notebooks/Notes`.
    pub notebook: Option<String>,
    /// How the window is laid out. See [`AppearanceConfig`].
    pub appearance: AppearanceConfig,
}

/// The window's layout.
///
/// ```toml
/// [appearance]
/// view_names = false   # only icons in the bar at the left
/// pane_gap = 4         # pixels between panes
/// ```
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppearanceConfig {
    /// Show the views' names under their icons.
    pub view_names: bool,
    /// The space between panes, in pixels (2 to 16).
    pub pane_gap: f32,
}

impl Default for AppearanceConfig {
    fn default() -> Self {
        Self { view_names: true, pane_gap: 8.0 }
    }
}

/// The Investments view: your ETFs' value and gains, from
/// `~/.config/next-term/portfolio.toml`.
///
/// ```toml
/// [investments]
/// enabled = true
/// ```
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct InvestmentsConfig {
    /// Off by default: no view, no network requests.
    pub enabled: bool,
    /// How often prices are fetched again, in minutes, while markets are
    /// open (Monday to Friday, 8:00 to 18:00 local time).
    pub refresh_minutes: u64,
    /// Start with amounts hidden (`••••`; percentages stay), for screen
    /// sharing. `H` in the view shows them.
    pub hide_amounts: bool,
}

impl Default for InvestmentsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            refresh_minutes: 15,
            hide_amounts: true,
        }
    }
}

/// An AI agent CLI that sessions know how to resume.
///
/// When next-term quits while `name` runs in a terminal, the next start
/// opens a terminal in the same folder and types `resume` into it.
///
/// ```toml
/// [[agents]]
/// name = "claude"
/// resume = "claude --continue"
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentConfig {
    /// The program's name, as in its command line (e.g. "claude"). Also
    /// matched when it runs through an interpreter (`node .../copilot`).
    pub name: String,
    /// The command that resumes its most recent conversation.
    pub resume: String,
}

impl AgentConfig {
    fn new(name: &str, resume: &str) -> Self {
        Self {
            name: name.to_string(),
            resume: resume.to_string(),
        }
    }

    /// The agents known out of the box.
    pub fn defaults() -> Vec<Self> {
        vec![
            Self::new("claude", "claude --continue"),
            Self::new("copilot", "copilot --continue"),
            Self::new("pi", "pi --continue"),
        ]
    }

    /// The agent among `agents` that `command` (a program's command line)
    /// is running, if any. Looks at the program and, for scripts run by an
    /// interpreter like `node`, its first argument.
    pub fn find<'a>(agents: &'a [AgentConfig], command: &[String]) -> Option<&'a AgentConfig> {
        let file_name = |argument: &String| {
            std::path::Path::new(argument)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        command
            .iter()
            .take(2)
            .map(file_name)
            .find_map(|name| agents.iter().find(|agent| agent.name == name))
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            font: FontConfig::default(),
            terminal: TerminalConfig::default(),
            editor: EditorConfig::default(),
            theme: None,
            agents: AgentConfig::defaults(),
            leader_key: "ctrl-space".to_string(),
            investments: InvestmentsConfig::default(),
            notebook: None,
            appearance: AppearanceConfig::default(),
        }
    }
}

/// Settings for the code editor.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EditorConfig {
    /// Show spaces as `·` and tabs as `→`, faintly, like VS Code's
    /// "render whitespace". Toggle while editing with `SPC t w`.
    pub render_whitespace: bool,
    /// How keys work in the editor: "vscode" (the default: always typing;
    /// Shift selects; VS Code's shortcuts) or "vim" (modal).
    /// Switch while working with `SPC t v`.
    pub keymap: String,
}

impl Default for EditorConfig {
    fn default() -> Self {
        Self {
            render_whitespace: true,
            keymap: "vscode".to_string(),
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
    /// Colour log lines in the output (`journalctl`, `dmesg`, syslog, lines
    /// that start with a time) as the editor does, where the program
    /// printed them uncoloured.
    pub highlight_logs: bool,
    /// Show a desktop notification when an AI agent rings the bell (it
    /// waits for you) while the window is in the background.
    pub notify: bool,
}

impl Default for TerminalConfig {
    fn default() -> Self {
        Self {
            shell: None,
            shell_args: Vec::new(),
            scrollback_lines: 10_000,
            option_as_meta: !cfg!(target_os = "macos"),
            highlight_logs: true,
            notify: true,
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

    /// Turns the Investments view on or off in the settings file (made if
    /// missing), keeping everything else in it as written.
    pub fn save_investments_enabled(enabled: bool) -> anyhow::Result<()> {
        let path = Self::default_path().context("no home folder for the settings")?;
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let new_text = with_investments_enabled(&text, enabled);
        Self::parse(&new_text).context("the settings wouldn't read after the change")?;
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::write(&path, new_text).with_context(|| format!("writing {}", path.display()))
    }

    /// Parses settings from TOML text.
    pub fn parse(text: &str) -> anyhow::Result<Self> {
        Ok(toml::from_str(text)?)
    }
}

/// `text` (a settings file) with `[investments] enabled` set: the line
/// changed in place, or added to the section, or the section added.
fn with_investments_enabled(text: &str, enabled: bool) -> String {
    let setting = format!("enabled = {enabled}");
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let header = lines.iter().position(|line| line.trim() == "[investments]");
    match header {
        Some(header) => {
            let end = lines[header + 1..]
                .iter()
                .position(|line| line.trim_start().starts_with('['))
                .map_or(lines.len(), |offset| header + 1 + offset);
            let existing = (header + 1..end).find(|&index| {
                let line = lines[index].trim_start();
                line.starts_with("enabled") && line["enabled".len()..].trim_start().starts_with('=')
            });
            match existing {
                Some(index) => lines[index] = setting,
                None => lines.insert(header + 1, setting),
            }
        }
        None => {
            if lines.last().is_some_and(|line| !line.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push("[investments]".into());
            lines.push(setting);
        }
    }
    let mut text = lines.join("\n");
    text.push('\n');
    text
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
    fn agents_are_recognised_directly_or_through_an_interpreter() {
        let agents = AgentConfig::defaults();
        let command = |parts: &[&str]| parts.iter().map(|p| p.to_string()).collect::<Vec<_>>();
        let name =
            |parts: &[&str]| AgentConfig::find(&agents, &command(parts)).map(|a| a.name.clone());
        assert_eq!(name(&["/usr/local/bin/claude"]), Some("claude".into()));
        assert_eq!(
            name(&["node", "/opt/bin/copilot", "--x"]),
            Some("copilot".into())
        );
        assert_eq!(name(&["vim", "pi"]), Some("pi".into()));
        assert_eq!(name(&["vim", "notes.txt"]), None);
    }

    #[test]
    fn agents_and_theme_can_be_configured() {
        let config = Config::parse(
            "theme = \"nord\"\n[[agents]]\nname = \"aider\"\nresume = \"aider --restore-chat-history\"\n",
        )
        .unwrap();
        assert_eq!(config.theme.as_deref(), Some("nord"));
        assert_eq!(config.agents.len(), 1);
        assert_eq!(config.agents[0].name, "aider");
    }

    #[test]
    fn whitespace_rendering_can_be_turned_off() {
        let config = Config::parse("[editor]\nrender_whitespace = false\n").unwrap();
        assert!(!config.editor.render_whitespace);
    }

    #[test]
    fn investments_are_off_unless_turned_on() {
        let config = Config::parse("").unwrap();
        assert!(!config.investments.enabled);
        assert!(config.investments.hide_amounts);
        let config = Config::parse("[investments]\nenabled = true\nrefresh_minutes = 5\n").unwrap();
        assert!(config.investments.enabled);
        assert_eq!(config.investments.refresh_minutes, 5);
    }

    #[test]
    fn investments_switch_keeps_the_file() {
        let file = "# my settings\n[editor]\nkeymap = \"vim\"\n\n# Investments\n[investments]\nenabled = true # on\nrefresh_minutes = 5\n\n[[agents]]\nname = \"x\"\nresume = \"x\"\n";
        let off = with_investments_enabled(file, false);
        assert_eq!(off, file.replace("enabled = true # on", "enabled = false"));
        assert!(!Config::parse(&off).unwrap().investments.enabled);
        assert_eq!(Config::parse(&off).unwrap().editor.keymap, "vim");
        // No `enabled` line yet: added under the header.
        let added = with_investments_enabled("[investments]\nrefresh_minutes = 5\n", true);
        assert_eq!(added, "[investments]\nenabled = true\nrefresh_minutes = 5\n");
        // No section: appended.
        assert_eq!(with_investments_enabled("theme = \"x\"\n", true), "theme = \"x\"\n\n[investments]\nenabled = true\n");
        assert_eq!(with_investments_enabled("", false), "[investments]\nenabled = false\n");
    }

    #[test]
    fn the_layout_can_be_changed() {
        let config = Config::parse("[appearance]\nview_names = false\n").unwrap();
        assert!(!config.appearance.view_names);
        assert_eq!(config.appearance.pane_gap, 8.0);
        assert!(config.terminal.notify);
    }

    #[test]
    fn unknown_keys_are_rejected() {
        // Catches typos like `sise = 14` instead of silently ignoring them.
        assert!(Config::parse("[font]\nsise = 14.0\n").is_err());
    }
}
