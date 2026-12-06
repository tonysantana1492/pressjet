"""Serve the docs as Markdown for programs and AI agents.

After the build, the site also contains:

- /docs/<page>.md: the Markdown source of every page (for example /docs/templates.md),
- /docs/llms-full.txt: every page in navigation order, in one file,
- /docs/spec/*: the JSON Schemas and OpenAPI contracts, so links to them stay on pressjet.dev.
"""

import shutil
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SPEC = ROOT / "spec"
SITE = "https://pressjet.dev/docs/"
CONTRACTS = sorted(path.name for path in SPEC.iterdir() if path.suffix in {".json", ".yaml"})

_pages = {}


def on_page_markdown(markdown, *, page, **kwargs):
    _pages[page.file.src_uri] = (page.title, page.url, markdown)
    return markdown


def on_post_build(*, config, **kwargs):
    site = Path(config.site_dir)
    target = site / "spec"
    target.mkdir(exist_ok=True)
    for name in CONTRACTS:
        shutil.copyfile(SPEC / name, target / name)

    for source, (_, _, markdown) in _pages.items():
        mirror = site / source
        mirror.parent.mkdir(parents=True, exist_ok=True)
        mirror.write_text(markdown, encoding="utf-8")

    sections = []
    for source in _ordered(config):
        title, url, markdown = _pages[source]
        sections.append(f"<!-- {SITE}{url} -->\n\n{markdown.strip()}\n")
    header = (
        "# PressJet documentation\n\n"
        "Every page of https://pressjet.dev/docs/ in navigation order. Each page starts with a\n"
        "comment holding its URL. The short index is https://pressjet.dev/llms.txt.\n"
    )
    (site / "llms-full.txt").write_text(header + "\n" + "\n---\n\n".join(sections), encoding="utf-8")


def _ordered(config):
    """Pages in navigation order, then any others the build rendered."""
    seen = []

    def walk(items):
        for item in items:
            if isinstance(item, dict):
                for value in item.values():
                    walk(value if isinstance(value, list) else [value])
            elif isinstance(item, str) and item.endswith(".md") and item in _pages:
                seen.append(item)

    walk(config.nav or [])
    return seen + sorted(set(_pages) - set(seen))
