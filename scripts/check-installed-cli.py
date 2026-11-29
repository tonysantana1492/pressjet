"""Exercise the release CLI and its native HTML endpoint with the same fixture."""
import json
import os
import re
import signal
import socket
import subprocess
import sys
import time
from contextlib import suppress
from pathlib import Path
from urllib.error import URLError
from urllib.request import Request, urlopen

binary, version = sys.argv[1:]
invoice = """<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>Release invoice</title>
<style>@page { size: A4; margin: 16mm; } td, th { padding: 4pt; }</style></head>
<body><h1>Release invoice</h1><table>
<thead><tr><th>Item</th><th>Amount</th></tr></thead>
<tbody><tr><td>Print services</td><td>42.00</td></tr></tbody>
</table></body></html>"""

def check_pdf(path: Path) -> None:
    if not path.read_bytes().startswith(b"%PDF-"):
        raise RuntimeError(f"Invalid PDF at {path}")
    text = subprocess.check_output(["pdftotext", str(path), "-"], text=True)
    for expected in ("Release invoice", "Print services", "42.00"):
        if expected not in text:
            raise RuntimeError(f"{path} is missing {expected!r}")

reported_version = subprocess.check_output([binary, "--version"], text=True).strip()
if reported_version != f"pressjet {version}":
    sys.exit(f"Unexpected installed version: {reported_version}")

examples = Path(__file__).resolve().parents[1] / "docs/agents/examples"
inputs = [examples / "invoice.template.json", examples / "invoice.data.json"]
template_report = json.loads(subprocess.check_output([binary, "template", "check", *inputs]))
if template_report != {"ok": True, "pageCount": 2, "diagnostics": [], "omitted": 0}:
    sys.exit(f"Template invoice failed the layout check: {template_report}")
subprocess.run([binary, "template", "render", *inputs, "native-template.pdf"], check=True)
invoice_text = subprocess.check_output(["pdftotext", "-layout", "native-template.pdf", "-"], text=True)
pages = invoice_text.rstrip("\f").split("\f")
data = json.loads(inputs[1].read_text())
rows = re.findall(r"(Inspection \d+)\s+(\$[\d,.]+)", invoice_text)
if (len(pages) != 2 or rows != [(item["description"], item["amount"]) for item in data["items"]]
        or any(f"Page {i} of 2" not in page for i, page in enumerate(pages, 1))
        or f'Total {data["total"]}' not in pages[-1]):
    sys.exit("Template invoice PDF has incorrect pages, items, amounts or total")

Path("invoice.html").write_text(invoice)
report = subprocess.check_output([binary, "check", "invoice.html", "--json"], text=True)
if not json.loads(report)["ok"]:
    sys.exit(f"Invoice failed the layout check: {report}")
subprocess.run([binary, "render", "invoice.html", "--quiet", "-o", "cli.pdf"], check=True)
check_pdf(Path("cli.pdf"))

with socket.socket() as listener:
    listener.bind(("127.0.0.1", 0))
    port = listener.getsockname()[1]
endpoint = f"http://127.0.0.1:{port}"
key = "pj_sk_test_0123456789abcdef0123456789abcdef"
env = dict(
    os.environ, PRESSJET_HOST="127.0.0.1", PRESSJET_PORT=str(port), PRESSJET_API_KEY=key,
    PRESSJET_WORKERS="1",
)
# The HTTP check exercises the executable's default native route without the reference service.
env.pop("PRESSJET_HTML_SOCKET", None)
# For npm, the wrapper spawns the server. Start both in a process group so cleanup stops both.
with subprocess.Popen([binary, "serve"], env=env, start_new_session=True) as server:
    try:
        for _ in range(100):
            try:
                with urlopen(f"{endpoint}/health", timeout=1):
                    break
            except URLError:
                if server.poll() is not None:
                    raise RuntimeError("The packaged HTTP server exited")
                time.sleep(0.1)
        else:
            raise RuntimeError("The packaged HTTP server did not become healthy")
        request = Request(
            f"{endpoint}/v1/html",
            data=json.dumps({"version": 1, "html": invoice}).encode(),
            headers={"Content-Type": "application/json", "Authorization": f"Bearer {key}"},
        )
        with urlopen(request, timeout=10) as response:
            if response.headers["X-Pressjet-Engine"] != "native":
                raise RuntimeError("The HTML endpoint did not use the native engine")
            Path("http.pdf").write_bytes(response.read())
        check_pdf(Path("http.pdf"))
    finally:
        with suppress(ProcessLookupError):
            os.killpg(server.pid, signal.SIGTERM)

print(f"{reported_version}: two-page template, local HTML and native HTTP invoices verified")
