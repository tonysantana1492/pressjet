"""Exercise optional report readers, quantitative checks and project operations on Linux."""
import asyncio
import csv
import hashlib
import json
import math
import os
import runpy
import secrets
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from datetime import datetime, timezone
from decimal import Decimal
from pathlib import Path

import openpyxl
import polars as pl
from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client
from pypdf import PdfReader

skill = Path(sys.argv[1]).resolve()
cli = Path(sys.argv[2]).resolve()
analyze = skill / "scripts/analyze.py"
team = skill / "scripts/team.py"
sample = (skill / "assets/close.csv").read_text()
recipe = json.loads((skill / "assets/close.json").read_text())
basic = {"version": 1, "measure": "revenue", "group": "region"}


def save(path, data):
    path.write_text(json.dumps(data))


def read(path):
    return json.loads(path.read_bytes())


def references():
    """Independent tests using stdlib sample moments and Simpson integration of the t density."""
    data = list(csv.DictReader(sample.splitlines()))
    x = [int(row["revenue"]) for row in data]
    y = [int(row["cost"]) for row in data]
    before, after = x[:12], x[12:]
    delta = statistics.mean(after) - statistics.mean(before)
    a, b = (statistics.variance(group) / len(group) for group in (before, after))
    se = math.sqrt(a + b)
    df = (a + b)**2 / (a*a/(len(before)-1) + b*b/(len(after)-1))

    def pvalue(t, degrees):
        scale = math.gamma((degrees+1)/2) / (math.sqrt(degrees*math.pi) * math.gamma(degrees/2))
        h = abs(t) / 1000
        area = sum((1 if i in (0, 1000) else 4 if i % 2 else 2)
                   * (1+(i*h)**2/degrees)**(-(degrees+1)/2) for i in range(1001))
        return 1 - 2 * scale * h * area / 3

    left, right = 0, 5
    for _ in range(45):
        mid = (left+right)/2
        if pvalue(mid, df) > .05:
            left = mid
        else:
            right = mid
    r = statistics.correlation(x, y)
    z = math.atanh(r)
    half = statistics.NormalDist().inv_cdf(.975)/math.sqrt(len(x)-3)
    t = r * math.sqrt((len(x)-2)/(1-r*r))
    return {"pearson": (r, math.tanh(z-half), math.tanh(z+half), pvalue(t, len(x)-2)),
            "welch": (delta, delta-mid*se, delta+mid*se, pvalue(delta/se, df))}


