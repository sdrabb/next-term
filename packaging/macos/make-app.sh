#!/bin/sh
# Makes next-term.app (a macOS app bundle with the icon, for the Dock,
# Launchpad and Spotlight) from a next-term binary. Run on a Mac.
#
# Usage: packaging/macos/make-app.sh [path/to/next-term] [output folder]
# (defaults: target/release/next-term, and the current folder). Then
# drag next-term.app to /Applications, or:
#   cp -R next-term.app /Applications/
set -eu

here=$(cd "$(dirname "$0")" && pwd)
top=$(cd "$here/../.." 2>/dev/null && pwd || echo "$here")
binary=${1:-$top/target/release/next-term}
out=${2:-.}
icons=$top/assets/icons
[ -f "$icons/next-term-1024.png" ] || icons=$here
[ -x "$binary" ] || { echo "next-term binary not found: $binary" >&2; exit 1; }

version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$top/Cargo.toml" 2>/dev/null | head -n 1)
version=${version:-0.0.0}

app="$out/next-term.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$binary" "$app/Contents/MacOS/next-term"

# The icon: every size macOS asks for, from the 1024 px picture.
iconset=$(mktemp -d)/next-term.iconset
mkdir -p "$iconset"
for size in 16 32 128 256 512; do
    sips -z $size $size "$icons/next-term-1024.png" --out "$iconset/icon_${size}x${size}.png" >/dev/null
    double=$((size * 2))
    sips -z $double $double "$icons/next-term-1024.png" --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/next-term.icns"
rm -rf "$(dirname "$iconset")"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>next-term</string>
    <key>CFBundleDisplayName</key><string>next-term</string>
    <key>CFBundleIdentifier</key><string>dev.next-term.app</string>
    <key>CFBundleExecutable</key><string>next-term</string>
    <key>CFBundleIconFile</key><string>next-term</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>LSMinimumSystemVersion</key><string>11.0</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
</dict>
</plist>
PLIST

# Not signed: allow it once (see the README), or sign it ad hoc so
# Gatekeeper treats the bundle as one piece.
codesign --force --deep --sign - "$app" 2>/dev/null || true
echo "made $app"
