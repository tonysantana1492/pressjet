"""Compare two deployments using paired Chrome launches as sampling units."""
import json
from pathlib import Path
import sys

import numpy as np


def report(directory, rounds, reps):
    directory = Path(directory)
    samples = {}
    for line in (directory / "runs.jsonl").read_text().splitlines():
        row = json.loads(line)
        key = row["round"], row["id"]
        assert key not in samples and not row.get("profile"), key
        assert not row["later"], row["later"]
        samples[key] = row
    assert len(samples) == 2 * rounds
    pairs = [[samples[i, name] for name in ("pressjet", "http")] for i in range(rounds)]
    rng = np.random.default_rng(42)
    indices = rng.integers(rounds, size=(2000, rounds))
    results = {}

    def compare(label, extract, percentile=50):
        values = np.array([[extract(row) for row in pair] for pair in pairs])
        # Resample entire pairs, retaining the order of calls within each launch.
        def statistic(batch):
            return np.percentile(batch, percentile, axis=(1, 3), method="inverted_cdf" if percentile == 95 else "linear")
        before, after = statistic(values[None])[0]
        boot = statistic(values[indices])
        lo, hi = np.percentile(boot[:, 1] / boot[:, 0], [2.5, 97.5])
        results[label] = dict(portable=round(float(before), 3), http=round(float(after), 3),
                              ratio=round(float(after / before), 4), ci95=[round(float(lo), 4), round(float(hi), 4)])

    compare("bytes", lambda r: [sum(n for _, n, wire in r["first"] if wire)])
    compare("rssMiB", lambda r: [r["peak"] - r["base"]])
    if all("coldPeak" in row for row in samples.values()):
        assert all(row["base"] <= row["coldPeak"] <= row["peak"] for row in samples.values())
        compare("coldRssMiB", lambda r: [r["coldPeak"] - r["base"]])
    for p in (50, 95):
        compare(f"cold.p{p}", lambda r: [r["cold"]], p)
    for case in ("invoice", "report", "table", "long"):
        baseline = (directory / f"pressjet-{case}.pdf").read_bytes()
        assert baseline == (directory / f"http-{case}.pdf").read_bytes()
        for row in samples.values():
            assert row["warm"][case]["bytes"] == len(baseline)
            assert len(row["warm"][case]["times"]) == reps
        for p in (50, 95):
            compare(f"{case}.p{p}", lambda r: r["warm"][case]["times"], p)
    return dict(pairs=rounds, reps=reps, metrics=results)


if __name__ == "__main__":
    print(json.dumps(report(sys.argv[1], int(sys.argv[2]), int(sys.argv[3])), indent=2))
