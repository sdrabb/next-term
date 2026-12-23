//! Spacemacs-style leader keys: `Space`, then a short mnemonic sequence.
//!
//! Two keys start a sequence:
//! - `Space`, wherever plain letters aren't text: in an editor in Normal
//!   mode and in the file tree (not in terminals, where Space must reach
//!   the shell);
//! - the second leader key from the settings (`leader_key`, Ctrl+Space by
//!   default), everywhere, terminals included. Pressed twice, it goes to
//!   the program instead.
//!
//! The workspace watches keystrokes (see
//! `Workspace::on_keystroke`), collects the sequence, shows which keys can
//! come next (like Spacemacs' "which-key"), and when a sequence is
//! complete dispatches its action to the focused view, exactly as if its
//! shortcut had been pressed.
//!
//! To add a command: add an action (actions.rs), handle it in a view, and
//! list it in [`BINDINGS`]. Prefix keys get a name in [`GROUPS`].

use gpui::{Action, Keystroke};

use crate::actions::{
    BroadcastAll, BroadcastOff, ClearScrollback, DecreaseFontSize, FocusPreviousPane, GoToLine, IncreaseFontSize,
    Redo, ResetFontSize, ResetTerminal, ResizeDown, ResizeLeft, ResizeRight, ResizeUp, RevealInTree, ShowCode,
    ShowInCode, ShowTerminals, ToggleComment, ToggleFullScreen, Undo,
    BalanceSplits, ClosePane, CloseProjectFiles, CommandPalette, CopyFilePath, CopyRelativeFilePath, CopyRemoteLink,
    FindFile, OpenOnRemote,
    FindFolder, FocusDown, FocusLeft, FocusNextPane, FocusPane1, FocusPane2, FocusPane3,
    FocusPane4, FocusPane5, FocusPane6, FocusPane7, FocusPane8, FocusPane9, FocusRight, FocusUp,
    NewTab, NextTab, NextTheme, OpenFile, OpenFolder, OpenSettings, PreviousTab, ProjectBuffers, ProjectTerminal,
    ProjectTree, Quit, ShowInvestments, ChooseInternetRoute, ShowChangedFiles, CloseTab, CloseOtherTabs, CloseTabsToTheRight, CloseAllTabs, ToggleInvestmentsTab, ToggleAnalyze, RecentFiles, RecentFilesEverywhere, RefreshProject, Save, SearchBuffer, SearchProject, SelectTheme,
    ShowChanges, ShowHistory, FileHistory, SplitHorizontally, SplitVertically, SwitchBuffer, AlternateFile, SwitchProject, SwitchView,
    SendToAgent, NextWaiting, ToggleAgentPanel, FocusAgent, AddToNotes, QuickNote, ShowNotes, ExportNotes, InsertDateTime, ShowLineChange, ToggleBlame, ToggleDiff, ToggleFileTree, ToggleKeymap, ToggleLineNumbers, ToggleLongLines, ToggleMaximize, ToggleWhitespace,
};

/// A key that starts a leader sequence besides Space, from the
/// `leader_key` setting, e.g. `"ctrl-space"`: modifiers joined by `-`, then
/// the key.
#[derive(Debug, Clone, PartialEq)]
pub struct LeaderKey {
    key: String,
    control: bool,
    alt: bool,
    shift: bool,
    platform: bool,
    /// How it's shown in the hints, e.g. "Ctrl+Space".
    label: String,
}

