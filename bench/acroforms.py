#!/usr/bin/env python3
"""Measure native AcroForm rendering with a fresh process per sample on Linux."""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import statistics
import tempfile
import time


def layout(count, mixed):
    widgets = []
    kinds = ["text", "checkbox", "multiline", "dropdown", "listbox", "signature"] if mixed else [
        "text", "checkbox",
    ]
    for i in range(count):
        kind = kinds[i % len(kinds)]
        properties = {
            "name": f"field_{i}", "label": f"Field {i}", "kind": kind,
            "style": {"width": 130, "height": 24},
        }
        if kind == "text":
            properties["value"] = "Sample value"
        elif kind == "checkbox":
            properties["value"] = True
        elif kind == "multiline":
            properties["value"] = "First line\nSecond line"
        elif kind in ("dropdown", "listbox"):
            properties.update(options=["first", "second", "third"], value="second")
        widgets.append({"type": "field", "properties": properties, "children": []})
    pages = [
        {"type": "page", "properties": {"style": {"padding": 24, "gap": 3}}, "children": group}
        for group in (widgets[i:i+20] for i in range(0, count, 20))
    ]
    return {"type": "document", "properties": {}, "children": pages or [
        {"type": "page", "properties": {}, "children": []},
    ]}


def measure(command):
    started = time.perf_counter_ns()
    pid = os.posix_spawn(str(command[0]), list(map(str, command)), os.environ)
    _, status, usage = os.wait4(pid, 0)
    elapsed = (time.perf_counter_ns() - started) / 1_000_000
    if status != 0:
        raise SystemExit(f"{command[0]} failed with {os.waitstatus_to_exitcode(status)}")
    return elapsed, usage.ru_maxrss


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--samples", type=int, default=21)
    parser.add_argument("--mixed", action="store_true", help="Include the new control types")
    parser.add_argument("--cpu", type=int, help="Use one logical CPU from the current affinity mask")
    arguments = parser.parse_args()
    if arguments.samples < 1:
        parser.error("--samples must be positive")
    if arguments.cpu is not None:
        os.sched_setaffinity(0, {arguments.cpu})
    binary = arguments.binary.resolve()
    with binary.open("rb") as executable:
        digest = hashlib.file_digest(executable, "sha256").hexdigest()
    cases = (0, 2, 20, 100)
    with tempfile.TemporaryDirectory(prefix="pressjet-form-bench-") as path:
        work = Path(path)
        samples = {case: [] for case in cases}
        commands = {}
        for case in cases:
            source = work / f"{case}.json"
            source.write_text(json.dumps(layout(case, arguments.mixed)), encoding="utf-8")
            commands[case] = (binary, "render", source, "--quiet", "-o", work / f"{case}.pdf")
        for iteration in range(arguments.samples + 3):
            for case in cases:
                sample = measure(commands[case])
                if iteration >= 3:
                    samples[case].append(sample)
        for case in cases:
            elapsed = sorted(value[0] for value in samples[case])
            print(json.dumps({
                "binary_sha256": digest, "widgets": case, "mixed": arguments.mixed,
                "samples": len(elapsed), "p50_ms": round(statistics.median(elapsed), 2),
                "p95_ms": round(elapsed[math.ceil(len(elapsed) * 0.95) - 1], 2),
                "max_rss_kib": max(value[1] for value in samples[case]),
                "output_bytes": (work / f"{case}.pdf").stat().st_size,
            }))


if __name__ == "__main__":
    main()