def reports(root):
    data = root / "close.csv"
    data.write_text(sample)
    config = root / "close.json"
    out = root / "out"

    def check(settings, source=data, *args, error=None):
        save(config, settings)
        shutil.rmtree(out, ignore_errors=True)
        run = subprocess.run([sys.executable, "-I", analyze, source, "--recipe", config,
                              "--out", out, *args], capture_output=True, text=True, timeout=60)
        if error:
            assert run.returncode and error in run.stderr and not out.exists(), run.stderr
            return
        assert not run.returncode, run.stderr
        return read(out / "summary.json")

    ref = check(recipe, data, "--cli", cli)
    pages = [page.extract_text() for page in PdfReader(out / "report.pdf").pages]
    assert len(pages) == 2 and "6,570.00" in pages[0] and "3,840.00" in pages[1]
    assert "259.00" in pages[1] and "Welch" in pages[1] and "Pearson" in pages[1]
    assert ref["findings"][0]["metrics"] == ["totals.change", "totals.profitChange"]
    totals = ref["totals"]
    assert totals["previous"]["returns"] == "-50" and totals["previous"]["gross"] == "5583"
    assert totals["profitChange"] == "-259" and totals["marginPoints"] == "-15.64"
    assert sum(Decimal(row["contribution"]) for row in ref["groups"]) == 1037
    for name, values in references().items():
        test = ref["inference"]["tests"][name]
        for got, want in zip([test["effect"], *test["ci95"], test["p"]], values, strict=True):
            assert math.isclose(got, want, abs_tol=1e-8)
        assert math.isclose(test["pHolm"], 0.92604718038)
    book = openpyxl.Workbook()
    for row in csv.reader(sample.splitlines()):
        book.active.append(row)
    workbook = root / "sales.xlsx"
    book.save(workbook)
    excel = {**recipe, "excel": {"sheet": "Sheet", "range": "A1:F25"}}
    parquet = root / "sales.parquet"
    pl.read_csv(data).write_parquet(parquet)
    for source, settings in [(workbook, excel), (parquet, {**recipe, "backend": "duckdb"}),
                             (parquet, {**recipe, "backend": "polars"})]:
        got = check(settings, source)
        assert got["source"]["sha256"] == hashlib.sha256(source.read_bytes()).hexdigest()
        for field in ["groups", "totals", "records", "inference", "findings"]:
            assert got[field] == ref[field], field
    book.active["B2"] = "=1+2"
    book.save(workbook)
    check(excel, workbook, error="Formula")
    check({**recipe, "excel": {"sheet": "Sheet", "range": "A1:F1048576"}}, workbook, error="bounded")
    check({**recipe, "columns": ["region"]}, error="columns changed")
    check({**recipe, "findings": ["fake"]}, error="Expected fields")
    check({**recipe, "inference": {**recipe["inference"], "independent": False}}, error="design")
    repeated = {**recipe, "inference": {**recipe["inference"], "unit": "region"}}
    assert check(repeated)["inference"]["status"] == "missingOrRepeatedUnit"
    data.write_text(sample.replace("USD", "EUR", 1))
    check(recipe, error="Currency mismatch")
    data.write_text(sample.replace("2026-06", "2026-05"))
    check(recipe, error="Incomplete coverage")
    extra = sample.splitlines()[1] + "\n"
    data.write_text(sample + extra)
    check(recipe, error="Duplicate")
    drop = {**recipe, "duplicates": "drop-identical"}
    got = check(drop)
    assert got["totals"] == totals and got["records"]["excluded"] == {"duplicate": 1}
    data.write_text(sample + extra.replace("100", "101"))
    check(drop, error="conflicting")
    data.write_text("region;revenue\nx;1,12\ny;-0,10\n")
    lookup = root / "lookup.csv"
    lookup.write_text("id,name\nx,North\ny,North\n")
    joined = {**basic, "delimiter": ";", "decimal": ",", "lookup": {"key": "id", "value": "name"}}
    got = check(joined, data, "--lookup", lookup)
    assert got["groupCount"] == 1 and got["groups"][0]["current"]["total"] == "1.02"
    lookup.write_text("id,name\nx,N\nx,N\n")
    check(joined, data, "--lookup", lookup, error="Duplicate lookup")
    lookup.write_text("id,name\nx,N\n")
    check(joined, data, "--lookup", lookup, error="Unmatched")
    data.write_text("region,revenue,date\n" + "".join(
        f"x,{month},2026-{month:02}-01\n" for month in range(1, 13)))
    forecast = {**basic, "calendar": {"date": "date", "through": "2026-12-31"},
                "forecast": {"season": 3, "horizon": 2}}
    result = check(forecast, data, "--cli", cli)["forecast"]
    assert result["points"] == {"2027-01": "12", "2027-02": "12"}
    assert result["lastMonthMAE"] == "1.000000" and result["seasonalMAE"] == "3.000000"
    forecast["calendar"]["through"] = "2027-01-31"
    check(forecast, error="Incomplete coverage")
    data.write_text("region,revenue\n" + "".join(f"r{i},0.01\n" for i in range(10001)))
    check(basic, error="10,000 groups")
    result = check({**basic, "spill": True})
    assert result["groupCount"] == 10001 and len(result["groups"]) == 6
    with (out / "groups.jsonl").open() as stream:
        assert sum(Decimal(json.loads(line)["current"]["total"]) for line in stream) == Decimal("100.01")
    print("Validated readers, joint population, returns, exact joins, inference, forecast and spill")


async def mcp(root):
    params = StdioServerParameters(command=sys.executable, args=[
        "-I", str(team), "mcp", "--workspace", str(root), "--cli", str(cli)])
    async with stdio_client(params) as streams, ClientSession(*streams) as session:
        await session.initialize()
        tools = await session.list_tools()
        assert {tool.name for tool in tools.tools} == {"list_reports", "run_report", "cancel_report"}
        result = await session.call_tool("run_report", {"name": "sales"})
        assert "cached" in str(result.content), result
        denied = await session.call_tool("run_report", {"name": "../other"})
        assert "unknownReport" in str(denied.content), denied


