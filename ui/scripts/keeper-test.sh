#!/bin/bash
# Who gets the key of the keeper: a small bundle is signed in several ways, and files in it are swapped. The
# Keychain is played by the test, so nothing of the user is touched.
set -euo pipefail
cd "$(dirname "$0")/.."
work="$(cd "$(mktemp -d)" && pwd -P)"
trap 'rm -rf "$work"' EXIT
export HOME="$work/home" CFFIXED_USER_HOME="$work/home"
mkdir "$work/home"

build() {
    xcrun clang -fobjc-arc -Wall -Werror -mmacosx-version-min=15.0 "${@:2}" apps/desktop/tests/keeper.m -o "$work/$1" \
        -framework Foundation -framework Security -framework ServiceManagement -framework UserNotifications
}
build real                          # as it is shipped: it takes no signature without a certificate
build test -DWAJA_TEST_SIGNATURE    # the same, but for that
echo 'int main(void) { return 0; }' >"$work/waja.c"
echo 'int main(void) { return 1; }' >"$work/evil.c"
xcrun clang "$work/waja.c" -o "$work/waja"
xcrun clang "$work/evil.c" -o "$work/evil"
xcrun clang -dynamiclib "$work/waja.c" -o "$work/good.dylib"
xcrun clang -dynamiclib "$work/evil.c" -o "$work/evil.dylib"
for file in waja evil good.dylib evil.dylib; do codesign --force --sign - --options runtime "$work/$file" 2>/dev/null; done

# bundle <program> <options of codesign>
bundle() {
    local app="$work/Waja.app"
    rm -rf "$app"
    mkdir -p "$app/Contents/MacOS" "$app/Contents/Helpers" "$app/Contents/Frameworks"
    sed "s/@VERSION@/1.0.0/g" apps/desktop/Info.plist >"$app/Contents/Info.plist"
    cp "$work/$1" "$app/Contents/MacOS/Waja"
    cp "$work/waja" "$app/Contents/Helpers/waja"
    cp "$work/good.dylib" "$app/Contents/Frameworks/WajaBrowser.dylib"
    codesign --force --sign - "${@:2}" "$app" 2>/dev/null
}
# says <title> <mode> [files]; somebody else has named pipes too
program="$work/Waja.app/Contents/MacOS/Waja"
says() {
    echo "== $1"
    WAJA_KEEPER_FD=0 WAJA_KEEPER_REPLY_FD=0 "$program" "${@:2}"
}

bundle real --options runtime
says "signed without a certificate" none
bundle test
says "without the hardened runtime" none
cat >"$work/debug.entitlements" <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>com.apple.security.cs.disable-library-validation</key><true/></dict></plist>
EOF
bundle test --options runtime --entitlements "$work/debug.entitlements"
says "with a right that lets foreign code in" none
bundle test --options runtime
says "as it is to be" whole "$work/Waja.app" "$work/evil"
# a folder that looks like the app, with the real program in it and another waja beside that
bundle test --options runtime
mkdir -p "$work/other/Contents/MacOS" "$work/other/Contents/Helpers"
cp "$work/Waja.app/Contents/Info.plist" "$work/other/Contents/Info.plist"
cp "$work/evil" "$work/other/Contents/Helpers/waja"
ln -s "$program" "$work/other/Contents/MacOS/Waja"
program="$work/other/Contents/MacOS/Waja"
says "called from another folder" whole "$work/Waja.app" "$work/evil"
program="$work/Waja.app/Contents/MacOS/Waja"
bundle test --options runtime
cp "$work/evil" "$work/Waja.app/Contents/Helpers/waja"
says "with another waja" changed
bundle test --options runtime
cp "$work/evil.dylib" "$work/Waja.app/Contents/Frameworks/WajaBrowser.dylib"
says "with another library" changed
bundle test --options runtime
mkdir -p "$work/Waja.app/Contents/Resources" && echo more >"$work/Waja.app/Contents/Resources/more"
says "with one more file" changed
echo "keeper-test: all passed"
