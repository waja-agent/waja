#!/bin/bash
# Build in isolation and publish only the verified image and checksum.
set -euo pipefail
cd "$(dirname "$0")/.."
[ "$(uname -m)" = arm64 ] || { echo "Build on an Apple silicon Mac" >&2; exit 1; }
out="$PWD/target/release"
mkdir -p "$out"
work="$(mktemp -d "$PWD/target/dmg.XXXXXXXX")"
trap 'rm -rf "$work"' EXIT
mkdir "$work/volume"
scripts/bundle.sh "$work/volume"
app="$work/volume/Waja.app"
version="$(plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist")"
image="Waja-v$version-macos-arm64.dmg"
ln -s /Applications "$work/volume/Applications"
hdiutil create -srcfolder "$work/volume" -volname "Waja $version" \
    -fs HFS+ -format UDZO "$work/$image"
if [ "${WAJA_SIGN:--}" != "-" ]; then
    codesign --sign "$WAJA_SIGN" "$work/$image"
fi
hdiutil verify "$work/$image"
(cd "$work" && shasum -a 256 "$image" > "$image.sha256")
mv "$work/$image" "$work/$image.sha256" "$out/"
echo "Installer: $out/$image"