impl LeaderKey {
    /// Parses `"ctrl-f"`, `"alt-m"`, `"cmd-k"`... `None` for an empty or
    /// unknown description (the second leader is then off).
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim().to_lowercase();
        let (modifiers, key) = match text.rsplit_once('-') {
            // "ctrl--" is Ctrl+minus.
            Some((modifiers, "")) => (modifiers.strip_suffix('-')?, "-"),
            Some((modifiers, key)) => (modifiers, key),
            None => ("", text.as_str()),
        };
        if key.is_empty() {
            return None;
        }
        let mut leader = LeaderKey {
            key: key.to_string(),
            control: false,
            alt: false,
            shift: false,
            platform: false,
            label: String::new(),
        };
        // The label's parts, e.g. ["Ctrl", "F"].
        let mut parts: Vec<String> = Vec::new();
        for modifier in modifiers.split('-').filter(|part| !part.is_empty()) {
            let (flag, name) = match modifier {
                "ctrl" | "control" => (&mut leader.control, "Ctrl"),
                "alt" | "option" => (&mut leader.alt, "Alt"),
                "shift" => (&mut leader.shift, "Shift"),
                "cmd" | "super" | "win" => (&mut leader.platform, "Cmd"),
                _ => return None,
            };
            *flag = true;
            parts.push(name.to_string());
        }
        // A bare letter would make that letter untypeable.
        if parts.is_empty() && key.chars().count() == 1 {
            return None;
        }
        // "f" -> "F", "space" -> "Space".
        let mut chars = key.chars();
        let first = chars.next().map(|ch| ch.to_uppercase().to_string());
        parts.push(first.unwrap_or_default() + chars.as_str());
        leader.label = parts.join("+");
        Some(leader)
    }

    /// Whether `keystroke` is this key.
    pub fn matches(&self, keystroke: &Keystroke) -> bool {
        let modifiers = keystroke.modifiers;
        keystroke.key.eq_ignore_ascii_case(&self.key)
            && modifiers.control == self.control
            && modifiers.alt == self.alt
            && modifiers.shift == self.shift
            && modifiers.platform == self.platform
    }

    /// How it's shown, e.g. "Ctrl+Space".
    pub fn label(&self) -> &str {
        &self.label
    }
}

/// A complete leader sequence and what it does.
pub struct Binding {
    /// The keys after Space, e.g. `"pf"`.
    pub keys: &'static str,
    /// Shown in the hints.
    pub description: &'static str,
    /// Creates the action to dispatch.
    pub action: fn() -> Box<dyn Action>,
}

/// Names of prefix keys, shown in the hints as `+name`.
pub const GROUPS: &[(&str, &str)] = &[
    ("a", "AI agents"),
    ("b", "buffers"),
    ("f", "files"),
    ("fe", "emacs/settings"),
    ("g", "git"),
    ("i", "insert"),
    ("l", "layouts (tabs)"),
    ("n", "notes"),
    ("p", "project"),
    ("q", "quit"),
    ("s", "search"),
    ("t", "toggles"),
    ("T", "themes"),
    ("w", "windows"),
];

