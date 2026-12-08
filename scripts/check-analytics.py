"""Exercise the installed skill using the same inputs and CLI an agent would use."""
import hashlib
import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory


def main(skill, cli, work):
    script = skill / "scripts/analyze.py"
    sample = skill / "assets/sales.csv"
    options = ["--measure", "revenue", "--group", "region"]
    periods = ["--compare", "quarter", "Q1", "Q2"]

    def command(source, name, *extra):
        return [sys.executable, "-I", script, source, *options, "--out", work / name, *extra]

    def rejected(source, name, *extra):
        result = subprocess.run(command(source, name, *extra), capture_output=True)
        assert result.returncode == 2, result
        assert not (work / name).exists()

    def read(name):
        return json.loads((work / name / "summary.json").read_text())

    subprocess.run(command(sample, "sales", *periods, "--lang", "es", "--cli", cli), check=True)
    summary = read("sales")
    assert summary["source"]["sha256"] == hashlib.sha256(sample.read_bytes()).hexdigest()
    assert summary["records"] == {
        "read": 15, "accepted": 12, "outside": 1,
        "excluded": {"missingMeasure": 1, "invalidMeasure": 1},
        "exampleRecords": {"missingMeasure": [13], "invalidMeasure": [14]},
    }
    totals = summary["totals"]
    assert totals["current"]["total"] == "55696.25"
    assert totals["previous"]["total"] == "49350.75"
    assert totals["change"] == "6345.50" and totals["changePercent"] == "12.86"
    artifact = work / "sales/report.pdf"
    assert artifact.read_bytes().startswith(b"%PDF-")
    assert json.loads((work / "sales/layout.json").read_text())["pageCount"] == 1
    if subprocess.run(command(sample, "sales"), capture_output=True).returncode == 0:
        raise AssertionError("Overwrote a previous report")
    assert read("sales") == summary
    rejected(sample, "failed", "--cli", work / "missing-binary")

    ledger = work / "ledger.tsv"
    ledger.write_bytes(b'\xef\xbb\xbfregion\tquarter\trevenue\tnotes\r\n'
                       b'001\tQ1\t0\t"line one\nline two"\r\n'
                       b'001\tQ2\t0.10\tprivate\r\n001\tQ2\t0.20\tprivate\r\n'
                       b'002\tQ1\t-10\tprivate\r\n003\tQ2\t4\tprivate\r\n'
                       b'004\t\t3\tprivate\r\n\tQ2\t3\tprivate\r\n')
    subprocess.run(command(ledger, "tsv", *periods, "--cli", cli), check=True)
    data = read("tsv")
    assert "private" not in json.dumps(data)
    groups = {group["name"]: group for group in data["groups"]}
    assert groups["001"]["current"]["total"] == "0.30"
    assert groups["001"]["changePercent"] is None
    assert groups["002"]["current"] is None and groups["003"]["previous"] is None
    assert data["totals"]["changePercent"] is None
    assert data["records"]["excluded"] == {"missingPeriod": 1, "missingGroup": 1}

    lines = work / "data.jsonl"
    lines.write_text('{"region":"007","revenue":9007199254740993.12}\n'
                     '{"region":"007","revenue":-9007199254740993.11}\n')
    subprocess.run(command(lines, "jsonl"), check=True)
    assert read("jsonl")["totals"]["current"]["total"] == "0.01"
    lines.write_text('{"region":"a","revenue":2,"revenue":3}\n')
    rejected(lines, "duplicate-key")

    ranked = work / "ranked.csv"
    ranked.write_text("region,revenue\n" + "".join(f"R{i},0.01\n" for i in range(8)))
    subprocess.run(command(ranked, "ranked", "--cli", cli), check=True)
    full = read("ranked")
    assert full["totals"]["current"]["total"] == "0.08"
    assert len(full["groups"]) == 8
    view = json.loads((work / "ranked/document.json").read_text())
    table = next(item for item in view["children"][0]["children"] if item["type"] == "table")
    assert len(table["properties"]["rows"]) == 6
    assert table["properties"]["rows"][0][0].endswith("R0")

    bad = work / "bad.csv"
    for row in ["region,revenue,revenue\na,1,2", "region,revenue\na", "region,revenue\na,NaN",
                'region,revenue\na,"unfinished', 'region,revenue\na,' + '0' * 262144]:
        bad.write_text(row)
        rejected(bad, "bad")
    bad.write_text("region,revenue\n" + "".join(f"{i},1\n" for i in range(10001)))
    rejected(bad, "cardinality")

    # Both processes can start, but only one complete directory can be published.
    race = command(sample, "race", *periods)
    with subprocess.Popen(race, stderr=subprocess.PIPE) as first:
        second = subprocess.run(race, capture_output=True)
        first.communicate(timeout=20)
        assert sorted([first.returncode, second.returncode]) == [0, 2]
    assert read("race") == summary


if __name__ == "__main__":
    with TemporaryDirectory() as directory:
        main(Path(sys.argv[1]), sys.argv[2], Path(directory))
