#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
cargo build --locked
app="$PWD/target/Folium.app"
mkdir -p "$app/Contents/MacOS"
cp target/debug/jade-folium "$app/Contents/MacOS/Folium"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Folium</string>
<key>CFBundleExecutable</key><string>Folium</string>
<key>CFBundleIdentifier</key><string>rs.jade.folium.dev</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
exec "$app/Contents/MacOS/Folium" "$@"