/// Every leader command, Spacemacs' keys where it has one.
pub const BINDINGS: &[Binding] = &[
    bind(" ", "all commands (M-x)", || Box::new(CommandPalette)),
    bind("?", "list all keys", || Box::new(CommandPalette)),
    bind("1", "pane 1", || Box::new(FocusPane1)),
    bind("2", "pane 2", || Box::new(FocusPane2)),
    bind("3", "pane 3", || Box::new(FocusPane3)),
    bind("4", "pane 4", || Box::new(FocusPane4)),
    bind("5", "pane 5", || Box::new(FocusPane5)),
    bind("6", "pane 6", || Box::new(FocusPane6)),
    bind("7", "pane 7", || Box::new(FocusPane7)),
    bind("8", "pane 8", || Box::new(FocusPane8)),
    bind("9", "pane 9", || Box::new(FocusPane9)),
    bind("/", "search in project", || Box::new(SearchProject)),
    bind("'", "terminals / code", || Box::new(SwitchView)),
    bind("aa", "ask the AI agent about the selected lines", || Box::new(SendToAgent)),
    bind("as", "show or hide the AI agent beside the code", || Box::new(ToggleAgentPanel)),
    bind("aj", "from the code to the AI agent, and back", || Box::new(FocusAgent)),
    bind("an", "go to the terminal waiting for you", || Box::new(NextWaiting)),
    bind("id", "insert the date and time", || Box::new(InsertDateTime)),
    bind("na", "add the selection to a notes page", || Box::new(AddToNotes)),
    bind("nn", "notes", || Box::new(ShowNotes)),
    bind("nq", "quick note, from here", || Box::new(QuickNote)),
    bind("ne", "export the notes page as text", || Box::new(ExportNotes)),
    bind("bb", "open files", || Box::new(SwitchBuffer)),
    bind("\t", "previous file", || Box::new(AlternateFile)),
    bind("bd", "close file", || Box::new(ClosePane)),
    bind("ff", "find file", || Box::new(FindFile)),
    bind("fo", "open file… (any folder)", || Box::new(OpenFile)),
    bind("fr", "recent files (all projects)", || Box::new(RecentFilesEverywhere)),
    bind("fs", "save", || Box::new(Save)),
    bind("fed", "open settings file", || Box::new(OpenSettings)),
    bind("fy", "copy file path (full)", || Box::new(CopyFilePath)),
    bind("fY", "copy file path (from the project folder)", || Box::new(CopyRelativeFilePath)),
    bind("ft", "file tree", || Box::new(ToggleFileTree)),
    bind("gb", "blame: who wrote each line", || Box::new(ToggleBlame)),
    bind("gw", "the change that wrote this line", || Box::new(ShowLineChange(None))),
    bind("gd", "diff against HEAD", || Box::new(ToggleDiff)),
    bind("gl", "history (log, all branches)", || Box::new(ShowHistory)),
    bind("go", "open the lines on the website", || Box::new(OpenOnRemote)),
    bind("gy", "copy the lines' web link", || Box::new(CopyRemoteLink)),
    bind("gf", "history of this file", || Box::new(FileHistory)),
    bind("gc", "changed files (sidebar)", || Box::new(ShowChangedFiles)),
    bind("gs", "changes: review, stage, commit", || {
        Box::new(ShowChanges)
    }),
    bind("pf", "find file in project", || Box::new(FindFile)),
    bind("p/", "search in project", || Box::new(SearchProject)),
    bind("pp", "switch project", || Box::new(SwitchProject)),
    bind("po", "open folder as project…", || Box::new(OpenFolder)),
    bind("pd", "find folder", || Box::new(FindFolder)),
    bind("pr", "recent files", || Box::new(RecentFiles)),
    bind("pb", "project's open files", || Box::new(ProjectBuffers)),
    bind("pt", "file tree at project root", || Box::new(ProjectTree)),
    bind("pD", "file tree at project root", || Box::new(ProjectTree)),
    bind("p'", "terminal at project root", || {
        Box::new(ProjectTerminal)
    }),
    bind("p$", "terminal at project root", || {
        Box::new(ProjectTerminal)
    }),
    bind("pk", "close project's files", || {
        Box::new(CloseProjectFiles)
    }),
    bind("pI", "refresh project folders", || Box::new(RefreshProject)),
    bind("ps", "search in project", || Box::new(SearchProject)),
    bind("qq", "quit", || Box::new(Quit)),
    bind("ss", "search in this file", || Box::new(SearchBuffer)),
    bind("sp", "search in project", || Box::new(SearchProject)),
    bind("tw", "whitespace marks", || Box::new(ToggleWhitespace)),
    bind("tl", "terminal: wrap / scroll long lines", || Box::new(ToggleLongLines)),
    bind("tn", "line numbers", || Box::new(ToggleLineNumbers)),
    bind("tv", "VS Code / Vim keys", || Box::new(ToggleKeymap)),
    bind("ta", "analyze mode (grep the file)", || Box::new(ToggleAnalyze)),
    bind("tr", "internet route, network cards on / off", || Box::new(ChooseInternetRoute)),
    bind("ti", "investments", || Box::new(ShowInvestments)),
    bind("tI", "investments tab on / off", || Box::new(ToggleInvestmentsTab)),
    bind("ln", "next tab", || Box::new(NextTab)),
    bind("lp", "previous tab", || Box::new(PreviousTab)),
    bind("lc", "new tab", || Box::new(NewTab)),
    bind("lx", "close tab", || Box::new(CloseTab)),
    bind("lo", "close other tabs", || Box::new(CloseOtherTabs)),
    bind("lr", "close tabs to the right", || Box::new(CloseTabsToTheRight)),
    bind("la", "close all tabs", || Box::new(CloseAllTabs)),
    bind("Ts", "choose theme", || Box::new(SelectTheme)),
    bind("Tn", "next theme", || Box::new(NextTheme)),
    bind("w/", "split right", || Box::new(SplitVertically)),
    bind("wv", "split right", || Box::new(SplitVertically)),
    bind("ws", "split below", || Box::new(SplitHorizontally)),
    bind("w=", "balance splits", || Box::new(BalanceSplits)),
    bind("w-", "split below", || Box::new(SplitHorizontally)),
    bind("wd", "close pane", || Box::new(ClosePane)),
    bind("wm", "maximise pane", || Box::new(ToggleMaximize)),
    bind("ww", "next pane", || Box::new(FocusNextPane)),
    bind("wh", "pane left", || Box::new(FocusLeft)),
    bind("wj", "pane below", || Box::new(FocusDown)),
    bind("wk", "pane above", || Box::new(FocusUp)),
    bind("wl", "pane right", || Box::new(FocusRight)),
];

