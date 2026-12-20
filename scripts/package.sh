#!/bin/sh
# Build an unsigned component package. Installation and signing are separate.
set -eu
cd "$(dirname "$0")/.."
version=${1:?Usage: scripts/package.sh 1.2.3 [release|debug]}
profile=${2:-release}
printf '%s\n' "$version" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$' || exit 2
case "$profile" in
  debug) set -- ;;
  release) set -- --release ;;
  *) exit 2 ;;
esac
out="${FOLIUM_PACKAGE_DIR:-$PWD/target/$profile}/Folium-$version.pkg"
test ! -e "$out" || { echo "出力済みです $out" >&2; exit 1; }
FOLIUM_DISTRIBUTION=1 FOLIUM_PACKAGE_VERSION="$version" cargo build --locked -p jade-folium -p folium-cli -p folium-run -p folium-mcp "$@"
stage=$(mktemp -d "${TMPDIR:-/tmp}/folium.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
root="$stage/root"
app="$root/Folium.app/Contents"
bin="$app/MacOS"
mkdir -p "$bin"
install -m 755 "target/$profile/jade-folium" "$bin/Folium"
install -m 755 "target/$profile/folium" "$bin/folium-cli"
for tool in folium-run folium-mcp; do
  install -m 755 "target/$profile/$tool" "$bin/$tool"
done
swiftc -O crates/folium-pdf/src/Pdf.swift -o "$bin/folium-pdf"
swiftc -O crates/folium-edit/src/Edit.swift -o "$bin/folium-edit-pdf"
cat > "$app/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Folium</string>
<key>CFBundleExecutable</key><string>Folium</string>
<key>CFBundleIdentifier</key><string>rs.jade.folium</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleVersion</key><string>$version</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
codesign --force --sign - "$root/Folium.app"
pkgbuild --analyze --root "$root" "$stage/components.plist"
plutil -replace 0.BundleIsRelocatable -bool false "$stage/components.plist"
plutil -replace 0.BundleIsVersionChecked -bool true "$stage/components.plist"
plutil -replace 0.BundleOverwriteAction -string upgrade "$stage/components.plist"
pkgbuild --root "$root" --component-plist "$stage/components.plist" \
  --identifier rs.jade.folium.pkg --version "$version" --install-location /Applications \
  --ownership recommended "$stage/Folium.pkg"
pkgutil --expand-full "$stage/Folium.pkg" "$stage/expanded"
diff -rq "$root" "$stage/expanded/Payload"
codesign --verify --deep --strict "$stage/expanded/Payload/Folium.app"
cp -n "$stage/Folium.pkg" "$out"
cmp "$stage/Folium.pkg" "$out"
echo "$out"
