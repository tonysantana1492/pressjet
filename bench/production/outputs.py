"""Cold server startup and cross-release Poppler comparisons on loopback."""
import hashlib
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request

from load import server
from compare import CSS_FOOTER, gotenberg_html


def startup(binary):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    env = dict(os.environ, PRESSJET_PORT=str(port), PRESSJET_WORKERS="1", PRESSJET_HOST="127.0.0.1")
    start = time.monotonic()
    proc = subprocess.Popen([binary, "serve"], env=env, stdout=subprocess.DEVNULL)
    try:
        while proc.poll() is None and time.monotonic() - start < 10:
            try:
                with urllib.request.urlopen(f"http://127.0.0.1:{port}/health", timeout=1) as response:
                    if response.status == 200:
                        return round((time.monotonic() - start) * 1000, 3)
            except OSError:
                time.sleep(.001)
        raise RuntimeError("startup failed")
    finally:
        proc.terminate()
        proc.wait(timeout=10)


def render(engine, html):
    conn = engine.connect()
    try:
        conn.request("POST", "/v1/html", json.dumps({"version": 1, "html": html}),
                     {"Content-Type": "application/json", "Authorization": "Bearer " + engine.key})
        response = conn.getresponse()
        data = response.read()
        if response.status != 200 or not data.startswith(b"%PDF-"):
            raise ValueError(f"HTML failed with HTTP {response.status}")
    finally:
        conn.close()
    hashes = []
    for cmd in (["pdftotext", "-layout", "-", "-"], ["pdftoppm", "-r", "72", "-gray", "-"]):
        content = subprocess.check_output(cmd, input=data)
        if not content.strip():
            raise ValueError("empty output")
        hashes.append(hashlib.sha256(content).hexdigest())
    return hashes


def main(tools, out):
    binary = Path(os.environ["PRESSJET_BINARY"])
    times = [startup(binary) for _ in range(7)]
    with tempfile.TemporaryDirectory() as folder:
        subprocess.run([sys.executable, "bench/leases/build.py", folder], check=True)
        cases = {"invoice": gotenberg_html(1, title="Mixed load invoice").replace("</head>", CSS_FOOTER + "</head>"),
                 "lease": (Path(folder) / "lease50.html").read_text()}
    results = {}
    for name, path in (("0.1.0", tools / "0.1.0"), ("0.1.1", tools / "0.1.1"), ("selective", binary)):
        with server(path, [int(os.environ["BENCH_CPU"])]) as (engine, group):
            idle = int((group / "memory.current").read_text())
            results[name] = {key: render(engine, html) for key, html in cases.items()}
    (out / "startup.json").write_text(json.dumps(dict(startup_ms_to_health=times, idle_mib=idle/2**20)))
    (out / "mixed-output.json").write_text(json.dumps(results, indent=2))
    if any(value != results["selective"] for value in results.values()):
        raise ValueError("mixed output text or raster changed")


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2]))
