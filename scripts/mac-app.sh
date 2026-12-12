#!/bin/sh
# Baut kerzen-watch als macOS-Programm und legt es nach /Applications
# (ohne Schreibrecht dort nach ~/Applications). Danach startet es per
# Doppelklick, aus Spotlight oder dem Dock mit dem zuletzt gezeigten Chart.
#
#   scripts/mac-app.sh [ZIELORDNER]
#
# Das Log steht in ~/Library/Application Support/kerzen-watch/kerzen-watch.log.
set -eu
cd "$(dirname "$0")/.."

cargo build --release -p kerzen-watch

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
release=${CARGO_TARGET_DIR:-target}/release
app=$release/kerzen-watch.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp crates/kerzen-watch/assets/kerzen-watch.icns "$app/Contents/Resources/"
cp "$release/kerzen-watch" "$app/Contents/MacOS/kerzen-watch"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>kerzen-watch</string>
  <key>CFBundleDisplayName</key><string>kerzen-watch</string>
  <key>CFBundleIdentifier</key><string>local.kerzen-watch</string>
  <key>CFBundleExecutable</key><string>kerzen-watch</string>
  <key>CFBundleIconFile</key><string>kerzen-watch.icns</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
# Lokal gebaut, ohne Zertifikat: Ad-hoc-Signatur des ganzen Programms.
codesign --force --sign - "$app"

target=${1:-/Applications}
if [ ! -w "$target" ]; then
  target="$HOME/Applications"
  mkdir -p "$target"
fi
rm -rf "$target/kerzen-watch.app"
cp -R "$app" "$target/"
echo "kerzen-watch: $target/kerzen-watch.app"
