#!/bin/bash
# CEF minimal distribution for macOS arm64. Use the C headers and library from the same build.
set -euo pipefail
cd "$(dirname "$0")/.."
name=cef_binary_158.0.7+g8900448+chromium-158.0.8127.108_macosarm64_minimal
hash=45a375d112040bd5b1aa38df1dedb6152b5bc44fd5cf5ee5fca85a3050aa7647
dir="$PWD/target/native"
mkdir -p "$dir"
archive="$dir/$name.tar.bz2"
if [ ! -s "$archive" ]; then
    url=$(echo "$name" | sed 's/+/%2B/g')
    curl -qfsSL --retry 2 --proto '=https' "https://cef-builds.spotifycdn.com/$url.tar.bz2" -o "$archive.part"
    mv "$archive.part" "$archive"
fi
echo "$hash  $archive" | shasum -a 256 -c - >&2
if [ ! -f "$dir/$name/.extracted" ]; then
    tar xjf "$archive" -C "$dir"
    touch "$dir/$name/.extracted"
fi
echo "$dir/$name"
