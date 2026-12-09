#!/usr/bin/env python3
"""Copy the playground's JSON examples from templates/ into web/assets/playground/examples/.

Each example keeps the readable data (images as "asset:<file>"); the images it names are copied
once into examples/assets/. Run from the repository root after changing a template.
"""
import filecmp
import json
import re
import shutil
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "web/assets/playground/examples"
INDEX = OUT / "index.json"
ASSET = re.compile(r'"asset:([A-Za-z0-9_.-]+)"')


def check() -> int:
    """Exit 1 when a copied example differs from its template (run in CI)."""
    index = json.loads(INDEX.read_text())
    stale = []
    for item in index["json"]:
        source = ROOT / "templates" / item["dir"]
        target = OUT / "json" / item["dir"]
        pairs = [(source / "template.json", target / "template.json"), (source / "data.source.json", target / "data.json")]
        data = (source / "data.source.json").read_text()
        pairs += [(ROOT / "templates/_assets" / name, OUT / "assets" / name) for name in set(ASSET.findall(data))]
        stale += [str(b.relative_to(ROOT)) for a, b in pairs if not b.exists() or not filecmp.cmp(a, b, shallow=False)]
    for path in stale:
        print(f"stale: {path} (run scripts/build-playground-examples.py)")
    return 1 if stale else 0


def main() -> None:
    index = json.loads(INDEX.read_text())
    (OUT / "assets").mkdir(parents=True, exist_ok=True)
    for item in index["json"]:
        source = ROOT / "templates" / item["dir"]
        target = OUT / "json" / item["dir"]
        target.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source / "template.json", target / "template.json")
        data = (source / "data.source.json").read_text()
        (target / "data.json").write_text(data)
        for name in sorted(set(ASSET.findall(data))):
            shutil.copyfile(ROOT / "templates/_assets" / name, OUT / "assets" / name)
    print(f"Copied {len(index['json'])} JSON examples.")


if __name__ == "__main__":
    if "--check" in sys.argv:
        sys.exit(check())
    main()
