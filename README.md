# next-term

Tiled terminals, AI agent sessions and a Vim-style code editor in one fast,
GPU-drawn window. Written in Rust on [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui), for Linux
and macOS.

![next-term: terminals split side by side](docs/screenshots/terminals.png)

## What it does

**Terminals and AI agents.** Terminator-style splits and tabs, broadcast
typing to several panes, named terminals. Claude, Copilot CLI, pi and other
agents run side by side, and their sessions resume where you left them.

![Code view: file tree and editor](docs/screenshots/code.png)

**Code.** A file tree and an editor with Vim or VS Code keys, highlighting
for about 200 languages (Yocto/BitBake, device trees and logs too), project
search and a file finder. Click a git mark to see the change in the text
itself, or turn on blame to see who wrote each line. Files changed by other
programs are shown in their new version.

![An AI agent beside the code, asked about the selected lines](docs/screenshots/agent.png)

**An AI agent beside the code.** Select some lines and ask about them: the
question goes to your agent, and you read the answer next to the file.
Ctrl+click a file name in the answer to go there. The panel holds plain
terminals too.

![Changes view: staging lines and committing](docs/screenshots/changes.png)

**Git.** A Changes view like git-cola (stage single lines, commit, pull,
push) and a History view like gitk.

![Reviewing a pull request: its files, the diff, and a comment under a line](docs/screenshots/history.png)

**Pull request review.** Type a pull request's number to read it without
checking it out: its files at the left, the diff beside them. Space marks a
file reviewed and opens the next one. Write comments under the lines they're
about, and ask an AI agent about them or about the whole pull request. Marks
and comments stay on your computer, and you can go on later where you stopped.

![Notes view: folders of notes, and a page with a to-do list](docs/screenshots/notes.png)

**Notes.** One box to find or write a note, folders, to-do lists and code
blocks. They're plain files that Zim can open too.

**And more.** Analyze mode to grep big log files, a system and network monitor, Spacemacs-style leader keys, over 50 themes.

Every view and shortcut is described in the [guide](docs/GUIDE.md).

## Install

Download the archive for your system from the
[releases page](https://github.com/sdrabb/next-term/releases).

### Linux (Ubuntu 22.04 or newer, x86_64)

```sh
# 1. What it needs to run (Vulkan and xkbcommon)
sudo apt install mesa-vulkan-drivers libvulkan1 libxkbcommon-x11-0 \
    libxkbcommon0 libwayland-client0 libfontconfig1 libfreetype6

# 2. Unpack and run it in a project folder
tar -xzf next-term-v0.10.0-linux-x86_64.tar.gz
./next-term-v0.10.0-linux-x86_64/next-term ~/my/project

# 3. Optional: install it, with its icon in the applications menu
./next-term-v0.10.0-linux-x86_64/install.sh
```

With NVIDIA's own driver, Vulkan comes with the driver: skip
`mesa-vulkan-drivers`. If it doesn't start, run it with `RUST_LOG=info` to
see why. Works on Wayland and X11.

### macOS

Use `macos-arm64` for Apple Silicon and `macos-x86_64` for Intel. Drag
`next-term.app` to Applications. The app isn't signed, so the first time
allow it in System Settings › Privacy & Security, or run
`xattr -d com.apple.quarantine /Applications/next-term.app`.

### From source

Needs Rust (stable, from [rustup](https://rustup.rs)); on macOS, Xcode.
On Ubuntu, first install the build packages:

```sh
sudo apt install build-essential pkg-config cmake clang libfontconfig-dev \
    libfreetype-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev \
    libx11-dev libx11-xcb-dev libxcb1-dev libvulkan-dev libssl-dev libzstd-dev
```

```sh
cargo run --release -- ~/my/project
```

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT), at your option. The vendored
tree-sitter-bitbake grammar keeps its own license
(`crates/nt-syntax/vendor/tree-sitter-bitbake/LICENSE`).
