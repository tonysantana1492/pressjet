"""Exercise a running HTML-enabled server. Set PRESSJET_TEST_URL and PRESSJET_TEST_API_KEY.

The acceptance deployment enables a 256 KiB HTML limit and disables caching.
Poppler checks page contents and repeated headers. Pass a directory for the PDF/UA samples.
"""

import base64
import concurrent.futures
import json
import os
import re
from pathlib import Path
import subprocess
import sys
import time
from urllib.error import HTTPError
from urllib.request import Request, urlopen


def post(payload, *, authenticated=True, engine="reference"):
    """Posts to /v1/html; the reference service unless engine is "native"."""
    if engine == "reference":
        payload = {**payload, "engine": "reference"}
    headers = {"Content-Type": "application/json"}
    if authenticated:
        headers["Authorization"] = "Bearer " + os.environ["PRESSJET_TEST_API_KEY"]
    request = Request(
        os.environ["PRESSJET_TEST_URL"] + "/v1/html",
        json.dumps(payload).encode(),
        headers,
    )
    try:
        with urlopen(request, timeout=40) as res:
            assert res.headers.get("X-Pressjet-Engine") == engine, res.headers
            return res.status, res.read()
    except HTTPError as error:
        return error.code, error.read()


def pdf(source, engine="reference", **options):
    status, body = post({"version": 1, "html": source, **options}, engine=engine)
    assert status == 200 and body.startswith(b"%PDF-"), (status, body[:180])
    return body


def public_templates(engine="reference"):
    refs = Path(__file__).resolve().parents[2] / "experiments/html-invoices/references"
    for family, image_url, image_file, total in [
        (
            "sparksuite",
            "https://sparksuite.github.io/simple-html-invoice-template/images/logo.png",
            "logo.png",
            "$385.00",
        ),
        (
            "anvil",
            "https://github.com/anvilco/html-pdf-invoice-template/raw/main/img/heart.png",
            "heart.png",
            "$105.00",
        ),
    ]:
        folder = refs / family
        options = {
            "images": {
                image_url: base64.b64encode((folder / image_file).read_bytes()).decode()
            }
        }
        if family == "anvil":
            options["omitImages"] = [
                "https://app.useanvil.com/img/email-logo-black.png"
            ]
            options["stylesheets"] = [
                (folder / name).read_text()
                for name in ("invoice.css", "invoice-pdf.css", "page-margins.css")
            ]
        data = pdf((folder / "invoice.html").read_text(), engine, **options)
        assert (
            total
            in subprocess.check_output(["pdftotext", "-", "-"], input=data).decode()
        ), family


def native(out):
    """The default engine compiles HTML to the native tree: the same templates render, the
    accessible invoice and the list sample are tagged by the engine, and refusals arrive all at
    once."""
    public_templates("native")
    source = Path(__file__).with_name("invoice.ua.html").read_text()
    data = pdf(source, "native", profile="pdf-ua-1", fontFamily="Archivo", created="2026-11-01")
    (out / "invoice.native.ua.pdf").write_bytes(data)
    lists = Path(__file__).with_name("lists.ua.html").read_text()
    (out / "lists.native.ua.pdf").write_bytes(pdf(lists, "native", profile="pdf-ua-1"))
    status, body = post({"version": 1, "html": "<p><img src='a.png'><img src='b.png'></p>"}, engine="native")
    assert status == 422 and "missing_resource" in json.loads(body)["detail"], body
    status, body = post({"version": 1, "html": "<p>x</p>", "extra": 1}, engine="native")
    assert status == 400, body


def main():
    public_templates()
    out = Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    source = Path(__file__).with_name("invoice.ua.html").read_text()
    assert post({"version": 1, "html": source}, authenticated=False)[0] == 401
    for payload, code in [
        ({"version": 1, "html": source, "extra": True}, "invalid_request"),
        (
            {"version": 1, "html": "<p>\U0010ffff</p>", "fontFamily": "Archivo"},
            "invalid_document",
        ),
        ({"version": 1, "html": " " * 262145}, "limit_exceeded"),
        (
            {
                "version": 1,
                "html": '<html lang="en"><title>Invoice</title><table><tr><td>5</td></tr></table>',
                "profile": "pdf-ua-1",
            },
            "invalid_document",
        ),
        (
            {"version": 1, "html": "<p>Invoice</p>", "profile": "pdf-ua-1"},
            "invalid_document",
        ),
        ({"version": 1, "html": '<img src="unattached.png">'}, "invalid_document"),
        ({"version": 1, "html": source, "images": {"x": "!"}}, "invalid_request"),
        (
            {"version": 1, "html": source, "fontFamily": "Unavailable"},
            "invalid_document",
        ),
    ]:
        status, body = post(payload)
        assert status in (400, 422) and json.loads(body)["code"] == code, (status, body)

    logo = (
        Path(__file__).resolve().parents[2]
        / "experiments/html-invoices/references/sparksuite/logo.png"
    )
    encoded = base64.b64encode(logo.read_bytes()).decode()
    for alternative in ["", "Company logo"]:
        illustrated = source.replace(
            "<h1>", f'<img src="logo" alt="{alternative}" width="20"><h1>', 1
        )
        data = pdf(illustrated, profile="pdf-ua-1", images={"logo": encoded})
        tags = subprocess.check_output(["pdfinfo", "-struct", "-"], input=data).decode()
        assert ("Figure" in tags) == bool(alternative)

    def invoice(count):
        rows = "".join(
            f"<tr><td>Café {i:04}</td><td>1.00 USD</td></tr>" for i in range(count)
        )
        return (
            source[: source.index("<tbody>") + 7]
            + rows
            + source[source.index("</tbody>") :]
        ).replace("100.00 USD", f"{count}.00 USD")

    accessible = out / "invoice.ua.pdf"
    accessible.write_bytes(pdf(invoice(70), profile="pdf-ua-1", fontFamily="Archivo"))
    structure = subprocess.check_output(
        ["pdfinfo", "-struct-text", accessible]
    ).decode()
    assert structure.count("Table (block)") == 1 and structure.count('"Service"') == 1
    assert re.findall(r'"Café (\d{4})"', structure) == [f"{i:04}" for i in range(70)]
    columns = re.findall(r"TH <([^>]+)>", structure)
    assert len(columns) == 2 and structure.count(f"/Headers [({columns[1]})]") == 70
    assert '"70.00 USD"' in structure

    large = invoice(500)
    assert len(large.encode()) > 16384
    result = pdf(large)
    pages = (
        subprocess.check_output(["pdftotext", "-layout", "-", "-"], input=result)
        .decode()
        .split("\f")
    )
    pages = [page for page in pages if page.strip()]
    assert len(pages) > 1 and all(
        "Service" in page for page in pages if "Café " in page
    )
    text = "".join(pages)
    assert (
        all(text.count(f"Café {i:04}") == 1 for i in range(500))
        and "500.00 USD" in pages[-1]
    )
    started = time.monotonic()
    with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
        sizes = list(pool.map(lambda i: len(pdf(f"<p>Receipt {i}</p>")), range(16)))
    native(out)
    print(
        f"500 unique items on {len(pages)} pages; 16 PDFs at concurrency 2 in {time.monotonic() - started:.2f}s ({sum(sizes)} bytes)"
    )


if __name__ == "__main__":
    main()
