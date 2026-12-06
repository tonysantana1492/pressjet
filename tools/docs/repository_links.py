"""Keep links to repository files outside docs/ working on the public site."""

import os
import re
from pathlib import Path
from urllib.parse import quote, urlsplit

ROOT = Path(__file__).resolve().parents[2]
DOCS = ROOT / "docs"
SPEC = ROOT / "spec"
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
        relative = target.relative_to(ROOT).as_posix()
        fragment = f"#{url.fragment}" if url.fragment else ""
        if relative == "CHANGELOG.md":
            page_dir = (DOCS / page.file.src_uri).parent
            return f"]({Path(os.path.relpath(DOCS / 'changelog.md', page_dir)).as_posix()}{fragment}"
        sdk = re.fullmatch(r"sdks/(typescript|python|go|php|wasm)(?:/README\.md)?", relative)
        if sdk:
            page_dir = (DOCS / page.file.src_uri).parent
            return f"]({Path(os.path.relpath(DOCS / 'sdks' / (sdk[1] + '.md'), page_dir)).as_posix()}{fragment}"
        if target.parent == SPEC and target.suffix in {".json", ".yaml"}:
            return f"](/docs/spec/{target.name}{fragment})"
        route = "tree" if target.is_dir() else "blob"
        fragment = f"#{url.fragment}" if url.fragment else ""
        return f"]({REPOSITORY}/{route}/{REVISION}/{quote(target.relative_to(ROOT).as_posix())}{fragment}"

    return RELATIVE_LINK.sub(repository_link, markdown)
