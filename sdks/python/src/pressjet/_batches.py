"""Batch rendering, sync and async: one stored template rendered for many records, in the
background.

They need a secret key, a stored template and a server with the durable jobs database; otherwise
the server refuses with ``storage_unavailable``. Another project's batch answers ``not_found``.
"""

import re
import uuid
from collections.abc import Awaitable, Mapping, Sequence
from dataclasses import dataclass, field
from typing import Any, Protocol, TypeVar

from ._errors import PressjetError
from ._transport import Call, Response

T = TypeVar("T")

_BATCH_ID = re.compile(r"bat_[0-9a-f]{32}")
_DOCUMENT_ID = re.compile(r"doc_[0-9a-f]{32}")
_TEMPLATE_ID = re.compile(r"[a-z0-9][a-z0-9-]{0,63}")
_STATES = ("running", "succeeded", "partial", "failed")
_MAXIMUM_RECORDS = 10_000


class _Run(Protocol):
    def __call__(
        self, call: Call[T], timeout: float | None, headers: Mapping[str, str] | None
    ) -> T: ...


class _AsyncRun(Protocol):
    def __call__(
        self, call: Call[T], timeout: float | None, headers: Mapping[str, str] | None
    ) -> Awaitable[T]: ...


@dataclass(frozen=True)
class QueuedBatch:
    """A batch that was queued, as ``POST /v1/templates/{id}/batch`` answers."""

    id: str
    """``bat_`` and 32 hexadecimal digits."""
    state: str
    """``running``, ``succeeded``, ``partial`` or ``failed``."""
    total: int
    """The number of records."""
    output: str
    """``files`` or ``merged``."""
    url: str
    """The batch's path on the server, ``/v1/batches/{id}``."""


@dataclass(frozen=True)
class BatchError:
    """A record that failed, or (with ``index`` ``None``) a merge that did."""

    index: int | None
    """The record's position in the request, from zero."""
    code: str | None
    detail: str | None
    """The server's reason."""


@dataclass(frozen=True)
class Batch:
    """A batch's progress and outcome, as ``GET /v1/batches/{id}`` answers."""

    id: str
    state: str
    output: str
    total: int
    succeeded: int
    failed: int
    errors: list[BatchError]
    """Up to 1,000 failed records."""
    url: str
    created_at: str
    """RFC 3339, UTC."""
    finished_at: str | None
    """RFC 3339, UTC; ``None`` while the batch runs."""
    documents: list[str] | None = None
    """With ``files``, the ids of the records' documents that succeeded, in record order."""
    merged: str | None = None
    """With ``merged``, the id of the joined document once the batch has finished."""
    done: bool = field(init=False)
    """Whether the batch has finished, whatever its outcome."""

    def __post_init__(self) -> None:
        object.__setattr__(self, "done", self.state != "running")


def _json(response: Response) -> Any:
    try:
        return response.json()
    except ValueError as error:
        raise PressjetError("the server answered with something that is not JSON") from error


def _wrong(what: str) -> PressjetError:
    return PressjetError(f"the server answered with an unexpected batch: {what}")


def _read_queued(value: Any) -> QueuedBatch:
    if not isinstance(value, dict):
        raise _wrong("not an object")
    id, state, total = value.get("id"), value.get("state"), value.get("total")
    output, url = value.get("output"), value.get("url")
    if not isinstance(id, str) or _BATCH_ID.fullmatch(id) is None:
        raise _wrong("id")
    if state not in _STATES or not isinstance(total, int) or output not in ("files", "merged"):
        raise _wrong("state, total or output")
    if not isinstance(url, str):
        raise _wrong("url")
    return QueuedBatch(id=id, state=state, total=total, output=output, url=url)


def _queued(response: Response) -> QueuedBatch:
    return _read_queued(_json(response))


