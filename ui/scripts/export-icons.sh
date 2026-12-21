#!/bin/bash
# Export the same cutout as the native app for use outside Icon Composer.
set -euo pipefail
cd "$(dirname "$0")/.."
out="${1:-apps/desktop/icons}"
mkdir -p "$out"
for name in Waja Waja-transparent; do
    {
        cat <<'SVG'
<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 384 384" color="#1b1520">
  <title>Waja</title>
  <style>
    @media (prefers-color-scheme: dark) {
      svg { color: #e4e4e4 }
      rect { fill: #101010 }
    }
  </style>
SVG
        if [ "$name" = Waja ]; then
            echo '  <rect width="384" height="384" fill="#fff"/>'
        fi
        # Fit the 24-unit mark to 68.75% of the canvas, as in icon.json.
        echo '  <g transform="translate(60 60) scale(11)">'
        sed '1d; $d; s/^/  /' icons/icon.icon/Assets/Mark.svg
        echo '  </g>'
        echo '</svg>'
    } > "$out/$name.svg"
done
