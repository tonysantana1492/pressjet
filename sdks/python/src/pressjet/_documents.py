"""Saved documents, sync and async: renders the server keeps for the key's project
(``"store": true``), then read, listed and deleted.

They need a secret key and a server with the durable jobs database; otherwise the server
refuses with ``storage_unavailable``. Another project's document answers ``not_found``.
"""

import re
import uuid
from collections.abc import Awaitable, Callable, Mapping
from dataclasses import dataclass, field
from typing import Any, Protocol, TypeVar
from urllib.parse import urlencode, urlsplit

from ._errors import PressjetError
from ._transport import Call, Response

T = TypeVar("T")

_DOCUMENT_ID = re.compile(r"doc_[0-9a-f]{32}")
_TEMPLATE_ID = re.compile(r"[a-z0-9][a-z0-9-]{0,63}")


class _Run(Protocol):
    def __call__(
        self, call: Call[T], timeout: float | None, headers: Mapping[str, str] | None
    ) -> T: ...


class _AsyncRun(Protocol):
    def __call__(
        self, call: Call[T], timeout: float | None, headers: Mapping[str, str] | None
    ) -> Awaitable[T]: ...


@dataclass(frozen=True)
class StoredDocument:
    """A saved document, as ``"store": true`` and ``GET /v1/documents/{id}`` answer it."""

    id: str
    """``doc_`` and 32 hexadecimal digits."""
    bytes: int
    """The PDF's length."""
    sha256: str
    """The PDF's SHA-256, in lowercase hexadecimal."""
    pages: int
    url: str
    """The PDF's path on the server, ``/v1/documents/{id}/pdf``."""
    created_at: str
    """RFC 3339, UTC."""
    expires_at: str | None
    """When the server removes it (RFC 3339, UTC), or ``None`` when it is kept until deleted."""
    metadata: dict[str, str] = field(default_factory=dict)
    """The labels it was stored with."""


@dataclass(frozen=True)
class DocumentList:
    """One page of ``Documents.list``."""

    documents: list[StoredDocument]
    next: str | None
    """Pass as ``after`` for the next page; ``None`` on the last one."""


def _document_id(id: str) -> str:
    if _DOCUMENT_ID.fullmatch(id) is None:
        raise ValueError("Invalid document ID")
    return id


def _read_document(value: Any) -> StoredDocument:
    def wrong(what: str) -> PressjetError:
        return PressjetError(f"the server answered with an unexpected document: {what}")

    if not isinstance(value, dict):
        raise wrong("not an object")
    id, size, pages = value.get("id"), value.get("bytes"), value.get("pages")
    sha256, url, created_at = value.get("sha256"), value.get("url"), value.get("createdAt")
    expires_at, metadata = value.get("expiresAt"), value.get("metadata")
    if not isinstance(id, str) or _DOCUMENT_ID.fullmatch(id) is None:
        raise wrong("id")
    if not isinstance(size, int) or not isinstance(pages, int):
        raise wrong("bytes or pages")
    if not (isinstance(sha256, str) and isinstance(url, str) and isinstance(created_at, str)):
        raise wrong("sha256, url or createdAt")
    if expires_at is not None and not isinstance(expires_at, str):
        raise wrong("expiresAt")
    if not isinstance(metadata, dict) or not all(isinstance(v, str) for v in metadata.values()):
        raise wrong("metadata")
    return StoredDocument(
        id=id,
        bytes=size,
        sha256=sha256,
        pages=pages,
        url=url,
        created_at=created_at,
        expires_at=expires_at,
        metadata={str(name): str(label) for name, label in metadata.items()},
    )


def _document(response: Response) -> StoredDocument:
    try:
        value = response.json()
    except ValueError as error:
        raise PressjetError("the server answered with something that is not JSON") from error
    return _read_document(value)


def _list(response: Response) -> DocumentList:
    try:
        value = response.json()
    except ValueError as error:
        raise PressjetError("the server answered with something that is not JSON") from error
    if not isinstance(value, dict) or not isinstance(value.get("documents"), list):
        raise PressjetError("the server answered with an unexpected document list")
    following = value.get("next")
    if following is not None and not isinstance(following, str):
        raise PressjetError("the server answered with an unexpected document list")
    return DocumentList([_read_document(item) for item in value["documents"]], following)


