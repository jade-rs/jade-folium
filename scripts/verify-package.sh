#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
export FOLIUM_PACKAGE_DIR
FOLIUM_PACKAGE_DIR=$(mktemp -d "${TMPDIR:-/tmp}/folium-update.XXXXXXXX")
trap 'rm -rf "$FOLIUM_PACKAGE_DIR"' EXIT
for v in 0.1.0 0.1.1; do
  scripts/package.sh "$v" debug
done
cargo test --locked --test deploy -- --ignored
