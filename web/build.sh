#!/bin/sh
# Build the browser version into web/dist. Needs wasm-bindgen-cli and python3.
# Set FOLIUM_WEB_FONT to a font file that may be distributed to include it.
# Set FOLIUM_WEB_OCR to a built browser package of ndlocr-lite-rs, with its v2 models in
# models/, to offer OCR.
set -eu
cd "$(dirname "$0")/.."
cargo build --locked --profile web --target wasm32-unknown-unknown -p folium-web
out=web/dist
rm -rf "$out"
mkdir -p "$out/assets"
wasm-bindgen --target web --no-typescript --out-dir "$out" \
  target/wasm32-unknown-unknown/web/folium_web.wasm
if command -v wasm-opt >/dev/null; then
  # Only the features Rust enables by default. Others produce files that browsers reject.
  wasm-opt -O2 --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext \
    --enable-mutable-globals --enable-reference-types --enable-multivalue \
    "$out/folium_web_bg.wasm" -o "$out/optimized.wasm"
  mv "$out/optimized.wasm" "$out/folium_web_bg.wasm"
fi
cp web/index.html web/*.js web/style.css "$out/"
# A Japanese font to offer with the page. Without one, people choose a font of their own.
cat "${FOLIUM_WEB_FONT:-/dev/null}" >"$out/assets/japanese.font"
if [ -n "${FOLIUM_WEB_OCR:-}" ]; then
  mkdir "$out/ocr"
  cp -R "$FOLIUM_WEB_OCR/." "$out/ocr/"
fi
# What the page has to download for OCR. 0 means that this build has none.
cat "$out"/ocr/*.wasm "$out"/ocr/models/*.onnx 2>/dev/null | wc -c >"$out/assets/ocr.size"
python3 - "$out/assets" <<'PY'
import json, pathlib, shutil, struct, subprocess, sys

out = pathlib.Path(sys.argv[1])
packages = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--locked", "--format-version", "1",
     "--filter-platform", "wasm32-unknown-unknown"]))["packages"]
crates = {p["name"]: pathlib.Path(p["manifest_path"]).parent for p in packages}
fonts, cmaps = crates["hayro-font"] / "assets", crates["hayro-cmap"] / "assets"
# The order install_standard_fonts expects.
names = ["Sans", "SansBold", "SansItalic", "SansBoldItalic", "Fixed", "FixedBold",
         "FixedItalic", "FixedBoldItalic", "Serif", "SerifBold", "SerifItalic",
         "SerifBoldItalic", "Dingbats", "Symbol"]
files = [(fonts / f"Foxit{name}.pfb").read_bytes() for name in names]
(out / "fonts.bin").write_bytes(
    b"DLF1" + b"".join(struct.pack("<I", len(f)) for f in files) + b"".join(files))
shutil.copy(cmaps / "cmaps.brotli", out / "cmaps.bin")
PY
python3 scripts/licenses.py "$out/licenses"
du -sh "$out"
