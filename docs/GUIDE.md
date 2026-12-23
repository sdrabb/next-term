# next-term guide

Everything next-term does, view by view. For installing it, see the
[README](../README.md).

## Two views: Terminals and Code (Ctrl+Shift+Space)

The window has two views, each with its own tabs and splits:

- **Terminals**: your shells and AI agent sessions (claude, pi, copilot, ...).
  Ctrl+Shift+T opens another session in a new tab.
- **Code**: the project file tree and editors.

**Ctrl+Shift+Space** switches between them on any keyboard. Also:
Ctrl+` (on layouts with a backtick key), Cmd+1 / Cmd+2 on macOS, `SPC '` in the editor or
file tree, or a click on the view's icon in the bar at the left.
Each view keeps its tabs, splits and focus while you're in the other.
Opening a file from the tree goes to the Code view.

![Terminals: splits with a shell, a diff and an agent](screenshots/terminals.png)

**The bar at the left** starts with the views in three groups: where you work
(Terminals, Code), the repository (Changes, History), and what's yours
(Notes, Invest). Changes counts the changed files, and an amber dot on
Terminals means one is waiting for you.
**Open** starts at the bottom and opens a folder or file. Drag any icon
onto another to move it into that position. The project remembers the order;
keyboard shortcuts stay with their views. Hover anything for its
shortcut. For a narrower bar without the names, set `view_names = false`
under `[appearance]` in the settings.

**The tabs** are above the panes, after the file tree's button (in the Code
view). When they don't fit, scroll them with the mouse wheel, or click
**▾** for a list to pick from. **+** opens a terminal, or in the Code view
a file of the project.

**The status bar** at the bottom says what matters now (typing goes to
several terminals; an agent is waiting; the keys of the Changes view) or
how to get all commands. The network and the system monitor are at its
right end.

**The focused pane** is the lighter one with a thin coloured ring. While
you broadcast, every terminal that gets what you type has a red ring and
says "Receiving".

**When an agent waits for you:** a terminal that rings the bell while
you're looking elsewhere says "Waiting for you", with an amber dot on its
tab and on Terminals. `SPC a n` (Ctrl+Space `a` `n` from anywhere), or a
click on the status bar, goes to it; looking at it clears the mark. If
next-term isn't the window in front, you also get a desktop notification
(`notify = false` under `[terminal]` turns that off). It works with any
program that rings the terminal bell; some agents only do so after a
setting of theirs is changed.

**An empty Code view** offers what to start with: a terminal, a file, a
folder, or the last conversation of each agent that's installed.

![Code: a change shown in the text itself](screenshots/code.png)

**Click a git mark** (the coloured bar left of the line numbers) to see
the change in the text itself: the lines as they were at the last commit
(red) open right above the ones that replaced them (green), and the rest
of the file moves down. In a line that was only edited, the words that
differ are marked stronger. You can go on editing the new lines. Of a long
deletion the first lines are shown, with the rest a click away. Beside it:
**↑** / **↓** for the previous / next change, **Revert** (puts the
committed lines back; undo with `u` / Ctrl+Z) and **Stage** (saves, then
stages just this change). Click the mark again, or press Escape, to close.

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

**An AI agent beside the code:** press Ctrl+Shift+J (or **Agent** at the end
of the tabs, or `SPC a s`) for a panel at the right with your agent, so that
you see the code and the conversation at once. With no agent running, it
offers to start one, to go on with the last conversation, or to open a plain
**Terminal** in the project's folder. Ctrl+Shift+J
goes back and forth between the code and the agent, and so do Alt+arrows.
The panel stays while you change file or tab. It has a tab for each agent,
with an amber dot when one waits for you, and **+** starts another, or a
terminal. The
button beside **×** puts it under the code; drag its edge to resize it
(double-click: the usual size). They're the same sessions as in Terminals:
the **×** at the panel's corner only hides it, and they go on there. The
**×** on a tab closes that one and ends what runs in it. Ctrl+Shift+W closes
a plain terminal, and hides the panel if it shows an agent.

![The agent beside the code, asked about the selected lines](screenshots/agent.png)

**Ask about some lines:** select part of a file and press Ctrl+Shift+L (or
`SPC a a`, or **Ask the AI agent…** in the right-click menu). Type your
question in the box under the lines and press Enter (Shift+Enter: a new
line; Esc: close). The place (`src/main.rs:10-20`), the text and your
question go to the agent in the panel, and the answer appears there, while
you stay in the file. With nothing selected, it's the cursor's line; with no
question, the lines go in the agent's prompt and you go on typing there.
If the agent is asking you something itself (a permission, for example),
your question isn't sent, and stays in the box: answer the agent first. Text
over 50 kB isn't pasted, only where it is. The agents it looks for are those
of `[[agents]]` in the settings (claude, copilot and pi by default).