/// A command of the palette (`SPC SPC`): the leader commands, and those
/// that only have a shortcut.
pub struct Command {
    /// What it's about; the palette lists commands by it.
    pub category: &'static str,
    pub description: &'static str,
    /// Its leader keys, if any.
    pub keys: Option<&'static str>,
    pub action: fn() -> Box<dyn Action>,
}

/// Commands without leader keys.
const OTHERS: &[Command] = &[
    other("Panes", "type in every terminal at once (broadcast)", || Box::new(BroadcastAll)),
    other("Panes", "stop typing in every terminal", || Box::new(BroadcastOff)),
    other("Panes", "previous pane", || Box::new(FocusPreviousPane)),
    other("Panes", "make the pane narrower", || Box::new(ResizeLeft)),
    other("Panes", "make the pane wider", || Box::new(ResizeRight)),
    other("Panes", "make the pane shorter", || Box::new(ResizeUp)),
    other("Panes", "make the pane taller", || Box::new(ResizeDown)),
    other("Terminal", "bigger text", || Box::new(IncreaseFontSize)),
    other("Terminal", "smaller text", || Box::new(DecreaseFontSize)),
    other("Terminal", "normal text size", || Box::new(ResetFontSize)),
    other("Terminal", "clear the scrollback", || Box::new(ClearScrollback)),
    other("Terminal", "reset the terminal", || Box::new(ResetTerminal)),
    other("Terminal", "open the terminal's folder in Code", || Box::new(ShowInCode)),
    other("Views", "full screen", || Box::new(ToggleFullScreen)),
    other("Views", "go to Terminals", || Box::new(ShowTerminals)),
    other("Views", "go to Code", || Box::new(ShowCode)),
    other("Edit", "undo", || Box::new(Undo)),
    other("Edit", "redo", || Box::new(Redo)),
    other("Edit", "comment / uncomment lines", || Box::new(ToggleComment)),
    other("Edit", "go to line", || Box::new(GoToLine)),
    other("Files", "show the file in the file tree", || Box::new(RevealInTree)),
];

