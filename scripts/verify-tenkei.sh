#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
quint test specs/review.qnt --match='^selectionTest$' --seed=1 --out-itf=specs/review.itf.json
quint test specs/search.qnt --match='^navigationTest$' --seed=1 --out-itf=specs/search.itf.json
quint test specs/removal.qnt --match='^removalTest$' --seed=1 --out-itf=specs/removal.itf.json
quint test specs/compare.qnt --match='^compareTest$' --seed=1 --out-itf=specs/compare.itf.json
quint test specs/batch.qnt --match='^batchTest$' --seed=1 --out-itf=specs/batch.itf.json
quint test specs/compare_scan.qnt --match='^scanTest$' --seed=1 --out-itf=specs/compare_scan.itf.json
quint test specs/volume.qnt --match='^volumeTest$' --seed=1 --out-itf=specs/volume.itf.json
for suite in cli edit license deploy sdk mcp runner translation retry scan_layout; do
  quint test "specs/$suite.qnt" --match="^${suite}Test$" --seed=1 --out-itf="specs/$suite.itf.json"
done
# Drop only volatile generator metadata so a second run leaves the checkout clean.
node <<'JS'
const fs = require("node:fs");
for (const name of ["review", "search", "removal", "compare", "batch", "compare_scan", "volume", "cli", "edit", "license", "deploy", "sdk", "mcp", "runner", "translation", "retry", "scan_layout"]) {
  const path = `specs/${name}.itf.json`;
  const trace = JSON.parse(fs.readFileSync(path, "utf8"));
  delete trace["#meta"].timestamp;
  delete trace["#meta"].description;
  fs.writeFileSync(path, JSON.stringify(trace) + "\n");
}
JS
cargo test --locked --test review --test search --test removal --test compare --test batch --test translation --test ocr_layout
cargo test --locked -p folium-edit -p folium-license -p folium-cli -p folium-sdk -p folium-run -p folium-mcp
if [ "${1:-}" = "--full" ]; then
  scripts/verify-package.sh
  cargo test --locked --test compare --test compare_scan --test ocr_layout --test volume -- --ignored --test-threads=1
fi
