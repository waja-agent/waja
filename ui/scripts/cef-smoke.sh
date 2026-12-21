#!/bin/bash
# Run after bundle.sh. The signed app remains untouched.
set -euo pipefail
app="$1"
work="$(mktemp -d /private/tmp/waja-cef.XXXXXXXX)"
trap 'rm -rf "$work"' EXIT
cp -R "$app" "$work/Waja.app"
cd "$(dirname "$0")/.."
xcrun clang -fobjc-arc -Wall -Werror -framework AppKit apps/desktop/tests/bookmarks.m -o "$work/bookmarks"
"$work/bookmarks" "$work"
exe="$work/Waja.app/Contents/MacOS/Waja"
xcrun clang -fobjc-arc -Wall -Werror -framework AppKit -framework Security apps/desktop/tests/browser.m -o "$exe"
codesign --force --sign - "$work/Waja.app"
mkdir "$work/home"
HOME="$work/home" CFFIXED_USER_HOME="$work/home" python3 - "$exe" <<'PY'
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import subprocess
import sys
import threading

pages = []
class Page(BaseHTTPRequestHandler):
    def do_GET(self):
        pages.append(self.path)
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        self.wfile.write(b"""<!doctype html><p>Waja browser test</p>
          <input placeholder="Name" id="field"><input type="password" value="masked">
          <select id="list"><option>One</option><option>Two</option></select>
          <button onclick="this.textContent=field.value+list.value">Show</button>
          <input type="button" value="Google Search" onclick="this.value='Results'">
          <div style="height:1100px"></div><p>Reached bottom</p><button>Different control</button>""")

with ThreadingHTTPServer(("127.0.0.1", 0), Page) as server:
    threading.Thread(target=server.serve_forever, daemon=True).start()
    subprocess.run([sys.argv[1], f"http://127.0.0.1:{server.server_port}/"], check=True, timeout=120)
    assert "/" in pages and pages.count("/two.html") >= 2, pages
PY
