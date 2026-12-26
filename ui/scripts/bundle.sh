#!/bin/bash
# Makes ui/target/Waja.app: the app, with CLI, updater, control and speech helpers in Contents/Helpers/. All are built in release and
# signed, ad-hoc unless WAJA_SIGN names a certificate. Nothing of the certificate is kept in a file.
set -euo pipefail
cd "$(dirname "$0")/.."
ui="$PWD"
root="$(cd .. && pwd)"
app="$ui/target/Waja.app"
# A distribution build must leave the running development app alone.
if [ "$#" -gt 0 ]; then
    out="$(cd "$1" && pwd)"
    app="$out/Waja.app"
    if [ -e "$app" ] || [ -L "$app" ]; then
        echo "Bundle destination already exists: $app" >&2
        exit 1
    fi
fi
sign="${WAJA_SIGN:--}"
background="${WAJA_ICON_BACKGROUND:-white}"
case "$background" in
    white|transparent) ;;
    *) echo "WAJA_ICON_BACKGROUND must be white or transparent" >&2; exit 1 ;;
esac
version="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)"
[ -n "$version" ] || { echo "no version in ui/Cargo.toml" >&2; exit 1; }

# Optimize the three bundled Rust executables for size without changing standalone builds.
export CARGO_PROFILE_RELEASE_OPT_LEVEL="${CARGO_PROFILE_RELEASE_OPT_LEVEL:-s}"
(cd "$root" && cargo build --locked --release -p waja-cli)
SHERPA_ONNX_LIB_DIR="$(scripts/speech-native.sh)"
export SHERPA_ONNX_LIB_DIR
cef="$(scripts/cef-native.sh)"
cargo build --locked --release -p waja-desktop --target-dir target
cargo build --locked --release -p waja-speech --target-dir target

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# Icon Composer supplies the light and dark vector layers and a legacy ICNS.
xcrun actool icons/icon.icon --compile "$work" --platform macosx --minimum-deployment-target 15.0 \
    --app-icon icon --output-partial-info-plist "$work/icon.plist" --output-format human-readable-text
if [ "$background" = transparent ]; then
    # Only the legacy ICNS permits a transparent plate. The system owns the modern one.
    scripts/export-icons.sh "$work"
    icons="$work/icon.iconset"
    mkdir "$icons"
    for size in 16 32 128 256 512; do
        sips -s format png -z "$size" "$size" "$work/Waja-transparent.svg" --out "$icons/icon_${size}x${size}.png" >/dev/null
        sips -s format png -z "$((size * 2))" "$((size * 2))" "$work/Waja-transparent.svg" --out "$icons/icon_${size}x${size}@2x.png" >/dev/null
    done
    iconutil -c icns "$icons" -o "$work/icon.icns"
fi

xcrun swiftc -whole-module-optimization -parse-as-library -target arm64-apple-macos15.0 -swift-version 5 -warnings-as-errors -O \
    apps/desktop/Control/*.swift -o "$work/waja-control"

xcrun swiftc -whole-module-optimization -parse-as-library -target arm64-apple-macos15.0 -swift-version 5 -warnings-as-errors -O \
    apps/desktop/Updater/*.swift -o "$work/waja-update"

if [ "$#" -eq 0 ]; then rm -rf "$app"; fi
mkdir -p "$app/Contents/MacOS" "$app/Contents/Helpers" "$app/Contents/Resources"
sed "s/@VERSION@/$version/g" apps/desktop/Info.plist >"$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist" >/dev/null
control="$app/Contents/Helpers/Waja Control.app"
mkdir -p "$control/Contents/MacOS" "$control/Contents/Resources"
cp "$work/icon.icns" "$work/Assets.car" "$control/Contents/Resources/"
sed "s/@VERSION@/$version/g" apps/desktop/Control/Info.plist >"$control/Contents/Info.plist"
plutil -lint "$control/Contents/Info.plist" >/dev/null
mkdir -p "$app/Contents/Library/LaunchAgents"
cp apps/desktop/app.waja.keeper.plist "$app/Contents/Library/LaunchAgents/"
mkdir -p "$app/Contents/Resources/th.lproj" "$control/Contents/Resources/th.lproj"
cp apps/desktop/InfoPlist.th.strings "$app/Contents/Resources/th.lproj/InfoPlist.strings"
cp apps/desktop/Control/InfoPlist.th.strings "$control/Contents/Resources/th.lproj/InfoPlist.strings"
cp "$work/waja-control" "$control/Contents/MacOS/"
cp "$work/waja-update" "$app/Contents/Helpers/"
cp target/release/waja-speech "$app/Contents/Helpers/waja-speech"
cp target/release/Waja "$app/Contents/MacOS/Waja"
cp "$root/target/release/waja" "$app/Contents/Helpers/waja"
cp "$work/icon.icns" "$work/Assets.car" "$app/Contents/Resources/"
licenses="$app/Contents/Resources/Licenses"
mkdir -p "$licenses"
cp "$root/LICENSE" "$licenses/Waja.txt"
cp "$root/licenses/open-vetta-Apache-2.0.txt" "$licenses/OpenVetta.txt"
cp crates/app/assets/OFL.txt "$licenses/Anuphan.txt"
cp crates/app/assets/Inter-OFL.txt "$licenses/Inter.txt"
cp crates/app/assets/OpenMono-OFL.txt "$licenses/OpenMono.txt"
cp crates/speech/THIRD-PARTY-NOTICES.txt "$licenses/Speech.txt"
python3 scripts/notices.py "$licenses/Rust.txt"

# A certificate gets the hardened runtime, and only such an app gets the key of the keeper, see Keeper.m. An
# ad-hoc one could keep no foreign code away from it, so its work ends with the app.
options=()
[ "$sign" = "-" ] || options=(--options runtime)
scripts/cef-bundle.sh "$app" "$cef" "$sign"
codesign --force --sign "$sign" ${options[@]+"${options[@]}"} "$app/Contents/Helpers/waja"
codesign --force --sign "$sign" ${options[@]+"${options[@]}"} "$app/Contents/Helpers/waja-update"
for helper in "$app/Contents/Helpers/waja-speech" "$control"; do
    codesign --force --sign "$sign" ${options[@]+"${options[@]}"} --entitlements apps/desktop/audio.entitlements "$helper"
done
codesign --force --sign "$sign" ${options[@]+"${options[@]}"} --entitlements apps/desktop/audio.entitlements "$app"
codesign --verify --deep --strict "$app"

echo "Waja.app is at $app"
du -sh "$app" | awk '{print "size: " $1}'
