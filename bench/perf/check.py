#!/usr/bin/env python3
"""Compare two perf runs: fail when a case's instructions or peak_anon_kib ratio is too high.
peak_kib (VmHWM, includes the mapped binary, which moves when it is relinked), median_ms and
cpu_ms are printed for information only.

usage: check.py <baseline.json> <candidate.json> [--max-ratio 1.03] [--target-ratio R]
Prints one line per failing metric: `<case> <metric> <ratio> ...`; exits 1 on any failure.
"""
import argparse
import json
import sys

METRICS = ("instructions", "peak_anon_kib")
INFORMATIONAL = ("peak_kib", "median_ms", "cpu_ms")


def load(path):
    with open(path) as handle:
        data = json.load(handle)
    return {entry["name"]: entry for entry in data["cases"]}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("baseline")
    parser.add_argument("candidate")
    parser.add_argument("--max-ratio", type=float, default=1.03)
    parser.add_argument("--target-ratio", type=float)
    args = parser.parse_args()
    baseline, candidate = load(args.baseline), load(args.candidate)
    failures = 0

    for name, base in baseline.items():
        if name not in candidate:
            print(f"{name} missing from the candidate")
            failures += 1
            continue
        for metric in METRICS:
            old, new = base.get(metric), candidate[name].get(metric)
            if not old or not new:
                print(f"{name} {metric} is zero or missing ({old} -> {new})")
                if metric not in base or metric not in candidate[name]:
                    side = "baseline" if metric not in base else "candidate"
                    print(f"  the {side} file has no {metric}; record it again with bench/perf/run.sh")
                failures += 1
                continue
            ratio = new / old
            detail = f"{ratio:.3f} ({old} -> {new})"
            if ratio > args.max_ratio:
                print(f"{name} {metric} {detail} exceeds max {args.max_ratio}")
                failures += 1
            elif args.target_ratio is not None and ratio > args.target_ratio:
                print(f"{name} {metric} {detail} misses target {args.target_ratio}")
                failures += 1

        for metric in INFORMATIONAL:
            if base.get(metric) and metric in candidate[name]:
                ratio = candidate[name][metric] / base[metric]
                print(f"{name} {metric} {ratio:.3f} info")

    for name in candidate.keys() - baseline.keys():
        print(f"{name} not in the baseline (ignored)")
    print("FAIL" if failures else "ok")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
