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
case "${1:-standard}" in
    standard|compact) ;;
    *) echo 'usage: translation/setup.sh [standard|compact]' >&2; exit 2 ;;
esac
ln -sf "$runner" llama-completion

model=Hy-MT3-1.8B-Q4_K_M.gguf
revision=02969629feae5b30a9c084179517a5de188f8862
digest=bae6e591103654ff43ef0de7d1492f6e6df1f955505f6bb2cc52e86fc399a942
repo=tencent/Hy-MT3-1.8B-GGUF
dir=.
if [ "${1:-standard}" = compact ]; then
    if ! "$runner" --help 2>&1 | grep -q -- '--override-kv'; then
        echo 'Update llama.cpp to a version supporting --override-kv' >&2
        exit 1
    fi
    repo=mradermacher/Hy-MT3-1.8B-i1-GGUF
    model=Hy-MT3-1.8B.i1-IQ3_XS.gguf
    revision=cd6e3cb93f4c2d90bcc474d1f2fd95ec2d52c2af
    digest=2f2c35982cd49b4ac62d17e4eb76e7c2ef3d543164c2065c9f9f5f76ab9158b9
fi
# Leave legacy installations in place. New downloads go to the user's data volume.
if [ ! -f "$model" ] || [ -L "$model" ]; then
    dir="$HOME/Library/Application Support/Folium/translation"
    mkdir -p "$dir"
fi
verify() {
    echo "$digest  $1" | shasum -a 256 -c -
}

if [ ! -f "$dir/$model" ] || ! verify "$dir/$model"; then
    part=$(mktemp "$dir/$model.part.XXXXXXXX")
    trap 'rm -f "$part"' EXIT
    curl --retry 3 -fsSL "https://huggingface.co/$repo/resolve/$revision/$model" -o "$part"
    verify "$part"
    mv "$part" "$dir/$model"
fi
if [ "$dir" != . ] && ! [ "$model" -ef "$dir/$model" ]; then
    ln -s "$dir/$model" "$model"
fi
