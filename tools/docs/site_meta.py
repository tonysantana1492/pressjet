"""Expose the workspace version to the documentation theme."""

import os
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def on_config(config, **kwargs):
    manifest = tomllib.loads((ROOT / "Cargo.toml").read_text())
    config.extra["version"] = manifest["workspace"]["package"]["version"]
    if os.environ.get("GITHUB_REF", "refs/heads/main") != "refs/heads/main":
        config.edit_uri = ""
    return config