/// Every command, in the order the palette lists them: by category.
pub fn commands() -> &'static [Command] {
    static COMMANDS: std::sync::LazyLock<Vec<Command>> = std::sync::LazyLock::new(|| {
        let mut commands: Vec<Command> = Vec::new();
        for binding in BINDINGS {
            // Not the palette itself, nor a second way to the same command.
            let known = commands.iter().any(|command| command.description == binding.description);
            if matches!(binding.keys, " " | "?") || known {
                continue;
            }
            commands.push(Command {
                category: category(binding.keys),
                description: binding.description,
                keys: Some(binding.keys),
                action: binding.action,
            });
        }
        commands.extend(OTHERS.iter().map(|command| Command { ..*command }));
        let mut order: Vec<&str> = Vec::new();
        for command in &commands {
            if !order.contains(&command.category) {
                order.push(command.category);
            }
        }
        // Pane 1 to 9 after the other pane commands: nine rows of little news.
        let numbered = |command: &Command| command.keys.is_some_and(|keys| keys.starts_with(|c: char| c.is_ascii_digit()));
        commands.sort_by_key(|command| (order.iter().position(|name| *name == command.category), numbered(command)));
        commands
    });
    &COMMANDS
}

/// The category of the command with leader keys `keys`.
fn category(keys: &str) -> &'static str {
    match keys.chars().next() {
        Some('1'..='9' | 'w') => "Panes",
        Some('/' | 's') => "Search",
        Some('a') => "AI agents",
        Some('b' | 'f' | '\t') => "Files",
        Some('g') => "Git",
        Some('i') => "Edit",
        Some('l') => "Tabs",
        Some('n') => "Notes",
        Some('p') => "Project",
        Some('T') => "Themes",
        Some('q') => "App",
        _ => "Views",
    }
}

const fn other(category: &'static str, description: &'static str, action: fn() -> Box<dyn Action>) -> Command {
    Command { category, description, keys: None, action }
}

const fn bind(
    keys: &'static str,
    description: &'static str,
    action: fn() -> Box<dyn Action>,
) -> Binding {
    Binding {
        keys,
        description,
        action,
    }
}

