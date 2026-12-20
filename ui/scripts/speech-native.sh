#!/bin/bash
# Run before Cargo so sherpa-onnx-sys uses a checked static library.
set -euo pipefail
cd "$(dirname "$0")/.."
name=sherpa-onnx-v2.0.4-osx-arm64-static-lib
hash=9ad41dac6b0dec78a6750a494eb596c9eadce91e0f232bfe1b361b1ced7cd25e
dir="$PWD/target/native"
mkdir -p "$dir"
archive="$dir/$name.tar.bz2"
if [ ! -s "$archive" ]; then
    if [ -s "../spikes/speech/native/$name.tar.bz2" ]; then
        cp "../spikes/speech/native/$name.tar.bz2" "$archive"
    else
        curl -qfsSL --proto '=https' --retry 2 "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.4/$name.tar.bz2" -o "$archive.part"
        mv "$archive.part" "$archive"
    fi
fi
echo "$hash  $archive" | shasum -a 256 -c - >&2
tar -xjf "$archive" -C "$dir"
echo "$dir/$name/lib"
