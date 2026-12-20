//! Spacemacs-style leader keys: `Space`, then a short mnemonic sequence.
//!
//! The leader works wherever plain letters aren't text: in an editor in
//! Normal mode and in the file tree (not in terminals, where Space must
//! reach the shell). The workspace watches keystrokes (see
//! `Workspace::on_keystroke`), collects the sequence, shows which keys can
//! come next (like Spacemacs' "which-key"), and when a sequence is
//! complete dispatches its action to the focused view, exactly as if its
//! shortcut had been pressed.
//!
//! To add a command: add an action (actions.rs), handle it in a view, and
//! list it in [`BINDINGS`]. Prefix keys get a name in [`GROUPS`].

use gpui::Action;

use crate::actions::{
    ClosePane, FindFile, FocusDown, FocusLeft, FocusNextPane, FocusRight, FocusUp, NextTheme, Quit,
    Save, SearchBuffer, SearchProject, SelectTheme, SplitHorizontally, SplitVertically,
    SwitchBuffer, SwitchView, ToggleDiff, ToggleFileTree, ToggleMaximize, ToggleWhitespace,
};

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
    ("b", "buffers"),
    ("f", "files"),
    ("g", "git"),
    ("p", "project"),
    ("q", "quit"),
    ("s", "search"),
    ("t", "toggles"),
    ("T", "themes"),
    ("w", "windows"),
];

/// Every leader command, Spacemacs' keys where it has one.
pub const BINDINGS: &[Binding] = &[
    bind("/", "search in project", || Box::new(SearchProject)),
    bind("'", "terminals (F8)", || Box::new(SwitchView)),
    bind("bb", "open files", || Box::new(SwitchBuffer)),
    bind("bd", "close file", || Box::new(ClosePane)),
    bind("ff", "find file", || Box::new(FindFile)),
    bind("fs", "save", || Box::new(Save)),
    bind("ft", "file tree", || Box::new(ToggleFileTree)),
    bind("gd", "diff against HEAD", || Box::new(ToggleDiff)),
    bind("pf", "find file in project", || Box::new(FindFile)),
    bind("p/", "search in project", || Box::new(SearchProject)),
    bind("qq", "quit", || Box::new(Quit)),
    bind("ss", "search in this file", || Box::new(SearchBuffer)),
    bind("sp", "search in project", || Box::new(SearchProject)),
    bind("tw", "whitespace marks", || Box::new(ToggleWhitespace)),
    bind("Ts", "choose theme", || Box::new(SelectTheme)),
    bind("Tn", "next theme", || Box::new(NextTheme)),
    bind("w/", "split right", || Box::new(SplitVertically)),
    bind("w-", "split below", || Box::new(SplitHorizontally)),
    bind("wd", "close pane", || Box::new(ClosePane)),
    bind("wm", "maximise pane", || Box::new(ToggleMaximize)),
    bind("ww", "next pane", || Box::new(FocusNextPane)),
    bind("wh", "pane left", || Box::new(FocusLeft)),
    bind("wj", "pane below", || Box::new(FocusDown)),
    bind("wk", "pane above", || Box::new(FocusUp)),
    bind("wl", "pane right", || Box::new(FocusRight)),
];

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
pub fn spaced(sequence: &str) -> String {
    sequence
        .chars()
        .map(String::from)
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(
            project,
            vec![
                ('/', "search in project".to_string()),
                ('f', "find file in project".to_string())
            ]
        );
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
