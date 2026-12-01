"""Expose the workspace version to the documentation theme."""

import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def on_config(config, **kwargs):
    manifest = tomllib.loads((ROOT / "Cargo.toml").read_text())
    config.extra["version"] = manifest["workspace"]["package"]["version"]
    return config
