"""The batch calls against a local fake server."""

import asyncio
import json

import pytest
from conftest import FakeServer, Reply, problem

from pressjet import AsyncClient, Batch, Client, QueuedBatch

ID = "bat_" + "0" * 32
DOCUMENT = "doc_" + "a" * 32
QUEUED = {"id": ID, "state": "running", "total": 2, "output": "merged", "url": f"/v1/batches/{ID}"}
BATCH = {
    "id": ID,
    "state": "partial",
    "output": "files",
    "total": 3,
    "succeeded": 2,
    "failed": 1,
    "errors": [{"index": 1, "code": "invalid_document", "detail": "bad data"}],
    "documents": [DOCUMENT, DOCUMENT],
    "url": f"/v1/batches/{ID}",
    "createdAt": "2026-12-06T10:00:00Z",
    "finishedAt": "2026-12-06T10:00:05Z",
}


def answer(value: object, status: int = 200) -> Reply:
    return Reply(status, json.dumps(value).encode(), {"Content-Type": "application/json"})


def test_render_sends_the_records_and_keeps_one_key_across_retries(
    server: FakeServer, sleeps: list[float]
) -> None:
    server.reply(problem(503, "server_busy", "Busy"), answer(QUEUED, 202), answer(QUEUED, 202))
    with Client(api_key="pj_sk_unit", base_url=server.url) as client:
        queued = client.batches.render(
            "invoice", [{"number": "A"}, {"number": "B"}], output="merged", webhook=True
        )
        client.batches.render("invoice", [{}])
    assert queued == QueuedBatch(
        id=ID, state="running", total=2, output="merged", url=f"/v1/batches/{ID}"
    )
    first, retry, other = server.received
    assert (first.method, first.path) == ("POST", "/v1/templates/invoice/batch")
    body = first.json()
    assert body["records"] == [{"number": "A"}, {"number": "B"}]
    assert body["output"] == "merged" and body["webhook"] is True
    key = body["idempotencyKey"]
    assert first.headers["idempotency-key"] == key == retry.headers["idempotency-key"]
    assert retry.json()["idempotencyKey"] == key
    assert other.json()["idempotencyKey"] != key and "output" not in other.json()


def test_render_uses_the_callers_key(server: FakeServer) -> None:
    server.reply(answer({**QUEUED, "output": "files"}, 202))
    with Client(api_key="pj_sk_unit", base_url=server.url) as client:
        client.batches.render("invoice", [{}], idempotency_key="invoices-12")
    assert server.received[0].json() == {"records": [{}], "idempotencyKey": "invoices-12"}
    assert server.received[0].headers["idempotency-key"] == "invoices-12"


def test_bad_input_is_refused_before_anything_is_sent(server: FakeServer) -> None:
    with Client(api_key="pj_sk_unit", base_url=server.url) as client:
        with pytest.raises(ValueError):
            client.batches.render("Bad Id", [{}])
        with pytest.raises(ValueError):
            client.batches.render("invoice", [])
        with pytest.raises(ValueError):
            client.batches.render("invoice", [{}] * 10_001)
        with pytest.raises(ValueError):
            client.batches.render("invoice", [{}], output="zip")
        with pytest.raises(ValueError):
            client.batches.get("bat_short")
    assert server.received == []


def test_get_reads_progress_failed_records_and_documents(server: FakeServer) -> None:
    server.reply(answer(BATCH))
    with Client(api_key="pj_sk_unit", base_url=server.url) as client:
        batch = client.batches.get(ID)
    assert isinstance(batch, Batch) and batch.done
    assert (batch.state, batch.succeeded, batch.failed) == ("partial", 2, 1)
    assert [(error.index, error.code, error.detail) for error in batch.errors] == [
        (1, "invalid_document", "bad data")
    ]
    assert batch.documents == [DOCUMENT, DOCUMENT] and batch.merged is None
    assert server.received[0].path == f"/v1/batches/{ID}"


def test_a_running_batch_is_not_done_and_an_unexpected_answer_is_an_error(
    server: FakeServer,
) -> None:
    running = {**BATCH, "state": "running", "finishedAt": None, "errors": []}
    server.reply(answer(running), answer({"id": ID, "state": "weird"}))
    with Client(api_key="pj_sk_unit", base_url=server.url) as client:
        assert not client.batches.get(ID).done
        with pytest.raises(Exception, match="unexpected batch"):
            client.batches.get(ID)


def test_async_render_and_get(server: FakeServer) -> None:
    server.reply(answer(QUEUED, 202), answer(BATCH))

    async def run() -> tuple[QueuedBatch, Batch]:
        client = AsyncClient(api_key="pj_sk_unit", base_url=server.url)
        return await client.batches.render("invoice", [{}]), await client.batches.get(ID)

    queued, batch = asyncio.run(run())
    assert queued.id == ID and batch.failed == 1
    assert server.received[0].headers["idempotency-key"]
