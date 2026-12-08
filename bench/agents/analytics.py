"""One local benchmark run. Time the analyzer separately from fixture creation and rendering."""
import argparse
from collections import defaultdict
from decimal import Decimal
import json
from pathlib import Path
import platform
import resource
import subprocess
import sys
import tempfile
import time

SCRIPT = Path(__file__).resolve().parents[2] / "skills/pressjet-pdf/scripts/analyze.py"


def fixture(path, rows):
    # Deterministic ten-column ledger with 100 groups, returns and one blank every 97 rows.
    cents = defaultdict(int)
    with path.open("w", encoding="utf-8", newline="") as stream:
        stream.write("region,amount,id,channel,period,units,sku,branch,team,currency\n")
        for i in range(rows):
            group = f"R{i % 100:02}"
            value = (i * 7919 % 100000) - 5000
            amount = ""
            if i % 97:
                cents[group] += value
                amount = f"{'-' if value < 0 else ''}{abs(value) // 100}.{abs(value) % 100:02}"
            stream.write(f"{group},{amount},{i},web,Q1,1,ABC,10,west,USD\n")
    return cents


def run(rows):
    with tempfile.TemporaryDirectory() as temp:
        source = Path(temp) / "input.csv"
        expected = fixture(source, rows)
        out = Path(temp) / "out"
        start = time.perf_counter()
        subprocess.run([sys.executable, "-I", SCRIPT, source, "--measure", "amount",
                        "--group", "region", "--out", out], check=True, stdout=subprocess.DEVNULL)
        elapsed = time.perf_counter() - start
        rss = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
        summary = json.loads((out / "summary.json").read_text())
        actual = {item["name"]: Decimal(item["current"]["total"]) * 100
                  for item in summary["groups"]}
        if actual != expected or summary["records"]["accepted"] != rows - (rows + 96) // 97:
            raise ValueError("Independent integer totals or record counts disagree")
        print(json.dumps({"rows": rows, "source": summary["source"], "python": platform.python_version(),
                          "platform": platform.platform(), "seconds": round(elapsed, 3),
                          "peakMiB": round(rss / (1024 ** 2 if sys.platform == "darwin" else 1024), 2)}))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("rows", type=int, choices=[12003, 100000, 500000, 1000000, 10000000])
    run(parser.parse_args().rows)
