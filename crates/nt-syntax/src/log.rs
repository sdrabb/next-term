//! Highlighting for logs: `journalctl` output, syslog, `dmesg`, BitBake
//! and other `.log` files.
//!
//! Logs have no grammar, so this goes line by line with a few patterns:
//! - the time at the start (`Dec 16 10:23:45`, `2026-12-16T10:23:45.123+01:00`,
//!   `2026-12-16 10:23:45,123`, dmesg's `[   12.345678]`), dimmed;
//! - syslog/journal's host and `unit[pid]:`;
//! - levels: `ERROR`, `FATAL`, `failed` (red), `WARNING` (yellow),
//!   `DEBUG` / `TRACE` (dimmed), `INFO` / `NOTE` (blue-ish); a line
//!   with an error or warning level is coloured whole;
//! - systemd's "Started …" / "Reached target …" (green) and "Failed to …";
//! - journalctl's `-- Boot … --` separators;
//! - quoted strings, numbers, `key=value` keys, URLs and IP addresses.

use std::ops::Range;
use std::sync::OnceLock;

use regex::Regex;

use crate::highlight::{HighlightKind, HighlightSpan};

/// The patterns, built once.
struct Patterns {
    /// The time at the start of a line.
    time: Regex,
    /// Syslog / journal short format after the time: `host unit[pid]:`.
    syslog: Regex,
    /// Level words.
    error: Regex,
    warning: Regex,
    info: Regex,
    debug: Regex,
    /// systemd's good news.
    success: Regex,
    /// Things inside the message.
    string: Regex,
    url: Regex,
    ip: Regex,
    key: Regex,
    number: Regex,
}

fn patterns() -> &'static Patterns {
    static PATTERNS: OnceLock<Patterns> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        let regex = |pattern: &str| Regex::new(pattern).expect("valid log pattern");
        Patterns {
            time: regex(
                r"^(?:\[\s*\d+\.\d+\]|[A-Z][a-z]{2}\s+\d{1,2}\s+\d{2}:\d{2}:\d{2}(?:\.\d+)?|\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}(?:[.,]\d+)?(?:Z|[+-]\d{2}:?\d{2})?|\d{2}:\d{2}:\d{2}(?:[.,]\d+)?)",
            ),
            syslog: regex(r"^(\s+)([\w.-]+)(\s+)([^\s\[:]+)(\[\d+\])?:"),
            error: regex(
                r"(?i)\b(?:error|err|fatal|crit(?:ical)?|alert|emerg(?:ency)?|panic|failed|failure|segfault|exception|traceback)\b|\bE/",
            ),
            warning: regex(r"(?i)\b(?:warn(?:ing)?|deprecated)\b|\bW/"),
            info: regex(r"\b(?:INFO|NOTICE|NOTE|Info|Notice|Note)\b|\bI/"),
            debug: regex(r"(?i)\b(?:debug|trace|verbose)\b|\b[DV]/"),
            success: regex(
                r"^(?:Started|Finished|Reached target|Mounted|Listening on|Created slice|Activated|Succeeded|Successfully)\b|\b(?:succeeded|successful(?:ly)?|done|OK)\b",
            ),
            string: regex(r#""(?:[^"\\]|\\.)*"|'(?:[^'\\\s]|\\.)[^'\\]*'"#),
            url: regex(r#"\b(?:https?|ftp|file|git|ssh)://[^\s"'<>)]+"#),
            ip: regex(r"\b\d{1,3}(?:\.\d{1,3}){3}(?::\d+)?\b|\b(?:[0-9a-fA-F]{1,4}:){4,7}[0-9a-fA-F]{1,4}\b"),
            key: regex(r"\b([A-Za-z_][\w.-]*)="),
            number: regex(r"\b(?:0x[0-9a-fA-F]+|\d+(?:\.\d+)?(?:[kKMGT]i?B|ms|us|s|%)?)\b"),
        }
    })
}

/// Highlights a log.
pub fn highlight(source: &str) -> Vec<HighlightSpan> {
    let mut spans = Vec::new();
    let mut start = 0;
    for line in source.split_inclusive('\n') {
        let content = line.trim_end_matches(['\n', '\r']);
        highlight_line(content, start, &mut spans);
        start += line.len();
    }
    spans
}

