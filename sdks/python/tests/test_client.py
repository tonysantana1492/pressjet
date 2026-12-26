"""Client behavior against a local fake server: requests, retries, problems and limits."""

import asyncio
import base64
import json
import socket
import time
from datetime import UTC, datetime, timedelta, timezone

import pytest
from conftest import FakeServer, Reply, problem

import pressjet
from pressjet import (
    Anchor,
    APIError,
    AsyncClient,
    CheckedPage,
    Client,
    Diagnostic,
    DiagnosticCode,
    ErrorCode,
    OverlayMark,
    PressjetConnectionError,
    PressjetError,
    PressjetTimeoutError,
    ResponseTooLargeError,
    TextEdit,
    document,
    page,
    text,
)

HELLO = document(page(text("Hello")))
PDF = b"%PDF-1.7 fake"


def client_for(server: FakeServer, **options: object) -> Client:
    return Client(api_key="pj_sk_unit", base_url=server.url + "/", **options)  # type: ignore[arg-type]


def png_page(number: int) -> dict[str, object]:
    return {
        "pageNumber": number,
        "width": 10,
        "height": 20,
        "dataUrl": "data:image/png;base64," + base64.b64encode(b"png%d" % number).decode(),
    }


def test_generate_sends_the_request_and_returns_bytes(server: FakeServer) -> None:
    server.reply(Reply(200, PDF, {"Content-Type": "application/pdf"}))
    with client_for(server, headers={"X-Extra": "client"}) as client:
        assert client.generate(HELLO, headers={"X-Call": "call"}) == PDF
    [request] = server.received
    assert request.method == "POST"
    assert request.path == "/v1/generate"
    assert request.json() == {"version": 1, "layout": HELLO}
    assert request.headers["authorization"] == "Bearer pj_sk_unit"
    assert request.headers["content-type"] == "application/json"
    assert request.headers["user-agent"] == f"pressjet-python/{pressjet.__version__}"
    assert request.headers["x-extra"] == "client"
    assert request.headers["x-call"] == "call"
    assert len(request.headers["x-request-id"]) == 32


def test_html_encodes_image_attachments(server: FakeServer) -> None:
    server.reply(Reply(200, PDF))
    with client_for(server) as client:
        assert client.html("<p>Hi</p>", {"images": {"logo": b"abc"}}) == PDF
    [request] = server.received
    assert request.path == "/v1/html"
    assert request.json() == {"version": 1, "html": "<p>Hi</p>", "images": {"logo": "YWJj"}}


def test_html_multipart_sends_raw_images(server: FakeServer) -> None:
    server.reply(Reply(200, PDF))
    with client_for(server) as client:
        assert (
            client.html_multipart("<img src='photos/logo.jpg'>", {"photos/logo.jpg": b"\x00\xff"})
            == PDF
        )
    [request] = server.received
    assert request.path == "/v1/html"
    assert request.headers["content-type"].startswith("multipart/form-data; boundary=")
    assert b'"version":1' in request.body
    assert b'name="photos/logo.jpg"; filename="image"' in request.body
    assert b"\r\n\x00\xff\r\n" in request.body


