"""Compare local PDF renderers on equal invoice row counts (Linux Docker and Poppler)."""

import argparse
import base64
import csv
import http.client
import json
import os
import re
import socket
import statistics
import subprocess
import time
from contextlib import nullcontext
from pathlib import Path

from bench import charge, gotenberg_html, multipart, request_for, unique_title
from cgroup_metrics import Sample, container_group

# The adapters and servers run on the same private Docker bridge.
SERVICES = {
    "pressjet": ("pj-bench-native", 8080),
    "gotenberg": ("pj-bench-chrome", 3000),
    "browserless": ("pj-bench-browserless", 3000),
    "weasyprint": ("pj-bench-weasy", 8080),
    "react-pdf": ("pj-bench-react", 8080),
    "dompdf": ("pj-bench-dompdf", 8080),
    "jspdf": ("pj-bench-jspdf", 8080),
}
CSS_FOOTER = """<style>@page { @bottom-left {
  content: "Page " counter(page) " of " counter(pages);
  font: 7pt Helvetica, Arial, sans-serif; color: #6b7280;
} }</style>"""


def dompdf_html(rows):
    """The invoice as an HTML table: dompdf implements CSS 2.1, without flexbox."""
    body = "".join(
        f"<tr><td class=d>{label}</td><td class=q>1</td><td class=a>{amount}</td></tr>"
        for label, amount in (charge(index) for index in range(rows))
    )
    total = sum(100 + index * 1.25 for index in range(rows))
    return f"""<!doctype html><html><head><meta charset="utf-8"><title>{unique_title()}</title><style>
@page {{ size: letter; margin: 32pt 32pt 48pt; }}
body {{ font: 9pt Helvetica, Arial, sans-serif; margin: 0; color: #111; }}
.top {{ background: #242424; color: #fff; padding: 12pt; margin-bottom: 12pt; }}
.top b {{ float: right; font-size: 16pt; letter-spacing: 2pt; }}
table {{ width: 100%; border-collapse: collapse; }}
td, th {{ border-bottom: 0.5pt solid #e5e7eb; padding: 6pt 0; font-weight: normal; }}
th {{ font-size: 7pt; border: 0; text-align: left; }}
tr {{ page-break-inside: avoid; }}
.d {{ padding-right: 24pt; }} .q {{ width: 40pt; text-align: center; }}
.a {{ width: 80pt; text-align: right; font-family: Courier, monospace; }}
.total {{ text-align: right; font-size: 12pt; font-weight: 700; margin-top: 12pt; page-break-inside: avoid; }}
</style></head><body>
<div class=top><b>INVOICE</b><div style="font-size:11pt">Example Freight Co.<br>100 Example Road, Springfield</div></div>
<table><thead><tr><th class=d>DESCRIPTION</th><th class=q>QTY</th><th class=a>AMOUNT</th></tr></thead><tbody>
{body}
</tbody></table>
<div class=total>Amount due (USD) ${total:,.2f}</div>
</body></html>"""


def matched_invoice(rows):
    """One registered face, explicit breaks every 20 items, and the same content on each page."""
    lines = []
    page_count = (rows + 19) // 20
    for index in range(rows):
        _, amount = charge(index)
        style = ' style="break-before:page"' if index and index % 20 == 0 else ""
        lines.append(f"<p{style}>Item {index + 1:04d}: Envío – inspección € {amount}</p>")
        if index + 1 == rows:
            total = sum(100 + i * 1.25 for i in range(rows))
            lines.append(f"<p>Total ${total:,.2f}</p>")
        if (index + 1) % 20 == 0 or index + 1 == rows:
            lines.append(f"<p>Page {index // 20 + 1} of {page_count}</p>")
    return f"""<html><head><meta charset="utf-8"><title>{unique_title()}</title><style>
@page {{ size: Letter; margin: 32pt }} body,p {{ margin: 0; font-family: Archivo; font-size: 10pt }}
</style></head><body>{''.join(lines)}</body></html>"""