def _bytes(response: Response) -> bytes:
    return response.body


def _pdf_or_location(response: Response) -> tuple[bytes, str | None]:
    """The PDF, or the absolute URL a redirect sends it to."""
    if response.status < 300:
        return response.body, None
    location = response.headers["Location"] or ""
    parts = urlsplit(location)
    if parts.scheme not in ("http", "https") or not parts.netloc:
        raise PressjetError("the server redirected the PDF to no http or https URL")
    return b"", location


def _with_idempotency_key(headers: Mapping[str, str] | None) -> dict[str, str]:
    """The call's headers with one ``Idempotency-Key`` for the call, kept across its retries, so
    a retry gets the same document; a key the call already names is used instead."""
    merged = dict(headers or {})
    if not any(name.lower() == "idempotency-key" for name in merged):
        merged = {"Idempotency-Key": uuid.uuid4().hex, **merged}
    return merged


def _nothing(response: Response) -> None:
    return None


class _Calls:
    """Builds each saved-document request; shared by both groups."""

    def __init__(
        self,
        layout_body: Callable[[Any, Any], dict[str, Any]],
        html_body: Callable[[str, Any], dict[str, Any]],
    ) -> None:
        self.layout_body = layout_body
        self.html_body = html_body

    @staticmethod
    def store(
        path: str, body: dict[str, Any], metadata: Mapping[str, str] | None
    ) -> Call[StoredDocument]:
        body["store"] = True
        if metadata is not None:
            body["metadata"] = dict(metadata)
        return Call("POST", path, body, _document)

    def generate(
        self, document: Any, fonts: Any, metadata: Mapping[str, str] | None
    ) -> Call[StoredDocument]:
        return self.store("/v1/generate", self.layout_body(document, fonts), metadata)

    def html(
        self, html: str, settings: Any, metadata: Mapping[str, str] | None
    ) -> Call[StoredDocument]:
        return self.store("/v1/html", self.html_body(html, settings), metadata)

    def render_template(
        self, id: str, data: Mapping[str, Any], metadata: Mapping[str, str] | None
    ) -> Call[StoredDocument]:
        if _TEMPLATE_ID.fullmatch(id) is None:
            raise ValueError("Invalid template ID")
        body: dict[str, Any] = {"version": 1, "data": dict(data)}
        return self.store(f"/v1/templates/{id}/render", body, metadata)

    @staticmethod
    def get(id: str) -> Call[StoredDocument]:
        return Call("GET", f"/v1/documents/{_document_id(id)}", None, _document)

    @staticmethod
    def pdf(id: str) -> Call[tuple[bytes, str | None]]:
        path = f"/v1/documents/{_document_id(id)}/pdf"
        return Call("GET", path, None, _pdf_or_location, redirects=True)

    @staticmethod
    def presigned(url: str) -> Call[bytes]:
        return Call("GET", url, None, _bytes, presigned=True)

    @staticmethod
    def delete(id: str) -> Call[None]:
        return Call("DELETE", f"/v1/documents/{_document_id(id)}", None, _nothing)

    @staticmethod
    def list(after: str | None, limit: int | None) -> Call[DocumentList]:
        query: dict[str, str] = {}
        if after is not None:
            query["after"] = _document_id(after)
        if limit is not None:
            if not 1 <= limit <= 100:
                raise ValueError("limit is 1 to 100")
            query["limit"] = str(limit)
        path = "/v1/documents" + (f"?{urlencode(query)}" if query else "")
        return Call("GET", path, None, _list)


