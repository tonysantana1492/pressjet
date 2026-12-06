"""Build and check the template catalog.

Each folder in templates/ holds one template:

    template.json       the v1 template
    data.source.json    sample data; "asset:<file>" strings name an image in templates/_assets
    meta.json           title, category, description, size and field descriptions
    data.json           generated: the sample data with every image embedded as base64
    sample.pdf          generated: the template rendered with data.json
    preview-<n>.png     generated: the first pages of sample.pdf

    python3 templates/_tools/build.py --binary target/release/pressjet           # build everything
    python3 templates/_tools/build.py --binary pressjet invoice-standard          # one template
    python3 templates/_tools/build.py --binary target/release/pressjet --check    # CI: no rendering

--check verifies that data.json is current and that every template passes `pressjet template check`
without errors or warnings. Building also needs pdftoppm (Poppler) for the previews.
"""

import argparse
import base64
import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
ASSETS = ROOT / "_assets"
CATEGORIES = ["Billing and finance", "Business documents", "Reports", "Logistics", "Certificates and events"]
PREVIEW_PAGES = 2
# 120 dpi keeps text sharp on phone screens (an A4 page is 992 px wide).
PREVIEW_DPI = 120


def templates(names):
    found = sorted(p for p in ROOT.iterdir() if p.is_dir() and not p.name.startswith("_"))
    return [p for p in found if not names or p.name in names]


def embed(value):
    if isinstance(value, dict):
        return {key: embed(item) for key, item in value.items()}
    if isinstance(value, list):
        return [embed(item) for item in value]
    if isinstance(value, str) and value.startswith("asset:"):
        path = ASSETS / value.removeprefix("asset:")
        kind = "png" if path.suffix == ".png" else "jpeg"
        return f"data:image/{kind};base64," + base64.b64encode(path.read_bytes()).decode()
    return value


def data_json(folder):
    source = json.loads((folder / "data.source.json").read_text())
    return json.dumps(embed(source), indent=2, ensure_ascii=False) + "\n"


def check_meta(folder):
    meta = json.loads((folder / "meta.json").read_text())
    missing = {"title", "category", "description", "size", "features"} - set(meta)
    assert not missing, f"{folder.name}/meta.json: missing {sorted(missing)}"
    assert meta["category"] in CATEGORIES, f"{folder.name}: unknown category {meta['category']}"
    template = json.loads((folder / "template.json").read_text())
    assert template.get("v") == 1, f"{folder.name}: template.json must be a v1 template"
    return meta


def run_check(binary, folder):
    result = subprocess.run([binary, "template", "check", folder / "template.json", folder / "data.json"],
                            capture_output=True, text=True, timeout=60)
    report = json.loads(result.stdout or "{}") if result.stdout.strip().startswith("{") else {}
    problems = report.get("diagnostics", [])
    if result.returncode or not report.get("ok") or problems:
        raise SystemExit(f"{folder.name}: {result.stdout.strip() or result.stderr.strip()}")
    return report.get("pageCount")


def build(binary, folder):
    pdf = folder / "sample.pdf"
    subprocess.run([binary, "template", "render", folder / "template.json", folder / "data.json", pdf],
                   check=True, timeout=120, capture_output=True)
    for old in folder.glob("preview-*.png"):
        old.unlink()
    with tempfile.TemporaryDirectory() as tmp:
        subprocess.run(["pdftoppm", "-png", "-r", str(PREVIEW_DPI), "-f", "1", "-l", str(PREVIEW_PAGES), pdf,
                        f"{tmp}/p"], check=True, timeout=120)
        for index, page in enumerate(sorted(Path(tmp).glob("p*.png")), 1):
            target = folder / f"preview-{index}.png"
            shutil.move(page, target)
            shrink(target)


def shrink(png):
    """Keep previews sharp but small: the templates use grays and one red, so 128 colors suffice."""
    try:
        from PIL import Image
    except ImportError:
        return
    image = Image.open(png).convert("RGB")
    image.quantize(colors=128, method=Image.Quantize.MEDIANCUT, dither=Image.Dither.NONE).save(png, optimize=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--binary", required=True)
    parser.add_argument("--check", action="store_true")
    parser.add_argument("names", nargs="*")
    args = parser.parse_args()
    stale = []
    for folder in templates(args.names):
        check_meta(folder)
        fresh = data_json(folder)
        target = folder / "data.json"
        if args.check:
            if not target.is_file() or target.read_text() != fresh:
                stale.append(folder.name)
                continue
        else:
            target.write_text(fresh)
        pages = run_check(args.binary, folder)
        if not args.check:
            build(args.binary, folder)
        print(f"{folder.name}: {pages} page(s)", flush=True)
    if stale:
        sys.exit("Regenerate data.json with templates/_tools/build.py for: " + ", ".join(stale))


if __name__ == "__main__":
    main()
