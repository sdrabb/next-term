//! The tasks of the TODO view there was before Notes had its own list: they
//! were in `~/.config/next-term/TODO.md`, as Markdown (`- [ ] flash the
//! board  due:2026-12-19  created:2026-12-16`). They're copied to the note
//! "To do" once; the file stays as it is.

use std::path::PathBuf;

/// The file they were in.
pub fn path() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("next-term").join("TODO.md"))
}

/// The tasks of `text`: whether each is done, and what it says (its date
/// too; not when it was added or done).
pub fn read(text: &str) -> Vec<(bool, String)> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim_start();
            let rest = line.strip_prefix("- [").or_else(|| line.strip_prefix("* ["))?;
            let (mark, rest) = rest.split_once(']')?;
            let done = match mark {
                " " => false,
                "x" | "X" => true,
                _ => return None,
            };
            let words: Vec<&str> =
                rest.split_whitespace().filter(|word| !word.starts_with("created:") && !word.starts_with("done:")).collect();
            (!words.is_empty()).then(|| (done, words.join(" ")))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasks_are_read() {
        let text = "# TODO\n\n- [ ] flash it #yocto  due:2026-12-19  created:2026-12-16\n- [x] answer  created:2026-12-10  done:2026-12-16\n- a line\n- [ ]\n";
        assert_eq!(read(text), [(false, "flash it #yocto due:2026-12-19".to_string()), (true, "answer".to_string())]);
    }
}
