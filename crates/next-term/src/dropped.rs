//! Files dragged onto a terminal (from the file tree or from another
//! program, such as the desktop's file manager) as text to paste: their
//! paths, quoted for the shell.

use std::path::{Path, PathBuf};

/// The paths separated by spaces, and a space at the end to type on.
pub fn as_arguments(paths: &[PathBuf]) -> String {
    paths.iter().map(|path| quote(path) + " ").collect()
}

/// `path` as one word of a shell command: as it is if it's plain, else in
/// quotes.
fn quote(path: &Path) -> String {
    let path = path.to_string_lossy();
    let is_plain = |ch: char| ch.is_alphanumeric() || "/._-+,:@%".contains(ch);
    if !path.is_empty() && path.chars().all(is_plain) {
        return path.into_owned();
    }
    if !path.contains(char::is_control) {
        return format!("'{}'", path.replace('\'', r"'\''"));
    }
    // A line break or an escape in a name mustn't act as a key: written
    // out, in the $'...' quotes of bash and zsh.
    let mut quoted = String::from("$'");
    for ch in path.chars() {
        match ch {
            '\'' | '\\' => quoted.extend(['\\', ch]),
            ch if ch.is_control() => {
                let mut bytes = [0; 4];
                for byte in ch.encode_utf8(&mut bytes).bytes() {
                    quoted += &format!("\\{byte:03o}");
                }
            }
            ch => quoted.push(ch),
        }
    }
    quoted + "'"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arguments(paths: &[&str]) -> String {
        as_arguments(&paths.iter().map(PathBuf::from).collect::<Vec<_>>())
    }

    #[test]
    fn plain_paths_stay_as_they_are() {
        assert_eq!(arguments(&["/home/me/src/main.rs"]), "/home/me/src/main.rs ");
        assert_eq!(arguments(&["/a", "/perché.txt"]), "/a /perché.txt ");
    }

    #[test]
    fn others_are_quoted() {
        assert_eq!(arguments(&["/my files/a.txt", "/b"]), "'/my files/a.txt' /b ");
        assert_eq!(arguments(&["/it's"]), r"'/it'\''s' ");
        assert_eq!(arguments(&["/$(reboot);x"]), "'/$(reboot);x' ");
        assert_eq!(arguments(&["/~x"]), "'/~x' ");
        assert_eq!(arguments(&["/a\nb\x1b'\\"]), r"$'/a\012b\033\'\\' ");
    }
}
