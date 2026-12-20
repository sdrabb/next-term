#!/bin/sh
# Installs next-term for the current user, with its icon in the Dash /
# applications menu:
#   ~/.local/bin/next-term
#   ~/.local/share/applications/next-term.desktop
#   ~/.local/share/icons/hicolor/{scalable,256x256}/apps/next-term.*
#
# Usage: packaging/linux/install.sh [path/to/next-term]
# (default: target/release/next-term, or ./next-term from a release
# archive). Run it again to update. Remove with --uninstall.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
top=$(cd "$here/../.." 2>/dev/null && pwd || echo "$here")
bin_dir="$HOME/.local/bin"
apps_dir="$HOME/.local/share/applications"
icons_dir="$HOME/.local/share/icons/hicolor"

refresh() {
    update-desktop-database -q "$apps_dir" 2>/dev/null || true
    gtk-update-icon-cache -q -t "$icons_dir" 2>/dev/null || true
}

if [ "${1:-}" = "--uninstall" ]; then
    rm -f "$bin_dir/next-term" "$apps_dir/next-term.desktop" \
        "$icons_dir/scalable/apps/next-term.svg" "$icons_dir/256x256/apps/next-term.png"
    refresh
    echo "next-term uninstalled"
    exit 0
fi

binary=${1:-}
if [ -z "$binary" ]; then
    for candidate in "$top/target/release/next-term" "$here/next-term" "./next-term"; do
        [ -x "$candidate" ] && binary=$candidate && break
    done
fi
[ -n "$binary" ] && [ -x "$binary" ] || {
    echo "next-term binary not found: build it (cargo build --release) or give its path" >&2
    exit 1
}

# The icons sit in assets/icons in the repository, next to this script in
# a release archive.
icons=$top/assets/icons
[ -f "$icons/next-term.svg" ] || icons=$here

mkdir -p "$bin_dir" "$apps_dir" "$icons_dir/scalable/apps" "$icons_dir/256x256/apps"
# Copy to a new file, then rename: works while next-term is running.
cp "$binary" "$bin_dir/next-term.new" && mv -f "$bin_dir/next-term.new" "$bin_dir/next-term"
cp "$icons/next-term.svg" "$icons_dir/scalable/apps/next-term.svg"
cp "$icons/next-term-256.png" "$icons_dir/256x256/apps/next-term.png"
# The desktop file with the full path (desktop files don't read $PATH
# set up by a shell).
sed "s|^Exec=next-term|Exec=$bin_dir/next-term|" "$here/next-term.desktop" \
    > "$apps_dir/next-term.desktop"
refresh
echo "next-term installed: $bin_dir/next-term (in the Dash as \"next-term\")"
