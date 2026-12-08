"""Time a two-page close, separating analysis, layout, rendering and a cached team build."""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from pypdf import PdfReader

skill = Path(__file__).resolve().parents[2] / "skills/pressjet-pdf"
cli = Path(sys.argv[1]).resolve()
env = {**os.environ, "OPENBLAS_NUM_THREADS": "1", "OMP_NUM_THREADS": "1"}


def timed(*command):
    start = time.perf_counter()
    data = subprocess.check_output(command, stderr=subprocess.PIPE, env=env, timeout=60)
    return round((time.perf_counter()-start)*1000, 2), data


with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    for name in ["close.csv", "close.json"]:
        shutil.copyfile(skill / "assets" / name, root / name)
    (root / "reports.json").write_text(json.dumps({"version": 1, "reports": {
        "sales": {"input": "close.csv", "recipe": "close.json"}}}))
    run = [sys.executable, "-I", skill / "scripts/team.py", "run", "--workspace", root,
           "--cli", cli, "--name", "sales"]
    for trial in range(30):
        out = root / str(trial)
        layout = out / "document.json"
        pdf = out / "report.pdf"
        startup, _ = timed(sys.executable, "-I", "-c", "pass")
        analysis, _ = timed(sys.executable, "-I", skill / "scripts/analyze.py", root / "close.csv",
                            "--recipe", root / "close.json", "--out", out)
        check, result = timed(cli, "check", layout, "--json")
        assert json.loads(result)["ok"] and not json.loads(result)["diagnostics"]
        render, text = timed(cli, "render", layout, "-o", pdf, "--text")
        assert b"6,570.00 | 5,533.00 | +18.74%" in text
        start = time.perf_counter()
        pages = [page.extract_text() for page in PdfReader(pdf).pages]
        assert len(pages) == 2 and "6,570.00" in pages[0] and "3,840.00" in pages[1]
        verify = round(1000*(time.perf_counter()-start), 2)
        cold, first = timed(*run)
        warm, second = timed(*run)
        assert json.loads(first)["status"] == "completed" and json.loads(second)["status"] == "cached"
        assert json.loads(first)["directory"] == json.loads(second)["directory"]
        shutil.rmtree(root / json.loads(first)["directory"])
        print(json.dumps(dict(trial=trial, pythonMs=startup, analyzeMs=analysis, layoutMs=check,
                              renderReadbackMs=render, independentReadbackMs=verify,
                              uncachedMs=cold, cachedMs=warm)), flush=True)
