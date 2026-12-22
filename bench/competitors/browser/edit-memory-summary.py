"""Summarize fresh Chrome sessions, weighting each session equally."""
import json
from pathlib import Path
from statistics import median

root = Path("results/edit")
rows = json.loads((root / "memory.json").read_text())
summary = {}
for mode in sorted({row["mode"] for row in rows}):
    summary[mode] = {}
    for engine in ("pressjet", "pdflib"):
        samples = [r for r in rows if (r["engine"], r["mode"]) == (engine, mode)]
        values = {
            k: round(median(row[k] for row in samples), 3)
            for k in ("base", "peak", "delta", "cold", "ms", "bytes")
        }
        values["sessions"] = len(samples)
        summary[mode][engine] = values
        print(mode, engine, values)
(root / "memory-summary.json").write_text(json.dumps(summary, indent=2) + "\n")
