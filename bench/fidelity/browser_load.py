"""Compare two native binaries on an uncached mixed HTML workload on Linux."""
import base64
import concurrent.futures
import http.client
import json
import os
from pathlib import Path
import secrets
import socket
import statistics
import subprocess
import sys
import time


HERE = Path(__file__).resolve().parent
FONTS = HERE.parents[1] / "crates/pressjet-engine/fonts"


def requests():
    invoice = (HERE / "browser/bootstrap4-invoice.html").read_text()
    rows = "".join(f"<section><div><table><tr><td>Row {i}</td></tr></table></div></section>"
                   for i in range(120))
    report = """<!doctype html><style>
        @page { size: 300pt 200pt; margin: 20pt }
        body, section, div, table, tr, td {
            break-before: avoid; break-inside: avoid; break-after: avoid
        }
        td { padding: 5pt }
        </style>""" + rows
    fonts = [{"family": "Report", "weight": int(name[:3]),
              "src": base64.b64encode((FONTS / f"Archivo_{name}.ttf").read_bytes()).decode()}
             for name in ["400Regular", "600SemiBold", "700Bold"]]
    # Prepare unique bodies outside the timed loop to avoid in-flight sharing.
    return [(i >= 0 and i % 4 == 0, json.dumps({
        "version": 1, "html": (report if i >= 0 and i % 4 == 0 else invoice) + f"<!--{i}-->",
        "fonts": fonts, "stylesheets": ["body { font-family: Report, sans-serif }"]
    }).encode()) for i in range(-40, 160)]


def measure(binary, jobs, wait):
    key = secrets.token_hex(32)
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        port = listener.getsockname()[1]
    env = dict(os.environ, PRESSJET_HOST="127.0.0.1", PRESSJET_PORT=str(port),
               PRESSJET_WORKERS="2", PRESSJET_API_KEY=key, PRESSJET_SHORT_JOB_WAIT_MS=str(wait),
               PRESSJET_MAX_QUEUE="16", PRESSJET_CACHE_BYTES="0")
    cpus = sorted(os.sched_getaffinity(0))[:2]
    if len(cpus) != 2:
        raise RuntimeError("This comparison needs two CPUs")
    service = subprocess.Popen([binary], env=env, preexec_fn=lambda: os.sched_setaffinity(0, cpus),
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def send(job):
        long, body = job
        client = http.client.HTTPConnection("127.0.0.1", port, timeout=60)
        start = time.perf_counter()
        try:
            client.request("POST", "/v1/html", body, {"Content-Type": "application/json",
                                                     "Authorization": "Bearer " + key})
            reply = client.getresponse()
            data = reply.read()
            if reply.status != 200 or not data.startswith(b"%PDF"):
                raise RuntimeError((reply.status, data[:200]))
            return long, 1000 * (time.perf_counter() - start)
        finally:
            client.close()

    try:
        for _ in range(100):
            try:
                with socket.create_connection(("127.0.0.1", port), timeout=.5):
                    break
            except OSError:
                time.sleep(.05)
        single = [send(job)[1] for job in jobs[:40]][8:]
        start = time.perf_counter()
        with concurrent.futures.ThreadPoolExecutor(8) as pool:
            result = list(pool.map(send, jobs[40:]))
        elapsed = time.perf_counter() - start
        short = [ms for long, ms in result if not long]
        mixed = [ms for _, ms in result]
        return dict(single_p50=statistics.median(single), short_p50=statistics.median(short),
                    short_p95=statistics.quantiles(short, n=20)[18], mixed_p50=statistics.median(mixed),
                    mixed_p95=statistics.quantiles(mixed, n=20)[18], docs_s=len(mixed)/elapsed)
    finally:
        service.terminate()
        service.wait(timeout=10)


if __name__ == "__main__":
    before, after = sys.argv[1:]
    jobs = requests()
    print("Request bytes", len(jobs[0][1]), len(jobs[40][1]), flush=True)
    configurations = [(before, 0), (after, 0), (after, 5)]
    trials = {config: [] for config in configurations}
    for i in range(5):
        for binary, wait in configurations:
            row = measure(binary, jobs, wait)
            trials[binary, wait].append(row)
            print(i, binary, wait, json.dumps(row), flush=True)
        configurations.reverse()
    for config, rows in trials.items():
        print("median", *config, {k: round(statistics.median(r[k] for r in rows), 2) for k in rows[0]})
