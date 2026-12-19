#!/bin/bash
# Draws every state of the screens, light and dark, into ui/shots/, and says which pictures changed.
# No window opens. A picture is 1280 x 800 points at two pixels a point, as the Mac's own screen
# shows it, or as wide as the number at the end of its name says, as in `picture_size` of `window.rs`.
# The same code gives the same file, so what is told here as changed has to be looked at.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build --quiet -p waja-desktop --target-dir target
app="$PWD/target/debug/Waja"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
export app work

# Nothing of this shell goes into the program.
run() { env -i HOME="$work" PATH=/usr/bin:/bin "$app" "$@"; }
draw() {
    local size=1280x800 last="${1##*-}"
    local when=(--settle)
    [[ "$last" =~ ^[0-9]+$ ]] && size="${last}x780"
    [[ "$1" == window-link* ]] && when=(--script "$work/link.json" --at 1.5)
    run --snap "$work/$1-$2.png" --scene "$1" --theme "$2" \
        --size "$size" --scale 2 "${when[@]}" --scroll-bars when-scrolling 2>"$work/$1-$2.log" ||
        { echo "could not draw $1-$2:" >&2; cat "$work/$1-$2.log" >&2; return 1; }
}
export -f run draw

# The pointer goes to the link, so that its tip is in the picture. A link is called by its address.
place="$(printf 'accounts-of-a-bank-with-a-long-name.%.0s' 1 2 3 4 5)evil.example"
echo "[{\"t\":0.2,\"type\":\"move\",\"key\":\"https://$place/login?next=%2Faccounts%2Foverview\"}]" >"$work/link.json"

run --list-scenes >"$work/scenes" 2>/dev/null
while read -r scene; do printf '%s light\n%s dark\n' "$scene" "$scene"; done <"$work/scenes" |
    xargs -P "$(getconf _NPROCESSORS_ONLN)" -L 1 bash -c 'draw "$0" "$1"'

mkdir -p shots
same=0
for new in "$work"/*.png; do
    name="$(basename "$new")"
    if cmp -s "$new" "shots/$name"; then
        same=$((same + 1))
        continue
    fi
    if [ -e "shots/$name" ]; then echo "changed: ui/shots/$name"; else echo "new:     ui/shots/$name"; fi
    cp "$new" "shots/$name"
done
for old in shots/*.png; do
    [ -e "$work/$(basename "$old")" ] || { echo "gone:    ui/$old"; rm "$old"; }
done
echo "$same as before"
