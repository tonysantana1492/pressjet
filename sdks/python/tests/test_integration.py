"""Every operation against a real server; set PRESSJET_TEST_URL and PRESSJET_TEST_API_KEY."""

import asyncio
import base64
import hashlib
import json
import os
import re
import subprocess
from collections.abc import Iterator
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

import pytest
from conftest import load_fixture
from test_conformance import build_invoice, fixture_logo

from pressjet import APIError, AsyncClient, Client, DiagnosticCode, ErrorCode, document, page, text

URL = os.environ.get("PRESSJET_TEST_URL")
KEY = os.environ.get("PRESSJET_TEST_API_KEY")

pytestmark = pytest.mark.skipif(
    not (URL and KEY), reason="PRESSJET_TEST_URL and PRESSJET_TEST_API_KEY are not set"
)

PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"


@pytest.fixture(scope="module")
def client() -> Iterator[Client]:
    with Client(api_key=KEY, base_url=URL) as pressjet:
        yield pressjet


@pytest.fixture(scope="module")
def invoice() -> Any:
    return build_invoice(fixture_logo(load_fixture("invoice.document.json")))


@pytest.fixture(scope="module")
def invoice_pdf(client: Client, invoice: Any) -> bytes:
    return client.generate(invoice)


def test_health(client: Client) -> None:
    health = client.health()
    assert health["status"] == "ok"
    assert isinstance(health["version"], str)


def test_info(client: Client) -> None:
    info = client.info()
    assert info["name"] == "pressjet"
    assert "generate" in info["operations"]
    assert "verify" in info["operations"]
    assert info["verificationKey"] is None or isinstance(info["verificationKey"], str)


def test_generate(invoice_pdf: bytes) -> None:
    assert invoice_pdf.startswith(b"%PDF-")


def test_preview(client: Client, invoice: Any) -> None:
    preview = client.preview(invoice, {"scale": 0.5})
    assert preview.pdf.startswith(b"%PDF-")
    assert preview.total_pages == 2
    assert [p.page_number for p in preview.pages] == [1, 2]
    assert all(p.png.startswith(PNG_SIGNATURE) and p.width > 0 for p in preview.pages)


def test_check(client: Client, invoice: Any) -> None:
    assert client.check(invoice).ok
    report = client.check(load_fixture("defects.document.json"))
    expected = load_fixture("defects.report.json")
    assert report.ok is expected["ok"]
    assert report.page_count == expected["pageCount"]
    assert [(d.code, d.severity, d.pointer, d.page) for d in report.diagnostics] == [
        (d["code"], d["severity"], d["pointer"], d.get("page")) for d in expected["diagnostics"]
    ]
    assert report.dropped == 0


