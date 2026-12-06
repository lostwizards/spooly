#!/bin/sh
# Builds dist/Spooly.app from the release binary. Pass --no-build to reuse an existing build.
set -eu
cd "$(dirname "$0")/.."

if [ "${1:-}" != "--no-build" ]; then
    cargo build --release --locked
fi

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
APP=dist/Spooly.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/spooly "$APP/Contents/MacOS/Spooly"

# App icon: every size iconutil wants, scaled from the 1024 px master.
ICONSET=$(mktemp -d)/Spooly.iconset
mkdir -p "$ICONSET"
for size in 16 32 128 256 512; do
    sips -z $size $size assets/icon-1024.png --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
    double=$((size * 2))
    sips -z $double $double assets/icon-1024.png --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/Spooly.icns"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>Spooly</string>
    <key>CFBundleDisplayName</key><string>Spooly</string>
    <key>CFBundleIdentifier</key><string>app.spooly.desktop</string>
    <key>CFBundleExecutable</key><string>Spooly</string>
    <key>CFBundleIconFile</key><string>Spooly</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$VERSION</string>
    <key>CFBundleVersion</key><string>$VERSION</string>
    <key>LSMinimumSystemVersion</key><string>11.0</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.utilities</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>CFBundleDevelopmentRegion</key><string>en</string>
    <key>CFBundleLocalizations</key><array><string>en</string><string>it</string></array>
</dict>
</plist>
PLIST

# Ad-hoc signature, so Gatekeeper sees a consistent bundle (no developer identity involved).
codesign --force --deep --sign - "$APP" >/dev/null 2>&1 || true
echo "Built $APP"
