"""Collect license files from the two locked workspaces into the Mac bundle."""
import json
from pathlib import Path
import subprocess
import sys

ui = Path(__file__).resolve().parents[1]
destination = Path(sys.argv[1])
notices = {}
for workspace in (ui.parent, ui):
    sources = subprocess.check_output([
        "cargo", "metadata", "--locked", "--offline", "--format-version", "1",
        "--filter-platform", "aarch64-apple-darwin"
    ], cwd=workspace)
    for package in json.loads(sources)["packages"]:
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
        label = f"{package['name']} {package['version']} ({package['license']})"
        if not files:
            raise SystemExit(f"Missing license file for {label}")
        for file in files:
            text = file.read_text(encoding="utf-8").strip()
            notices.setdefault(text, set()).add(label)

with destination.open("w", encoding="utf-8") as output:
    for text, labels in sorted(notices.items(), key=lambda n: (min(n[1]), n[0])):
        output.write("\n".join(sorted(labels)) + "\n\n" + text + "\n\n")
