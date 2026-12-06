"""The saved-document calls against a local fake server."""

import asyncio
import json

from conftest import FakeServer, Reply, problem

from pressjet import AsyncClient, Client, StoredDocument, document, page, text

HELLO = document(page(text("Hello")))
ID = "doc_" + "0" * 32
DOCUMENT = {
    "id": ID,
    "bytes": 4,
    "sha256": "a" * 64,
    "pages": 1,
    "url": f"/v1/documents/{ID}/pdf",
    "createdAt": "2026-12-05T10:00:00Z",
    "expiresAt": None,
    "metadata": {"customer": "acme"},
}


def stored() -> Reply:
    return Reply(201, json.dumps(DOCUMENT).encode(), {"Content-Type": "application/json"})


def test_pdf_follows_a_redirect_without_the_key_or_headers(server: FakeServer) -> None:
    presigned = f"{server.url}/bucket/doc.pdf?X-Amz-Signature=abc"
    server.reply(Reply(302, b"", {"Location": presigned}), Reply(200, b"%PDF"))
    with Client(api_key="pj_sk_unit", base_url=server.url, headers={"X-Tenant": "t"}) as client:
        assert client.documents.pdf(ID, headers={"X-Call": "c"}) == b"%PDF"
    asked, followed = server.received
    assert asked.path == f"/v1/documents/{ID}/pdf"
    assert asked.headers["authorization"] == "Bearer pj_sk_unit"
    assert followed.path == "/bucket/doc.pdf?X-Amz-Signature=abc"
    for name in ("authorization", "x-tenant", "x-call"):
        assert name not in followed.headers


def test_async_pdf_follows_a_redirect_without_the_key(server: FakeServer) -> None:
    server.reply(Reply(302, b"", {"Location": f"{server.url}/bucket/doc.pdf"}), Reply(200, b"%PDF"))

    async def fetch() -> bytes:
        client = AsyncClient(api_key="pj_sk_unit", base_url=server.url)
        return await client.documents.pdf(ID)

    assert asyncio.run(fetch()) == b"%PDF"
    assert "authorization" not in server.received[1].headers


def test_stored_renders_keep_one_idempotency_key_across_retries(
    server: FakeServer, sleeps: list[float]
) -> None:
    server.reply(problem(503, "server_busy", "Busy"), stored(), stored())
    with Client(api_key="pj_sk_unit", base_url=server.url) as client:
        first = client.documents.generate(HELLO, metadata={"customer": "acme"})
        client.documents.generate(HELLO)
    assert first == StoredDocument(
        id=ID,
        bytes=4,
        sha256="a" * 64,
        pages=1,
        url=f"/v1/documents/{ID}/pdf",
        created_at="2026-12-05T10:00:00Z",
        expires_at=None,
        metadata={"customer": "acme"},
    )
    keys = [request.headers["idempotency-key"] for request in server.received]
    assert len(keys[0]) == 32 and keys[1] == keys[0] and keys[2] != keys[0]
    assert server.received[0].json()["store"] is True


def test_a_key_in_the_call_headers_is_used_as_given(server: FakeServer) -> None:
    server.reply(stored())
    with Client(api_key="pj_sk_unit", base_url=server.url) as client:
        client.documents.generate(HELLO, headers={"idempotency-key": "order-1"})
    assert server.received[0].headers["idempotency-key"] == "order-1"
