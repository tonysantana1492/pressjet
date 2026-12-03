"""Benchmarks Pressjet against Gotenberg (Chromium) on the same invoice at any length.

Start the engines with the same resources, for example:

    docker run -d --name bench-pressjet --cpus 1 --memory 1g -p 127.0.0.1:18100:8080 \
        -e PRESSJET_API_KEY=$PRESSJET_API_KEY -e PRESSJET_MAX_PAGES=2000 -e PRESSJET_CACHE_BYTES=0 \
        ghcr.io/tonysantana1492/pressjet
    docker run -d --name bench-gotenberg --cpus 1 --memory 1g -p 127.0.0.1:18101:3000 \
        gotenberg/gotenberg:8

then:

    PRESSJET_API_KEY=... python3 bench/bench.py long --pages 6 50 100 200
    PRESSJET_API_KEY=... python3 bench/bench.py throughput --clients 1 4 16 --seconds 20

The invoice is synthetic: a header, a table of charge rows and totals, with a page-number footer.
Pressjet receives it as a document tree; Gotenberg receives the same invoice as an HTML page, which
is how Chromium-based services are used. Every request is a different document (a unique title),
so no cache answers it. With --containers, CPU time and peak memory are read from each container's
cgroup (Linux with cgroup v2). Results are printed as JSON lines.
"""

from __future__ import annotations

import argparse
import http.client
import json
from html import escape
import os
import statistics
import subprocess
import threading
import time
import uuid
from pathlib import Path
from urllib.parse import urlparse

_counter = 0
_lock = threading.Lock()


def unique_title() -> str:
    global _counter
    with _lock:
        _counter += 1
        return f"INV-{os.getpid()}-{_counter:06d}"


def charge(index: int) -> tuple[str, str]:
    label = f"Item {index + 1:04d}: freight, handling, inspection and delivery confirmation for a long-distance shipment"
    return label, f"${100 + index * 1.25:,.2f}"


def node(kind: str, properties: dict, *children) -> dict:
    return {"type": kind, "properties": properties, "children": list(children)}


def pressjet_document(rows: int) -> dict:
    cell = {"fontSize": 9}
    table = [
        node("view", {"style": {"flexDirection": "row", "borderBottomWidth": 0.5, "borderBottomColor": "#e5e7eb", "paddingVertical": 6}},
             node("text", {"style": {**cell, "flex": 1, "paddingRight": 24}}, label),
             node("text", {"style": {**cell, "width": 40, "textAlign": "center"}}, "1"),
             node("text", {"style": {**cell, "width": 80, "textAlign": "right", "fontFamily": "Courier"}}, amount))
        for label, amount in (charge(index) for index in range(rows))
    ]
    total = sum(100 + index * 1.25 for index in range(rows))
    page = node(
        "page", {"size": "LETTER", "style": {"paddingTop": 32, "paddingHorizontal": 32, "paddingBottom": 48, "fontFamily": "Helvetica", "color": "#111111"}},
        node("view", {"style": {"flexDirection": "row", "justifyContent": "space-between", "alignItems": "center", "backgroundColor": "#242424", "padding": 12, "marginBottom": 12}},
             node("text", {"style": {"color": "#ffffff", "fontSize": 11}}, "Example Freight Co.\n100 Example Road, Springfield"),
             node("text", {"style": {"color": "#ffffff", "fontSize": 16, "letterSpacing": 2, "fontWeight": "bold"}}, "INVOICE")),
        node("view", {"style": {"flexDirection": "row", "paddingVertical": 6}},
             node("text", {"style": {"fontSize": 7, "flex": 1}}, "DESCRIPTION"),
             node("text", {"style": {"fontSize": 7, "width": 40, "textAlign": "center"}}, "QTY"),
             node("text", {"style": {"fontSize": 7, "width": 80, "textAlign": "right"}}, "AMOUNT")),
        *table,
        node("text", {"wrap": False, "style": {"textAlign": "right", "fontSize": 12, "fontWeight": "bold", "marginTop": 12}}, f"Amount due (USD) ${total:,.2f}"),
        node("text", {"fixed": True, "pageNumberText": "Page {pageNumber} of {totalPages}", "style": {"position": "absolute", "bottom": 20, "left": 32, "fontSize": 7, "color": "#6b7280"}}),
    )
    return node("document", {"title": unique_title()}, page)


