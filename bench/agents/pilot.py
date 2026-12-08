"""Score five consenting teams' paired closes using anonymous local timing records."""
import csv
import json
import sys
from decimal import Decimal, InvalidOperation
from pathlib import Path
from statistics import median

fields = {"team", "close", "baseline_minutes", "pressjet_minutes", "corrections", "independent",
          "reconciled", "isolation_ok"}
teams = {}
with Path(sys.argv[1]).open(newline="", encoding="utf-8-sig") as file:
    reader = csv.DictReader(file)
    if not reader.fieldnames or set(reader.fieldnames) != fields or len(reader.fieldnames) != len(fields):
        raise SystemExit("Expected the exact pilot CSV header")
    for index, row in enumerate(reader, 2):
        try:
            team, close = row["team"].strip(), row["close"]
            before, after = Decimal(row["baseline_minutes"]), Decimal(row["pressjet_minutes"])
            corrections = int(row["corrections"])
            if (None in row or not team or close not in ("1", "2") or close in teams.get(team, {})
                    or not before.is_finite() or not after.is_finite() or min(before, after) <= 0
                    or corrections < 0 or any(row[field] not in ("yes", "no")
                                              for field in ("independent", "reconciled", "isolation_ok"))):
                raise ValueError
        except (InvalidOperation, AttributeError, TypeError, ValueError):
            raise SystemExit(f"Invalid pilot row {index}") from None
        teams.setdefault(team, {})[close] = (100 * (before-after)/before, corrections,
                                             row["independent"] == "yes",
                                             row["reconciled"] == row["isolation_ok"] == "yes")

if len(teams) != 5 or any(set(rows) != {"1", "2"} for rows in teams.values()):
    raise SystemExit("Need two closes from each of five distinct teams")
second = [rows["2"] for rows in teams.values()]
safe = all(values[3] for rows in teams.values() for values in rows.values())
improvement = median(values[0] for values in second)
independent = sum(values[2] for values in second)
passed = safe and improvement >= 30 and independent >= 4
print(json.dumps({"passed": passed, "allExactAndIsolated": safe, "independentSecondCloses": independent,
                  "medianSecondCloseReductionPercent": str(round(improvement, 3)),
                  "secondCloseCorrections": sum(values[1] for values in second)}))
sys.exit(0 if passed else 1)
