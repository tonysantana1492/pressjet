"""HTTP transport on ``urllib.request``: retries, deadlines, size limits and problem parsing."""

import email.utils
import json
import math
import random
import socket
import time
import urllib.error
import urllib.request
import uuid
from collections.abc import Callable, Mapping
from dataclasses import dataclass, field
from datetime import UTC, datetime
from email.message import Message
from http import HTTPStatus
from http.client import HTTPException, HTTPResponse
from typing import Any, Generic, TypeVar

from ._deadline import DeadlineHTTPHandler, DeadlineHTTPSHandler, response_deadline
from ._errors import (
    APIError,
    PressjetConnectionError,
    PressjetTimeoutError,
    ResponseTooLargeError,
)
from ._version import __version__

DEFAULT_BASE_URL = "http://localhost:8080"
DEFAULT_TIMEOUT = 60.0
DEFAULT_MAX_RETRIES = 2
DEFAULT_MAX_RESPONSE_BYTES = 128 * 1024 * 1024

RETRY_STATUSES = frozenset({429, 502, 503, 504})
REDIRECT_STATUSES = frozenset({301, 302, 303, 307, 308})
USER_AGENT = f"pressjet-python/{__version__}"

_BACKOFF_BASE = 0.5
_BACKOFF_CAP = 8.0
_JITTER = 0.25
_READ_CHUNK = 64 * 1024

# Indirection so tests can observe waits without sleeping.
_sleep = time.sleep
_monotonic = time.monotonic


@dataclass(frozen=True)
class Response:
    status: int
    headers: Message
    body: bytes

    def json(self) -> Any:
        return json.loads(self.body)


T = TypeVar("T")


@dataclass(frozen=True)
class Call(Generic[T]):
    """One request and how to read its answer; the clients run it, sync or async."""

    method: str
    path: str
    body: Mapping[str, Any] | bytes | None
    parse: Callable[[Response], T]
    content_type: str | None = None
    redirects: bool = False
    """Answer a redirect with a ``Location`` instead of failing on it."""
    presigned: bool = False
    """``path`` is an absolute URL that carries its own authorization: it gets neither the API
    key nor the client's or the call's headers."""


@dataclass(frozen=True)
class Settings:
    api_key: str | None = field(repr=False)
    base_url: str
    timeout: float
    max_retries: int
    max_response_bytes: int
    headers: Mapping[str, str] = field(repr=False)


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(
        self,
        req: urllib.request.Request,
        fp: Any,
        code: int,
        msg: str,
        headers: Message,
        newurl: str,
    ) -> None:
        return None