def gotenberg_html(rows: int, *, title: str | None = None) -> str:
    body = "".join(
        f"<div class=row><div class=d>{label}</div><div class=q>1</div><div class=a>{amount}</div></div>"
        for label, amount in (charge(index) for index in range(rows))
    )
    total = sum(100 + index * 1.25 for index in range(rows))
    return f"""<!doctype html><html><head><meta charset="utf-8"><title>{escape(unique_title() if title is None else title)}</title><style>
@page {{ size: Letter; margin: 32pt 32pt 48pt; }}
body {{ font: 9pt Helvetica, Arial, sans-serif; margin: 0; color: #111; }}
.top {{ display: flex; justify-content: space-between; align-items: center; background: #242424; color: #fff; padding: 12pt; margin-bottom: 12pt; }}
.top b {{ font-size: 16pt; letter-spacing: 2pt; }}
.head, .row {{ display: flex; border-bottom: 0.5pt solid #e5e7eb; padding: 6pt 0; break-inside: avoid; }}
.head {{ font-size: 7pt; border: 0; }}
.d {{ flex: 1; padding-right: 24pt; }} .q {{ width: 40pt; text-align: center; }}
.a {{ width: 80pt; text-align: right; font-family: Courier, monospace; }}
.total {{ text-align: right; font-size: 12pt; font-weight: 700; margin-top: 12pt; break-inside: avoid; }}
</style></head><body>
<div class=top><div style="font-size:11pt">Example Freight Co.<br>100 Example Road, Springfield</div><b>INVOICE</b></div>
<div class=head><div class=d>DESCRIPTION</div><div class=q>QTY</div><div class=a>AMOUNT</div></div>
{body}
<div class=total>Amount due (USD) ${total:,.2f}</div>
</body></html>"""


FOOTER = """<html><head><style>body { font: 7pt Helvetica, Arial, sans-serif; color: #6b7280; margin: 0 32pt; }</style></head>
<body>Page <span class="pageNumber"></span> of <span class="totalPages"></span></body></html>"""


def multipart(files: dict[str, str], fields: dict[str, str]) -> tuple[bytes, str]:
    boundary = uuid.uuid4().hex
    parts = [f'--{boundary}\r\nContent-Disposition: form-data; name="{name}"\r\n\r\n{value}\r\n'.encode() for name, value in fields.items()]
    for name, content in files.items():
        parts.append(f'--{boundary}\r\nContent-Disposition: form-data; name="files"; filename="{name}"\r\nContent-Type: text/html\r\n\r\n'.encode() + content.encode() + b"\r\n")
    parts.append(f"--{boundary}--\r\n".encode())
    return b"".join(parts), f"multipart/form-data; boundary={boundary}"


def request_for(engine: str, rows: int, key: str) -> tuple[str, bytes, dict]:
    if engine == "gotenberg":
        body, content_type = multipart({"index.html": gotenberg_html(rows), "footer.html": FOOTER}, {"preferCssPageSize": "true", "printBackground": "true"})
        return "/forms/chromium/convert/html", body, {"Content-Type": content_type}
    body = json.dumps({"version": 1, "layout": pressjet_document(rows)}).encode()
    return "/v1/generate", body, {"Authorization": f"Bearer {key}", "Content-Type": "application/json"}


class Engine:
    def __init__(self, name: str, url: str, key: str, container: str | None):
        self.name, self.key, self.container = name, key, container
        origin = urlparse(url)
        self.host, self.port = origin.hostname, origin.port or 80

    def connect(self) -> http.client.HTTPConnection:
        return http.client.HTTPConnection(self.host, self.port, timeout=300)

    def send(self, rows: int, connection: http.client.HTTPConnection | None = None) -> tuple[int, bytes, float]:
        path, body, headers = request_for(self.name, rows, self.key)
        own = connection is None
        connection = connection or self.connect()
        started = time.perf_counter()
        try:
            connection.request("POST", path, body=body, headers=headers)
            response = connection.getresponse()
            data, status = response.read(), response.status
        except OSError:
            status, data = 0, b""
        elapsed = (time.perf_counter() - started) * 1000
        if own:
            connection.close()
        return status, data, elapsed

    def cgroup(self, name: str) -> str | None:
        if not self.container:
            return None
        identifier = subprocess.run(["docker", "inspect", "--format", "{{.Id}}", self.container], capture_output=True, text=True, check=True).stdout.strip()
        directory = next(Path("/sys/fs/cgroup").glob(f"**/docker-{identifier}.scope"), None)
        return (directory / name).read_text() if directory else None

    def cpu_ms(self) -> float | None:
        text = self.cgroup("cpu.stat")
        return next((int(line.split()[1]) / 1000 for line in (text or "").splitlines() if line.startswith("usage_usec")), None)

    def memory_mib(self) -> float | None:
        text = self.cgroup("memory.current")
        return int(text) / 1048576 if text else None


