# next-term

Tiled terminals, AI agent sessions (Claude, pi, Copilot CLI, ...) and a
Vim-style code editor in one fast, GPU-drawn window. macOS and Linux.

See [docs/DESIGN.md](docs/DESIGN.md) for goals, architecture and milestones.

## Status

Early but used every day (0.8). What works today:

- **Terminals:** Terminator-style splits, tabs, broadcast input, named
  terminals, selection and copy, scrollbars, log colours; AI agent sessions
  (Claude, pi, Copilot CLI, ...) that resume where you left them.
- **Code:** file tree, tabs, and an editor with Vim or VS Code-style
  editing, tree-sitter highlighting (including Yocto/BitBake, device trees
  and big log files), git change marks, project search and a file finder.
- **Git:** a Changes view like git-cola (stage single lines, commit,
  fetch/pull/push) and a History view like gitk.
- **More:** Analyze mode to grep a file, a TODO list, Zim notes, a system
  and network monitor, Spacemacs-style leader keys, over 50 themes.

Linux (X11 and Wayland) and macOS. Bugs and missing pieces: please open an
issue.

## Install a release

Ready-made builds are on the
[releases page](https://github.com/sdrabb/next-term/releases): one archive
per system.

### Linux (Ubuntu 22.04 or newer, x86_64)

1. **Install what it needs to run.** next-term draws with the GPU through
   Vulkan, and reads the keyboard with xkbcommon:

   ```sh
   sudo apt update
   sudo apt install mesa-vulkan-drivers libvulkan1 libxkbcommon-x11-0 \
       libxkbcommon0 libwayland-client0 libfontconfig1 libfreetype6
   ```

   With NVIDIA's own driver, Vulkan comes with the driver instead of
   `mesa-vulkan-drivers`. To check that Vulkan works:
   `sudo apt install vulkan-tools && vulkaninfo --summary`.

2. **Download and unpack** `next-term-<version>-linux-x86_64.tar.gz`,
   from the releases page or with the GitHub CLI:

   ```sh
   gh release download v0.8.1 --repo sdrabb/next-term --pattern '*linux*'
   tar -xzf next-term-v0.8.1-linux-x86_64.tar.gz
   ```

3. **Run it** with a project folder (default: the current folder):

   ```sh
   ./next-term-v0.8.1-linux-x86_64/next-term ~/my/project
   ```

4. **Optional: install it** so `next-term` works from anywhere and is in
   the Dash / applications menu with its icon (pin it with right-click ›
   Pin to Dash):

   ```sh
   ./next-term-v0.8.1-linux-x86_64/install.sh
   ```

   From a clone, after `cargo build --release`:
   `packaging/linux/install.sh`. Run it again after a rebuild to update;
   `install.sh --uninstall` removes it. It puts the binary in
   `~/.local/bin` (on the PATH on Ubuntu after logging in again), the
   icon in `~/.local/share/icons` and `next-term.desktop` in
   `~/.local/share/applications`. The window says it's `next-term`
   (`StartupWMClass`), so even when started from a terminal it shows with
   its icon, not as an unknown app.

It works on both Wayland and X11 (Ubuntu's default session is Wayland).
If it doesn't start, run it from a terminal with `RUST_LOG=info` to see
why; "no Vulkan device" or a `vk` error means the Vulkan driver is
missing (step 1). On Linux, the shortcuts use Ctrl where macOS uses Cmd.

### macOS

`macos-arm64` is for Apple Silicon, `macos-x86_64` for Intel. The archive
holds `next-term.app`, with its icon for the Dock, Launchpad and
Spotlight: drag it to Applications (`cp -R next-term.app /Applications/`).
From a clone, `packaging/macos/make-app.sh` makes it from
`target/release/next-term`. Started as a bare binary from a terminal,
macOS shows a generic icon in the Dock; started as the app, the real one. The binary
isn't signed, so the first time macOS refuses to open it. Allow it with
`xattr -d com.apple.quarantine ./next-term`, or in System Settings ›
Privacy & Security.

### How releases are made

GitHub Actions (`.github/workflows/release.yml`) builds and publishes them
when a version tag such as `v0.8.1` is pushed.

## Build and run

Requires Rust (stable, via [rustup](https://rustup.rs)). On macOS, Xcode
must be installed (for the Metal shader compiler). On Ubuntu, the build
needs these development packages:

```sh
sudo apt install build-essential pkg-config cmake clang libfontconfig-dev \
    libfreetype-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev \
    libx11-dev libx11-xcb-dev libxcb1-dev libvulkan-dev libssl-dev libzstd-dev
```

```sh
cargo run --release -- [PROJECT_FOLDER]   # default: the current folder
```

## Two views: Terminals and Code (Ctrl+Shift+Space)

The window has two views, each with its own tabs and splits:

- **Terminals**: your shells and AI agent sessions (claude, pi, copilot, ...).
  Ctrl+Shift+T opens another session in a new tab.
- **Code**: the project file tree and editors.

**Ctrl+Shift+Space** switches between them on any keyboard. Also:
Ctrl+` (on layouts with a backtick key), Cmd+1 / Cmd+2 on macOS, `SPC '` in the editor or
file tree, or a click on the view's icon in the bar at the top.
Each view keeps its tabs, splits and focus while you're in the other.
Opening a file from the tree goes to the Code view.

**The bar at the top**, from the left: open a folder or file; the views
(Terminals, Code, Changes, History, TODO) as icons, the shown one with its
name, and badges for changed files and overdue tasks; the file tree's
button (in the Code view); the tabs; the network and system monitor. Hover
anything for its name and shortcut. When the tabs don't fit, scroll them
with the mouse wheel, or click **▾** for a list to pick from. **+** opens
a terminal, or in the Code view a file of the project.
**Click a git mark** (the coloured bar left of the line numbers) to see
the change, as in VS Code: what the lines were (red) and are now
(green), with **Revert** (puts the committed lines back; undo with `u`
/ Ctrl+Z), **Stage** (saves, then stages just this change), **Commit…**
(opens Changes), ↑ / ↓ for the previous / next change, and × or Escape
to close.

**TODO view** (F12, Alt+4 / Cmd+4, `SPC t t`, or "TODO" in the bar; the
bar shows how many are overdue, in red). Two tabs, Tab switches:

- **Tasks**: your tasks, one list for every project, kept in
  `~/.config/next-term/TODO.md` (created on the first task), by due date: Overdue, Today, This week, Later, No
  date, Done. `a` adds a task: write `due:fri`, `due:tomorrow`,
  `due:+3d`, `due:2w` or `due:2026-12-20` in it for a date, `#tags` for
  tags. Each task records the day it was added (`created:`) and shows it:
  "added 2026-12-16 · 3 days ago". `x` (or Space, or a click on its box) marks it done (with the
  date), `e` edits it, `d` deletes it (asks first), Enter opens
  `TODO.md` at that line. It's plain Markdown, so editing it by hand
  works too:

  ```text
  - [ ] flash the new image #yocto  due:2026-12-19  created:2026-12-16
  - [x] answer the review  created:2026-12-10  done:2026-12-16
  ```

- **In the code** (of the current project): every `TODO`, `FIXME`, `HACK`, `XXX` and `BUG` comment,
  with who wrote it and how long ago (git blame), oldest first; a date
  in the comment (`TODO(2026-12-20): …` or `… due:fri`) makes it due like
  a task. `m` shows only yours, Enter opens the line.

In both, `/` filters, `h` hides done tasks, `r` re-reads, `q` or Escape
leaves.

Typing a task, an edit or a filter works like a normal text field: ←/→,
Home/End, Ctrl+←/→ by word, Delete, Ctrl+Backspace, Ctrl+A/E/U/W as in
the shell, Ctrl+V to paste and Ctrl+C to copy (Cmd on macOS).

**Investments view** (optional, off by default: no view and no network
requests until you turn it on). Turn the tab on or off with `SPC t I`,
"Show / Hide the Investments tab" in the **Open ▾** menu or Ctrl+Shift+P,
or by right-clicking the Invest pill; it takes effect at once and is saved
in `~/.config/next-term/config.toml`:

```toml
[investments]
enabled = true
# refresh_minutes = 15   # during market hours (Mon–Fri 8–18)
# hide_amounts = true    # start with amounts hidden
```

Then Alt+5 (Cmd+5), `SPC t i`, or "Invest" in the bar, which shows
today's change as a percentage (never an amount) and `⚠ N` for price
alerts. What you hold lives in `~/.config/next-term/portfolio.toml`, outside
every project, so it can't be committed by accident; only tickers, ISINs and fund names
are sent to Yahoo Finance, to get prices (no account or key needed):

```toml
base_currency = "EUR"

[[buy]]
symbol = "VWCE.DE"     # .DE Xetra, .MI Milan
date = "2025-03-10"
quantity = 12
price = 118.40
fees = 2.95

[[sell]]               # and [[dividend]] symbol, date, amount
symbol = "VWCE.DE"
date = "2026-06-01"
quantity = 2
price = 150.10

[[cash]]
name = "Savings"
amount = 5000

[[alert]]
symbol = "VWCE.DE"
below = 140            # and/or above = 180
```

The view shows the totals (value, today, gain on holdings, realised gains
from sells and dividends, invested, cash), the holdings' value over
1W/1M/3M/6M/1Y (`1`–`5`), how the portfolio is split, and a row per ETF:
quantity, average cost (fees included), price, day, value, gain, weight
and its last 30 days. Amounts start hidden as `••••` for screen sharing;
`H` shows them (percentages always show). `a` adds a buy (`VWCE.DE 12
118.40 2025-03-10 fees 2.95`; the date defaults to today), `s` a sell,
`d` a dividend, `e` opens the file, `r` fetches prices, Enter opens the
ETF on Yahoo Finance. Prices are cached in `~/.cache/next-term`, so the
view opens offline and says how old they are.
Each row says where and when its price is from ("XETRA 15:27"). US
shares (Nasdaq, NYSE) use the pre-market (from 10:00 Italian time) and
after-hours (until 02:00) prices when newer, as brokers like Trade
Republic trade them in euros nearly all day; a broker's own euro price can
still differ a little (its exchange, spread and exchange rate).

**Trade Republic** (or any broker): instead of every buy, a position can
be written as the broker shows it, with `[[holding]]`:

```toml
[[holding]]
isin = "IE00BK5BQT80"     # the ticker is looked up: Xetra first, then Milan
quantity = 25.5
average_price = 112.35    # optional: the app's average buy price, for gains
price = 162.16            # optional: used when there's no live price
account = "Trade Republic"
```

`i` in the view imports Trade Republic's **transactions export** (the
CSV, `transactions_<from>_<to>.csv`): every buy and sell becomes a
`[[buy]]` / `[[sell]]` with its date, price and fees (keyed by ISIN), so
gains and the chart are right; interest on cash becomes `[[interest]]`
(after tax, counted as realised); the cash balance is the sum of the
file's movements, so export from the account's opening. Names, IBANs and
card payments aren't copied.

Or `i` with a **net worth statement** (the PDF
from the app's documents; the newest one in Downloads is proposed): every
position becomes a `[[holding]]` and the cash a `[[cash]]`, between two
marker lines in `portfolio.toml`. Importing a newer export (CSV or PDF)
replaces them, and a statement import keeps the `average_price` (and `symbol`) lines you added. The
statement has no buy prices, so gains show once you add `average_price`
from the app. Positions without a market price use the statement's.
Entries with an `account` are added up by account. It needs `pdftotext`
(poppler-utils, part of Ubuntu's desktop).

**Open the lines on the website:** select some lines (or just put the
cursor on one) and choose **Open on the website** in the right-click menu
(`SPC g o`, or "open the lines on the website" in Ctrl+Shift+P): the
browser shows them highlighted on GitHub, GitLab, Bitbucket, Azure DevOps
or Gitea / Codeberg, from the `origin` remote (SSH aliases such as
`github.com-work` included). **Copy web link to the lines** (`SPC g y`)
copies the link instead, to send to someone. The link is to the commit
you're on (a permalink) when it's pushed, else to the branch; the status
line says so, and warns when the file has uncommitted changes (the
website's lines may differ).

**Give lines to an AI agent:** select part of a file and press Ctrl+Shift+L
(or `SPC a a`, or **Give to the AI agent** in the right-click menu). Where
the lines are (`src/main.rs:10-20`) and their text go into the prompt of the
agent running in a terminal, and you're taken there to type your question:
nothing is sent until you press Enter. With several agents running, you
choose one from a list; with nothing selected, it's the cursor's line. Text
over 50 kB isn't pasted, only where it is. The agents it looks for are
those of `[[agents]]` in the settings (claude, copilot and pi by default).

**Search in the project** (`SPC /`, Ctrl+Shift+F) has **files to
include** and **files to exclude** lines, as in VS Code: Tab moves
between the query and them. Comma-separated: a name matches anywhere
(`*.rs`, `tests`, `target`), a path from the project folder (`src/ui`,
`crates/*/src`, `docs/**/*.md`), and `!pattern` in the include line
excludes. They're kept for the next search.

**Where you are in a file:** a scrollbar on the right of the editor
shows the part on screen; drag it, or click the track to jump. Marks on
it show the changed lines (green added, yellow modified, red deleted),
the selection and the cursor; a file git doesn't track yet is all
green. They follow commits, checkouts and stashes within a few seconds.
The status line shows the line out of the
total and Top / Bot / All / a percentage, as in Vim.

**Working with files:** right-click a file, a folder or empty space in
the tree for New file / New folder, Rename, Duplicate, Cut / Copy /
Paste, Delete (to the trash, after asking), Copy file name / path /
relative path, Open terminal here, and Show in file manager. With the tree focused, the
same have keys (as in nvim-tree): `a` new file (`src/new/mod.rs` makes the
folders too; end with `/` for a folder), `A` new folder, `r` or F2
rename, `D` duplicate, `y` copy, `x` cut, `p` paste, `d` or Delete
delete, `c` / `C` copy the path / relative path, `R` refresh. Names are
typed at the top of the tree. Open files follow a rename or move.

Each file opens in its own tab in the bar, as in VS Code (a file that's
already open just shows its tab). Click a tab's **×** (or middle-click
the tab) to close it; **●** marks unsaved changes, and closing such a tab
warns first: click again to discard them. Hover a tab for the full path.
Drag the file tree's right edge to make it narrower or wider (double-click
the edge for the default width); the width is remembered with the session.

The Code view follows your terminal: `cd` somewhere, switch to Code, and the file
tree opens at that folder. A folder outside the current project switches
the tree (and the finder and search) to that folder's git repository.
With several terminals, it follows the one you last used in the Terminals
view (the focused pane of the shown tab). The project's name is at the top
of the file tree, and in the tooltip of the bar's Code icon.

Right-click a terminal for a menu: copy/paste, split, new tab, maximise,
close, broadcast, wrap or scroll long lines, clear scrollback, reset,
zoom, open its folder in Code, and themes.

**Naming a terminal:** double-click its title bar or its tab and type. Enter
or a click elsewhere keeps the name, Escape doesn't (Ctrl+U clears the box).
The name stays whatever the program calls itself, and is saved with the
session; an empty name goes back to the program's title.

**Scrollbars in a terminal:** the one at the right shows where you are in
the history; drag it, or click the track to jump. Long lines normally wrap
to the pane's width. "Don't wrap long lines" in the right-click menu (or
`SPC t l`, or the command palette) keeps them whole in that terminal, up to
300 columns, and you scroll sideways with the bar at the bottom, Shift +
the mouse wheel or a touchpad. Programs then believe the terminal is 300
columns wide, so tables and progress bars get wide too; full-screen ones
(vim, less, htop) still get the visible width. The history takes more
memory meanwhile.

## Analyze mode (grep a file)

Besides Vim and VS Code keys, an editor has a third mode for *reading*
a file, such as a big log: **Analyze**. Turn it on with `SPC t a`,
Ctrl+Shift+A, or "Analyze" in the editor's right-click menu, and off the
same way, or with Esc / `q`. The file is read-only there.

- `/` (or `|`) types a grep: its options and pattern, as you would after
  `grep` in a shell, e.g. `-i error`, `-v debug`, `-E "disk (full|gone)"`,
  `-w id`, `-C 2 panic`. The lines update as you type: only the matching
  ones stay, with their line numbers in the file, their syntax or log
  colours, and the matches highlighted. Enter keeps the grep, Esc drops it.
- Each grep narrows the previous one, like a pipe:
  `grep -i error | grep -v timeout`. Backspace (or `u`) undoes the last
  one, `c` clears them all.
- `j` / `k`, arrows, Ctrl+D / Ctrl+U, PgUp / PgDn, `g` / `G` move; `n` / `N`
  jump between matches (skipping `-C` context lines).
- Scrollbars as in the editor: the one at the right for the lines shown,
  and one along the bottom when lines are too long to fit (or Shift + the
  mouse wheel, or a sideways swipe on a touchpad).
- Enter, `o` or a double-click opens the line in the editor. The greps are
  kept: Analyze mode comes back to them, run again on the current text.
- `y` copies the line, `Y` every line shown.

It runs your system's `grep`, so all of its options work.

## Split panes and the system monitor

Drag the line between two split panes (terminals or editors) to give one
more room; double-click it to share the space equally again. The sizes
are saved with the session. Ctrl+Shift+arrows still resize from the
keyboard.

The right end of the bar always shows CPU and memory use; above 85% they
turn red. Hover it for the memory in GB, the network traffic (↓ received,
↑ sent per second) and the main interface with its IPv4 address. Click it
for the details: host and uptime, load, swap, the default gateway, DNS servers,
and every interface with its addresses, MAC and traffic (click an
address to copy it).

**Internet route** (Linux with NetworkManager): left of those, an
icon is the network the computer reaches the internet through (hover it
for its name), yellow when NetworkManager detects no internet on it. Click it, or `SPC t r`,
to use another connected network, or "Automatic" to let the system
decide again. It applies to the whole computer, not only next-term, and
connections that are open (SSH, downloads) may drop. Only the live
priorities (route metrics) change, not the saved network profiles:
reconnecting a network or rebooting undoes it.

**Network cards off and on:** in the system monitor's details, each card
has a switch, and those turned off stay listed so you can turn them on
again. The internet route menu has the same ("Turn off Wi-Fi · Home").
A card stays off until you turn it on, and next-term asks first if the
internet goes through it. It's disconnected, not powered down. Cards
without a cable, and interfaces NetworkManager doesn't manage (Docker's,
loopback), have no switch.

## Changes view (git, like git-cola)

**F9** (Cmd+3 on macOS, `SPC g s`, Ctrl/Cmd+Shift+G in VS Code mode, or
"Changes" in the bar, which also shows how many files changed) opens the
Changes view; F9 or `q` goes back.

- It shows the repository of where you are: from the Terminals view, the
  focused terminal's folder (after a `cd`); from the Code view, the
  focused file's. If that isn't in a git repository (a terminal in your
  home folder), it's the file tree's project. The header names the
  repository (hover: its full path); click it, or press `R`, to switch to
  another one you have open (other terminals' and files' repositories,
  recent projects). History picks its repository the same way.
- Left: the **Unstaged** files (including new ones) and the **Staged**
  ones. Right: the diff of the selected file. The header shows the branch
  and how many commits are to push (↑) and to pull (↓). Drag the edge
  between the lists and the diff, or the top edge of the commit area, to
  resize them (double-click an edge for the default size); the line
  between Unstaged and Staged drags too.
- **Files:** `j` / `k` (or arrows) select a file; `s` or Enter stages it
  (in the staged list: unstages it); double-click does the same. `S`
  stages everything, `U` unstages everything.
- **Hunks and lines:** Tab (or `l`) moves into the diff, where a cursor
  line moves with `j` / `k`, and `]` / `[` (or `n` / `p`) jump between
  hunks. `s` stages the hunk under the cursor. To stage *some lines*,
  select them first: `v` then `j` / `k`, or Shift+arrows, `J` / `K`,
  Shift+click, or drag with the mouse; then `s`. In a staged file's diff,
  `s` unstages instead. Tab, `h` or Escape go back to the lists.
- **Throwing changes away** (always asks first; `y` or Enter = yes):
  - `d` in the diff discards the selected lines (or the hunk) from the
    working tree;
  - `d` on a file in the Unstaged list discards its unstaged changes, and
    keeps the staged ones (a new, untracked file is deleted);
  - `d` on a file in the Staged list resets it to the last commit, losing
    both staged and unstaged changes.

  The buttons above the diff do the same.
- **Remote:** `f` fetch, `F` pull, `P` push (magit's keys), or the Fetch,
  Pull and Push buttons. A branch with no upstream is pushed to `origin`
  and tracks it. There's no terminal to type a password into, so use an
  SSH agent (`ssh-add`) or a git credential helper.
- **Force push:** after an amend or a rebase a push is rejected; the view
  then offers to force push (`y` / Enter), or use the **Force push…**
  button. It uses `--force-with-lease`: refused if someone else pushed
  to the branch since your last fetch, so their commits aren't lost.
- **Commit:** `c` (or a click) goes to the commit message, and Ctrl+Enter
  (Cmd+Enter) commits. `a` or the Amend box amends the last commit (its
  message is loaded to edit). The message area can be made **Smaller** (to one
  line; again to restore) or **Bigger** with its buttons, or resized by
  dragging the grip on its top edge.
- **Edit a changed file:** `o` or `e`, the **Open in Code** button over
  the diff, or a double-click on a diff line opens the file in the Code
  view, with the cursor on that change (on the first change if you
  haven't moved into the diff). `r` or F5 refreshes (it also
  refreshes on its own every few seconds).

Git runs as the `git` command, so your settings, hooks and commit signing
apply. Not there yet: branches, stash and history.

## History view (commits, like gitk)

**F10** (or `SPC g l`, or "History" in the bar) shows the commit history
of the repository you're in (the focused terminal's or file's, as the
Changes view does); F10, `q` or Escape go back.

- Top: the commit graph, with branches, tags, `HEAD` and remote branches
  as badges, and each commit's id, message, author and age. **All
  branches** is on by default, like `gitk --all` (every branch, tag,
  remote branch and stash): `a` or the button switches to only what
  `HEAD` reaches. The first 2000 commits load at once, more as you
  scroll to the end.
- Bottom: the selected commit's details and message, the diff of the
  selected file, and (right) the files it changed, against its first
  parent.
- Keys: `j` / `k`, PgUp / PgDn, `g` / `G` move through the commits; Tab
  (or Enter) goes to the files, then the diff, where `j` / `k`, `d` /
  `u` scroll and `J` / `K` change file; `h` or Escape come back.
- `/` finds text in the messages, authors, ids and branch names; `S`
  finds the commits that add or remove some text (`git log -S`, gitk's
  "containing"). `n` / `N` go to the next / previous match.
- `y` copies the commit id; `o` (or a double-click on a file) opens the
  file in the editor; `r` refreshes.
- **Filter (`f`):** type what to keep, like `author:alberto since:2w
  fix crash`. Plain words (or `message:` / `m:`) are looked for in the
  message, all of them, in any case; `author:` / `a:` and `committer:` /
  `c:` match a name or email; `since:` / `until:` take `3h`, `2d`, `2w`,
  `6mo`, `1y` or any date git reads (`2026-01-31`, `yesterday`);
  `changes:` / `s:` keeps commits adding or removing that text; `path:`
  limits to a file or folder; `merges:no` / `merges:only`. `pr` keeps
  only merged pull requests and `pr:1234` that one, as Azure DevOps and
  GitHub name them in the message (open ones aren't in the history; to
  look for the word itself: `m:pr`). Quotes keep
  spaces (`a:"Ann Lee"`). The header shows the filter; click it or press
  `F` to remove it. Right-click a commit → "Only commits by …"; on
  a merged pull request also "Open PR … in the browser". While
  filtering, commits are listed without the graph.
- **Select and copy:** drag over the details, message or diff to select
  text (double-click: a word, triple-click: a line, Shift+click extends);
  Ctrl+Shift+C, Ctrl+C or `y` copies it (with nothing selected: the
  commit id).
- **Right-click a commit** for git: copy its id or message; check out
  its branch, a remote branch (as a local tracking one) or the commit;
  create a branch (optionally checked out) or tag there; cherry-pick,
  revert, merge or rebase onto it; reset the current branch to it (soft,
  mixed, hard); delete its branches or tags. Everything that changes the
  repository asks first (`y` / Enter). If git stops on a conflict, its
  message is shown; finish in a terminal or the Changes view.
  Right-click a file for open, its history, copy path.
- Drag the line under the commit list, or left of the files, to resize.
- **File history:** `SPC g f` (or "File history" in the editor's
  right-click menu) shows only the commits that changed the focused
  file (under its current name). Click the `file: …` button (or `F`) to see the
  whole history again.

## Sessions

next-term remembers each project folder's window: both views, their tabs
and splits, each terminal's folder, and each open file with its cursor.
Starting next-term in the same folder brings it all back.

If an AI agent was running in a terminal, it's started again with its
"continue the last conversation" command:

| Agent | Resumed with |
|---|---|
| claude | `claude --continue` |
| copilot | `copilot --continue` |
| pi | `pi --continue` |

Other programs aren't restarted; their terminal opens in the same folder.
Add or change agents in the settings (this replaces the list above):

```toml
[[agents]]
name = "claude"
resume = "claude --continue"
```

Sessions are saved every few seconds and when the app closes, in
`~/.local/state/next-term/sessions/` (Linux) or
`~/Library/Application Support/next-term/sessions/` (macOS). Delete the
file to start fresh.

## Themes

`SPC T s` lists the themes (moving through the list previews them),
`SPC T n` goes to the next one; type in the list to filter (e.g. "duo").
Built in: Modus Vivendi (default, from
[modus-themes](https://github.com/protesilaos/modus-themes)), Catppuccin
Mocha and Latte (light), Dracula, Gruvbox Dark, Nord, One Dark, Solarized
Dark and Light, Spacemacs Dark, Tokyo Night, Zenburn, Spacegray, Base16
Eighties (with Solarized Light and Spacemacs Dark, the themes of
[makohoek's Spacemacs setup](https://github.com/makohoek/dotfiles/tree/master/spacemacs)),
and all 40 [ef-themes](https://github.com/protesilaos/ef-themes) by
Protesilaos Stavrou (ef-duo-dark, ef-duo-light, ef-dream, ef-winter,
ef-summer, ef-elea-dark, ef-maris-light, colour-blind-safe
ef-deuteranopia/ef-tritanopia variants, ...). Those palettes are imported
with `crates/nt-theme/tools/import_ef_themes.py`, which can be re-run to
pick up new ones. Set one in the settings with
`theme = "dracula"`; a theme picked in the app wins and is remembered.

The file tree marks changed files like VS Code: a git status colour and
a letter on the right (M modified, A added, U new, R renamed, ! conflict),
a ● on folders holding changes, and the number of changed files at the
top. It checks every 2 seconds, so files an agent edits or creates in a
terminal show up on their own.

The file tree colours file names by type (each language family, Yocto
recipes, config, docs, build files, media; generated and hidden files are
faint), using the theme's colours.

## Leader keys (Spacemacs style)

Press `Space` in an editor (Vim Normal mode) or in the file tree, or
**Ctrl+Space anywhere** (terminals, Insert mode and VS Code mode
included), then a sequence. A panel at the bottom shows which keys can
come next; Escape or Ctrl+G cancels, Backspace steps back. Below, `SPC`
means either key, e.g. Ctrl+Space `p` `f` finds a file.

Ctrl+Space pressed twice sends a real Ctrl+Space to the program. Choose
another key with `leader_key = "alt-m"` in the settings, or
`leader_key = ""` to turn it off. On macOS, if Ctrl+Space switches your
keyboard input source, turn that shortcut off in System Settings ›
Keyboard › Keyboard Shortcuts › Input Sources, or pick another key.

| Keys | Does |
|---|---|
| `SPC SPC` / `SPC ?` | Every command, searchable, with its keys (Spacemacs' M-x) |
| `SPC 1` … `SPC 9` | Go to pane 1–9 of the tab (left to right, top to bottom) |
| `SPC p f` / `SPC f f` | Find a file in the project (fuzzy) — also Cmd+P |
| `SPC p p` | Switch to a recently used project (then find a file in it) |
| `SPC p o` | Open any folder as the project (system file chooser) |
| `SPC f o` | Open any file (system file chooser); its repository becomes the project |
| `SPC p r` | Recently opened files of this project |
| `SPC f r` | Recently opened files of every project (type part of the project's folder to narrow); opening one switches to its project |
| `SPC p d` | Find a folder and show it in the tree |
| `SPC p b` | This project's open files |
| `SPC p t` / `SPC p D` | File tree at the project's top folder |
| `SPC p '` / `SPC p $` | New terminal tab at the project's top folder |
| `SPC p k` | Close this project's files (unsaved ones stay open) |
| `SPC p I` | Re-read the project's folders |
| `SPC /` / `SPC s p` | Search text in the project (regex, smart case; Tab: files to include / exclude) — also Cmd+Shift+F |
| `SPC s s` | Search lines in the current file |
| `SPC a a` | Give the selected lines to the AI agent (also Ctrl+Shift+L) |
| `SPC b b` | Jump to an open file |
| `SPC TAB` | Back to the previous file; again to come back (reopens it if it was closed) |
| `SPC b d` | Close the file |
| `SPC f s` | Save |
| `SPC f y` | Copy the file's full path (also Alt+Shift+C) |
| `SPC f Y` | Copy the file's path from the project folder (also Ctrl+Alt+Shift+C) |
| `SPC f e d` | Open the settings file |
| `SPC f t` | Show/hide the file tree (also its button in the bar) |
| `SPC t v` | Switch the editor between Vim and VS Code keys |
| `SPC l x` / `o` / `r` / `a` | Close the tab / the others / those to its right / all |
| `SPC g c` | Changed files in the sidebar (also Ctrl+Shift+G) |
| `SPC g d` | Diff against the last commit |
| `SPC t w` / `SPC t n` | Show/hide whitespace marks / line numbers |
| `SPC w /` or `w v` / `SPC w -` or `w s` | Split right / below (with a terminal) |
| `SPC w =` | Give all splits equal sizes |
| `SPC w h j k l` / `SPC w w` | Move to the pane left/down/up/right / next |
| `SPC w d` / `SPC w m` | Close / maximise the pane |
| `SPC '` | Switch to the Terminals view |
| `SPC l c` / `SPC l n` / `SPC l p` | New tab / next tab / previous tab |
| `SPC T s` / `SPC T n` | Choose a theme / next theme |
| `SPC q q` | Quit |

In the finder: type to filter, Up/Down (or Ctrl+N/Ctrl+P) to move, Enter
opens (at the matching line for searches), Escape closes.

## Shortcuts

Terminator's defaults, on macOS and Linux alike.

| Action | Shortcut |
|---|---|
| Switch Terminals / Code view | Ctrl+Shift+Space, Ctrl+` (not Terminator keys) |
| Go to Terminals / Code / Changes | Alt+1 / Alt+2 / Alt+3 (Cmd+1/2/3 on macOS) |
| Open a folder or file | Ctrl+Alt+O (also Cmd+O on macOS, Ctrl+O in VS Code mode), or the folder button at the left of the bar |
| Close the finder or a menu | Escape, wherever the focus is |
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

**File tree** (Ctrl+Shift+B, Cmd+B on macOS, Ctrl+B in VS Code mode, or its
button in the bar at the top: show it, again: hide it):
`j`/`k` or arrows move, `l`/`h` expand/collapse, Enter opens, Escape returns
to the panes. As in VS Code, the tree follows the file you're on: opening a
file, switching tabs or panes selects it there, expanding its folders and
scrolling to it (files outside the tree's project, or ignored, are left
alone).

**Editor** (opens when you pick a file in the tree). Two ways of editing,
switched with `SPC t v`, a click on the mode at the bottom left, the
right-click menu, or `keymap = "vim"` in the settings:

- **Vim**, starting in Normal mode:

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

- **VS Code** (the default): no modes, you type right away. Ctrl below is Cmd on macOS,
  as in VS Code:

| | Keys |
|---|---|
| Select | Shift+arrows / Home / End / PageUp / PageDown, Shift+Ctrl+arrows (by word), Ctrl+A, Ctrl+L (line) |
| Move | arrows, Ctrl+arrows or Alt+arrows (by word), Home (indentation, then column 0), End, Ctrl+Home / Ctrl+End; on macOS also Cmd+arrows |
| Clipboard | Ctrl+C / Ctrl+X / Ctrl+V (with nothing selected: the whole line) |
| Undo / redo | Ctrl+Z / Ctrl+Shift+Z (Ctrl+Y on Linux) |
| Lines | Alt+↑/↓ move, Shift+Alt+↑/↓ copy, Ctrl+Shift+K delete, Ctrl+Enter new line below, Tab / Shift+Tab indent |
| Comment | Ctrl+/ |
| Find | Ctrl+F, then Enter; F3 / Shift+F3 next / previous (Cmd+G on macOS). With text selected, Ctrl+F looks for it (Enter or F3: the next one) and Ctrl+Shift+F searches the project for it |
| Go to line | Ctrl+G |
| Files | Ctrl+P find file, Ctrl+Shift+F search the project, Ctrl+Shift+P all commands, Ctrl+B file tree, Ctrl+W close, Ctrl+S save |

Ctrl+P, Ctrl+Shift+P, Ctrl+Shift+F, Ctrl+B, Ctrl+O and Ctrl+Shift+G work
anywhere in the Code view in VS Code mode: also with no file open, in the
file tree, or in a terminal opened there (as VS Code's terminal lets them
through). The Terminals view's terminals keep them for the shell.

The mouse works in both: click to place the cursor, drag to select (in
Vim, that's Visual mode), double-click a word, triple-click a line,
Shift+click to extend. Right-click opens a menu: cut, copy, paste, select
all, undo, redo, comment, delete line, find, go to line, diff, show in
file tree, copy path, switch keys, close.

The gutter marks lines changed since the last git commit: green for added,
blue for modified, red where lines were deleted. Spaces and tabs show as
faint `·` and `→` marks (setting `render_whitespace`, or `SPC t w`). Closing an editor with
unsaved changes warns first; close again to discard them.

**Closing tabs:** right-click a tab for **Close**, **Close others**,
**Close to the right** and **Close all** (also `SPC l x` / `o` / `r` /
`a` for the shown tab). Tabs with unsaved files stay open when closing
several: a toast says how many were kept. Closing every tab doesn't quit
the app; the Code view shows its file tree.

**Changed files (as VS Code's Source Control):** the file tree's header
has two tabs, **FILES** and **CHANGES N**. Changes lists every file git
sees as changed in the project, with its letter (M modified, A added,
U untracked, R renamed, D deleted, ! conflict) and folder, refreshed
every couple of seconds. Enter or a click opens the file; `=` or the
row's ± opens it with the diff against the last commit. Tab switches
between the two; Ctrl+Shift+G or `SPC g c` goes straight there. The
file commands (rename, delete, copy path, ...) work on the selected
change too. To stage and commit, use the Changes view (F9).

**Project header:** the top of the Code view's file tree shows the
project's name and git branch (`next-term ⎇ main ▾`; hover for the full
folder). Click it for your recent projects, the current one ticked: type
to filter, Enter switches (the tree, TODO, project search and Ctrl+P
follow; open files stay open). "Open folder…" at the bottom opens any
other folder as the project.

**Copying a file's path:** Alt+Shift+C copies the full path, and
Ctrl+Alt+Shift+C the path from the project folder (as VS Code), in the
editor (the open file) and in the file tree (the selected file; there
also `c` / `C`). Also `SPC f y` / `SPC f Y`, the editor's right-click
menu and the command palette. For just the file's name, right-click it in
the file tree, or its tab, and choose **Copy file name**.

**Notes (a Zim notebook):** **Notes** in the bar (`SPC n n`) shows your
notebook: its pages as a tree on the left, the open page on the right.
Pages are plain text in [Zim](https://zim-wiki.org)'s own format, one file
each in a notebook folder, so Zim and next-term share the same pages. Page
`Projects:Next Term` is `Projects/Next_Term.txt`. Changes are saved by
themselves as you type, as in Zim.

- **Notebooks:** the notebook's name at the top of the tree lists your
  notebooks (the ones you chose before and Zim's), with **New notebook…**
  (a folder made where you choose, which Zim can open too), **Open a
  folder as a notebook…** and **Remove … from this list** (its files
  stay). The one you choose is shown next time, in every project. At
  first it's the notebook Zim opens (its default), else
  `~/Notebooks/Notes`, or the `notebook` setting. With none there yet (no
  Zim), Notes offers to make it, make one elsewhere, or open a folder.
- **Tabs:** pages you open get a tab above the page, like Zim's bar of
  recent pages: click one to go back to it, × or a middle-click closes it,
  Ctrl+PageDown / Ctrl+PageUp go to the next / previous. Each notebook
  keeps its tabs and its open page.
- **Ctrl+P** (or `SPC p f`) in Notes goes to a page by name (fuzzy: `wplan`
  finds `Work:Plan`); type a new name to make that page.
- In the tree: sub-pages fold like Zim's (▸ / ▾, or `l` / `h`), and the
  open page's parents are unfolded. Drag its right edge to make it wider
  (double-click the edge: back to the default width; it's remembered).
  Right-click a page: open, **New page here**, **New sub-page**,
  **Duplicate** (a copy of the page beside it, `Page copy`), rename,
  delete, copy its name or its `[[link]]`, open it in Zim; right-click
  below the pages: new page. Keys: `N` new sub-page, `D` duplicate,
  `n` (or **+ Page**) makes a page (`Parent:Child` makes a
  sub-page), `r` renames one (its sub-pages move with it), `d` deletes one
  (to the trash, after asking), Enter or a click opens one, Tab goes to the
  page.
- `/` (or the box at the top, or `SPC /` / Ctrl+Shift+F anywhere in the
  notebook) searches every page, names and text; Enter or a click opens
  the page at that line. Escape clears the search. `SPC s s` searches the
  open page's lines (Vim's `/` and Ctrl+F work in it too).
- **Ctrl+D** in a page puts the date and time (`2026-12-18 15:50`) at the
  cursor, as in Zim; `SPC i d` does it in any file.
- **Add to notes:** select text in a terminal or a file, right-click,
  **Add to notes** (`SPC n a`), then pick the page (the open one is
  first), or type a new name to make one. It goes at the end of the page,
  under a heading with the time and where it came from (`path:lines`, or
  the terminal and its folder), as Zim verbatim text. In a file with
  nothing selected, the cursor's line is added.
- Right-click in a page: **Export page…** (`SPC n e`) saves it as plain
  text where you choose, and **Open in Zim** if Zim is installed.

Pages are shown as Zim shows them: big headings, bullets and checkboxes,
**bold**, //italic//, __marked__ and ~~struck~~ text, verbatim blocks, and
pictures in place. `[[links]]` open the page (found as Zim finds it: beside
this page, then beside its parents; `+Sub` under it, `:Top` from the top),
web addresses open in the browser, a click on a picture opens it full size.
**Ctrl+E** (or **View / Edit** above the page) switches to the page's
source, highlighted, in the editor, and back; `e` or a double-click on a
line edits it there. While viewing, `j` / `k` scroll, Space a page, `g` /
`G` top / bottom, Escape goes to the tree.

**Pictures:** paste one (a screenshot, Ctrl+V) and it's saved in the page's
folder as `pasted_image.png` (then `pasted_image001.png`, …) and
`{{./pasted_image.png}}` goes in the page, as Zim does: at the cursor while
editing (the page's pictures are listed under it then), at the end while
viewing.

**Logs in terminals:** output lines that look like a log (`journalctl`,
`dmesg`, syslog, anything starting with a time) get the same colours as
logs in the editor: errors red, warnings yellow, times dimmed and so on.
Other output, and text the program already coloured, is left as it is.
Turn it off with `highlight_logs = false` under `[terminal]`.

**Opening links:** Ctrl+click (Cmd+click on macOS) a web address to open
it in your browser: in a terminal (also when it wraps onto the next row,
and links that programs attach to their text), in the editor and in
Analyze mode. A plain click still places the cursor or selects.

**Dragging a file onto a terminal** pastes its full path, quoted if the
shell needs it: from your desktop's file manager (several at once too), or
from the file tree to a terminal in the Code view. It's also a quick way to
give a file or a picture to an AI agent.

**Middle click** (Linux) pastes the text you selected last with the
mouse, in next-term or any other program, without Ctrl+C: in a terminal,
in the editor (where you click), in the commit message and in the finder.
Selecting in a terminal, the editor or History also makes the text ready
to middle-click into other programs.

**Editing a search or a name:** while typing one (the editor's `/` and Ctrl+F, `:`
commands, Analyze mode's filter, the finder and project search, the
History view's search, filter and new branch / tag names, the file
tree's new / rename box), ← → Home End move the cursor, Ctrl+← → (or
Alt) by word; Backspace / Delete remove a character, with Ctrl a
word; Ctrl+U clears what's before the cursor.

**Pasting into a search:** Ctrl+V (or Ctrl+Shift+V) pastes the
clipboard's first line into whatever search or name you're typing: the
editor's `/` and Ctrl+F, `:` commands, Analyze mode's filter, the file
finder, project search and command palette, the History view's search
and filter, and the file tree's new / rename box.

**Long lines** don't wrap: scroll sideways with Shift + the mouse wheel,
a touchpad swipe, or the scrollbar along the bottom of the editor (shown
when a line is wider than the pane). Moving the cursor past the edge
scrolls along with it; the line numbers stay in place.

**Feedback on file actions:** saving (Ctrl+S, `:w`, `:wq`), a failed
save, copying a path or a web link, reverting or staging a change, and
the file tree's new / rename / duplicate / copy / cut / paste / delete each
show a short message in the window's bottom-right corner: green ✓ when
done, red ✗ with the reason when not (errors stay longer).

Highlighted languages: Rust, C, C++, Python, Go, JavaScript, TypeScript/TSX,
Bash, JSON, TOML, YAML, Markdown, HTML, CSS, Make, CMake, diff/patch, and
BitBake (`.bb`, `.bbappend`, `.bbclass`, `.inc`, and `.conf` under `conf/`),
and device trees (`.dts`, `.dtsi`, `.dtso`, Zephyr `.overlay`: nodes,
labels, properties, `&references`, values and the `#include` / `#define`
preprocessor lines).

Files up to 200 MiB open in the editor. Logs are highlighted at any of
those sizes (a 200 MiB one takes a couple of seconds, in the background);
other files up to 4 MiB, beyond which they're shown plain.

Logs too: `journalctl` output, syslog, `dmesg`, serial console captures,
BitBake task logs (`log.do_compile`, …) and any `.log` file (also rotated
ones like `syslog.1`). A file whose lines start with timestamps is
recognised as a log whatever its name (a `journalctl > boot.txt` dump).
Times are dimmed, the host and `unit[pid]` coloured, lines with an
error, `failed` or `FATAL` are red, warnings yellow, debug lines dimmed,
and systemd's "Started …" / "Reached target …" green; `-- Boot … --`
separators, quoted strings, `key=` names, numbers, IP addresses and URLs
stand out.

## Settings

Optional, in `~/.config/next-term/config.toml`:

```toml
notebook = "~/Notebooks/Notes"  # Notes' first notebook (default: Zim's); then the one chosen in Notes

[font]
family = "Menlo"
size = 13.0
line_height = 1.25

[terminal]
shell = "/bin/zsh"        # default: $SHELL
scrollback_lines = 10000
option_as_meta = false    # true: Option/Alt sends ESC+key
highlight_logs = true     # colour log lines (journalctl, dmesg) in the output

[editor]
render_whitespace = true  # show spaces as · and tabs as →
keymap = "vscode"         # or "vim"

# Top level (before any [section]):
# theme = "tokyo-night"
# leader_key = "ctrl-space"  # a leader that works everywhere; "" turns it off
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
| `crates/nt-theme` | Colour themes; no UI code |
| `crates/nt-session` | Saving/restoring the window layout; no UI code |

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT), at your option. The vendored
tree-sitter-bitbake grammar keeps its own license
(`crates/nt-syntax/vendor/tree-sitter-bitbake/LICENSE`).