def render(engine, host, port, rows, resource_sample=None, html_source=None, font=None):
    if engine == "dompdf":
        path, body, headers = "/render", dompdf_html(rows).encode(), {"Content-Type": "text/html; charset=utf-8"}
    elif engine == "jspdf":
        charges = [charge(index) for index in range(rows)]
        total = sum(100 + index * 1.25 for index in range(rows))
        data = {"title": unique_title(), "rows": [[label, "1", amount] for label, amount in charges], "total": f"${total:,.2f}"}
        path, body, headers = "/render", json.dumps(data).encode(), {"Content-Type": "application/json"}
    elif engine in ("pressjet-wasm", "forme", "weasyprint", "gotenberg", "browserless", "pressjet-html", "pressjet-html-reference", "pressjet-baseline-html"):
        html = html_source or gotenberg_html(rows).replace("</head>", CSS_FOOTER + "</head>")
        if engine in ("pressjet-html", "pressjet-html-reference", "pressjet-baseline-html"):
            path = "/v1/html"
            payload = {"version": 1, "html": html}
            if font:
                payload["fonts"] = [{"family": "Archivo", "src": font}]
            body = json.dumps(payload).encode()
            headers = {"Content-Type": "application/json", "Authorization": f"Bearer {os.environ['PRESSJET_API_KEY']}"}
        elif engine == "gotenberg":
            path = "/forms/chromium/convert/html"
            body, content_type = multipart(
                {"index.html": html}, {"preferCssPageSize": "true", "printBackground": "true"}
            )
            headers = {"Content-Type": content_type}
        elif engine == "browserless":
            path = "/pdf?token=local-benchmark-only"
            body = json.dumps({"html": html, "options": {"preferCSSPageSize": True, "printBackground": True}}).encode()
            headers = {"Content-Type": "application/json"}
        else:
            path = "/render"
            body = html.encode()
            headers = {"Content-Type": "text/html; charset=utf-8"}
            if font:
                body = json.dumps({"html": html, "font": font}).encode()
                headers = {"Content-Type": "application/json"}
    else:
        path, body, headers = request_for(engine, rows, os.environ["PRESSJET_API_KEY"])
        if engine == "react-pdf":
            path, headers = "/render", {"Content-Type": "application/json"}
    conn = http.client.HTTPConnection(host, port, timeout=120)
    try:
        with resource_sample if resource_sample is not None else nullcontext():
            start = time.perf_counter_ns()
            conn.request("POST", path, body, headers)
            response = conn.getresponse()
            pdf = response.read()
            ms = (time.perf_counter_ns() - start) / 1e6
        if response.status != 200 or not pdf.startswith(b"%PDF-"):
            raise ValueError(f"{engine} returned HTTP {response.status} without a usable PDF")
        if (engine.startswith("pressjet") and engine != "pressjet-wasm"
                and response.getheader("x-pressjet-served") != "rendered"):
            raise ValueError(f"{engine} did not render the invoice afresh")
        return pdf, round(ms, 2)
    finally:
        conn.close()