class Transport:
    """Sends one logical request, retrying as ``docs/sdk-design.md`` describes."""

    def __init__(self, settings: Settings) -> None:
        self.settings = settings
        self._opener = urllib.request.build_opener(
            DeadlineHTTPHandler(), DeadlineHTTPSHandler(), _NoRedirect()
        )

    def send(
        self,
        method: str,
        path: str,
        body: Mapping[str, Any] | bytes | None = None,
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
        content_type: str | None = None,
        redirects: bool = False,
        presigned: bool = False,
    ) -> Response:
        settings = self.settings
        budget = settings.timeout if timeout is None else timeout
        deadline = _monotonic() + budget
        data = body if body is None or isinstance(body, bytes) else _encode_json(body)
        url = path if presigned else settings.base_url + path
        attempt = 0
        while True:
            remaining = deadline - _monotonic()
            if remaining <= 0:
                raise PressjetTimeoutError(f"{method} {path} timed out after {budget:g} s")
            request = urllib.request.Request(
                url,
                data=data,
                method=method,
                headers=(
                    _presigned_headers()
                    if presigned
                    else self._headers(data is not None, headers, content_type)
                ),
            )
            try:
                response = self._attempt(request, deadline)
            except PressjetTimeoutError:
                raise
            except PressjetConnectionError:
                if attempt >= settings.max_retries:
                    raise
                if not self._wait(_backoff(attempt), deadline):
                    raise
                attempt += 1
                continue
            if 200 <= response.status < 300:
                return response
            if redirects and response.status in REDIRECT_STATUSES and response.headers["Location"]:
                return response
            error = _problem(response)
            if response.status in RETRY_STATUSES and attempt < settings.max_retries:
                wait = error.retry_after if error.retry_after is not None else _backoff(attempt)
                if self._wait(wait, deadline):
                    attempt += 1
                    continue
            raise error

    def _headers(
        self, has_body: bool, extra: Mapping[str, str] | None, content_type: str | None
    ) -> dict[str, str]:
        merged: dict[str, tuple[str, str]] = {}

        def put(name: str, value: str) -> None:
            if any(c in value for c in ("\r", "\n", "\x00")) or not _latin1(value):
                raise ValueError("Invalid request header value")
            merged[name.lower()] = (name, value)

        put("User-Agent", USER_AGENT)
        put("Accept", "application/pdf, application/json, application/problem+json")
        put("X-Request-Id", uuid.uuid4().hex)
        if has_body:
            put("Content-Type", "application/json")
        if self.settings.api_key:
            put("Authorization", f"Bearer {self.settings.api_key}")
        for source in (self.settings.headers, extra or {}):
            for name, value in source.items():
                put(name, value)
        if content_type is not None:
            put("Content-Type", content_type)
        return dict(merged.values())

    def _attempt(self, request: urllib.request.Request, deadline: float) -> Response:
        remaining = max(deadline - _monotonic(), 0.001)
        token = response_deadline.set(deadline)
        try:
            raw: HTTPResponse | urllib.error.HTTPError
            try:
                raw = self._opener.open(request, timeout=remaining)
            except urllib.error.HTTPError as error:
                raw = error
            with raw:
                status = raw.status if isinstance(raw, HTTPResponse) else raw.code
                body = self._read(raw, deadline)
                return Response(status=status, headers=raw.headers, body=body)
        except (ResponseTooLargeError, PressjetTimeoutError):
            raise
        except TimeoutError as error:
            raise PressjetTimeoutError(f"{request.method} {request.full_url} timed out") from error
        except urllib.error.URLError as error:
            if isinstance(error.reason, (socket.timeout, TimeoutError)):
                raise PressjetTimeoutError(
                    f"{request.method} {request.full_url} timed out"
                ) from error
            raise PressjetConnectionError(
                f"could not reach {request.full_url}: {error.reason}"
            ) from error
        except (OSError, HTTPException) as error:
            raise PressjetConnectionError(
                f"connection to {request.full_url} failed: {error}"
            ) from error

        finally:
            response_deadline.reset(token)

    def _read(self, raw: HTTPResponse | urllib.error.HTTPError, deadline: float) -> bytes:
        limit = self.settings.max_response_bytes
        length = raw.headers.get("Content-Length")
        if length is not None and length.strip().isdigit() and int(length) > limit:
            raise ResponseTooLargeError(limit)
        chunks: list[bytes] = []
        size = 0
        while True:
            if _monotonic() >= deadline:
                raise PressjetTimeoutError("timed out while reading the response")
            chunk = raw.read(_READ_CHUNK)
            if not chunk:
                return b"".join(chunks)
            size += len(chunk)
            if size > limit:
                raise ResponseTooLargeError(limit)
            chunks.append(chunk)

    @staticmethod
    def _wait(seconds: float, deadline: float) -> bool:
        """Waits before a retry; ``False`` when the wait would pass the deadline."""
        if _monotonic() + seconds >= deadline:
            return False
        if seconds > 0:
            _sleep(seconds)
        return True


def _presigned_headers() -> dict[str, str]:
    return {"User-Agent": USER_AGENT, "Accept": "application/pdf", "X-Request-Id": uuid.uuid4().hex}


def _latin1(value: str) -> bool:
    return all(ord(char) <= 255 for char in value)


def _encode_json(body: Mapping[str, Any]) -> bytes:
    return json.dumps(body, ensure_ascii=False, allow_nan=False, separators=(",", ":")).encode()


def _backoff(attempt: int) -> float:
    base = _BACKOFF_BASE * (2.0**attempt)
    jitter = random.uniform(1 - _JITTER, 1 + _JITTER)
    return min(base * jitter, _BACKOFF_CAP)


def parse_retry_after(value: str | None) -> float | None:
    """Seconds from a ``Retry-After`` header: delta-seconds or an HTTP date."""
    if value is None:
        return None
    value = value.strip()
    try:
        seconds = float(value)
    except ValueError:
        try:
            when = email.utils.parsedate_to_datetime(value)
        except (TypeError, ValueError):
            return None
        if when.tzinfo is None:
            when = when.replace(tzinfo=UTC)
        seconds = (when - datetime.now(UTC)).total_seconds()
    return max(seconds, 0.0) if math.isfinite(seconds) else None


_PROBLEM_MEMBERS = frozenset({"type", "title", "status", "code", "detail", "instance", "requestId"})


def _problem(response: Response) -> APIError:
    status = response.status
    retry_after = parse_retry_after(response.headers.get("Retry-After"))
    header_id = response.headers.get("X-Request-Id") or ""
    document: Any = None
    try:
        document = response.json()
    except ValueError:
        document = None
    if (
        isinstance(document, dict)
        and isinstance(document.get("code"), str)
        and isinstance(document.get("title"), str)
    ):
        detail = document.get("detail")
        request_id = document.get("requestId")
        return APIError(
            status=status,
            code=document["code"],
            title=document["title"],
            detail=detail if isinstance(detail, str) else None,
            request_id=request_id if isinstance(request_id, str) else header_id,
            retry_after=retry_after,
            extensions={k: v for k, v in document.items() if k not in _PROBLEM_MEMBERS},
        )
    return APIError(
        status=status,
        code=f"http_{status}",
        title=_reason(status),
        detail=None,
        request_id=header_id,
        retry_after=retry_after,
    )


def _reason(status: int) -> str:
    try:
        return HTTPStatus(status).phrase
    except ValueError:
        return f"HTTP {status}"