def test_environment_fallbacks(server: FakeServer, monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setenv("PRESSJET_API_KEY", "pj_sk_env")
    monkeypatch.setenv("PRESSJET_URL", server.url)
    server.reply(Reply(200, b'{"status":"ok","version":"0.1.0"}'))
    client = Client()
    assert client.base_url == server.url
    assert client.health() == {"status": "ok", "version": "0.1.0"}
    assert server.received[0].headers["authorization"] == "Bearer pj_sk_env"
    assert server.received[0].path == "/health"


def test_default_base_url(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.delenv("PRESSJET_URL", raising=False)
    assert Client().base_url == "http://localhost:8080"


def test_preview_decodes_pdf_and_page_images(server: FakeServer) -> None:
    answer = {
        "pdfBase64": base64.b64encode(PDF).decode(),
        "totalPages": 2,
        "pages": [png_page(1), png_page(2)],
    }
    server.reply(Reply(200, json.dumps(answer).encode()))
    preview = client_for(server).preview(HELLO, {"scale": 2})
    assert preview.pdf == PDF
    assert preview.total_pages == 2
    assert [p.png for p in preview.pages] == [b"png1", b"png2"]
    assert (preview.pages[0].page_number, preview.pages[0].width, preview.pages[0].height) == (
        1,
        10,
        20,
    )
    assert server.received[0].json()["options"] == {"scale": 2}


def test_check_reads_a_layout_report_and_sends_the_document_as_it_is(server: FakeServer) -> None:
    answer = {
        "ok": False,
        "pageCount": 1,
        "pages": [{"number": 1, "width": 595.3, "height": 841.9, "filled": 0.4}],
        "diagnostics": [
            {
                "code": "missing_glyph",
                "severity": "error",
                "pointer": "/children/0/children/2",
                "page": 1,
                "message": "1 character(s) have no glyph",
                "fix": "Replace them.",
                "characters": ["U+4E2D"],
                "count": 1,
            },
            {
                "code": "outside_page",
                "severity": "error",
                "pointer": "/children/0/children/3",
                "page": 1,
                "message": "past the right edge",
                "fix": "Make it fit.",
                "overflow": {"right": 12.5},
            },
            {
                "code": "cramped_lines",
                "severity": "error",
                "pointer": "/children/0/children/4",
                "message": "lines overlap",
                "fix": "Remove it.",
                "lineHeight": 13,
                "fontSize": 22,
            },
        ],
        "dropped": 3,
    }
    server.reply(Reply(200, json.dumps(answer).encode()))
    loose = {"type": "document", "children": []}
    report = client_for(server).check(loose)
    assert server.received[0].path == "/v1/check"
    assert server.received[0].json() == {"version": 1, "layout": loose}
    assert (report.ok, report.page_count, report.dropped) == (False, 1, 3)
    assert report.pages == [CheckedPage(number=1, width=595.3, height=841.9, filled=0.4)]
    glyph, outside, cramped = report.diagnostics
    assert glyph == Diagnostic(
        code="missing_glyph",
        severity="error",
        pointer="/children/0/children/2",
        message="1 character(s) have no glyph",
        fix="Replace them.",
        page=1,
        characters=["U+4E2D"],
        count=1,
    )
    assert glyph.code == DiagnosticCode.MISSING_GLYPH
    assert outside.overflow == {"right": 12.5}
    assert (cramped.page, cramped.line_height, cramped.font_size) == (None, 13.0, 22.0)
    assert len(report.errors) == 3


def test_check_refuses_an_answer_that_is_not_a_layout_report(server: FakeServer) -> None:
    server.reply(Reply(200, b'{"ok":"yes","pageCount":0,"pages":[],"diagnostics":[]}'))
    with pytest.raises(PressjetError, match="not a layout report"):
        client_for(server).check(HELLO)


def test_preview_options_default_to_an_empty_object(server: FakeServer) -> None:
    server.reply(Reply(200, json.dumps({"pdfBase64": "", "totalPages": 1, "pages": []}).encode()))
    client_for(server).preview(HELLO)
    assert server.received[0].json()["options"] == {}


def test_binary_inputs_are_base64_and_strings_pass_through(server: FakeServer) -> None:
    server.reply(Reply(200, PDF), Reply(200, PDF), Reply(200, b'{"totalPages":1,"pages":[]}'))
    client = client_for(server)
    client.merge([b"\x00\x01", "data:application/pdf;base64,AAA="])
    client.draw({"commands": []}, append_pdfs=[b"\xff"])
    raster = client.rasterize(b"img", {"mimeType": "image/png"})
    merge, draw, rasterize = (r.json() for r in server.received)
    assert merge == {"version": 1, "pdfs": ["AAE=", "data:application/pdf;base64,AAA="]}
    assert draw == {"version": 1, "flow": {"commands": []}, "appendPdfs": ["/w=="]}
    assert rasterize == {"version": 1, "bytes": "aW1n", "options": {"mimeType": "image/png"}}
    assert raster.total_pages == 1


def test_overlay_sends_the_pdf_marks_and_fonts(server: FakeServer) -> None:
    server.reply(Reply(200, PDF))
    mark: OverlayMark = {
        "pages": "all",
        "width": 300,
        "height": 80,
        "content": {"type": "text", "properties": {}, "children": ["VOIDED"]},
    }
    client_for(server).overlay(b"pdf", [mark], fonts=[{"family": "Brand", "src": b"\x04"}])
    assert server.received[0].path == "/v1/overlay"
    assert server.received[0].json() == {
        "version": 1,
        "pdf": "cGRm",
        "marks": [mark],
        "fonts": [{"family": "Brand", "src": "BA=="}],
    }


def test_draw_omits_append_pdfs_when_unset(server: FakeServer) -> None:
    server.reply(Reply(200, PDF))
    client_for(server).draw({"commands": []})
    assert "appendPdfs" not in server.received[0].json()


def test_sign_sends_rfc3339_in_utc(server: FakeServer) -> None:
    server.reply(Reply(200, PDF))
    moment = datetime(2026, 1, 2, 5, 4, 5, tzinfo=timezone(timedelta(hours=2)))
    client_for(server).sign(b"pdf", name="Ana", reason="Approval", signing_time=moment)
    assert server.received[0].json() == {
        "version": 1,
        "pdf": "cGRm",
        "signature": {"name": "Ana", "reason": "Approval", "signingTime": "2026-01-02T03:04:05Z"},
    }


def test_sign_omits_signing_time_when_unset(server: FakeServer) -> None:
    server.reply(Reply(200, PDF))
    client_for(server).sign(b"pdf", name="Ana", reason="Approval")
    assert server.received[0].json()["signature"] == {"name": "Ana", "reason": "Approval"}


def test_async_sign_omits_signing_time_when_unset(server: FakeServer) -> None:
    server.reply(Reply(200, PDF))

    async def run() -> bytes:
        async with AsyncClient(api_key="k", base_url=server.url) as client:
            return await client.sign(b"pdf", name="Ana", reason="Approval")

    assert asyncio.run(run()) == PDF
    assert "signingTime" not in server.received[0].json()["signature"]


def test_sign_sends_pades_options(server: FakeServer) -> None:
    server.reply(Reply(200, PDF))
    moment = datetime(2026, 1, 2, 3, 4, 5, tzinfo=UTC)
    client_for(server).sign(
        b"pdf",
        name="Ana",
        reason="Approval",
        signing_time=moment,
        certify=2,
        level="B-LTA",
        field="Buyer",
        visible={"page": 1, "rect": (72, 72, 272, 132), "lines": ["Ana"]},
        lock={"action": "include", "fields": ["Total"]},
        digest="SHA-384",
        rsa_padding="pss",
    )
    assert server.received[0].json()["signature"] == {
        "name": "Ana",
        "reason": "Approval",
        "signingTime": "2026-01-02T03:04:05Z",
        "certify": 2,
        "level": "B-LTA",
        "field": "Buyer",
        "visible": {"page": 1, "rect": [72, 72, 272, 132], "lines": ["Ana"]},
        "lock": {"action": "include", "fields": ["Total"]},
        "digest": "SHA-384",
        "rsaPadding": "pss",
    }
    with pytest.raises(ValueError, match="certify"):
        client_for(server).sign(b"pdf", name="a", reason="b", signing_time=moment, certify=4)


def test_validate_signatures_and_encrypt(server: FakeServer) -> None:
    report = {"valid": True, "validationTime": "2026-01-02T03:04:05Z", "signatures": []}
    server.reply(Reply(200, json.dumps(report).encode()))
    server.reply(Reply(200, PDF))
    client = client_for(server)
    moment = datetime(2026, 1, 2, 3, 4, 5, tzinfo=UTC)
    assert client.validate_signatures(b"pdf", trust_anchors="PEM", validation_time=moment) == report
    assert client.encrypt(b"pdf", owner_password="owner", permissions=["print"]) == PDF
    assert server.received[0].path == "/v1/validate-signatures"
    assert server.received[0].json() == {
        "version": 1,
        "pdf": "cGRm",
        "trustAnchors": "PEM",
        "validationTime": "2026-01-02T03:04:05Z",
    }
    assert server.received[1].path == "/v1/encrypt"
    assert server.received[1].json() == {
        "version": 1,
        "pdf": "cGRm",
        "encryption": {"ownerPassword": "owner", "permissions": ["print"]},
    }


def test_edit_and_read_text(server: FakeServer) -> None:
    pages = [{"page": 1, "width": 612, "height": 792, "unreadableText": False, "blocks": []}]
    server.reply(Reply(200, PDF))
    server.reply(Reply(200, json.dumps({"version": 1, "pages": pages}).encode()))
    server.reply(Reply(200, json.dumps({"version": 1, "pages": [{}]}).encode()))
    client = client_for(server)
    edits: list[TextEdit] = [{"page": 1, "find": "Draft", "replace": "Final", "all": True}]
    assert client.edit_text(b"pdf", edits, on_missing_glyph="substitute") == PDF
    assert client.read_text(b"pdf", pages=[1]) == pages
    assert server.received[0].path == "/v1/edit-text"
    assert server.received[0].json() == {
        "version": 1,
        "pdf": "cGRm",
        "edits": edits,
        "onMissingGlyph": "substitute",
    }
    assert server.received[1].path == "/v1/read-text"
    assert server.received[1].json() == {"version": 1, "pdf": "cGRm", "options": {"pages": [1]}}
    with pytest.raises(PressjetError, match="without the text"):
        client.read_text(b"pdf")


def test_async_validate_signatures_refuses_a_malformed_report(server: FakeServer) -> None:
    server.reply(Reply(200, json.dumps({"valid": "yes"}).encode()))

    async def run() -> object:
        async with AsyncClient(api_key="k", base_url=server.url) as client:
            return await client.validate_signatures(b"pdf")

    with pytest.raises(PressjetError, match="validation report"):
        asyncio.run(run())


def test_async_overlay(server: FakeServer) -> None:
    server.reply(Reply(200, PDF))
    marks: list[OverlayMark] = [
        {
            "pages": "all",
            "width": 300,
            "height": 80,
            "content": {"type": "text", "properties": {}, "children": ["VOIDED"]},
        }
    ]

    async def run() -> bytes:
        async with AsyncClient(api_key="k", base_url=server.url) as client:
            return await client.overlay(b"pdf", marks)

    assert asyncio.run(run()) == PDF
    assert server.received[0].path == "/v1/overlay"
    assert server.received[0].json() == {"version": 1, "pdf": "cGRm", "marks": marks}


def test_signing_document_error_codes() -> None:
    assert ErrorCode.PDF_ALREADY_SIGNED.value == "pdf_already_signed"
    assert ErrorCode.PDF_HAS_FORM_FIELDS.value == "pdf_has_form_fields"


def test_sign_refuses_naive_datetimes(server: FakeServer) -> None:
    with pytest.raises(ValueError, match="timezone-aware"):
        client_for(server).sign(b"pdf", name="a", reason="b", signing_time=datetime(2026, 1, 1))
    assert server.received == []


def test_problem_answers_become_api_errors(server: FakeServer) -> None:
    server.reply(
        problem(422, "invalid_document", "Invalid document", "/children/0: unknown key", "r-9")
    )
    with pytest.raises(APIError) as caught:
        client_for(server).generate(HELLO)
    error = caught.value
    assert isinstance(error, PressjetError)
    assert (error.status, error.code, error.title) == (422, "invalid_document", "Invalid document")
    assert error.code == ErrorCode.INVALID_DOCUMENT
    assert error.detail == "/children/0: unknown key"
    assert error.request_id == "r-9"
    assert error.retry_after is None
    assert (
        str(error) == "Invalid document: /children/0: unknown key (invalid_document, request r-9)"
    )
    assert len(server.received) == 1


def test_problem_without_detail_message(server: FakeServer) -> None:
    server.reply(problem(401, "unauthorized", "Unauthorized", request_id="r-1"))
    with pytest.raises(APIError, match=r"^Unauthorized \(unauthorized, request r-1\)$"):
        client_for(server).generate(HELLO)


def test_non_problem_answers_get_an_http_code(server: FakeServer) -> None:
    server.reply(Reply(500, b"<html>oops</html>", {"X-Request-Id": "hdr-1"}))
    with pytest.raises(APIError) as caught:
        client_for(server).generate(HELLO)
    assert caught.value.code == "http_500"
    assert caught.value.status == 500
    assert caught.value.title == "Internal Server Error"
    assert caught.value.request_id == "hdr-1"


def test_retries_follow_retry_after(server: FakeServer, sleeps: list[float]) -> None:
    server.reply(
        problem(429, "rate_limited", "Rate limited", headers={"Retry-After": "3"}),
        problem(503, "server_busy", "Busy", headers={"Retry-After": "1"}),
        Reply(200, PDF),
    )
    assert client_for(server).generate(HELLO) == PDF
    assert sleeps == [3.0, 1.0]
    ids = {request.headers["x-request-id"] for request in server.received}
    assert len(ids) == 3


def test_retries_back_off_with_jitter(server: FakeServer, sleeps: list[float]) -> None:
    server.reply(Reply(502, b""), Reply(504, b""), Reply(200, PDF))
    assert client_for(server).generate(HELLO) == PDF
    assert 0.375 <= sleeps[0] <= 0.625
    assert 0.75 <= sleeps[1] <= 1.25


def test_retries_stop_after_max_retries(server: FakeServer, sleeps: list[float]) -> None:
    server.reply(*(problem(503, "server_busy", "Busy") for _ in range(3)), Reply(200, PDF))
    with pytest.raises(APIError) as caught:
        client_for(server, max_retries=2).generate(HELLO)
    assert caught.value.code == "server_busy"
    assert len(server.received) == 3
    assert len(sleeps) == 2


def test_no_retry_for_other_statuses(server: FakeServer, sleeps: list[float]) -> None:
    server.reply(problem(500, "internal_error", "Internal error"), Reply(200, PDF))
    with pytest.raises(APIError):
        client_for(server).generate(HELLO)
    assert len(server.received) == 1
    assert sleeps == []


def test_retry_after_past_the_timeout_fails_at_once(
    server: FakeServer, sleeps: list[float]
) -> None:
    server.reply(problem(429, "rate_limited", "Slow down", headers={"Retry-After": "120"}))
    with pytest.raises(APIError) as caught:
        client_for(server, timeout=5).generate(HELLO)
    assert caught.value.retry_after == 120.0
    assert sleeps == []
    assert len(server.received) == 1


def test_http_date_retry_after(server: FakeServer, sleeps: list[float]) -> None:
    from email.utils import format_datetime

    later = format_datetime(datetime.now(UTC) + timedelta(seconds=30), usegmt=True)
    server.reply(
        problem(503, "server_busy", "Busy", headers={"Retry-After": later}), Reply(200, PDF)
    )
    client_for(server).generate(HELLO)
    assert 25 <= sleeps[0] <= 30


def test_connection_failures_are_retried_then_raised(sleeps: list[float]) -> None:
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        port = probe.getsockname()[1]
    client = Client(base_url=f"http://127.0.0.1:{port}", max_retries=2)
    with pytest.raises(PressjetConnectionError) as caught:
        client.health()
    assert not isinstance(caught.value, PressjetTimeoutError)
    assert caught.value.__cause__ is not None
    assert len(sleeps) == 2


@pytest.mark.parametrize("status", [200, 503])
def test_partial_response_reads_obey_the_call_deadline(server: FakeServer, status: int) -> None:
    server.reply(Reply(status, b"12345678901234567890", chunk_interval=0.08))
    started = time.monotonic()
    with pytest.raises(PressjetTimeoutError):
        client_for(server).generate(HELLO, timeout=0.25)
    # A buffered read without an absolute deadline takes over 1.5 seconds here.
    assert time.monotonic() - started < 1.0
    assert len(server.received) == 1


def test_timeout_bounds_the_call(server: FakeServer) -> None:
    server.reply(Reply(200, PDF, delay=2))
    with pytest.raises(PressjetTimeoutError) as caught:
        client_for(server).generate(HELLO, timeout=0.3)
    assert caught.value.__cause__ is not None


def test_max_response_bytes_by_content_length(server: FakeServer) -> None:
    server.reply(Reply(200, b"x" * 2048))
    with pytest.raises(ResponseTooLargeError):
        client_for(server, max_response_bytes=1024).generate(HELLO)


def test_max_response_bytes_while_streaming(server: FakeServer) -> None:
    server.reply(Reply(200, b"x" * 200_000, send_length=False))
    with pytest.raises(ResponseTooLargeError):
        client_for(server, max_response_bytes=100_000).generate(HELLO)


def test_answer_within_max_response_bytes(server: FakeServer) -> None:
    server.reply(Reply(200, b"x" * 1024, send_length=False))
    assert len(client_for(server, max_response_bytes=1024).generate(HELLO)) == 1024


def test_async_client(server: FakeServer, sleeps: list[float]) -> None:
    server.reply(problem(503, "server_busy", "Busy", headers={"Retry-After": "0"}), Reply(200, PDF))

    async def run() -> bytes:
        async with AsyncClient(api_key="k", base_url=server.url) as client:
            return await client.generate(HELLO)

    assert asyncio.run(run()) == PDF
    assert len(server.received) == 2
    assert sleeps == []


def test_invalid_options() -> None:
    with pytest.raises(ValueError):
        Client(timeout=0)
    with pytest.raises(ValueError):
        Client(max_retries=-1)


def test_redirect_is_returned_without_following(server: FakeServer) -> None:
    server.reply(Reply(302, headers={"Location": "/elsewhere"}))
    with client_for(server) as client, pytest.raises(APIError) as caught:
        client.health()
    assert caught.value.status == 302
    assert len(server.received) == 1


def test_settings_repr_omits_credentials() -> None:
    from pressjet._transport import Settings

    settings = Settings("secret", "http://localhost", 10, 2, 1024, {"X-Key": "private"})
    assert "secret" not in repr(settings)
    assert "private" not in repr(settings)


@pytest.mark.parametrize("value", ["nan", "inf", "-inf"])
def test_nonfinite_retry_after_uses_backoff(value: str) -> None:
    from pressjet._transport import parse_retry_after

    assert parse_retry_after(value) is None


def test_invalid_key_is_refused_without_echoing_it() -> None:
    with Client(api_key="private-key-marker\nsecond") as client, pytest.raises(ValueError) as error:
        client.health()
    assert str(error.value) == "Invalid request header value"


def report(**fields: object) -> bytes:
    return json.dumps(
        {"ok": True, "pageCount": 1, "pages": [], "diagnostics": [], **fields}
    ).encode()


def test_fonts_are_sent_with_generate_preview_and_check(server: FakeServer) -> None:
    server.reply(
        Reply(200, PDF),
        Reply(200, json.dumps({"pdfBase64": "", "totalPages": 1, "pages": []}).encode()),
        Reply(200, report()),
    )
    fonts: list[pressjet.FontFace] = [
        {"family": "Brand", "weight": 700, "style": "italic", "src": b"ttf"},
        {"src": "b3Rm"},
    ]
    sent = [{"family": "Brand", "weight": 700, "style": "italic", "src": "dHRm"}, {"src": "b3Rm"}]
    client = client_for(server)
    client.generate(HELLO, fonts=fonts)
    client.preview(HELLO, {"scale": 2}, fonts=fonts)
    client.check(HELLO, fonts=fonts)
    generate, preview, check = (request.json() for request in server.received)
    assert generate == {"version": 1, "layout": HELLO, "fonts": sent}
    assert preview == {"version": 1, "layout": HELLO, "options": {"scale": 2}, "fonts": sent}
    assert check == {"version": 1, "layout": HELLO, "fonts": sent}
    assert fonts[0]["src"] == b"ttf"


def test_html_sends_engine_conformance_and_fonts(server: FakeServer) -> None:
    server.reply(Reply(200, PDF))
    settings: pressjet.HtmlOptions = {
        "engine": "reference",
        "profile": "pdf-a-2b",
        "conformance": ("pdf-a-2b", "pdf-ua-1"),
        "created": "2026-01-02T03:04:05Z",
        "lang": "en",
        "fonts": [{"src": b"otf"}],
    }
    client_for(server).html("<p>Hi</p>", settings)
    assert server.received[0].json() == {
        "version": 1,
        "html": "<p>Hi</p>",
        "engine": "reference",
        "profile": "pdf-a-2b",
        "conformance": ["pdf-a-2b", "pdf-ua-1"],
        "created": "2026-01-02T03:04:05Z",
        "lang": "en",
        "fonts": [{"src": "b3Rm"}],
    }


def test_check_html_posts_html_to_check_and_reads_anchors(server: FakeServer) -> None:
    diagnostic = {
        "code": "ignored_css",
        "severity": "warning",
        "pointer": "",
        "message": "float is not supported",
        "fix": "Use flexbox.",
    }
    anchor = {"id": "total", "page": 2, "x": 40, "y": 100.5, "width": 515.3, "height": 14}
    server.reply(Reply(200, report(diagnostics=[diagnostic], anchors=[anchor])))
    result = client_for(server).check_html(
        "<p id=total>Total</p>",
        {"stylesheets": ["p { float: left }"], "images": {"logo": b"abc"}, "lang": "en"},
    )
    [request] = server.received
    assert request.path == "/v1/check"
    assert request.json() == {
        "version": 1,
        "html": "<p id=total>Total</p>",
        "stylesheets": ["p { float: left }"],
        "images": {"logo": "YWJj"},
        "lang": "en",
    }
    assert result.ok
    assert result.diagnostics[0].code == DiagnosticCode.IGNORED_CSS
    assert result.anchors == [Anchor(id="total", page=2, x=40.0, y=100.5, width=515.3, height=14.0)]


def test_check_without_anchors_has_an_empty_list(server: FakeServer) -> None:
    server.reply(Reply(200, report()))
    assert client_for(server).check(HELLO).anchors == []


def test_check_refuses_malformed_anchors(server: FakeServer) -> None:
    server.reply(Reply(200, report(anchors=[{"id": "a", "page": 1, "x": 0, "y": 0}])))
    with pytest.raises(PressjetError, match="width is not a number"):
        client_for(server).check(HELLO)


def test_new_diagnostic_codes() -> None:
    assert [
        DiagnosticCode.FONT_SUBSTITUTED,
        DiagnosticCode.INVALID_REQUEST,
        DiagnosticCode.IGNORED_CSS,
        DiagnosticCode.IGNORED_HTML,
        DiagnosticCode.MISSING_RESOURCE,
    ] == [
        "font_substituted",
        "invalid_request",
        "ignored_css",
        "ignored_html",
        "missing_resource",
    ]


def test_async_check_html_and_fonts(server: FakeServer) -> None:
    server.reply(Reply(200, report()), Reply(200, PDF))

    async def run() -> bytes:
        async with AsyncClient(api_key="k", base_url=server.url) as client:
            assert (await client.check_html("<p>Hi</p>")).ok
            return await client.generate(HELLO, fonts=[{"src": b"ttf"}])

    assert asyncio.run(run()) == PDF
    check, generate = (request.json() for request in server.received)
    assert check == {"version": 1, "html": "<p>Hi</p>"}
    assert generate["fonts"] == [{"src": "dHRm"}]


def test_verify_posts_the_code_key_and_layout(server: FakeServer) -> None:
    answer = {
        "valid": True,
        "id": "OH-2026-0417",
        "digest": "QY7VmyuA4Q_ang5sqG8xaA",
        "page": 3,
        "totalPages": 12,
        "signature": "valid",
        "documentMatches": True,
    }
    server.reply(Reply(200, json.dumps(answer).encode(), {"Content-Type": "application/json"}))
    code = "PJV1:OH-2026-0417:QY7VmyuA4Q_ang5sqG8xaA:3/12:c2ln"
    result = client_for(server).verify(code, public_key="cHVibGlj", layout=HELLO)
    [request] = server.received
    assert request.method == "POST"
    assert request.path == "/v1/verify"
    assert request.json() == {"version": 1, "code": code, "publicKey": "cHVibGlj", "layout": HELLO}
    assert result == pressjet.Verification(
        valid=True,
        id="OH-2026-0417",
        digest="QY7VmyuA4Q_ang5sqG8xaA",
        page=3,
        total_pages=12,
        signature="valid",
        document_matches=True,
    )


def test_verify_sends_only_the_code_and_reads_a_refusal(server: FakeServer) -> None:
    server.reply(Reply(200, json.dumps({"valid": False, "reason": "not a Pressjet code"}).encode()))
    result = client_for(server).verify("hello")
    assert server.received[0].json() == {"version": 1, "code": "hello"}
    assert result == pressjet.Verification(valid=False, reason="not a Pressjet code")
    assert result.signature is None and result.document_matches is None


def test_verify_refuses_an_answer_that_is_not_a_verification(server: FakeServer) -> None:
    server.reply(
        Reply(200, json.dumps({"ok": True}).encode()),
        Reply(200, json.dumps({"valid": True, "signature": "forged"}).encode()),
    )
    client = client_for(server)
    with pytest.raises(PressjetError, match="not a verification"):
        client.verify("PJV1:a:b:1/1")
    with pytest.raises(PressjetError, match="unknown signature 'forged'"):
        client.verify("PJV1:a:b:1/1")


def test_html_sends_verification(server: FakeServer) -> None:
    server.reply(Reply(200, PDF))
    stamp: pressjet.VerificationSettings = {"id": "INV-42", "position": "left-edge"}
    client_for(server).html("<p>Hi</p>", {"verification": stamp})
    assert server.received[0].json() == {"version": 1, "html": "<p>Hi</p>", "verification": stamp}


def test_check_reads_barcode_diagnostics(server: FakeServer) -> None:
    small = {
        "code": "barcode_too_small",
        "severity": "warning",
        "pointer": "/children/0/children/0",
        "message": "The modules are 0.18 mm wide.",
        "fix": "Make the barcode larger.",
        "page": 1,
        "module": 0.18,
    }
    covered = {**small, "code": "barcode_covered", "message": "Text covers it."}
    del covered["module"]
    server.reply(Reply(200, report(diagnostics=[small, covered])))
    first, second = client_for(server).check(HELLO).diagnostics
    assert first.code == DiagnosticCode.BARCODE_TOO_SMALL and first.module == 0.18
    assert second.code == DiagnosticCode.BARCODE_COVERED and second.module is None


def test_async_verify(server: FakeServer) -> None:
    server.reply(Reply(200, json.dumps({"valid": True, "signature": "absent"}).encode()))

    async def run() -> pressjet.Verification:
        async with AsyncClient(api_key="k", base_url=server.url) as client:
            return await client.verify("PJV1:a:b:1/1", layout=HELLO)

    assert asyncio.run(run()) == pressjet.Verification(valid=True, signature="absent")
    assert server.received[0].json() == {"version": 1, "code": "PJV1:a:b:1/1", "layout": HELLO}


def test_create_ticket_sends_the_request_and_returns_the_ticket(server: FakeServer) -> None:
    answer = {
        "ticket": "pj_tk_a.b",
        "expiresAt": 1800000000,
        "method": "POST",
        "path": "/v1/templates/invoice/render",
        "body": '{"version":1,"data":{}}',
    }
    server.reply(Reply(201, json.dumps(answer).encode(), {"Content-Type": "application/json"}))
    with client_for(server) as client:
        ticket = client.create_ticket(
            "template-render",
            template="invoice",
            body={"version": 1, "data": {}},
            origin="https://app.example.com",
            expires_in=120,
        )
    assert ticket == answer
    [request] = server.received
    assert request.path == "/v1/tickets"
    assert request.json() == {
        "version": 1,
        "operation": "template-render",
        "template": "invoice",
        "body": {"version": 1, "data": {}},
        "origin": "https://app.example.com",
        "expiresIn": 120,
    }


def test_create_ticket_sends_links_jobs_and_single_use(server: FakeServer) -> None:
    answer = {
        "ticket": "pj_tk_a.b",
        "expiresAt": 1,
        "method": "GET",
        "path": "/v1/jobs/abc/pdf",
        "url": "/v1/jobs/abc/pdf?ticket=pj_tk_a.b",
        "singleUse": True,
    }
    server.reply(Reply(201, json.dumps(answer).encode(), {"Content-Type": "application/json"}))
    with client_for(server) as client:
        assert (
            client.create_ticket("job-pdf", job="abc", single_use=True, filename="invoice.pdf")
            == answer
        )
    assert server.received[0].json() == {
        "version": 1,
        "operation": "job-pdf",
        "singleUse": True,
        "job": "abc",
        "filename": "invoice.pdf",
    }


def test_create_ticket_refuses_what_no_ticket_carries(server: FakeServer) -> None:
    with client_for(server) as client:
        with pytest.raises(ValueError):
            client.create_ticket("sign")
        with pytest.raises(ValueError):
            client.create_ticket("generate", expires_in=3601)
    assert server.received == []


def test_ticket_refusals_are_typed(server: FakeServer) -> None:
    server.reply(problem(501, "tickets_not_configured", "No ticket keys"))
    with client_for(server) as client, pytest.raises(APIError) as raised:
        client.create_ticket("generate")
    assert raised.value.code == ErrorCode.TICKETS_NOT_CONFIGURED


def test_async_create_ticket(server: FakeServer) -> None:
    answer = {"ticket": "pj_tk_a.b", "expiresAt": 1, "method": "POST", "path": "/v1/generate"}
    server.reply(Reply(201, json.dumps(answer).encode(), {"Content-Type": "application/json"}))

    async def run() -> dict[str, object]:
        async with AsyncClient(api_key="pj_sk_unit", base_url=server.url) as client:
            return await client.create_ticket("generate")

    assert asyncio.run(run()) == answer
    assert server.received[0].json() == {"version": 1, "operation": "generate"}