def validate(pdf, rows, matched=False):
    text = subprocess.check_output(["pdftotext", "-layout", "-", "-"], input=pdf).decode()
    pages = text.rstrip("\f").split("\f")
    items = re.findall(r"Item (\d+):", text)
    if items != [f"{i:04d}" for i in range(1, rows + 1)]:
        raise ValueError("missing, duplicated or unordered invoice items")
    if matched:
        if len(pages) != (rows + 19) // 20:
            raise ValueError("mismatched page counts on the controlled invoice")
        for index, page in enumerate(pages):
            expected = list(range(index * 20 + 1, min(rows, (index + 1) * 20) + 1))
            if list(map(int, re.findall(r"Item (\d+):", page))) != expected or page.count("Envío – inspección €") != len(expected):
                raise ValueError("incorrect page break or damaged print text")
        fonts = subprocess.check_output(["pdffonts", "-"], input=pdf).decode().splitlines()[2:]
        if not fonts or not all("Archivo" in line.split()[0] and line.split()[-5] == "yes" for line in fonts):
            raise ValueError(f"expected only embedded Archivo: {fonts}")
    amounts = re.findall(r"\$[\d,]+\.\d{2}", text)
    values = [100 + i * 1.25 for i in range(rows)]
    if amounts != [f"${v:,.2f}" for v in [*values, sum(values)]]:
        raise ValueError("incorrect amounts or invoice total")
    return len(pages), all(f"Page {i} of {len(pages)}" in page for i, page in enumerate(pages, 1))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rows", nargs="+", type=int, default=[1, 100, 500])
    parser.add_argument("--warmups", type=int, default=1, help="Warm-up requests per engine and size")
    parser.add_argument("--samples", type=int, default=7)
    parser.add_argument("--save-examples", type=Path)
    parser.add_argument("--resource-csv", type=Path, help="Record per-request Linux cgroup v2 metrics")
    parser.add_argument("--both-inputs", action="store_true", help="Also measure the public HTML endpoint, /v1/html")
    parser.add_argument("--engines", nargs="+", help="measure only these services (default: all)")
    parser.add_argument("--pressjet-baseline", metavar="CONTAINER", help="Also measure this Pressjet container on pj-invoice-bench")
    parser.add_argument("--html-reference", action="store_true", help="Include a second HTML deployment with native row layout disabled")
    parser.add_argument("--matched-pages", action="store_true", help="Use embedded Archivo and 20 items per page")
    args = parser.parse_args()
    font = None
    if args.matched_pages:
        if not args.engines or set(args.engines) - {"forme", "pressjet-wasm", "pressjet-html"}:
            parser.error("--matched-pages requires explicit Forme or Pressjet HTML engines")
        path = Path(__file__).resolve().parents[1] / "crates/pressjet-engine/fonts/Archivo_400Regular.ttf"
        font = base64.b64encode(path.read_bytes()).decode()
    if args.html_reference and not args.both_inputs:
        parser.error("--html-reference requires --both-inputs")
    if args.warmups < 1 or args.samples < 1 or min(args.rows) < 1:
        parser.error("warmups, samples and row counts must be positive")
    if args.save_examples:
        args.save_examples.mkdir(parents=True, exist_ok=True)
    hosts = {}
    groups = {}
    records = []
    services = dict(SERVICES)
    if args.engines and "forme" in args.engines:
        services["forme"] = ("pj-bench-forme", 8080)
    if args.engines and "pressjet-wasm" in args.engines:
        services["pressjet-wasm"] = ("pj-bench-wasm", 8080)
    if args.both_inputs:
        # /v1/html compiles HTML in the API itself; the isolated worker serves only engine: "reference".
        services["pressjet-html"] = ("pj-bench-native", 8080)
    if args.pressjet_baseline:
        services["pressjet-baseline-json"] = (args.pressjet_baseline, 8080)
        if args.both_inputs:
            services["pressjet-baseline-html"] = (args.pressjet_baseline, 8080)
    if args.html_reference:
        services["pressjet-html-reference"] = ("pj-bench-html-reference-api", 8080)
    if args.engines:
        unknown = set(args.engines) - set(services)
        if unknown:
            parser.error(f"unknown engines: {', '.join(sorted(unknown))}")
        services = {name: target for name, target in services.items() if name in args.engines}
    for name, (container, port) in services.items():
        host = subprocess.check_output(
            ["docker", "inspect", "-f", '{{(index .NetworkSettings.Networks "pj-invoice-bench").IPAddress}}', container],
            text=True,
        ).strip()
        deadline = time.monotonic() + 60
        while True:
            try:
                with socket.create_connection((host, port), timeout=2):
                    break
            except OSError:
                if time.monotonic() >= deadline:
                    raise RuntimeError(f"{name} did not start") from None
                time.sleep(0.5)
        hosts[name] = (host, port)
        if args.resource_csv:
            groups[name] = [container_group(container)]
            if name == "pressjet-html-reference":
                groups[name].append(container_group("pj-bench-html-reference-worker"))
    for rows in args.rows:
        samples = {name: [] for name in hosts}
        sizes = {name: [] for name in hosts}
        quality = {}
        for iteration in range(args.samples + args.warmups):
            html_source = None
            reference_pair = {}
            if args.matched_pages:
                html_source = matched_invoice(rows)
            elif args.html_reference or "forme" in hosts or "pressjet-baseline-html" in hosts:
                html_source = gotenberg_html(rows).replace("</head>", CSS_FOOTER + "</head>")
            names = list(hosts)
            offset = iteration % len(names)
            for name in names[offset:] + names[:offset]:
                sample = Sample(*groups[name]) if args.resource_csv and iteration >= args.warmups else None
                pdf, ms = render(name, *hosts[name], rows, sample, html_source, font)
                if args.html_reference and name in ("pressjet-html", "pressjet-html-reference"):
                    reference_pair[name] = pdf
                pages, footer = validate(pdf, rows, args.matched_pages)
                if (args.matched_pages or args.pressjet_baseline) and not footer:
                    raise ValueError("missing page footer")
                if iteration == 0:
                    quality[name] = (pages, footer)
                    if args.save_examples:
                        (args.save_examples / f"{name}-{rows}.pdf").write_bytes(pdf)
                elif iteration >= args.warmups:
                    if (pages, footer) != quality[name]:
                        raise ValueError(f"inconsistent pagination for {name}")
                    samples[name].append(ms)
                    sizes[name].append(len(pdf))
                    if sample is not None:
                        records.append({
                            "engine": name, "rows": rows, "round": iteration - args.warmups + 1, "pages": pages,
                            "page_footers": footer, "pdf_bytes": len(pdf), "latency_ms": ms,
                            **sample.metrics(),
                        })
            if args.html_reference and reference_pair["pressjet-html"] != reference_pair["pressjet-html-reference"]:
                raise ValueError(f"HTML PDF bytes differ at {rows} rows in round {iteration}")
        for name, values in samples.items():
            pages, footer = quality[name]
            report = {
                "engine": name, "rows": rows, "pages": pages, "page_footers": footer,
                "median_pdf_kib": round(statistics.median(sizes[name]) / 1024, 1),
                "samples_ms": values, "median_ms": round(statistics.median(values), 2),
            }
            print(json.dumps(report), flush=True)

    if args.resource_csv:
        with args.resource_csv.open("w", newline="") as output:
            writer = csv.DictWriter(output, fieldnames=records[0].keys(), lineterminator="\n")
            writer.writeheader()
            writer.writerows(records)


if __name__ == "__main__":
    main()
