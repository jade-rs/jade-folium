#!/bin/sh
set -eu
cd "$(dirname "$0")"

runner="$(brew --prefix llama.cpp)/bin/llama-completion"
if [ ! -x "$runner" ]; then
    echo 'Install llama.cpp with brew install llama.cpp' >&2
    exit 1
fi
if ! "$runner" --help 2>&1 | grep -q -- '--load-mode'; then
    echo 'Update llama.cpp to a version supporting --load-mode none' >&2
    exit 1
fi
ln -sf "$runner" llama-completion

model=Hy-MT3-1.8B-Q4_K_M.gguf
revision=02969629feae5b30a9c084179517a5de188f8862
digest=bae6e591103654ff43ef0de7d1492f6e6df1f955505f6bb2cc52e86fc399a942
verify() {
    echo "$digest  $1" | shasum -a 256 -c -
}

if [ -f "$model" ] && verify "$model"; then
    exit 0
fi
curl --retry 3 -fsSL "https://huggingface.co/tencent/Hy-MT3-1.8B-GGUF/resolve/$revision/$model" -o "$model.part"
verify "$model.part"
mv "$model.part" "$model"
