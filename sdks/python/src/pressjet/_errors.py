"""Errors raised by the Pressjet client."""

from enum import StrEnum


class ErrorCode(StrEnum):
    """Every stable ``code`` a Pressjet problem answer may carry (``spec/openapi.yaml``).

    ``APIError.code`` is a plain ``str`` because an answer that is not a problem document gets
    the code ``http_<status>``; it still compares equal to these members.
    """

    UNAUTHORIZED = "unauthorized"
    FORBIDDEN = "forbidden"
    ORIGIN_NOT_ALLOWED = "origin_not_allowed"
    NOT_FOUND = "not_found"
    METHOD_NOT_ALLOWED = "method_not_allowed"
    UNSUPPORTED_MEDIA_TYPE = "unsupported_media_type"
    PAYLOAD_TOO_LARGE = "payload_too_large"
    REQUEST_TIMEOUT = "request_timeout"
    RATE_LIMITED = "rate_limited"
    SERVER_BUSY = "server_busy"
    SHUTTING_DOWN = "shutting_down"
    HTML_NOT_CONFIGURED = "html_not_configured"
    SIGNING_NOT_CONFIGURED = "signing_not_configured"
    INVALID_REQUEST = "invalid_request"
    INVALID_DOCUMENT = "invalid_document"
    LIMIT_EXCEEDED = "limit_exceeded"
    PDF_ALREADY_SIGNED = "pdf_already_signed"
    PDF_HAS_FORM_FIELDS = "pdf_has_form_fields"
    RENDER_TIMEOUT = "render_timeout"
    RENDER_FAILED = "render_failed"
    INTERNAL_ERROR = "internal_error"

    def __str__(self) -> str:
        return self.value


class PressjetError(Exception):
    """The base of every error this SDK raises."""


class APIError(PressjetError):
    """The server refused the request with a problem answer (RFC 9457).

    The message reads ``"<title>: <detail> (<code>, request <request_id>)"``.
    """

    status: int
    """The HTTP status."""
    code: str
    """The stable problem code (see ``ErrorCode``), or ``http_<status>`` for other answers."""
    title: str
    detail: str | None
    """For invalid requests and documents, what is wrong and where (a JSON Pointer)."""
    request_id: str
    """The request id the server answered with, for its logs. Empty when it sent none."""
    retry_after: float | None
    """Seconds the server asked to wait before retrying, when it sent ``Retry-After``."""

    def __init__(
        self,
        *,
        status: int,
        code: str,
        title: str,
        detail: str | None = None,
        request_id: str = "",
        retry_after: float | None = None,
    ) -> None:
        self.status = status
        self.code = code
        self.title = title
        self.detail = detail
        self.request_id = request_id
        self.retry_after = retry_after
        super().__init__(self._message())

    def _message(self) -> str:
        head = f"{self.title}: {self.detail}" if self.detail else self.title
        where = f"{self.code}, request {self.request_id}" if self.request_id else self.code
        return f"{head} ({where})"

    def __repr__(self) -> str:
        return (
            f"APIError(status={self.status!r}, code={self.code!r}, title={self.title!r}, "
            f"detail={self.detail!r}, request_id={self.request_id!r}, "
            f"retry_after={self.retry_after!r})"
        )


class PressjetConnectionError(PressjetError):
    """The server could not be reached or the connection failed. ``__cause__`` keeps the
    underlying error."""


class PressjetTimeoutError(PressjetConnectionError):
    """The request, including its retries, did not finish within the timeout."""


class ResponseTooLargeError(PressjetError):
    """The answer was larger than ``max_response_bytes`` and was not read."""

    def __init__(self, limit: int) -> None:
        self.limit = limit
        super().__init__(f"the response is larger than max_response_bytes ({limit} bytes)")