def page_count(pdf: bytes) -> int:
    """Counts page objects; good enough for the PDFs both engines write."""
    return pdf.count(b"/Type /Page") - pdf.count(b"/Type /Pages") or pdf.count(b"/Type/Page") - pdf.count(b"/Type/Pages")


def rows_for(engine: Engine, pages: int) -> int:
    """The number of charge rows that makes this engine's invoice exactly `pages` long."""
    low, high = 1, pages * 40
    while low < high:
        middle = (low + high) // 2
        status, pdf, _ = engine.send(middle)
        if status == 200 and page_count(pdf) < pages:
            low = middle + 1
        elif status in (200, 422):
            high = middle
        else:
            raise SystemExit(f"{engine.name} failed a {middle}-row invoice while sizing ({status})")
    return low


def long_documents(engines: list[Engine], args: argparse.Namespace) -> None:
    for pages in args.pages:
        for engine in engines:
            rows = rows_for(engine, pages)
            cpu_before = engine.cpu_ms()
            results = [engine.send(rows) for _ in range(args.samples)]
            cpu_after = engine.cpu_ms()
            good = [(pdf, ms) for status, pdf, ms in results if status == 200]
            report = {"engine": engine.name, "target_pages": pages, "rows": rows, "statuses": sorted({status for status, _, _ in results})}
            if good:
                median = statistics.median(ms for _, ms in good)
                report |= {"pages": page_count(good[0][0]), "median_ms": round(median, 1), "pdf_kib": round(len(good[0][0]) / 1024, 1)}
            if cpu_before is not None and cpu_after is not None:
                report["cpu_ms_per_document"] = round((cpu_after - cpu_before) / args.samples, 1)
            print(json.dumps(report), flush=True)


def throughput(engines: list[Engine], args: argparse.Namespace) -> None:
    for engine in engines:
        rows = rows_for(engine, args.size)
        for clients in args.clients:
            results: list[tuple[int, float]] = []
            deadline = time.perf_counter() + args.seconds

            def client() -> None:
                connection = engine.connect()
                while time.perf_counter() < deadline:
                    status, _, ms = engine.send(rows, connection)
                    results.append((status, ms))
                    if status == 0:
                        connection.close()
                        connection = engine.connect()
                connection.close()

            cpu_before = engine.cpu_ms()
            started = time.perf_counter()
            threads = [threading.Thread(target=client) for _ in range(clients)]
            for thread in threads:
                thread.start()
            for thread in threads:
                thread.join()
            elapsed = time.perf_counter() - started
            cpu_after = engine.cpu_ms()
            done = sorted(ms for status, ms in results if status == 200)
            report = {"engine": engine.name, "pages": args.size, "clients": clients, "documents_per_second": round(len(done) / elapsed, 2),
                      "completed": len(done), "refused": sum(1 for status, _ in results if status != 200)}
            if done:
                report |= {"p50_ms": round(done[len(done) // 2], 1), "p95_ms": round(done[min(len(done) - 1, int(len(done) * 0.95))], 1)}
            if cpu_before is not None and cpu_after is not None and done:
                report["cpu_ms_per_document"] = round((cpu_after - cpu_before) / len(done), 1)
            print(json.dumps(report), flush=True)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("mode", choices=["long", "throughput"])
    parser.add_argument("--pressjet", default="http://127.0.0.1:18100", help="Pressjet origin")
    parser.add_argument("--gotenberg", default="http://127.0.0.1:18101", help="Gotenberg origin; 'none' to skip")
    parser.add_argument("--containers", nargs=2, metavar=("PRESSJET", "GOTENBERG"), help="container names, for CPU and memory")
    parser.add_argument("--pages", type=int, nargs="+", default=[6, 50, 100])
    parser.add_argument("--samples", type=int, default=3)
    parser.add_argument("--size", type=int, default=1, help="pages per document in throughput mode")
    parser.add_argument("--clients", type=int, nargs="+", default=[1, 4, 16])
    parser.add_argument("--seconds", type=float, default=20)
    args = parser.parse_args()

    key = os.environ.get("PRESSJET_API_KEY", "")
    containers = args.containers or [None, None]
    engines = [Engine("pressjet", args.pressjet, key, containers[0])]
    if args.gotenberg != "none":
        engines.append(Engine("gotenberg", args.gotenberg, key, containers[1]))

    (long_documents if args.mode == "long" else throughput)(engines, args)


if __name__ == "__main__":
    main()
