#!/usr/bin/env python3
"""Summarize paired renderer observations and mixed-load batches."""
import argparse
from collections import defaultdict
import json
from math import ceil
from pathlib import Path
from random import Random
from statistics import median


def percentile(values, probability):
    sample = sorted(values)
    return sample[max(0, ceil(probability * len(sample)) - 1)] if sample else None


def paired_interval(ratios):
    if len(ratios) < 5:
        return None
    generator = Random(20261130)
    draws = [median(generator.choices(ratios, k=len(ratios))) for _ in range(10_000)]
    return [percentile(draws, 0.025), percentile(draws, 0.975)]


def sequential(rows):
    cohorts = defaultdict(list)
    for row in rows:
        cohorts[(row["fixture"], row["engine"])].append(row)
    for case in sorted({fixture for fixture, _ in cohorts}):
        results = {}
        by_round = {}
        for engine in ("pressjet", "forme"):
            rows = cohorts.get((case, engine), [])
            errors = {row["error"] for row in rows if row.get("error")}
            valid = [row for row in rows if row.get("sample", 0) > 0 and not row.get("error")]
            values = [row["ms"] for row in valid]
            first = [row["ms"] for row in rows if row.get("sample") == 0 and not row.get("error")]
            round_ms = defaultdict(list)
            for row in valid:
                round_ms[row["round"]].append(row["ms"])
            by_round[engine] = {key: median(values) for key, values in round_ms.items()}
            results[engine] = {
                "n": len(values), "p50": percentile(values, 0.50),
                "p95": percentile(values, 0.95), "p99": percentile(values, 0.99),
                "initialMedianMs": median(first) if first else None,
                "failures": sum(bool(row.get("error")) for row in rows), "errors": sorted(errors),
            }
        pair = by_round["pressjet"].keys() & by_round["forme"].keys()
        ratio = [by_round["forme"][round_number] / by_round["pressjet"][round_number]
                 for round_number in sorted(pair)] if all(not item["errors"] for item in results.values()) else []
        yield {"fixture": case, **results, "pairedRounds": len(ratio),
               "formeToPressjetRatio": median(ratio) if ratio else None,
               "ratioInterval95": paired_interval(ratio)}


def mixed(rows):
    requests = defaultdict(list)
    batches = defaultdict(list)
    for row in rows:
        group = (row["engine"], row["rate"])
        (requests if "request" in row else batches)[group].append(row)
    for (engine, rate), items in sorted(requests.items()):
        valid = [item for item in items if item["valid"]]
        counts = defaultdict(int)
        for item in items:
            if not item["valid"]:
                counts[str(item["status"])] += 1
        timings = [item["ms"] for item in valid]
        trials = batches[engine, rate]
        yield {"engine": engine, "rate": rate, "submitted": len(items), "valid": len(valid),
               "invalidByStatus": dict(counts), "pdfsPerSecond": median(x["validPerSecond"] for x in trials),
               "p95": percentile(timings, 0.95), "p99": percentile(timings, 0.99),
               "arrivalLagP95Ms": percentile([item["arrivalLagMs"] for item in items], 0.95),
               "peakRssKiB": median(x["after"]["VmHWM"] for x in trials)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("file", type=Path)
    args = parser.parse_args()
    with args.file.open() as source:
        rows = [json.loads(line) for line in source]
    if not rows:
        parser.error("No benchmark observations were recorded")
    report = mixed(rows) if "rate" in rows[0] else sequential(rows)
    for result in report:
        print(json.dumps(result, ensure_ascii=False))


if __name__ == "__main__":
    main()