def _batch(response: Response) -> Batch:
    value = _json(response)
    queued = _read_queued(value)
    succeeded, failed, errors = value.get("succeeded"), value.get("failed"), value.get("errors")
    created_at, finished_at = value.get("createdAt"), value.get("finishedAt")
    if not isinstance(succeeded, int) or not isinstance(failed, int):
        raise _wrong("succeeded or failed")
    if not isinstance(errors, list) or not isinstance(created_at, str):
        raise _wrong("errors or createdAt")
    if finished_at is not None and not isinstance(finished_at, str):
        raise _wrong("finishedAt")
    read: list[BatchError] = []
    for item in errors:
        if not isinstance(item, dict):
            raise _wrong("an error")
        index, code, detail = item.get("index"), item.get("code"), item.get("detail")
        if index is not None and not isinstance(index, int):
            raise _wrong("an error's index")
        read.append(
            BatchError(
                index=index,
                code=code if isinstance(code, str) else None,
                detail=detail if isinstance(detail, str) else None,
            )
        )
    documents = value.get("documents")
    if documents is not None and not (
        isinstance(documents, list)
        and all(isinstance(id, str) and _DOCUMENT_ID.fullmatch(id) for id in documents)
    ):
        raise _wrong("documents")
    merged = value.get("merged")
    if merged is not None and not (isinstance(merged, str) and _DOCUMENT_ID.fullmatch(merged)):
        raise _wrong("merged")
    return Batch(
        id=queued.id,
        state=queued.state,
        output=queued.output,
        total=queued.total,
        succeeded=succeeded,
        failed=failed,
        errors=read,
        url=queued.url,
        created_at=created_at,
        finished_at=finished_at,
        documents=documents,
        merged=merged,
    )


class _Calls:
    """Builds each batch request; shared by both groups."""

    @staticmethod
    def render(
        template_id: str,
        records: Sequence[Mapping[str, Any]],
        output: str | None,
        idempotency_key: str | None,
        webhook: bool,
        headers: Mapping[str, str] | None,
    ) -> tuple[Call[QueuedBatch], dict[str, str]]:
        if _TEMPLATE_ID.fullmatch(template_id) is None:
            raise ValueError("Invalid template ID")
        if not 1 <= len(records) <= _MAXIMUM_RECORDS:
            raise ValueError(f"A batch holds 1 to {_MAXIMUM_RECORDS} records, got {len(records)}")
        if output not in (None, "files", "merged"):
            raise ValueError('output is "files" or "merged"')
        # One key for the call, kept across its retries, so a retry gets the same batch. It is
        # also sent as a header, which marks the request as safe to retry.
        key = idempotency_key or uuid.uuid4().hex
        body: dict[str, Any] = {
            "records": [dict(record) for record in records],
            "idempotencyKey": key,
        }
        if output is not None:
            body["output"] = output
        if webhook:
            body["webhook"] = True
        merged = dict(headers or {})
        if not any(name.lower() == "idempotency-key" for name in merged):
            merged = {"Idempotency-Key": key, **merged}
        return Call("POST", f"/v1/templates/{template_id}/batch", body, _queued), merged

    @staticmethod
    def get(id: str) -> Call[Batch]:
        if _BATCH_ID.fullmatch(id) is None:
            raise ValueError("Invalid batch ID")
        return Call("GET", f"/v1/batches/{id}", None, _batch)


class Batches:
    """The batch calls, reached as ``client.batches``.

    Every method also takes ``timeout`` and ``headers`` for one call.
    """

    def __init__(self, run: _Run) -> None:
        self._run = run

    def render(
        self,
        template_id: str,
        records: Sequence[Mapping[str, Any]],
        *,
        output: str | None = None,
        idempotency_key: str | None = None,
        webhook: bool = False,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> QueuedBatch:
        """Renders the stored template for each of ``records`` (up to 10,000), each the ``data``
        of a template render (``POST /v1/templates/{id}/batch``). ``output`` is ``"files"`` (the
        default) or ``"merged"``. The same ``idempotency_key`` with the same records answers the
        same batch; without one, a new random key is kept across the call's retries. The batch
        runs in the background: poll ``get`` until it is ``done``."""
        call, sent = _Calls.render(template_id, records, output, idempotency_key, webhook, headers)
        return self._run(call, timeout, sent)

    def get(
        self, id: str, *, timeout: float | None = None, headers: Mapping[str, str] | None = None
    ) -> Batch:
        """A batch of the key's project (``GET /v1/batches/{id}``)."""
        return self._run(_Calls.get(id), timeout, headers)


class AsyncBatches:
    """The batch calls of ``AsyncClient``, with the same methods as ``Batches``."""

    def __init__(self, run: _AsyncRun) -> None:
        self._run = run

    async def render(
        self,
        template_id: str,
        records: Sequence[Mapping[str, Any]],
        *,
        output: str | None = None,
        idempotency_key: str | None = None,
        webhook: bool = False,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> QueuedBatch:
        """Renders the stored template for each of ``records``."""
        call, sent = _Calls.render(template_id, records, output, idempotency_key, webhook, headers)
        return await self._run(call, timeout, sent)

    async def get(
        self, id: str, *, timeout: float | None = None, headers: Mapping[str, str] | None = None
    ) -> Batch:
        """A batch of the key's project."""
        return await self._run(_Calls.get(id), timeout, headers)
