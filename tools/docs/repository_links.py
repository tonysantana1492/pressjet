"""Keep links to repository files outside docs/ working on the public site."""

import os
import re
from pathlib import Path
from urllib.parse import quote, urlsplit

ROOT = Path(__file__).resolve().parents[2]
DOCS = ROOT / "docs"
REPOSITORY = "https://github.com/tonysantana1492/pressjet"
REVISION = os.environ.get("PRESSJET_DOCS_REVISION", "main")
RELATIVE_LINK = re.compile(r"\]\((?P<url>(?:\.\./)+[^\s)]+)(?=[\s)])")


def on_page_markdown(markdown, *, page, **kwargs):
    def repository_link(match):
        url = urlsplit(match.group("url"))
        target = (DOCS / page.file.src_uri).parent.joinpath(url.path).resolve()
        if target.is_relative_to(DOCS) or not target.is_relative_to(ROOT):
            return match.group()
        if not target.exists():
            return match.group()
        route = "tree" if target.is_dir() else "blob"
        fragment = f"#{url.fragment}" if url.fragment else ""
        return f"]({REPOSITORY}/{route}/{REVISION}/{quote(target.relative_to(ROOT).as_posix())}{fragment}"

    return RELATIVE_LINK.sub(repository_link, markdown)
