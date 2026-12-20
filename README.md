# next-term

Tiled terminals, AI agent sessions (Claude, pi, Copilot CLI, ...) and a
Vim-style code editor in one fast, GPU-drawn window. macOS and Linux.

See [docs/DESIGN.md](docs/DESIGN.md) for goals, architecture and milestones.

## Status

**M0:** one window running your shell.

## Build and run

Requires Rust (stable, via [rustup](https://rustup.rs)). On macOS, Xcode
must be installed (for the Metal shader compiler).

```sh
cargo run --release
```

## Shortcuts

| Action | macOS | Linux |
|---|---|---|
| Paste | Cmd+V | Ctrl+Shift+V |
| Scroll history by a page | Shift+PageUp / PageDown | same |
| Quit | Cmd+Q | Ctrl+Shift+Q |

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
| `crates/nt-config` | Loads settings |