**From the answer to the code:** Ctrl+click on a file's name in a terminal
(`tabs.rs:91`, `src/main.rs:10:5`) opens it at that line.

**Files changed by other programs** (an agent, `git checkout`, a formatter)
are shown in their new version within a second or two; the cursor and the
scroll stay with their lines, and undo brings the old text back. With
unsaved changes your text is left alone, and a bar asks which version to
keep. Saving doesn't overwrite the other version unless you save twice.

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

Drag the gap between two split panes (terminals or editors) to give one
more room; double-click it to share the space equally again. The sizes
are saved with the session. `pane_gap` under `[appearance]` sets how wide
the gap is. Ctrl+Shift+arrows still resize from the
keyboard.

The right end of the status bar always shows CPU and memory use; above 85% they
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

![Changes: one hunk staged, and the commit message](screenshots/changes.png)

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
- Left: the files **Not staged** (including new ones), and under them the
  **Next commit**: the staged files, the message and the Commit button.
  Right: the diff of the selected file, each hunk with its own **Stage**
  and **Discard** buttons. The Push and Pull buttons count the commits to
  push and to pull (as of the last fetch). Drag the gaps between the lists
  and the diff, or the grip over the commit message, to resize them
  (double-click for the default size).
- `?` shows every key of the view.
- **Files:** `j` / `k` (or arrows) select a file; `s` or Enter stages it
  (in the staged list: unstages it); double-click does the same. `S`
  stages everything, `U` unstages everything.
- **Hunks and lines:** Tab (or `l`) moves into the diff, where a cursor
  line moves with `j` / `k`, and `]` / `[` (or `n` / `p`) jump between
  hunks. `s` stages the hunk under the cursor. To stage *some lines*,
  select them first: `v` then `j` / `k`, or Shift+arrows, `J` / `K`,
  Shift+click, or drag with the mouse; then `s`. In a staged file's diff,
  `s` unstages instead. Tab, `h` or Escape go back to the lists.
- Lines wider than the diff: the bar under it, a sideways swipe, Shift +
  the wheel, or `l` / `h` (→ / ←) scroll sideways; at the left edge `h`
  goes back to the lists.
- **Throwing changes away** (always asks first; `y` or Enter = yes):
  - `d` in the diff discards the selected lines (or the hunk) from the
    working tree;
  - `d` on a file that's not staged discards its unstaged changes, and
    keeps the staged ones (a new, untracked file is deleted);
  - `d` on a staged file resets it to the last commit, losing
    both staged and unstaged changes.

  The buttons on each hunk and above the diff do the same.