def source_digest(layout: Any) -> str:
    """The digest a verification code carries (docs/verification.md): SHA-256 of the document
    with sorted keys and without its ``verification`` property, first 16 bytes, base64url."""
    unstamped = {**layout, "properties": dict(layout["properties"])}
    unstamped["properties"].pop("verification", None)
    canonical = json.dumps(unstamped, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    digest = hashlib.sha256(canonical.encode()).digest()[:16]
    return base64.urlsafe_b64encode(digest).decode("ascii").rstrip("=")


def test_barcodes_and_verification_render(client: Client) -> None:
    lease = load_fixture("verified.document.json")
    assert client.generate(lease).startswith(b"%PDF-")
    report = client.check(lease)
    assert report.ok
    assert report.page_count == 1
    assert not [
        d
        for d in report.diagnostics
        if d.code in (DiagnosticCode.BARCODE_TOO_SMALL, DiagnosticCode.BARCODE_COVERED)
    ]


def test_verify(client: Client) -> None:
    lease = load_fixture("verified.document.json")
    digest = source_digest(lease)
    text_code = f"PJV1:OH-2026-0417:{digest}:1/1"
    url_code = f"https://verify.example/check?id=OH-2026-0417&v=1&d={digest}&p=1/1"
    for code in (text_code, url_code):
        result = client.verify(code, layout=lease)
        assert result.valid, result
        assert (result.id, result.digest, result.page, result.total_pages) == (
            "OH-2026-0417",
            digest,
            1,
            1,
        )
        assert result.signature == "absent"
        assert result.document_matches is True
    changed = json.loads(json.dumps(lease).replace("first day", "second day"))
    altered = client.verify(text_code, layout=changed)
    assert altered.valid is False and altered.document_matches is False
    unsigned = client.verify(text_code, public_key=base64.urlsafe_b64encode(bytes(32)).decode())
    assert unsigned.valid and unsigned.signature == "absent" and unsigned.document_matches is None
    assert client.verify(f"PJV1:OH-2026-0417:{digest}:2/1").valid is False
    refused = client.verify("not a code")
    assert refused.valid is False and refused.reason


def test_html_with_verification(client: Client) -> None:
    pdf = client.html("<p>Invoice 42</p>", {"verification": {"id": "INV-42", "caption": False}})
    assert pdf.startswith(b"%PDF-")


def test_draw(client: Client, invoice_pdf: bytes) -> None:
    flow = load_fixture("terms.flow.json")
    drawn = client.draw(flow)
    assert drawn.startswith(b"%PDF-")
    with_appendix = client.draw(flow, append_pdfs=[invoice_pdf])
    assert client.rasterize(with_appendix, {"scale": 0.2}).total_pages == 4


def test_overlay(client: Client, invoice_pdf: bytes) -> None:
    marked = client.overlay(
        invoice_pdf,
        [
            {
                "pages": "all",
                "width": 300,
                "height": 80,
                "content": {
                    "type": "text",
                    "properties": {"style": {"fontSize": 48}},
                    "children": ["VOIDED"],
                },
            }
        ],
    )
    assert marked.startswith(b"%PDF-")


def test_merge(client: Client, invoice_pdf: bytes) -> None:
    merged = client.merge([invoice_pdf, invoice_pdf])
    assert client.rasterize(merged, {"scale": 0.2, "maximumPages": 1}).total_pages == 4


def test_rasterize(client: Client, invoice_pdf: bytes) -> None:
    raster = client.rasterize(invoice_pdf, {"scale": 0.5, "maximumPages": 1})
    assert raster.total_pages == 2
    assert len(raster.pages) == 1
    assert raster.pages[0].png.startswith(PNG_SIGNATURE)


def test_sign(client: Client, invoice_pdf: bytes, tmp_path: Path) -> None:
    signed = client.sign(
        invoice_pdf,
        name="Pressjet SDK test",
        reason="Integration test",
        signing_time=datetime.now(UTC),
    )
    assert signed.startswith(b"%PDF-")
    match = re.search(rb"/ByteRange\[0 (\d+) (\d+) (\d+)\s*\]", signed)
    assert match is not None
    start, end, tail = (int(n) for n in match.groups())
    assert end + tail == len(signed)
    assert signed[start : start + 1] == b"<" and signed[end - 1 : end] == b">"
    (tmp_path / "cms.der").write_bytes(bytes.fromhex(signed[start + 1 : end - 1].decode("ascii")))
    (tmp_path / "content").write_bytes(signed[:start] + signed[end:])
    subprocess.run(
        [
            "openssl",
            "cms",
            "-verify",
            "-binary",
            "-inform",
            "DER",
            "-in",
            "cms.der",
            "-content",
            "content",
            "-noverify",
            "-out",
            "verified",
        ],
        cwd=tmp_path,
        check=True,
        capture_output=True,
    )
    assert (tmp_path / "verified").read_bytes() == (tmp_path / "content").read_bytes()


def test_invalid_document_names_a_json_pointer(client: Client) -> None:
    unknown_style: Any = {"color": "red", "unknownKey": 1}
    broken = document(page(text("Hello", style=unknown_style)))
    with pytest.raises(APIError) as caught:
        client.generate(broken)
    error = caught.value
    assert error.code == ErrorCode.INVALID_DOCUMENT
    assert 400 <= error.status < 500
    assert error.detail is not None and "/children/" in error.detail
    assert error.request_id


def test_unauthorized() -> None:
    wrong = Client(api_key="pj_sk_wrong", base_url=URL, max_retries=0)
    with pytest.raises(APIError) as caught:
        wrong.generate(document(page(text("Hello"))))
    assert caught.value.code == ErrorCode.UNAUTHORIZED
    assert caught.value.status == 401


def test_async_verify() -> None:
    async def run() -> bool:
        async with AsyncClient(api_key=KEY, base_url=URL) as client:
            return (await client.verify("not a code")).valid

    assert asyncio.run(run()) is False


def test_async_generate(invoice: Any) -> None:
    async def run() -> bytes:
        async with AsyncClient(api_key=KEY, base_url=URL) as client:
            return await client.generate(invoice)

    assert asyncio.run(run()).startswith(b"%PDF-")


def test_signing_prepare_open_and_view(client: Client, invoice_pdf: bytes) -> None:
    if "signing" not in client.info()["operations"]:
        pytest.skip("the server does not list signing")
    signing = client.signing
    revision = signing.prepare_pdf(
        invoice_pdf,
        [
            {
                "role": "cliente",
                "mark": "signature",
                "page": 1,
                "x": 72,
                "y": 600,
                "width": 180,
                "height": 48,
            }
        ],
    )
    opened = signing.open(revision, ["ana@example.test"])
    tokens = [e["token"] for e in opened.effects if e["kind"] == "invite" and "token" in e]
    assert len(tokens) == 1
    view = signing.view(opened.envelope, tokens[0])
    assert view["status"] == "open"
    assert view["role"] == "cliente"


def test_stored_document_round_trip(client: Client, invoice: Any) -> None:
    try:
        stored = client.documents.generate(invoice, metadata={"customer": "acme"})
    except APIError as error:
        if error.code == ErrorCode.STORAGE_UNAVAILABLE:
            pytest.skip("the server has no database for documents")
        raise
    assert re.fullmatch(r"doc_[0-9a-f]{32}", stored.id)
    assert stored.metadata == {"customer": "acme"}
    assert client.documents.get(stored.id) == stored
    pdf = client.documents.pdf(stored.id)
    assert len(pdf) == stored.bytes
    assert hashlib.sha256(pdf).hexdigest() == stored.sha256
    client.documents.delete(stored.id)
    with pytest.raises(APIError) as gone:
        client.documents.get(stored.id)
    assert (gone.value.status, gone.value.code) == (404, ErrorCode.NOT_FOUND)
