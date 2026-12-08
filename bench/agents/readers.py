"""Compare end-to-end report analysis across local readers with the same dimension join."""
import argparse
import json
import os
import resource
import subprocess
import sys
import tempfile
import time
from decimal import Decimal
from pathlib import Path

import polars as pl

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--rows", type=int, default=100000)
parser.add_argument("--groups", type=int, default=20000)
parser.add_argument("--repeat", type=int, default=1)
args = parser.parse_args()
script = Path(__file__).resolve().parents[2] / "skills/pressjet-pdf/scripts/analyze.py"
assert 0 < args.groups <= args.rows
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    source = root / "data.csv"
    lookup = root / "names.csv"
    parquet = root / "data.parquet"
    cents = [0] * args.groups
    with lookup.open("w") as f:
        f.write("id,name\n")
        for i in range(args.groups):
            f.write(f"{i},R{i}\n")
    with source.open("w") as f:
        f.write("region,revenue,channel,period,units,sku,branch,team,currency,notes\n")
        for i in range(args.rows):
            v = i * 7919 % 100000
            cents[i % args.groups] += v
            f.write(f"{i % args.groups},{v//100}.{v%100:02},web,Q1,1,ABC,10,west,USD,standard\n")
    pl.scan_csv(source, infer_schema=False).sink_parquet(parquet)
    for trial in range(args.repeat):
        for backend in ("csv", "duckdb", "polars"):
            settings = {"version": 1, "measure": "revenue", "group": "region",
                        "lookup": {"key": "id", "value": "name"}, "spill": True}
            if backend != "csv":
                settings["backend"] = backend
            recipe = root / "recipe.json"
            recipe.write_text(json.dumps(settings))
            out = root / f"{trial}-{backend}"
            start = time.monotonic()
            subprocess.run([sys.executable, "-I", script, source if backend == "csv" else parquet,
                            "--recipe", recipe, "--lookup", lookup, "--out", out], check=True,
                           env={**os.environ, "POLARS_MAX_THREADS": "2"}, stdout=subprocess.DEVNULL)
            elapsed = time.monotonic() - start
            peak = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss / 1024
            summary = json.loads((out / "summary.json").read_bytes())
            assert summary["groupCount"] == args.groups and summary["records"]["accepted"] == args.rows
            checked = set()
            with (out / "groups.jsonl").open() as rows:
                for line in rows:
                    group = json.loads(line)
                    idx = int(group["name"][1:])
                    assert idx not in checked and Decimal(group["current"]["total"])*100 == cents[idx]
                    checked.add(idx)
            assert len(checked) == args.groups
            print(json.dumps(dict(trial=trial, reader=backend, rows=args.rows, groups=args.groups,
                                  source=summary["source"], seconds=round(elapsed, 3),
                                  cumulativeChildPeakMiB=round(peak, 2))), flush=True)
