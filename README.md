# next-term

Tiled terminals, AI agent sessions (Claude, pi, Copilot CLI, ...) and a
Vim-style code editor in one fast, GPU-drawn window. macOS and Linux.

See [docs/DESIGN.md](docs/DESIGN.md) for goals, architecture and milestones.

## Status

- **M0:** window running your shell.
- **M1:** Terminator-style splits, tabs, broadcast, selection and copy.
- **Browsing source** (first part of M3): file tree sidebar and a read-only
  file viewer.

## Build and run

Requires Rust (stable, via [rustup](https://rustup.rs)). On macOS, Xcode
must be installed (for the Metal shader compiler).

```sh
cargo run --release -- [PROJECT_FOLDER]   # default: the current folder
```

## Shortcuts

Terminator's defaults, on macOS and Linux alike.

| Action | Shortcut |
|---|---|
| Split top/bottom | Ctrl+Shift+O |
| Split left/right | Ctrl+Shift+E |
| Close pane | Ctrl+Shift+W |
| Move to neighbouring pane | Alt+Arrows |
| Next / previous pane | Ctrl+Tab, Ctrl+Shift+N / Ctrl+Shift+Tab, Ctrl+Shift+P |
| Resize split | Ctrl+Shift+Arrows |
| Maximise / restore pane | Ctrl+Shift+X |
| New tab / next / previous | Ctrl+Shift+T / Ctrl+PageDown / Ctrl+PageUp |
| Copy / paste | Ctrl+Shift+C / Ctrl+Shift+V (also Cmd+C / Cmd+V on macOS) |
| Select text | Drag; double click = word, triple click = line |
| Font bigger / smaller / reset | Ctrl+= / Ctrl+- / Ctrl+0 |
| Broadcast to all terminals / off | Alt+A / Alt+O |
| Scroll history by a page | Shift+PageUp / Shift+PageDown |
| Full screen | F11 (Ctrl+Cmd+F on macOS) |
| Quit | Ctrl+Shift+Q (also Cmd+Q on macOS) |

**File tree** (Ctrl+Shift+B, or Cmd+B on macOS: show and focus it; again: hide):
`j`/`k` or arrows move, `l`/`h` expand/collapse, Enter opens, Escape returns
to the panes.

**File viewer:** `j`/`k` lines, Ctrl+D/Ctrl+U half page, Ctrl+F/Ctrl+B page,
`gg`/`G` top/bottom.

## Settings

Optional, in `~/.config/next-term/config.toml`:

```toml
[font]
family = "Menlo"
size = 13.0
line_height = 1.25

[terminal]
shell = "/bin/zsh"        # default: $SHELL
scrollback_lines = 10000
option_as_meta = false    # true: Option/Alt sends ESC+key
```

## Code layout

| Crate | Job |
|---|---|
| `crates/next-term` | The app: window, views, input wiring |
| `crates/nt-terminal` | Runs a program in a PTY, keeps its screen; no UI code |
| `crates/nt-workspace` | Split and tab layout logic; no UI code |
| `crates/nt-project` | File tree and file reading; no UI code |
| `crates/nt-config` | Loads settings |