def teams(root):
    data = root / "close.csv"
    data.write_text(sample)
    save(root / "close.json", basic)
    spec = {"input": data.name, "recipe": "close.json", "hourUTC": datetime.now(timezone.utc).hour}
    save(root / "reports.json", {"version": 1, "reports": {"sales": spec}})
    command = [sys.executable, "-I", team, "--name", "sales", "--workspace", root, "--cli", cli]

    def call(action="run", *args, env=None):
        return json.loads(subprocess.check_output([*command, action, *args], env=env, timeout=45))

    first = call()
    folder = root / first["directory"]
    assert first["status"] == "completed" and call("batch")["status"] == "cached"
    assert call("due")["directory"] == first["directory"]
    asyncio.run(asyncio.wait_for(mcp(root), timeout=30))
    (folder / "report.pdf").write_bytes(b"corruption")
    assert call()["status"] == "completed"
    (folder.parent / "pending-interrupted").mkdir()
    data.write_text(sample.replace(",100,", ",101,"))
    second = call()
    assert second["directory"] != first["directory"] and not (folder.parent / "pending-interrupted").exists()
    assert read(root / second["directory"] / "summary.json")["totals"]["current"]["total"] == "12104"
    save(root / "close.json", {**basic, "title": "Another close"})
    assert call()["directory"] != second["directory"]
    os.utime(folder, (1, 1))
    assert call("expire")["status"] == "expiredChecked" and not folder.exists()
    other = root / "other"
    other.mkdir()
    for filename in ["close.json", "reports.json", "close.csv"]:
        shutil.copyfile(root / filename, other / filename)
    assert call("run", "--workspace", other)["directory"] != call()["directory"]
    (other / data.name).unlink()
    (other / data.name).symlink_to(data)
    assert subprocess.run([*command, "run", "--workspace", other], capture_output=True).returncode
    slow = root / "slow"
    slow.write_text('#!/bin/sh\nif [ "$1" = --version ]; then echo test; else sleep 15; fi\n')
    slow.chmod(0o700)
    slow_cmd = [*command, "run", "--cli", slow]
    with subprocess.Popen(slow_cmd, stderr=subprocess.PIPE, text=True) as proc:
        for _ in range(100):
            if list(folder.parent.glob("pending-*/log")):
                break
            time.sleep(.05)
        assert call()["status"] == "busy"
        call("cancel")
        assert "cancelled" in proc.communicate(timeout=8)[1]
    expired = subprocess.run([*slow_cmd, "--timeout", "1"], capture_output=True, text=True, timeout=8)
    assert expired.returncode and "deadline" in expired.stderr and not list(folder.parent.glob("pending-*"))
    print("Validated MCP over stdio, content refresh, isolation, locking, cancellation, deadlines and expiry")

    if "PRESSJET_JOBS_DATABASE_URL" in os.environ:
        helpers = runpy.run_path(str(Path(__file__).with_name("check-durable-jobs.py")))
        key, other_key = ["pj_sk_" + secrets.token_urlsafe(32) for _ in range(2)]
        keys = root / "keys.json"
        save(keys, {"keys": [{"id": "qa-" + secrets.token_hex(6), "operations": ["generate" if value == key else "html"],
                              "hash": "sha256:" + hashlib.sha256(value.encode()).hexdigest()}
                             for value in (key, other_key)]})
        env = {**os.environ, "PRESSJET_HOST": "127.0.0.1", "PRESSJET_PORT": "0",
               "PRESSJET_ACCESS_LOG": "false", "PRESSJET_WORKERS": "1", "PRESSJET_API_KEYS_FILE": str(keys)}
        env.pop("PRESSJET_API_KEY", None)
        with helpers["api"](cli, env) as host:
            def remote():
                result = call("run", "--jobs-url", host, env={**os.environ, "PRESSJET_API_KEY": key})
                dest = root / result["directory"]
                return dest, read(dest / "manifest.json")["job"]
            assert helpers["request"](host, "/v1/generate/jobs", other_key, {}, "denied")[0] == 403
            assert helpers["request"](host, "/v1/jobs", key, {}, "denied")[0] == 403
            dest, job = remote()
            assert helpers["request"](host, "/v1/jobs/" + job, other_key)[0] == 404
            shutil.rmtree(dest)
            assert remote() == (dest, job)
        print("Validated PostgreSQL jobs, artifact readback, idempotent replay and cross-key denial")


with tempfile.TemporaryDirectory() as tmp:
    reports(Path(tmp))
    teams(Path(tmp))
