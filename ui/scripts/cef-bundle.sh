#!/bin/bash
# Build and sign each sandboxed subprocess before signing its parent bundle.
set -euo pipefail
cd "$(dirname "$0")/.."
app=$1
root=$2
sign=$3
options=()
[ "$sign" = "-" ] || options=(--options runtime)
frameworks="$app/Contents/Frameworks"
name="Chromium Embedded Framework.framework"
framework="$frameworks/$name"
mkdir -p "$framework/Versions" "$app/Contents/Resources/CEF"
cp -R "$root/Release/$name" "$framework/Versions/A"
cp apps/desktop/BrowserControl.js "$app/Contents/Resources/"
cp "$root/LICENSE.txt" "$root/CREDITS.html" "$app/Contents/Resources/CEF/"
(
    cd "$framework"
    ln -s A Versions/Current
    for part in 'Chromium Embedded Framework' Libraries Resources; do
        ln -s "Versions/Current/$part" "$part"
    done
)
for lib in "$framework"/Libraries/*.dylib; do
    codesign --force --sign "$sign" ${options[@]+"${options[@]}"} "$lib"
done
codesign --force --sign "$sign" ${options[@]+"${options[@]}"} "$framework"
xcrun clang -fobjc-arc -mmacosx-version-min=15.0 -O2 -Wall -Werror -I"$root" -framework AppKit \
    -dynamiclib apps/desktop/Browser.m -o "$frameworks/WajaBrowser.dylib"
codesign --force --sign "$sign" ${options[@]+"${options[@]}"} "$frameworks/WajaBrowser.dylib"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
xcrun clang -mmacosx-version-min=15.0 -Wall -Werror -O2 -I"$root" apps/desktop/CefHelper.c -o "$work/helper"
for type in '' Renderer GPU Alerts Plugin; do
    helper='Waja Helper'
    id=app.waja.mac.helper
    if [ -n "$type" ]; then helper="$helper ($type)"; id="$id.$type"; fi
    dir="$frameworks/$helper.app/Contents"
    mkdir -p "$dir/MacOS"
    cp "$work/helper" "$dir/MacOS/$helper"
    cat >"$dir/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>$helper</string>
<key>CFBundleIdentifier</key><string>$id</string>
<key>CFBundleName</key><string>$helper</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleVersion</key><string>1</string>
<key>LSUIElement</key><true/>
</dict></plist>
EOF
    codesign --force --sign "$sign" ${options[@]+"${options[@]}"} --entitlements apps/desktop/cef.entitlements "$dir/.."
done
