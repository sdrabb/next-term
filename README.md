# next-term

Tiled terminals, AI agent sessions (Claude, pi, Copilot CLI, ...) and a
Vim-style code editor in one fast, GPU-drawn window. macOS and Linux.

See [docs/DESIGN.md](docs/DESIGN.md) for goals, architecture and milestones.

## Status

- **M0:** window running your shell.
- **M1:** Terminator-style splits, tabs, broadcast, selection and copy.
- **Editing** (most of M3): file tree sidebar and a Vim-style editor with
  syntax highlighting (including Yocto/BitBake) and git diff markers.

## Build and run

Requires Rust (stable, via [rustup](https://rustup.rs)). On macOS, Xcode
must be installed (for the Metal shader compiler).

```sh
cargo run --release -- [PROJECT_FOLDER]   # default: the current folder
```

## Two views: Terminals and Code (F8)

The window has two views, each with its own tabs and splits:

- **Terminals**: your shells and AI agent sessions (claude, pi, copilot, ...).
  Ctrl+Shift+T opens another session in a new tab.
- **Code**: the project file tree and editors.

**F8** switches between them (or click their names in the bar at the top).
Each view keeps its tabs, splits and focus while you're in the other.
Opening a file from the tree goes to the Code view.

The Code view follows your terminal: `cd` somewhere, press F8, and the file
tree opens at that folder. A folder outside the current project switches
the tree (and the finder and search) to that folder's git repository.

## Leader keys (Spacemacs style)

Press `Space` in an editor (Normal mode) or in the file tree, then a
sequence. A panel at the bottom shows which keys can come next.

| Keys | Does |
|---|---|
| `SPC p f` / `SPC f f` | Find a file in the project (fuzzy) — also Cmd+P |
| `SPC /` / `SPC s p` | Search text in the project (regex, smart case) — also Cmd+Shift+F |
| `SPC s s` | Search lines in the current file |
| `SPC b b` | Jump to an open file |
| `SPC b d` | Close the file |
| `SPC f s` | Save |
| `SPC f t` | Show/hide the file tree |
| `SPC g d` | Diff against the last commit |
| `SPC t w` | Show/hide whitespace marks |
| `SPC w /` / `SPC w -` | Split right / below (with a terminal) |
| `SPC w h j k l` / `SPC w w` | Move to the pane left/down/up/right / next |
| `SPC w d` / `SPC w m` | Close / maximise the pane |
| `SPC '` | Switch to the Terminals view |
| `SPC q q` | Quit |

In the finder: type to filter, Up/Down (or Ctrl+N/Ctrl+P) to move, Enter
opens (at the matching line for searches), Escape closes.

## Shortcuts

Terminator's defaults, on macOS and Linux alike.

| Action | Shortcut |
|---|---|
| Switch Terminals / Code view | F8 (not a Terminator key) |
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

**Editor** (opens when you pick a file in the tree). Vim keys, starting in
Normal mode:

| | Keys |
|---|---|
| Move | `h j k l` / arrows, `w b e`, `0 ^ $`, `gg G`, Ctrl+D/U, Ctrl+F/B, counts (`5j`) |
| Insert | `i a I A o O`, Esc back to Normal |
| Edit | `x`, `dd`, `dw`, `d$`, `cw`, `cc`, `yy`, `p P`, `J`, `r<char>`, `D C Y` |
| Visual | `v` / `V`, then `d y c` |
| Undo / redo | `u` / Ctrl+R |
| Search | `/text` Enter, then `n N` |
| Commands | `:w`, `:q`, `:q!`, `:wq`, `:x`, `:<line>` |
| Save | Ctrl+S (Cmd+S on macOS), `SPC f s` |
| Diff against the last commit | Ctrl+Shift+D or `SPC g d` (Esc closes) |

The gutter marks lines changed since the last git commit: green for added,
blue for modified, red where lines were deleted. Spaces and tabs show as
faint `·` and `→` marks (setting `render_whitespace`, or `SPC t w`). Closing an editor with
unsaved changes warns first; close again to discard them.

Highlighted languages: Rust, C, C++, Python, Go, JavaScript, TypeScript/TSX,
Bash, JSON, TOML, YAML, Markdown, HTML, CSS, Make, CMake, diff/patch, and
BitBake (`.bb`, `.bbappend`, `.bbclass`, `.inc`, and `.conf` under `conf/`).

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

[editor]
render_whitespace = true  # show spaces as · and tabs as →
```

## Code layout

| Crate | Job |
|---|---|
| `crates/next-term` | The app: window, views, input wiring |
| `crates/nt-terminal` | Runs a program in a PTY, keeps its screen; no UI code |
| `crates/nt-workspace` | Split and tab layout logic; no UI code |
| `crates/nt-project` | File tree; no UI code |
| `crates/nt-editor` | Text buffer, Vim editing, git diff; no UI code |
| `crates/nt-syntax` | Language detection and tree-sitter highlighting; no UI code |
| `crates/nt-config` | Loads settings |
