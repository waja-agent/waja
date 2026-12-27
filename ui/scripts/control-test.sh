#!/bin/bash
# Offline unless WAJA_LIVE=1. Only the rendered practice board goes to a provider.
set -euo pipefail
cd "$(dirname "$0")/../apps/desktop"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
inputs=()
for file in Control/*.swift; do
    [[ "$file" == Control/main.swift ]] || inputs+=("$file")
done
helpers="$work/Helpers"
app="$helpers/Waja Control.app"
bin="$app/Contents/MacOS/waja-control"
mkdir -p "$app/Contents/MacOS" "$work/home"
version="$(sed -n 's/^version = "\(.*\)"$/\1/p' ../../Cargo.toml | head -n 1)"
test -n "$version"
sed "s/@VERSION@/$version/g" Control/Info.plist >"$app/Contents/Info.plist"
if [[ "${WAJA_LIVE:-}" == "1" ]]; then
    from="${WAJA_HOME:-$HOME/.waja}"
    # the place of earlier versions, or the link that leads from there to where the files are
    [[ ! -d "$from/config/.waja" ]] || from="$from/config/.waja"
    for file in config.json .env; do
        if [[ -f "$from/$file" ]]; then
            ln -s "$from/$file" "$work/home/$file"
        fi
    done
    cp ../../target/Waja.app/Contents/Helpers/waja "$helpers/waja"
fi
xcrun swiftc -whole-module-optimization -target arm64-apple-macos15.0 -swift-version 5 -warnings-as-errors -parse-as-library \
    "${inputs[@]}" tests/Control.swift -o "$bin"
HOME="$work" WAJA_HOME="$work/home" "$bin" "${1:-$work}"
