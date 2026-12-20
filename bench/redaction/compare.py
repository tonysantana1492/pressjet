#!/usr/bin/env python3
"""Compare matched native PressJet builds on the same generated PDF and mask."""

import argparse
import json
import os
from pathlib import Path
import resource
import statistics
import subprocess
import tempfile
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--pages", type=int, default=10, choices=range(1, 13))
    parser.add_argument("--runs", type=int, default=9, choices=range(3, 32))
    args = parser.parse_args()
    baseline, candidate = args.baseline.resolve(), args.candidate.resolve()
    with tempfile.TemporaryDirectory(prefix="pressjet-redaction-bench-") as folder:
        directory = Path(folder)
        # Keep the disposable plan key out of the user's configuration.
        (directory / "pressjet").mkdir(mode=0o700)
        env = dict(os.environ, XDG_CONFIG_HOME=folder, HOME=folder)
        layout, original = directory / "layout.json", directory / "original.pdf"
        selectors, plan = directory / "selectors.json", directory / "plan.json"
        rectangles, result = directory / "rectangles.json", directory / "output"
        page = {"type": "page", "properties": {"style": {"padding": 32}}, "children": [
            {"type": "text", "properties": {"style": {"fontSize": 22}}, "children": [line]}
            for line in ("Synthetic secret P-123456", "Visible note")
        ]}
        layout.write_text(json.dumps({"type": "document", "properties": {}, "children": [page] * args.pages}))
        subprocess.run([baseline, "render", layout, "-o", original, "--quiet"], check=True)
        selectors.write_text(json.dumps({
            "version": 1, "selectors": [{"type": "text", "text": "P-123456", "page": 1}],
        }))
        subprocess.run([candidate, "redact", "plan", original, selectors, plan], check=True, env=env)
        details = json.loads(plan.read_bytes())["details"]
        assert len(details["regions"]) == 1 and not details["unmatchedSelectors"]
        rectangles.write_text(json.dumps(details["regions"]))
        commands = {
            "baseline_rectangles": [baseline, "redact", original, rectangles],
            "candidate_rectangles": [candidate, "redact", original, rectangles],
            "candidate_plan": [candidate, "redact", "plan", original, selectors],
            "candidate_preview": [candidate, "redact", "preview", original, plan],
            "candidate_apply": [candidate, "redact", "apply", original, plan],
        }
        samples = {name: [] for name in commands}
        for iteration in range(args.runs + 1):
            ordered = list(commands) if iteration % 2 == 0 else list(reversed(commands))
            for name in ordered:
                before = time.perf_counter_ns()
                usage_before = resource.getrusage(resource.RUSAGE_CHILDREN)
                process = subprocess.run(
                    ["/usr/bin/time", "-f", "%M", *commands[name], result],
                    check=True, env=env, stderr=subprocess.PIPE, text=True,
                )
                wall_ms = (time.perf_counter_ns() - before) / 1e6
                usage_after = resource.getrusage(resource.RUSAGE_CHILDREN)
                cpu_ms = 1000 * (
                    usage_after.ru_utime - usage_before.ru_utime + usage_after.ru_stime - usage_before.ru_stime
                )
                kib = int(process.stderr.splitlines()[-1])
                if iteration:
                    samples[name].append({
                        "wall_ms": wall_ms, "cpu_ms": cpu_ms, "peak_rss_kib": kib,
                        "output_bytes": result.stat().st_size,
                    })
                result.unlink()
        summary = {
            name: {metric: round(statistics.median(row[metric] for row in rows), 2) for metric in rows[0]}
            for name, rows in samples.items()
        }
        print(json.dumps({"pages": args.pages, "runs": args.runs, "medians": summary}, indent=2))


if __name__ == "__main__":
    main()
