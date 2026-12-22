"""Collect license files from the two locked workspaces into the Mac bundle."""
import json
from pathlib import Path
import subprocess
import sys

ui = Path(__file__).resolve().parents[1]
destination = Path(sys.argv[1])
notices = {}


def include(file, label):
    text = file.read_text(encoding="utf-8").strip()
    if not text:
        raise SystemExit(f"Empty license file for {label}")
    notices.setdefault(text, set()).add(label)


for workspace in (ui.parent, ui):
    sources = subprocess.check_output([
        "cargo", "metadata", "--locked", "--offline", "--format-version", "1",
        "--filter-platform", "aarch64-apple-darwin"
    ], cwd=workspace)
    packages = json.loads(sources)["packages"]
    # The companion crates omit the shared license from their archives.
    # Use the main crate from this exact release, without network access.
    shared = {
        (p["repository"], p["version"], p["license"]): Path(p["manifest_path"]).parent / "LICENSE"
        for p in packages if p["name"] in ("jsonschema", "rquickjs") and p["source"]
    }
    for package in packages:
        if not package["source"]:
            continue
        root = Path(package["manifest_path"]).parent
        files = [f for f in root.iterdir() if f.is_file()
                 and f.name.lower().startswith(("license", "copying", "notice"))]
        if package["source"].startswith("git+https://github.com/anomalyco/rune?"):
            repo = next(parent for parent in root.parents if (parent / ".git").exists())
            files.extend([repo / "LICENSE", repo / "THIRD_PARTY_NOTICES.md"])
            if package["name"] == "rune":
                files.extend(repo.glob("crates/**/OFL*.txt"))
        # These workspace crates publish their MIT license at the repository root.
        elif package["repository"] == "https://github.com/madsmtm/objc2":
            files.append(ui / "licenses/objc2-MIT.txt")
        elif package["name"] == "dasp_sample":
            files.append(ui / "licenses/dasp-MIT.txt")
        elif not files and package["license"] == "MIT":
            key = (package["repository"], package["version"], package["license"])
            if key in shared:
                files.append(shared[key])
            elif package["repository"] == "https://github.com/Nugine/simd":
                # Upstream LICENSE at d74c030d9dc4f3cae02146d1f497ff62726ef09a.
                files.append(ui / "licenses/simd-MIT.txt")
        label = f"{package['name']} {package['version']} ({package['license']})"
        if not files:
            raise SystemExit(f"Missing license file for {label}")
        for file in files:
            include(file, label)
        if package["name"] == "rquickjs-sys":
            include(root / "quickjs/LICENSE", f"QuickJS bundled with {label}")

codemode = ui.parent / "crates/ext/vendor/codemode"
locked = json.loads((codemode / "package-lock.json").read_text(encoding="utf-8"))["packages"]
for name in locked[""]["dependencies"]:
    dep = locked[f"node_modules/{name}"]
    include(codemode / f"LICENSE-{name}", f"{name} {dep['version']} ({dep['license']})")

with destination.open("w", encoding="utf-8") as output:
    for text, labels in sorted(notices.items(), key=lambda n: (min(n[1]), n[0])):
        output.write("\n".join(sorted(labels)) + "\n\n" + text + "\n\n")
