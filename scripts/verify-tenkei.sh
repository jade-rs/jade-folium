#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
quint test specs/review.qnt --match='^selectionTest$' --seed=1 --out-itf=specs/review.itf.json
quint test specs/search.qnt --match='^navigationTest$' --seed=1 --out-itf=specs/search.itf.json
quint test specs/removal.qnt --match='^removalTest$' --seed=1 --out-itf=specs/removal.itf.json
quint test specs/compare.qnt --match='^compareTest$' --seed=1 --out-itf=specs/compare.itf.json
quint test specs/batch.qnt --match='^batchTest$' --seed=1 --out-itf=specs/batch.itf.json
# Drop only volatile generator metadata so a second run leaves the checkout clean.
node <<'JS'
const fs = require("node:fs");
for (const name of ["review", "search", "removal", "compare", "batch"]) {
  const path = `specs/${name}.itf.json`;
  const trace = JSON.parse(fs.readFileSync(path, "utf8"));
  delete trace["#meta"].timestamp;
  delete trace["#meta"].description;
  fs.writeFileSync(path, JSON.stringify(trace) + "\n");
}
JS
cargo test --locked --test review --test search --test removal --test compare --test batch
