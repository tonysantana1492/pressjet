"""Expose source and published versions to the documentation theme."""

import json
import os
import re
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def on_config(config, **kwargs):
    manifest = tomllib.loads((ROOT / "Cargo.toml").read_text())
    config.extra["version"] = manifest["workspace"]["package"]["version"]
    config.extra["published_version"] = json.loads((ROOT / "release.json").read_text())["version"]
    if os.environ.get("GITHUB_REF", "refs/heads/main") != "refs/heads/main":
        config.edit_uri = ""
    return config


def describe(markdown):
    """The page's first prose paragraph, as plain text of at most about 160 characters."""
    paragraph, fence = [], False
    for line in markdown.splitlines():
        stripped = line.strip()
        if stripped.startswith(("```", "~~~")):
            fence = not fence
            continue
        if fence:
            continue
        if not stripped:
            if paragraph:
                break
            continue
        if stripped[0] in "#|<!>-*=[0123456789" and not paragraph:
            continue
        paragraph.append(stripped)
    text = " ".join(paragraph)
    text = re.sub(r"!?\[([^\]]*)\]\([^)]*\)", r"\1", text)
    text = re.sub(r"[`*_]|\{[^}]*\}", "", text).strip()
    if len(text) <= 160:
        return text
    cut = text[:160]
    end = max(cut.rfind(". "), cut.rfind("; "))
    return cut[: end + 1] if end > 60 else cut.rsplit(" ", 1)[0] + "…"


def on_page_markdown(markdown, *, page, **kwargs):
    if not page.meta.get("description"):
        description = describe(markdown)
        if description:
            page.meta["description"] = description
    return markdown
