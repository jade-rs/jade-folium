#!/bin/sh
# Build the opt-in macOS runner from pinned upstream source. No models are fetched.
set -eu
cd "$(dirname "$0")"
revision=620d2225cc436ab0b001e3200e590e3b286ef9ab
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
git clone --quiet --depth 1 --branch b11669 https://github.com/ggml-org/llama.cpp.git "$work/src"
test "$(git -C "$work/src" rev-parse HEAD)" = "$revision"
git -C "$work/src" apply "$PWD/llama-low-memory.patch"
cmake -S "$work/src" -B "$work/build" -G Ninja -DCMAKE_BUILD_TYPE=Release \
    -DGGML_METAL=ON -DGGML_METAL_EMBED_LIBRARY=ON -DBUILD_SHARED_LIBS=OFF \
    -DLLAMA_BUILD_TESTS=OFF -DLLAMA_BUILD_EXAMPLES=OFF -DLLAMA_BUILD_SERVER=OFF \
    -DLLAMA_OPENSSL=OFF
cmake --build "$work/build" --target llama-completion -j "${JOBS:-3}"
"$work/build/bin/llama-completion" --version
install -m 755 "$work/build/bin/llama-completion" llama-completion-folium
printf '%s\n' 'Run ln -sf llama-completion-folium translation/llama-completion from the project root to activate.'