/// The line's spans, at `offset` in the source.
fn highlight_line(line: &str, offset: usize, spans: &mut Vec<HighlightSpan>) {
    let patterns = patterns();
    let mut push = |range: Range<usize>, kind: HighlightKind| {
        if !range.is_empty() {
            spans.push(HighlightSpan { range: offset + range.start..offset + range.end, kind });
        }
    };

    // journalctl's separators: "-- Boot 1a2b… --", "-- Logs begin at …",
    // "-- No entries --".
    if line.starts_with("-- ") && line.trim_end().ends_with("--") || line.starts_with("-- Logs begin") || line.starts_with("-- Journal begins") {
        return push(0..line.len(), HighlightKind::Heading);
    }

    // The time, then host and unit[pid].
    let mut message_start = 0;
    if let Some(time) = patterns.time.find(line) {
        push(time.range(), HighlightKind::Comment);
        message_start = time.end();
        if let Some(captures) = patterns.syslog.captures(&line[message_start..]) {
            let at = |index: usize| captures.get(index).map(|m| m.start() + message_start..m.end() + message_start);
            if let Some(host) = at(2) {
                push(host, HighlightKind::Type);
            }
            if let Some(unit) = at(4) {
                push(unit, HighlightKind::Function);
            }
            if let Some(pid) = at(5) {
                push(pid, HighlightKind::Number);
            }
            message_start += captures.get(0).map_or(0, |m| m.end());
        }
    }
    let message = &line[message_start..];
    let trimmed_at = message.len() - message.trim_start().len();
    let text = message.trim_start();

    // A line with an error or a warning is coloured whole: it's what you're
    // looking for in a log.
    let level = if patterns.error.is_match(text) {
        Some(HighlightKind::LogError)
    } else if patterns.warning.is_match(text) {
        Some(HighlightKind::LogWarning)
    } else {
        None
    };
    if let Some(level) = level {
        return push(message_start + trimmed_at..line.len(), level);
    }
    if patterns.debug.find(text).is_some_and(|m| m.start() < 40) {
        return push(message_start + trimmed_at..line.len(), HighlightKind::Comment);
    }

    // Other lines: the parts worth noticing, without overlaps.
    let mut taken: Vec<(Range<usize>, HighlightKind)> = Vec::new();
    let mut take = |range: Range<usize>, kind: HighlightKind| {
        let range = range.start + message_start..range.end + message_start;
        if !taken.iter().any(|(other, _)| other.start < range.end && range.start < other.end) {
            taken.push((range, kind));
        }
    };
    if let Some(found) = patterns.success.find(message.trim_start()) {
        let shift = trimmed_at;
        take(found.start() + shift..found.end() + shift, HighlightKind::LogSuccess);
    }
    if let Some(found) = patterns.info.find(message) {
        take(found.range(), HighlightKind::Keyword);
    }
    for found in patterns.url.find_iter(message) {
        take(found.range(), HighlightKind::Link);
    }
    for found in patterns.string.find_iter(message) {
        take(found.range(), HighlightKind::String);
    }
    for found in patterns.ip.find_iter(message) {
        take(found.range(), HighlightKind::Constant);
    }
    for captures in patterns.key.captures_iter(message) {
        if let Some(key) = captures.get(1) {
            take(key.range(), HighlightKind::Property);
        }
    }
    for found in patterns.number.find_iter(message) {
        take(found.range(), HighlightKind::Number);
    }
    taken.sort_by_key(|(range, _)| range.start);
    for (range, kind) in taken {
        push(range, kind);
    }
}

/// The spans of one line of terminal output, if it looks like a log line
/// (it starts with a time, or it's one of journalctl's `-- … --`
/// separators). Other output (prompts, `ls`) gets `None`: it isn't a log.
pub fn log_line(line: &str) -> Option<Vec<HighlightSpan>> {
    let separator = line.starts_with("-- ") && line.trim_end().ends_with("--");
    if !separator && !patterns().time.is_match(line) {
        return None;
    }
    let mut spans = Vec::new();
    highlight_line(line, 0, &mut spans);
    Some(spans)
}