/// What a (partial) sequence means.
pub enum Step {
    /// A complete command.
    Run(&'static Binding),
    /// A prefix of one or more commands: wait for more keys.
    Pending,
    /// Nothing starts with this.
    Unbound,
}

/// Looks up the keys typed after Space so far.
pub fn lookup(sequence: &str) -> Step {
    if let Some(binding) = BINDINGS.iter().find(|binding| binding.keys == sequence) {
        return Step::Run(binding);
    }
    if BINDINGS
        .iter()
        .any(|binding| binding.keys.starts_with(sequence))
    {
        Step::Pending
    } else {
        Step::Unbound
    }
}

/// The keys that can follow `sequence`, each with what it does (a command,
/// or `+group` for a prefix), sorted by key.
pub fn hints(sequence: &str) -> Vec<(char, String)> {
    let mut hints: Vec<(char, String)> = Vec::new();
    for binding in BINDINGS {
        let Some(rest) = binding.keys.strip_prefix(sequence) else {
            continue;
        };
        let Some(next) = rest.chars().next() else {
            continue;
        };
        if hints.iter().any(|(key, _)| *key == next) {
            continue;
        }
        // `1` to `9` are listed once, as a range.
        if next.is_ascii_digit() && sequence.is_empty() {
            if next == '1' {
                hints.push(('1', "…9 go to pane by number".to_string()));
            }
            continue;
        }
        let description = if rest.chars().count() == 1 {
            binding.description.to_string()
        } else {
            let prefix = format!("{sequence}{next}");
            let name = GROUPS
                .iter()
                .find(|(keys, _)| *keys == prefix)
                .map_or("more", |(_, name)| *name);
            format!("+{name}")
        };
        hints.push((next, description));
    }
    hints.sort_by_key(|(key, _)| *key);
    hints
}

/// "pf" -> "p f", for showing sequences.
/// How one key of a sequence is shown: Space as "SPC", others as typed.
pub fn key_name(key: char) -> String {
    if key == ' ' {
        "SPC".to_string()
    } else if key == '\t' {
        "TAB".to_string()
    } else {
        key.to_string()
    }
}

/// Space itself is shown as "SPC" (`SPC SPC`, Spacemacs' M-x).
pub fn spaced(sequence: &str) -> String {
    sequence.chars().map(key_name).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Modifiers;

    #[test]
    fn sequences_resolve_step_by_step() {
        assert!(matches!(lookup("p"), Step::Pending));
        assert!(matches!(lookup("pf"), Step::Run(binding) if binding.description.contains("find")));
        assert!(matches!(lookup("/"), Step::Run(_)));
        assert!(matches!(lookup("z"), Step::Unbound));
        assert!(matches!(lookup("pz"), Step::Unbound));
    }

    #[test]
    fn hints_show_commands_and_groups() {
        let top = hints("");
        assert!(top.contains(&('p', "+project".to_string())));
        assert!(top.contains(&('/', "search in project".to_string())));
        let project = hints("p");
        assert!(project.contains(&('f', "find file in project".to_string())));
        assert!(project.contains(&('p', "switch project".to_string())));
        // Sorted by key.
        assert!(project.windows(2).all(|pair| pair[0].0 <= pair[1].0));
    }

    #[test]
    fn leader_keys_are_parsed_and_matched() {
        let leader = LeaderKey::parse("ctrl-f").unwrap();
        assert_eq!(leader.label(), "Ctrl+F");
        let mut keystroke = Keystroke {
            modifiers: Modifiers::control(),
            key: "f".into(),
            key_char: None,
        };
        assert!(leader.matches(&keystroke));
        keystroke.modifiers = Modifiers::none();
        assert!(!leader.matches(&keystroke));

        assert_eq!(LeaderKey::parse("Alt-M").unwrap().label(), "Alt+M");
        assert_eq!(
            LeaderKey::parse("ctrl-space").unwrap().label(),
            "Ctrl+Space"
        );
        assert!(LeaderKey::parse("").is_none());
        assert!(
            LeaderKey::parse("f").is_none(),
            "a bare letter isn't allowed"
        );
        assert!(LeaderKey::parse("hyper-f").is_none());
    }

    #[test]
    fn digits_are_one_hint_and_nested_groups_are_named() {
        let top = hints("");
        assert_eq!(
            top.iter().filter(|(key, _)| key.is_ascii_digit()).count(),
            1
        );
        assert!(hints("f").contains(&('e', "+emacs/settings".to_string())));
        assert!(matches!(lookup("fed"), Step::Run(_)));
        assert!(matches!(lookup(" "), Step::Run(_)));
    }

    #[test]
    fn the_palette_lists_every_command_once_by_category() {
        let commands = commands();
        let all_actions: Vec<&str> = commands.iter().map(|command| (command.action)().name()).collect();
        for binding in BINDINGS {
            let name = (binding.action)().name();
            assert!(name.ends_with("CommandPalette") || all_actions.contains(&name), "{name} is missing");
        }
        assert!(all_actions.iter().any(|name| name.ends_with("BroadcastAll")));
        for (index, command) in commands.iter().enumerate() {
            let later = &commands[index + 1..];
            assert!(later.iter().all(|other| other.description != command.description), "{} twice", command.description);
            // A category is one block.
            let left = later.iter().position(|other| other.category != command.category);
            if let Some(left) = left {
                assert!(later[left..].iter().all(|other| other.category != command.category), "{}", command.category);
            }
        }
    }

    #[test]
    fn every_prefix_has_a_group_name() {
        for binding in BINDINGS {
            let mut chars = binding.keys.chars();
            let first = chars.next().unwrap();
            if chars.next().is_some() {
                let first = first.to_string();
                assert!(
                    GROUPS.iter().any(|(keys, _)| *keys == first),
                    "no group name for prefix {first}"
                );
            }
        }
    }

    #[test]
    fn sequences_are_unique_and_not_prefixes_of_each_other() {
        for a in BINDINGS {
            for b in BINDINGS {
                if !std::ptr::eq(a, b) {
                    assert!(!b.keys.starts_with(a.keys), "{} hides {}", a.keys, b.keys);
                }
            }
        }
    }
}