- **Remote:** `f` fetch, `F` pull, `P` push (magit's keys), or the Fetch,
  Pull and Push buttons. A branch with no upstream is pushed to `origin`
  and tracks it. There's no terminal to type a password into, so use an
  SSH agent (`ssh-add`) or a git credential helper.
- **Force push:** after an amend or a rebase a push is rejected; the view
  then offers to force push (`y` / Enter), or use **Force push…**
  in the `⋯` menu. It uses `--force-with-lease`: refused if someone else pushed
  to the branch since your last fetch, so their commits aren't lost.
- **Commit:** `c` (or a click) goes to the commit message, and Ctrl+Enter
  (Cmd+Enter) commits. `a` or the Amend box amends the last commit (its
  message is loaded to edit). Commit is available once something is
  staged, or when amending.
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
- Lines wider than the panel: the bar under the text, a sideways swipe,
  Shift + the wheel, or `l` / `h` (→ / ←) in the diff scroll sideways. The
  line numbers stay in place; at the left edge `h` goes back to the files.
- `/` finds text in the messages, authors, ids and branch names; `S`
  finds the commits that add or remove some text (`git log -S`, gitk's
  "containing"). `n` / `N` go to the next / previous match.
- `y` copies the commit id; `o` (or a double-click on a file) opens the
  file in the editor; `r` refreshes.
- **Fetch all** (the button, or `U`) fetches every remote, with their tags,
  and drops the remote branches that are gone. It says what came ("3 new
  commits: origin/main, origin/fix (new)"); the new commits are in the list
  with **All branches** on. Your own branches and files don't change. A
  remote that can't be reached is named, and the others are still fetched.
- **Filter (`f`):** type what to keep, like `author:ann since:2w
  fix crash`. Plain words (or `message:` / `m:`) are looked for in the
  message, all of them, in any case; `author:` / `a:` and `committer:` /
  `c:` match a name or email; `since:` / `until:` take `3h`, `2d`, `2w`,
  `6mo`, `1y` or any date git reads (`2026-01-31`, `yesterday`);
  `changes:` / `s:` keeps commits adding or removing that text; `path:`
  limits to a file or folder; `merges:no` / `merges:only`. `pr` keeps
  only merged pull requests and `pr:1234` that one, as Azure DevOps and
  GitHub name them in the message (for open ones, see below; to look for
  the word itself: `m:pr`). Quotes keep
  spaces (`a:"Ann Lee"`). The header shows the filter; click it or press
  `F` to remove it. Right-click a commit → "Only commits by …"; on
  a merged pull request also "Review PR … here" and "Open PR … in the
  browser". While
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
  whole history again. In each commit that file is the one selected.
- **Who wrote a line:** see [Blame](#blame-who-wrote-each-line).

### Blame: who wrote each line

`SPC g b` in an editor (or **Blame** in its right-click menu) shows, left of
the line numbers, which commit each line comes from, its author and its age;
again to hide it. The brighter the mark at the edge, the newer the change. The
lines of the commit that wrote the cursor's line are lit.

- **Click** on it to open that commit in History, at the line, among the
  commits that changed the file. `q` goes back to the code.
- **`SPC g w`** does the same for the cursor's line, without the column;
  **The change that wrote line N** in the right-click menu, for the line you
  clicked.
- Lines you've changed say "Not committed yet". The column follows the text
  while you edit, and is read again after a commit or a checkout.
- If the file was renamed since, History shows it under the name it had. In a
  narrow pane the commit ids are left out.

### Reviewing a pull request

Press `p` (or **Review PR…**) and type its number, like `12`, or paste its
web page. It's fetched from the remote and shown here, open or merged: no
branch is made, and your files and branches don't change.

**Recent reviews** lists the last ten PRs reviewed in this repository,
most recent first, with their last saved file and comment counts. Choose
**Resume last review** or click a PR to fetch its latest changes and return
to the commit (or **All changes**), file, and diff line you were reading.
If that spot has changed, History explains the fallback instead of jumping
to a different line. **Remove** forgets only the shortcut, not the PR's
reviewed marks or comments.

![History: pull request 24, with two files reviewed and a comment under a line](screenshots/history.png)

- Its files are at the left, folder by folder, with the lines added and
  removed; the diff of the selected one has the rest of the room. In an edited
  line, the words that differ are marked stronger. Drag the line between them
  to resize.
- **`Space`** (or **Reviewed, next file**) marks the file reviewed and goes to
  the next one you haven't read; on a reviewed file it takes the mark off. A
  click on a file's checkbox only marks it. The bar at the top counts them.
  Marks are saved locally for this PR at once, and are there after a restart.
  A changed file version still needs a new tick. (For commands, use
  Ctrl+Space here: `Space` alone is for the marks.)
- In the diff, `j` / `k` move a cursor line, `]` / `[` go to the next /
  previous change, `J` / `K` to the next / previous file, `Tab` to the files
  and back.
- **All changes** shows everything the PR changes as one diff. Click it, or
  press `s`, for the list of its commits: choose one to see only what that one
  changes.
- **Comment on a line:** point at it and click the **+**, or press `c` on the
  cursor's line. For several lines, drag over them first. Write it there, under
  the code: `Ctrl+Enter` saves, `Esc` cancels. If you look at another file
  meanwhile, the box waits at the bottom.
- Comments stay under their lines, where you can edit, resolve or delete them,
  or **Ask the agent** about them. A file with open comments has a dot and
  their number. If the lines have changed since, the comment is at the top of
  its file with the lines as they were.
- **Comments** are only on this computer: nothing is posted. The button lists
  them all, the resolved ones too, to go to one or open it again; **Copy open
  comments as Markdown** is there.
- `r` (or **Refresh**) fetches it again, for commits pushed since. **Web
  page** opens it in the browser. **Close PR** (or `F`) goes back to the
  whole history.
- It's compared with the branch it goes to. If git can't tell which one,
  the remote's main branch is used: the bar says which ("into
  origin/main"). To choose it, write it after the number: `12 develop`.
- This works with GitHub, GitLab (merge requests), Azure DevOps, Gitea /
  Forgejo and Bitbucket Server, with the access that `git fetch` has.
  Bitbucket Cloud doesn't offer pull requests to git: there, only merged
  ones are found, in the history. Comments and approvals stay on the
  website.

**With an AI agent beside it:** **Agent** (or Ctrl+Shift+J) shows the same
panel as in the Code view, next to the history.

- **Review with the agent** opens a box with a question ready: change it, or
  press Enter to send it. The agent is told which commits to read; it uses
  git for that, in its own terminal.
- Ctrl+Shift+L (or **Ask the AI agent…** in the right-click menu) includes
  the highlighted text, its surrounding lines, and the commit or pull request
  shown. With no selection, it asks about the commit or pull request alone.
- Ctrl+click on a place in its answer (`src/main.rs:12`) shows that line in
  the diff here, selected: Ctrl+Shift+L then asks about it. A file that isn't
  among the changed ones opens in the Code view.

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
| `SPC a a` | Ask the AI agent about the selected lines, or what History shows (also Ctrl+Shift+L) |
| `SPC a s` | Show or hide the AI agent beside the code or the history |
| `SPC a j` | From the code to the AI agent, and back (also Ctrl+Shift+J) |
| `SPC a n` | Go to the terminal waiting for you |
| `SPC b b` | Jump to an open file |
| `SPC TAB` | Back to the previous file; again to come back (reopens it if it was closed) |
| `SPC b d` | Close the file |
| `SPC f s` | Save |
| `SPC f y` | Copy the file's full path (also Alt+Shift+C) |
| `SPC f Y` | Copy the file's path from the project folder (also Ctrl+Alt+Shift+C) |
| `SPC f e d` | Open the settings file |
| `SPC f t` | Show/hide the file tree (also its button left of the tabs) |
| `SPC t v` | Switch the editor between Vim and VS Code keys |
| `SPC l x` / `o` / `r` / `a` | Close the tab / the others / those to its right / all |
| `SPC g c` | Changed files in the sidebar (also Ctrl+Shift+G) |
| `SPC g d` | Diff against the last commit |
| `SPC g b` | Blame: who wrote each line, beside it |
| `SPC g w` | The change that wrote the cursor's line, in History |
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
| Open a folder or file | Ctrl+Alt+O (also Cmd+O on macOS, Ctrl+O in VS Code mode), or **Open** at the bottom left |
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
button left of the tabs: show it, again: hide it):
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
to filter, Enter switches (the tree, project search and Ctrl+P
follow; open files stay open). "Open folder…" at the bottom opens any
other folder as the project.

**Copying a file's path:** Alt+Shift+C copies the full path, and
Ctrl+Alt+Shift+C the path from the project folder (as VS Code), in the
editor (the open file) and in the file tree (the selected file; there
also `c` / `C`). Also `SPC f y` / `SPC f Y`, the editor's right-click
menu and the command palette. For just the file's name, right-click it in
the file tree, or its tab, and choose **Copy file name**.

![Notes: folders at the left, and a page with a to-do list](screenshots/notes.png)

**Notes** (Alt+4 / Cmd+4, F12, `SPC n n`, or "Notes" in the bar) has one box
to find or write a note, your notes, and the one that's open.

- **Write:** Ctrl+N starts a note. Its first line is its title, and its
  name; it's saved by itself as you type. Change the title and the note is
  renamed, with the links to it in other notes.
- **Find:** Ctrl+P (or Ctrl+F, `SPC /`) goes to the box. Type any words:
  notes with all of them in their name or text are listed, with the words
  marked. ↑ / ↓ show each one, Enter goes into it, Escape goes back to the
  note you had open. If there's none, Enter writes a note with that title
  (Shift+Enter does so in any case; `Folder:Title` puts it under another
  note).
- **Recent or Folders** (Ctrl+E, or the switch under the box; the one you
  used last is shown next time). *Recent* has your pinned notes first, then
  the last changed, each with the folder it's in. *Folders* is the notebook
  as it is on disk, with the open note in its place. An arrow unfolds a
  folder (← / → in the box do too); a folder that's also a note opens with
  a click on its name. Ctrl+N makes the new note in the folder you're in.
- **Move** a note, or a whole folder, by dragging it: onto a folder, or
  onto a note to put it beside that one (the empty space at the bottom is
  the top of the notebook). Links to it, and its own, still work.
- **Above the note** is where it is: click a folder there for what's in it.
- Ctrl+PageDown / Ctrl+PageUp go to the next / previous note. The list's
  right edge can be dragged (double-click it for the default width).
- A long list and a long note each have a scrollbar at their right: drag
  it, or click the track to jump.
- **⋯** above the note, or a right-click in the list: pin, rename or move,
  duplicate, copy its `[[link]]`, export it as plain text (`SPC n e`), open
  its file in Code or in Zim, delete (to the trash, after asking).
- The page is as wide as the window; **⋯** → *Narrow page* makes every note
  a column in the middle, *Full width* goes back. It's remembered. Text
  wraps; long lines in a block of code don't, and the block has a scrollbar
  under it (a sideways swipe or Shift + the wheel work too).

The note is always ready to type in, and shows how it reads; the markup
appears only around the cursor. At the start of a line, `[]` and a space
makes a checkbox, `-` a bullet, `1.` a numbered item, `#` / `##` / `###` a
heading, and `'''` a block of code. Enter goes on with the list, Enter
again ends it; Tab / Shift+Tab move an item in or out, Alt+↑ / Alt+↓ up or
down with what's under it. Ctrl+B and Ctrl+I make bold and italic, Ctrl+D
puts the date and time, Ctrl+Z / Ctrl+Y undo and redo. A pasted picture is
saved with the note and shown in it (double-click opens it). A click on a
link follows it: to another note, a web page, or a line of a file in Code.

**To-do lists** are notes with checkboxes: a click or Ctrl+Enter ticks one.
In the note called "To do", and in any with a heading "Done", what's ticked
moves under that heading, which stays folded until you click it. The tasks
of the TODO view there was are copied to "To do" the first time you open
Notes; `~/.config/next-term/TODO.md` stays as it was.

**A quick note**, from anywhere: Ctrl+Alt+N (Cmd+Alt+N on macOS, `SPC n q`)
opens a small box over what you're doing. Enter adds the text to "To do";
Tab chooses the last note, or another. In a file, it can add a link to the
line you're on. **Add to notes** (right-click in a terminal or a file, `SPC
n a`) adds the selected text to a note you pick, with the time and where
it's from.

Notes are plain text in [Zim](https://zim-wiki.org)'s own format, one file
each in a notebook folder: Zim and next-term can share them, and a note
changed in Zim is read again. (Changed in both at once, both versions are
kept.) The notebook's name at the top lists your notebooks, with **New
notebook…** and **Open a folder as a notebook…**; the one you choose is
shown next time, in every project. At first it's the one Zim opens, else
`~/Notebooks/Notes`, or the `notebook` setting.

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

**Highlighted languages:** some 200, among them

- Rust, C, C++, Python, Go, JavaScript, TypeScript/TSX, Java, C#, PHP, Ruby,
  Swift, Kotlin, Scala, Dart, Objective-C, Zig, Haskell, OCaml, F#, Erlang,
  Elixir, Clojure, Lisp, Julia, R, MATLAB, Fortran, Pascal, D, Nim, SQL;
- scripts: Bash (and sh, zsh, ksh), Fish, PowerShell, batch files, Perl, Lua,
  Tcl, AWK, Vim, Groovy;
- HTML, CSS, SCSS, Less, Vue, Svelte, XML, JSON, YAML, TOML, INI, Markdown
  (and the code in its blocks), LaTeX, GraphQL, Protocol Buffers;
- Make, CMake, Ninja, Dockerfile, Terraform, Nix, nginx, systemd units, git's
  files, diff/patch;
- for embedded work: BitBake (`.bb`, `.bbappend`, `.bbclass`, `.inc`, and
  `.conf` under `conf/`), device trees (`.dts`, `.dtsi`, `.dtso`, Zephyr
  `.overlay`), Kconfig and defconfigs, assembly (`.s`, `.S`), linker scripts,
  Verilog, SystemVerilog and VHDL.

A file's language is told from its name, else from its first lines: what runs
a script (`#!/bin/bash`, `#!/usr/bin/env python3`), or a line for Vim or Emacs
(`# vim: ft=sh`). The line at the bottom of the editor names it.

Files up to 200 MiB open in the editor. Logs are highlighted at any of
those sizes (a 200 MiB one takes a couple of seconds, in the background);
other files up to 4 MiB (1 MiB for the languages without a full grammar here),
beyond which they're shown plain.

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
notify = true             # desktop notification when a terminal waits for you

[appearance]
view_names = true         # false: only icons in the bar at the left
pane_gap = 8.0            # space between panes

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
