#!/bin/bash
# Makes ui/target/Waja.app: the app, with `waja` and `waja-speech` in Contents/Helpers/. All are built in release and
# signed, ad-hoc unless WAJA_SIGN names a certificate. Nothing of the certificate is kept in a file.
set -euo pipefail
cd "$(dirname "$0")/.."
ui="$PWD"
root="$(cd .. && pwd)"
app="$ui/target/Waja.app"
sign="${WAJA_SIGN:--}"
version="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)"
[ -n "$version" ] || { echo "no version in ui/Cargo.toml" >&2; exit 1; }

(cd "$root" && cargo build --release -p waja-cli)
SHERPA_ONNX_LIB_DIR="$(scripts/speech-native.sh)"
export SHERPA_ONNX_LIB_DIR
cef="$(scripts/cef-native.sh)"
cargo build --release -p waja-desktop --target-dir target
cargo build --release -p waja-speech --target-dir target

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# the icon: the picture is 1024 x 1024, and the system wants it in every size it uses
icons="$work/icon.iconset"
mkdir "$icons"
for size in 16 32 128 256 512; do
    sips -z "$size" "$size" apps/desktop/icon.png --out "$icons/icon_${size}x${size}.png" >/dev/null
    sips -z "$((size * 2))" "$((size * 2))" apps/desktop/icon.png --out "$icons/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$icons" -o "$work/icon.icns"

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Helpers" "$app/Contents/Resources"
sed "s/@VERSION@/$version/g" apps/desktop/Info.plist >"$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist" >/dev/null
cp target/release/waja-speech "$app/Contents/Helpers/waja-speech"
cp target/release/Waja "$app/Contents/MacOS/Waja"
cp "$root/target/release/waja" "$app/Contents/Helpers/waja"
cp "$work/icon.icns" "$app/Contents/Resources/icon.icns"

# a certificate gets the hardened runtime; an ad-hoc signature does not need it
options=()
[ "$sign" = "-" ] || options=(--options runtime)
scripts/cef-bundle.sh "$app" "$cef" "$sign"
codesign --force --sign "$sign" ${options[@]+"${options[@]}"} "$app/Contents/Helpers/waja"
codesign --force --sign "$sign" ${options[@]+"${options[@]}"} --entitlements apps/desktop/audio.entitlements "$app/Contents/Helpers/waja-speech"
codesign --force --sign "$sign" ${options[@]+"${options[@]}"} --entitlements apps/desktop/audio.entitlements "$app"
codesign --verify --deep --strict "$app"

echo "Waja.app is at $app"
du -sh "$app" | awk '{print "size: " $1}'