class Documents:
    """The saved-document calls, reached as ``client.documents``.

    ``metadata`` holds at most 16 labels, keys of 1 to 64 characters and values of at most 256,
    kept as given. Every method also takes ``timeout`` and ``headers`` for one call.
    """

    def __init__(self, run: _Run, calls: _Calls) -> None:
        self._run = run
        self._calls = calls

    def generate(
        self,
        document: Any,
        *,
        metadata: Mapping[str, str] | None = None,
        fonts: Any = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> StoredDocument:
        """Renders a document and keeps the PDF (``POST /v1/generate`` with ``"store": true``)."""
        call = self._calls.generate(document, fonts, metadata)
        return self._run(call, timeout, _with_idempotency_key(headers))

    def html(
        self,
        html: str,
        settings: Any = None,
        *,
        metadata: Mapping[str, str] | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> StoredDocument:
        """Prints HTML and keeps the PDF (``POST /v1/html`` with ``"store": true``)."""
        call = self._calls.html(html, settings, metadata)
        return self._run(call, timeout, _with_idempotency_key(headers))

    def render_template(
        self,
        id: str,
        data: Mapping[str, Any],
        *,
        metadata: Mapping[str, str] | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> StoredDocument:
        """Renders a server template and keeps the PDF."""
        call = self._calls.render_template(id, data, metadata)
        return self._run(call, timeout, _with_idempotency_key(headers))

    def get(
        self, id: str, *, timeout: float | None = None, headers: Mapping[str, str] | None = None
    ) -> StoredDocument:
        """A document of the key's project (``GET /v1/documents/{id}``)."""
        return self._run(_Calls.get(id), timeout, headers)

    def pdf(
        self, id: str, *, timeout: float | None = None, headers: Mapping[str, str] | None = None
    ) -> bytes:
        """The document's PDF (``GET /v1/documents/{id}/pdf``). A server that keeps PDFs in a
        bucket may answer with a redirect to a presigned URL; it is followed without the API key
        or any header of the client or the call."""
        pdf, location = self._run(_Calls.pdf(id), timeout, headers)
        if location is None:
            return pdf
        return self._run(_Calls.presigned(location), timeout, None)

    def delete(
        self, id: str, *, timeout: float | None = None, headers: Mapping[str, str] | None = None
    ) -> None:
        """Deletes the document and its PDF (``DELETE /v1/documents/{id}``)."""
        self._run(_Calls.delete(id), timeout, headers)

    def list(
        self,
        *,
        after: str | None = None,
        limit: int | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> DocumentList:
        """One page of the project's documents, ordered by id (``GET /v1/documents``)."""
        return self._run(_Calls.list(after, limit), timeout, headers)


class AsyncDocuments:
    """The saved-document calls of ``AsyncClient``, with the same methods as ``Documents``."""

    def __init__(self, run: _AsyncRun, calls: _Calls) -> None:
        self._run = run
        self._calls = calls

    async def generate(
        self,
        document: Any,
        *,
        metadata: Mapping[str, str] | None = None,
        fonts: Any = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> StoredDocument:
        """Renders a document and keeps the PDF."""
        call = self._calls.generate(document, fonts, metadata)
        return await self._run(call, timeout, _with_idempotency_key(headers))

    async def html(
        self,
        html: str,
        settings: Any = None,
        *,
        metadata: Mapping[str, str] | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> StoredDocument:
        """Prints HTML and keeps the PDF."""
        call = self._calls.html(html, settings, metadata)
        return await self._run(call, timeout, _with_idempotency_key(headers))

    async def render_template(
        self,
        id: str,
        data: Mapping[str, Any],
        *,
        metadata: Mapping[str, str] | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> StoredDocument:
        """Renders a server template and keeps the PDF."""
        call = self._calls.render_template(id, data, metadata)
        return await self._run(call, timeout, _with_idempotency_key(headers))

    async def get(
        self, id: str, *, timeout: float | None = None, headers: Mapping[str, str] | None = None
    ) -> StoredDocument:
        """A document of the key's project."""
        return await self._run(_Calls.get(id), timeout, headers)

    async def pdf(
        self, id: str, *, timeout: float | None = None, headers: Mapping[str, str] | None = None
    ) -> bytes:
        """The document's PDF, following a redirect as ``Documents.pdf`` does."""
        pdf, location = await self._run(_Calls.pdf(id), timeout, headers)
        if location is None:
            return pdf
        return await self._run(_Calls.presigned(location), timeout, None)

    async def delete(
        self, id: str, *, timeout: float | None = None, headers: Mapping[str, str] | None = None
    ) -> None:
        """Deletes the document and its PDF."""
        await self._run(_Calls.delete(id), timeout, headers)

    async def list(
        self,
        *,
        after: str | None = None,
        limit: int | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> DocumentList:
        """One page of the project's documents, ordered by id."""
        return await self._run(_Calls.list(after, limit), timeout, headers)
