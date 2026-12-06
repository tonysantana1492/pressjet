"""Publish the repository CHANGELOG.md as the docs page changelog.md."""

import re
from pathlib import Path

from mkdocs.structure.files import File

ROOT = Path(__file__).resolve().parents[2]
SOURCE = ROOT / "CHANGELOG.md"
LINK = re.compile(r"\]\((?!https?://|#|mailto:)(?P<path>[^\s)]+)\)")

INTRO = """# Changelog

Every change to PressJet, newest first. [Release notes](release-notes.md) summarize each
release and list the version published on each package registry.
"""


def _link(match):
    path = match.group("path")
    if path.startswith("docs/"):
        return f"]({path.removeprefix('docs/')})"
    return f"](../{path})"


def render(text):
    body = text.split("\n", 1)[1] if text.startswith("# ") else text
    return INTRO + LINK.sub(_link, body)


def on_files(files, *, config, **kwargs):
    content = render(SOURCE.read_text(encoding="utf-8"))
    files.append(File.generated(config, "changelog.md", content=content))
    return files
