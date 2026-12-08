"""Compare source-only refresh under Quarto project freeze and PressJet recipe caching."""
import json
import subprocess
import sys
import tempfile
from pathlib import Path

team = Path(__file__).resolve().parents[2] / "skills/pressjet-pdf/scripts/team.py"
quarto, cli = [Path(arg).resolve() for arg in sys.argv[1:]]
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    (root / "_quarto.yml").write_text("project:\n  type: default\nexecute:\n  freeze: auto\n")
    (root / "close.qmd").write_text("""---
title: Ledger
jupyter: python3
format: html
---

```{python}
import csv
from decimal import Decimal
with open("data.csv") as source:
    print("RESULT", sum(Decimal(row["amount"]) for row in csv.DictReader(source)))
```
""")
    (root / "reports.json").write_text(json.dumps({"version": 1, "reports": {
        "sales": {"input": "data.csv", "recipe": "config.json"}}}))
    (root / "config.json").write_text(json.dumps({"version": 1, "measure": "amount", "group": "region"}))
    for value in ("10.21", "10.21", "24.08"):
        (root / "data.csv").write_text("region,amount\nA," + value + "\n")
        subprocess.run([quarto, "render", "--quiet"], cwd=root, check=True)
        html = (root / "close.html").read_text()
        result = json.loads(subprocess.check_output(
            [sys.executable, "-I", team, "run", "--name", "sales", "--workspace", root, "--cli", cli]))
        data = json.loads((root / result["directory"] / "summary.json").read_text())
        assert data["totals"]["current"]["total"] == value
        print(value, result["status"], "freeze: auto", "fresh" if "RESULT " + value in html else "stale")
    subprocess.run([quarto, "render", "close.qmd", "--quiet"], cwd=root, check=True)
    assert "RESULT 24.08" in (root / "close.html").read_text()
    print("explicit Quarto document render: fresh")
