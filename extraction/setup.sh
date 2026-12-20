#!/bin/sh
set -eu
cd "$(dirname "$0")"

if [ ! -x .venv/bin/python ]; then
    uv venv --python 3.12 .venv
fi
uv pip install --python .venv/bin/python torch==2.9.1 transformers==4.57.6 sentencepiece==0.2.3 protobuf==7.37.1

revision=24899e5de370b56d179604a007c0d727bf144504
mkdir -p model
cd model
for file in config.json tokenizer.json tokenizer.model tokenizer_config.json special_tokens_map.json model.safetensors; do
    if [ ! -s "$file" ]; then
        curl --retry 3 -fsSL "https://huggingface.co/cl-nagoya/ruri-v3-30m/resolve/$revision/$file" -o "$file.part"
        mv "$file.part" "$file"
    fi
done
