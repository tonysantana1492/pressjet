#!/usr/bin/env python3
"""Compare old workloads on the published and candidate native CLI, pinned to one CPU."""
import argparse
import csv
from pathlib import Path
import statistics
import subprocess
import tempfile


def measure(binary, inputs, runs):
    rows = []
    with tempfile.TemporaryDirectory() as folder:
        output = Path(folder) / "document.pdf"
        usage = Path(folder) / "usage"
        for source in inputs:
            samples = []
            for _ in range(runs + 1):
                command = ["/usr/bin/time", "-o", usage, "-f", "%e %M",
                           binary, "render", source, "--quiet", "-o", output]
                result = subprocess.run(["perf", "stat", "-x,", "-e", "instructions:u", *command],
                                        capture_output=True, text=True, check=True)
                instructions = sum(int(line.split(",")[0]) for line in result.stderr.splitlines()
                                   if ("instructions:u" in line or "/instructions/u" in line) and line.split(",")[0].isdigit())
                if instructions == 0:
                    raise RuntimeError(f"Instructions were unavailable: {result.stderr}")
                seconds, rss = usage.read_text().split()
                samples.append((instructions, float(seconds), int(rss)))
            rows.append(tuple(statistics.median(item[i] for item in samples[1:]) for i in range(3)))
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=lambda path: Path(path).resolve())
    parser.add_argument("candidate", type=lambda path: Path(path).resolve())
    parser.add_argument("output", type=Path)
    parser.add_argument("html", nargs="+", type=Path)
    parser.add_argument("--runs", type=int, default=7)
    args = parser.parse_args()
    baseline = measure(args.baseline, args.html, args.runs)
    candidate = measure(args.candidate, args.html, args.runs)
    with args.output.open("w", newline="") as output:
        writer = csv.writer(output)
        writer.writerow(["fixture", "baseline_instructions", "candidate_instructions", "instruction_delta_pct",
                         "baseline_seconds", "candidate_seconds", "baseline_rss_kib", "candidate_rss_kib", "rss_delta_pct"])
        for source, old, new in zip(args.html, baseline, candidate, strict=True):
            writer.writerow([source.name, old[0], new[0], 100 * (new[0] / old[0] - 1),
                             old[1], new[1], old[2], new[2], 100 * (new[2] / old[2] - 1)])


if __name__ == "__main__":
    main()
