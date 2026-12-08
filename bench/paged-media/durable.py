#!/usr/bin/env python3
"""Run the existing PostgreSQL/MinIO benchmark with paged-media single jobs."""
import importlib.util
import os
from pathlib import Path

from scale import fixture


def main():
    path = Path(__file__).resolve().parents[1] / "scale" / "run.py"
    spec = importlib.util.spec_from_file_location("pressjet_durable_scale", path)
    runner = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(runner)
    runner.PROJECT = f"pjpaged-{os.getpid()}"
    source = "".join(fixture(10, 20, 10))

    def unique_document(number):
        return source.replace("Section-1<", f"Section-1 receipt {number}<", 1)

    runner.single_html = unique_document
    return runner.main()


if __name__ == "__main__":
    raise SystemExit(main())
