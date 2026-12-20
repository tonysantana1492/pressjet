"""Check the static GNU experiment against musl using linkage.sh and allocator.py output."""

import argparse
import json
from pathlib import Path
from statistics import median

from allocator import CASES


def check(http, workers, candidate):
    passed = True
    for label in ("base", "static", candidate):
        for clients in (1, 8):
            rows = [r for r in http if r["variant"] == label and r["clients"] == clients]
            if sorted(r["round"] for r in rows) != [1, 2, 3, 4] or any(
                r["refused"] or r["pages"] != 1 or r["completed"] <= 0 for r in rows
            ):
                raise ValueError(f"{label}, {clients} clients: missing or failed HTTP round")
            rates = [r["documents_per_second"] for r in rows]
            print(f"{label}, {clients} clients: {median(rates):.2f} PDFs/s ({min(rates)}–{max(rates)})")
            if label == candidate and clients == 8:
                passed &= median(rates) >= 900
        if workers["passes"] < 3 or workers["failures"][label]:
            raise ValueError(f"{label}: incomplete worker run")

    for metric in ("peak_anon_kib", "peak_kib"):
        ratios = {}
        individual = []
        for case in CASES:
            samples = {}
            for label in ("base", "static", candidate):
                runs = workers["variants"][label][case]["passes"]
                values = [r[metric] for r in runs]
                if len(values) != workers["passes"] or min(values) <= 0:
                    raise ValueError(f"{label}, {case}: missing {metric}")
                samples[label] = values
            base, trial = samples["base"], samples[candidate]
            ratios[case] = median(trial) / median(base)
            individual.extend((t / b, case, i) for i, (b, t) in enumerate(zip(base, trial), 1))
        worst = max(ratios, key=ratios.get)
        peak, case, index = max(individual)
        print(f"{metric}: worst median {ratios[worst]-1:+.2%} ({worst}), "
              f"worst individual {peak-1:+.2%} ({case}, pass {index})")
        passed &= ratios[worst] <= 1.10
    return passed


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("http", type=Path)
    parser.add_argument("workers", type=Path)
    parser.add_argument("candidate")
    args = parser.parse_args()
    rounds = [json.loads(line) for line in args.http.read_text().splitlines()]
    raise SystemExit(0 if check(rounds, json.loads(args.workers.read_text()), args.candidate) else 1)
