#!/bin/sh
set -eu
umask 077
here=$(cd "$(dirname "$0")" && pwd)
source_dir=${1:-"$here/../../../bokuweb/ndlocr-lite-rs"}
runtime="$here/runtime"

mkdir -p "$runtime"
export CARGO_HOME="$runtime/cargo" TMPDIR="$runtime"
cargo build --manifest-path "$source_dir/Cargo.toml" --locked --release \
    --features onnx --bin ndlocr-lite-rs --target-dir "$runtime"
python3 -B "$source_dir/tools/fetch_upstream_assets.py" "$runtime/models" --version v2
