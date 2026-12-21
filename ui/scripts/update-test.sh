#!/bin/bash
# Exercise installation and rollback in an isolated directory with tiny signed fixtures.
set -euo pipefail
cd "$(dirname "$0")/.."
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
export HOME="$work" WAJA_HOME="$work/home"
fixture() {
    local app="$1/Waja.app"
    mkdir -p "$app/Contents/MacOS"
    sed "s/@VERSION@/$2/g" apps/desktop/Info.plist >"$app/Contents/Info.plist"
    cp /usr/bin/true "$app/Contents/MacOS/Waja"
    codesign --force --sign - "$app"
}
fixture "$work" 0.2.0
fixture "$work/volume" 0.2.1
hdiutil create -quiet -srcfolder "$work/volume" -volname "Waja test" -fs HFS+ -format ULMO "$work/test.dmg"
xcrun swiftc -parse-as-library -swift-version 5 -warnings-as-errors \
    apps/desktop/Updater/{ExitMonitor,Package}.swift apps/desktop/tests/Updater.swift -o "$work/test"
digest="$(shasum -a 256 "$work/test.dmg" | cut -d' ' -f1)"
"$work/test" "$work" "$work/test.dmg" "$digest"
codesign --verify --deep --strict "$work/Waja.app"