/// Whether `text` (the start of a file) looks like a log: most of its first
/// non-empty lines start with a time, or it's journalctl output.
pub fn looks_like_log(text: &str) -> bool {
    let lines: Vec<&str> = text.lines().filter(|line| !line.trim().is_empty()).take(20).collect();
    if lines.is_empty() {
        return false;
    }
    if lines[0].starts_with("-- Logs begin at") || lines[0].starts_with("-- Journal begins at") {
        return true;
    }
    let timed = lines.iter().filter(|line| patterns().time.is_match(line)).count();
    lines.len() >= 3 && timed * 10 >= lines.len() * 7
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The (text, kind) pairs of the spans.
    fn kinds(source: &str) -> Vec<(&str, HighlightKind)> {
        highlight(source).into_iter().map(|span| (&source[span.range], span.kind)).collect()
    }

    #[test]
    fn journal_lines() {
        let line = "Dec 16 10:23:45 yocto-box systemd[1]: Started Network Manager.";
        assert_eq!(
            kinds(line),
            [
                ("Dec 16 10:23:45", HighlightKind::Comment),
                ("yocto-box", HighlightKind::Type),
                ("systemd", HighlightKind::Function),
                ("[1]", HighlightKind::Number),
                ("Started", HighlightKind::LogSuccess),
            ]
        );
        let failed = "Dec 16 10:23:46 yocto-box kernel: usb 1-1: device descriptor read/64, error -71";
        assert_eq!(kinds(failed).last(), Some(&("usb 1-1: device descriptor read/64, error -71", HighlightKind::LogError)));
        let warning = "2026-12-16T10:23:45.123+01:00 host app[42]: WARNING: low memory";
        assert_eq!(kinds(warning).last(), Some(&("WARNING: low memory", HighlightKind::LogWarning)));
        assert_eq!(kinds("-- Boot 1a2b3c4d --"), [("-- Boot 1a2b3c4d --", HighlightKind::Heading)]);
    }

    #[test]
    fn only_log_lines_of_terminal_output() {
        let line = "Dec 16 10:23:45 yocto-box systemd[1]: Started Network Manager.";
        assert_eq!(log_line(line), Some(highlight(line)));
        assert!(log_line("[   12.345678] usb 1-1: new device").is_some());
        assert!(log_line("-- Boot 1a2b3c4d --").is_some());
        assert_eq!(log_line("me@box:~$ ls -l"), None);
        assert_eq!(log_line("total 42 error.txt"), None);
        assert_eq!(log_line(""), None);
    }

    #[test]
    fn message_parts() {
        let line = "[    1.234567] eth0: link up, speed=1000 addr 192.168.1.10 see \"docs\"";
        assert_eq!(
            kinds(line),
            [
                ("[    1.234567]", HighlightKind::Comment),
                ("speed", HighlightKind::Property),
                ("1000", HighlightKind::Number),
                ("192.168.1.10", HighlightKind::Constant),
                ("\"docs\"", HighlightKind::String),
            ]
        );
        // BitBake's levels.
        assert_eq!(kinds("NOTE: Executing Tasks"), [("NOTE", HighlightKind::Keyword)]);
        assert_eq!(kinds("ERROR: Task failed"), [("ERROR: Task failed", HighlightKind::LogError)]);
        // Offsets on later lines are right.
        let two = "ok line\nDEBUG: details";
        assert_eq!(kinds(two), [("DEBUG: details", HighlightKind::Comment)]);
    }

    #[test]
    fn recognises_logs_by_content() {
        let journal = "Dec 16 10:23:45 box a: x\nDec 16 10:23:46 box a: y\nDec 16 10:23:47 box b: z\n";
        assert!(looks_like_log(journal));
        assert!(looks_like_log("-- Logs begin at Mon 2026-12-14 --\n"));
        assert!(!looks_like_log("fn main() {\n    println!(\"hi\");\n}\n"));
        assert!(!looks_like_log("12:00:00 one line only\n"));
    }
}
