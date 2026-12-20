# next-term — Design

A fast, GPU-drawn workspace where tiled terminals, AI agent sessions and a
modal code editor are all panes in one layout.

## Decisions

| Topic | Decision |
|---|---|
| Language | Rust (stable) |
| UI framework | GPUI (fallback: winit + wgpu + cosmic-text) |
| Platforms | macOS and Linux first; Windows later |
| Default editing mode | Vim-style modal, with `SPC` leader; VS Code-style non-modal as an option |
| Config | TOML at `~/.config/next-term/config.toml`, per-project `.next-term.toml` |

## Goals (v1)

### 1. Tiling terminals
- Horizontal/vertical splits, tabs, keyboard resize and focus movement.
- Broadcast groups: input typed once goes to every terminal in the group.
- Named layouts saved and restored per project.
- GPU rendering, scrollback with search.

### 2. AI agent panes
- Agents (`claude`, `pi`, `copilot`, any CLI) are ordinary PTY programs
  launched from profiles; no vendor API integration.
- Launch an agent in the project root with one keystroke.
- Notify when an agent waits for input (BEL, OSC 9, OSC 777).
- "Send to agent": push selection, current file path or a diagnostic into an
  agent pane.
- Files changed on disk by agents reload in open buffers and appear in a diff view.

### 3. Editor
- Vim modal editing; `SPC` leader with a which-key popup
  (`SPC f f` find file, `SPC p /` search project, `SPC a c` open Claude, ...).
- Command palette, file tree, fuzzy finder, multiple cursors.
- tree-sitter highlighting, LSP (completion, go-to-definition, diagnostics),
  git gutter.

### 4. Performance budget
- Cold start < 150 ms; idle memory < 150 MB.
- Open a Linux-kernel-sized repo without blocking the UI.
- Rope buffers, lazily loaded file tree, ripgrep's `ignore`/`grep` crates,
  render only visible rows, all I/O off the UI thread.

## Non-goals (v1)
Plugin system, extension marketplace, debugger, remote development,
collaborative editing, Windows support.

## Architecture

```
crates/
  next-term/        binary: app startup, window, keymap dispatch
  nt-terminal/      PTY + VT emulation (alacritty_terminal); no UI code
  nt-workspace/     pane tree (splits/tabs), layouts, broadcast groups
  nt-editor/        rope buffer (ropey), vim state machine, tree-sitter
  nt-project/       file tree, file reading; later fuzzy finder, search, git (gix)
  nt-lsp/           LSP client (lsp-types + tokio)
  nt-config/        TOML config, profiles, keymaps
```

Panes implement a common trait-like shape: render, handle key, title, focus.
The workspace owns a tree of `Split { axis, children, ratios }` and
`Leaf(Pane)` nodes. A pane is one of `Terminal`, `Agent` (a Terminal with a
profile and notification hooks), `Editor`, `FileTree`, `Diff`.

Keys flow: window → global keymap (leader sequences, pane navigation) →
focused pane. In a terminal pane, everything except a configurable escape
chord goes to the PTY.

## Milestones
1. **M0 skeleton** — window, one working terminal pane, TOML config.
2. **M1 tiling** — splits, tabs, broadcast groups, saved layouts.
3. **M2 agents** — profiles, waiting-for-input alerts, send-to-agent.
4. **M3 editor core** — rope buffer, vim mode + `SPC` leader, tree-sitter,
   file tree, fuzzy finder. *Done except the fuzzy finder; git gutter and
   diff view (from M4) came early.*
5. **M4 dev tools** — LSP, project search, git, diff view.
6. **M5 release** — macOS/Linux packages, large-repo performance tests.
