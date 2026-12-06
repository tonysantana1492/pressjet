"""Warm sequential and four-client measurements using identical HTML and the same CPU quota."""

import argparse
import csv
import hashlib
import http.client
import json
import math
import re
import socket
import statistics
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from bench import multipart
from cgroup_metrics import Sample, container_group

SERVICES = {
    "Pressjet": ("pj-bench-common", 8080),
    "WeasyPrint": ("pj-bench-weasy", 8080),
    "Browserless": ("pj-bench-browserless", 3000),
    "Gotenberg": ("pj-bench-chrome", 3000),
}


def new_invoice():
    rows = "".join(f"<tr><td>Service {i:02d}</td><td>${i}.00</td></tr>" for i in range(1, 19))
    return (
        """<!doctype html><html><head><title>Warehouse services</title><style>
    @page {size:A4;margin:40pt} body {font:12pt Helvetica,Arial,sans-serif}
    table {width:100%;border-collapse:collapse} th,td {padding:4pt}
    th {background:#eeeeee} td:last-child {text-align:right}
    </style></head><body><h1>Warehouse services</h1><table><thead><tr><th>Service</th>
    <th>Amount</th></tr></thead><tbody>"""
        + rows
        + "</tbody></table><p>Invoice total $171.00</p></body></html>"
    ).encode()


def request(name, host, port, html):
    body = html
    path = "/render"
    mime = "text/html; charset=utf-8"
    if name == "Browserless":
        path = "/pdf?token=local-benchmark-only"
        mime = "application/json"
        body = json.dumps(
            {"html": html.decode(), "options": {"preferCSSPageSize": True, "printBackground": True}}
        ).encode()
    elif name == "Gotenberg":
        path = "/forms/chromium/convert/html"
        body, mime = multipart(
            {"index.html": html.decode()}, {"preferCssPageSize": "true", "printBackground": "true"}
        )
    with closing(http.client.HTTPConnection(host, port, timeout=30)) as conn:
        start = time.perf_counter_ns()
        conn.request("POST", path, body, {"Content-Type": mime})
        res = conn.getresponse()
        pdf = res.read()
        ms = (time.perf_counter_ns() - start) / 1e6
    if res.status != 200 or not pdf.startswith(b"%PDF-"):
        raise ValueError(f"{name} failed: HTTP {res.status}")
    return ms, pdf


def verify(pdf):
    raw = subprocess.check_output(["pdftotext", "-layout", "-", "-"], input=pdf).decode()
    rows = re.findall(r"Service (\d+)\s+\$(\d+)\.00", raw)
    if (
        rows != [(f"{i:02d}", str(i)) for i in range(1, 19)]
        or raw.count("$171.00") != 1
        or raw.count("\f") != 1
    ):
        raise ValueError("invoice fidelity check failed")


def summary(path):
    with path.open(newline="") as f:
        rows = list(csv.DictReader(f))
    for clients in (1, 4):
        for name in SERVICES:
            group = [r for r in rows if r["renderer"] == name and int(r["clients"]) == clients]
            times = sorted(float(t) for r in group for t in r["request_ms"].split())
            cpus = [float(r["cpu_ms"]) / clients for r in group]
            ram = [float(r["peak_mib"]) for r in group]
            rate = len(times) * 1000 / sum(float(r["batch_ms"]) for r in group)
            print(
                f"{name:12} clients={clients} samples={len(times)} "
                f"median={statistics.median(times):.2f} ms p95={times[math.ceil(0.95 * len(times)) - 1]:.2f} ms "
                f"CPU={statistics.median(cpus):.2f} ms/PDF RAM={statistics.median(ram):.2f} MiB "
                f"rate={rate:.2f} PDF/s"
            )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--rounds", type=int, default=24)
    parser.add_argument(
        "--examples", type=Path, help="save the input and one validated PDF per renderer"
    )
    parser.add_argument("--summarize", action="store_true", help="read an existing CSV")
    args = parser.parse_args()
    if args.summarize:
        summary(args.output)
        return
    if args.rounds < 4:
        parser.error("use at least four rounds")
    html = new_invoice()
    print("Identical input SHA-256", hashlib.sha256(html).hexdigest(), flush=True)
    if args.examples:
        args.examples.mkdir(exist_ok=True, parents=True)
        (args.examples / "invoice.html").write_bytes(html)
    hosts = {}
    groups = {}
    for name, (container, port) in SERVICES.items():
        host = subprocess.check_output(
            [
                "docker",
                "inspect",
                "-f",
                '{{(index .NetworkSettings.Networks "pj-invoice-bench").IPAddress}}',
                container,
            ],
            text=True,
        ).strip()
        hosts[name] = (host, port)
        groups[name] = container_group(container)
        deadline = time.monotonic() + 45
        while True:
            try:
                with socket.create_connection((host, port), timeout=2):
                    break
            except OSError:
                if time.monotonic() >= deadline:
                    raise
                time.sleep(0.25)
        example = request(name, host, port, html)[1]
        verify(example)
        if args.examples:
            (args.examples / (name + ".pdf")).write_bytes(example)
    with args.output.open("w", newline="") as f, ThreadPoolExecutor(max_workers=4) as pool:
        writer = csv.writer(f, lineterminator="\n")
        writer.writerow(
            ["renderer", "clients", "round", "batch_ms", "cpu_ms", "peak_mib", "request_ms"]
        )
        for clients in (1, 4):
            for r in range(args.rounds if clients == 1 else max(1, args.rounds // 4)):
                names = list(hosts)
                for name in names[r % 4 :] + names[: r % 4]:
                    with Sample(groups[name]) as sample:
                        start = time.perf_counter_ns()
                        jobs = [
                            pool.submit(request, name, *hosts[name], html) for _ in range(clients)
                        ]
                        results = [job.result() for job in jobs]
                        elapsed = (time.perf_counter_ns() - start) / 1e6
                    for _, pdf in results:
                        verify(pdf)
                    writer.writerow(
                        [
                            name,
                            clients,
                            r + 1,
                            round(elapsed, 2),
                            round(sample.cpu_ms, 2),
                            round(sample.peak / 2**20, 2),
                            " ".join(f"{ms:.2f}" for ms, _ in results),
                        ]
                    )
                    f.flush()


if __name__ == "__main__":
    main()
