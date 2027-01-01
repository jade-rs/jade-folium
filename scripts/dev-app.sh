#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
# Without Xcode's Metal compiler, build the shaders when the app starts.
if xcrun -f metal >/dev/null 2>&1; then
  cargo build --locked
else
  cargo build --locked --features gpui/runtime_shaders
fi
# Not in target: a build cache may delete files there, and macOS refuses open and save panels to an
# app whose executable is gone.
app="${TMPDIR:-/tmp}/Folium-dev.app"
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
