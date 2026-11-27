#!/usr/bin/env bash
# Builds a universal (Apple Silicon + Intel) "nmonScope.app" and a .dmg disk image in dist/.
# Usage: scripts/bundle_macos.sh            (run from the project root)
set -euo pipefail

cd "$(dirname "$0")/.."
APP="nmonScope"
BIN=nmonScope
VERSION=$(grep -m1 '^version' Cargo.toml | cut -d '"' -f2)
DIST=dist
BUNDLE="$DIST/$APP.app"

rustup target add aarch64-apple-darwin x86_64-apple-darwin >/dev/null
cargo build --release --target aarch64-apple-darwin
cargo build --release --target x86_64-apple-darwin

rm -rf "$BUNDLE"
mkdir -p "$BUNDLE/Contents/MacOS" "$BUNDLE/Contents/Resources"
lipo -create -output "$BUNDLE/Contents/MacOS/$BIN" \
    "target/aarch64-apple-darwin/release/$BIN" \
    "target/x86_64-apple-darwin/release/$BIN"

# interface language files (editable; more can be added as xx_YY.lng)
cp -R lang "$BUNDLE/Contents/Resources/lang"
# application icon (Finder, Dock, Launchpad)
cp assets/icon/nmonscope.icns "$BUNDLE/Contents/Resources/nmonScope.icns"

cat > "$BUNDLE/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>$APP</string>
    <key>CFBundleDisplayName</key><string>$APP</string>
    <key>CFBundleIdentifier</key><string>io.github.nmonscope</string>
    <key>CFBundleExecutable</key><string>$BIN</string>
    <key>CFBundleIconFile</key><string>nmonScope</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleVersion</key><string>$VERSION</string>
    <key>CFBundleShortVersionString</key><string>$VERSION</string>
    <key>LSMinimumSystemVersion</key><string>11.0</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST

# Ad-hoc signature: enough to run locally (other Macs need right click > Open the first time).
codesign --force --deep --sign - "$BUNDLE"

rm -f "$DIST/$BIN-macos-universal.dmg"
hdiutil create -volname "$APP" -srcfolder "$BUNDLE" -ov -format UDZO "$DIST/$BIN-macos-universal.dmg" >/dev/null
echo "Created $BUNDLE and $DIST/$BIN-macos-universal.dmg"
