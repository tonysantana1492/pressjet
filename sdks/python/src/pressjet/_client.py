"""The synchronous and asynchronous Pressjet clients."""

import asyncio
import base64
import binascii
import os
import re
import uuid
from collections.abc import Mapping, Sequence
from dataclasses import dataclass, field
from datetime import UTC, datetime
from enum import StrEnum
from types import TracebackType
from typing import Any, Literal, TypeAlias, TypedDict, TypeVar, cast

from ._batches import AsyncBatches, Batches
from ._builders import BinaryData, encode_binary
from ._documents import AsyncDocuments, Documents, _Calls
from ._errors import PressjetError
from ._signing import AsyncSigning, Signing
from ._transport import (
    DEFAULT_BASE_URL,
    DEFAULT_MAX_RESPONSE_BYTES,
    DEFAULT_MAX_RETRIES,
    DEFAULT_TIMEOUT,
    Call,
    Response,
    Settings,
    Transport,
    _encode_json,
)
from ._types import (
    AssociatedFile,
    Conformance,
    DocumentNode,
    EncryptionPermission,
    FieldLock,
    FontStyle,
    OverlayMark,
    RasterOptions,
    RevocationMode,
    RsaPadding,
    SignatureDigest,
    SignatureLevel,
    SignatureValidationReport,
    TextEdit,
    VerificationSettings,
    VisibleSignature,
)

API_VERSION = 1
PNG_DATA_URL_PREFIX = "data:image/png;base64,"

Document: TypeAlias = DocumentNode | Mapping[str, Any]
"""A document tree built with the builders, or the same shape as plain JSON data."""
Flow: TypeAlias = Mapping[str, Any]
"""A flow (``spec/flow.schema.json``) as plain JSON data."""
Binary: TypeAlias = BinaryData | str
"""Bytes (encoded as base64 by the SDK), or a string that is already base64 or a ``data:`` URL."""
Options: TypeAlias = RasterOptions | Mapping[str, Any]


class _FontSource(TypedDict):
    src: Binary
    """A TrueType or OpenType file: bytes (encoded as base64 by the SDK), or a base64 string."""


class FontFace(_FontSource, total=False):
    """A font sent with a request (``Fonts`` in ``spec/openapi.yaml``), which ``fontFamily`` may
    then name. Faces whose license forbids embedding are refused."""

    family: str
    """Defaults to the family the font file names."""
    weight: float
    """1 to 1000."""
    style: FontStyle


class HtmlCheckOptions(TypedDict, total=False):
    """Attachments, print profile and fonts for HTML, as ``check_html`` sends them."""

    stylesheets: Sequence[str]
    images: Mapping[str, Binary]
    """Resource names mapped to PNG or JPEG bytes. No URL is fetched."""
    options: Mapping[str, object]
    fetch: bool
    assets: Mapping[str, str]
    compat: bool
    onMissingResource: Literal["error", "browser", "omit"]
    pagination: Literal["smart", "chromium"]
    forms: Literal["static", "fillable"]
    omitImages: Sequence[str]
    profile: Literal[
        "standard", "pdf-ua-1", "pdf-ua-2", "pdf-a-2b", "pdf-a-3b", "pdf-a-4", "pdf-a-4f"
    ]
    associatedFiles: Sequence[AssociatedFile]
    facturX: str
    conformance: Conformance | Sequence[Conformance]
    created: str
    """When the document was made, ISO 8601; needed for PDF/A-2b."""
    lang: str
    """The document's language when the HTML has no ``lang`` attribute."""
    fontFamily: str
    """The default family when the CSS names none."""
    fonts: Sequence[FontFace]
    """Faces the CSS may name besides the embedded and installed ones; at most 32."""


class HtmlOptions(HtmlCheckOptions, total=False):
    """Attachments, print profile, fonts and engine for printing HTML with ``html``."""

    engine: Literal["native", "reference"]
    """``native`` (the default) compiles the HTML for the document engine; ``reference`` uses the
    server's optional WeasyPrint service."""
    verification: VerificationSettings
    """A verification code on every page, as the document property; the native engine only."""


VerificationSignature = Literal["valid", "invalid", "unchecked", "absent"]
"""``valid`` or ``invalid`` when a public key is known, ``unchecked`` when the code is signed but
no key is known, ``absent`` when the code carries no signature."""

_SIGNATURES: Mapping[str, VerificationSignature] = {
    "valid": "valid",
    "invalid": "invalid",
    "unchecked": "unchecked",
    "absent": "absent",
}


T = TypeVar("T")
S = TypeVar("S", bound="Client")
A = TypeVar("A", bound="AsyncClient")


@dataclass(frozen=True)
class PageImage:
    """One rendered page as a PNG image."""

    page_number: int
    width: int
    height: int
    png: bytes = field(repr=False)


@dataclass(frozen=True)
class Raster:
    """The answer of ``rasterize``: one image per rasterized page."""

    total_pages: int
    """Every page of the input, even when ``maximumPages`` rasterized fewer."""
    pages: list[PageImage]


@dataclass(frozen=True)
class Preview(Raster):
    """The answer of ``preview``: the PDF and one image per page."""

    pdf: bytes = field(repr=False)


class DiagnosticCode(StrEnum):
    """Every code a layout report may carry (``spec/check.schema.json``).

    ``Diagnostic.code`` is a plain ``str`` so a code added by a newer server still reads; it
    compares equal to these members.
    """

    INVALID_DOCUMENT = "invalid_document"
    """A key, type or value the format does not have; all unknown keys are listed at once."""
    LIMIT_EXCEEDED = "limit_exceeded"
    """The document passes a budget: pages, nodes or image pixels."""
    IGNORED_VALUE = "ignored_value"
    """A keyword style or a color whose value the format does not have; rendering ignores it."""
    COVERED_GLYPH = "covered_glyph"
    TABLE_COLUMN_SHIFT = "table_column_shift"
    FULL_FONT_EMBEDDING = "full_font_embedding"
    MISSING_GLYPH = "missing_glyph"
    """Characters no embedded font can draw; they would print as boxes."""
    UNSUPPORTED_SCRIPT = "unsupported_script"
    """Right-to-left text, which is not supported yet."""
    OUTSIDE_PAGE = "outside_page"
    """A node reaches past the page edge and is cut off."""
    OVERFLOWS_PARENT = "overflows_parent"
    """A node is larger than the view that holds it and may cover what follows."""
    CRAMPED_LINES = "cramped_lines"
    """Lines are closer together than the text is tall and print over one another."""
    WORD_BROKEN = "word_broken"
    """A column is so narrow that words are split between letters."""
    LOOSE_LINE = "loose_line"
    """A justified line whose spaces each widen by more than twice their own advance, so over three
    times their natural width."""
    HYPHENS_WITHOUT_LANGUAGE = "hyphens_without_language"
    """``hyphens: "auto"`` on text that has no language, so no word can be divided."""
    SPARSE_LAST_PAGE = "sparse_last_page"
    """The last page is nearly empty."""
    STRANDED_HEADING = "stranded_heading"
    """A heading sits at the bottom of a page, apart from its content."""
    LOW_RESOLUTION_IMAGE = "low_resolution_image"
    """An image is drawn larger than its pixels allow."""
    SHADOW_BUDGET = "shadow_budget"
    """Blurred shadows are left out: their masks would pass the document's shadow mask budget even
    at a lower resolution. One finding per document, at the first, with their ``count``."""
    UNSETTLED_FLOATS = "unsettled_floats"
    """The lines beside floats still moved when a page's layout passes reached their cap; the last
    pass is kept. One finding per page, at the first box whose lines had not settled."""
    BARCODE_TOO_SMALL = "barcode_too_small"
    """A barcode's modules are too small to scan reliably."""
    BARCODE_COVERED = "barcode_covered"
    """Something is drawn over a barcode or a verification code."""
    FONT_SUBSTITUTED = "font_substituted"
    """The font family lacks the weight or style asked for, or a family is not available."""
    INVALID_REQUEST = "invalid_request"
    """An HTML request field is unknown or malformed."""
    IGNORED_CSS = "ignored_css"
    """CSS the print profile cannot honour; it is left out."""
    IGNORED_HTML = "ignored_html"
    """HTML that is not rendered, such as scripts."""
    MISSING_RESOURCE = "missing_resource"
    """An image, style sheet or font file that is not attached."""
    HTML_TOO_DEEP = "html_too_deep"
    """HTML whose elements nest more than 512 levels deep."""
    HTML_TOO_MANY_ELEMENTS = "html_too_many_elements"
    """HTML that makes the parser create far more elements than its size explains."""
    HTML_TOO_LARGE = "html_too_large"
    """HTML with more elements and comments, styles or layout nodes than the node limit allows."""
    UNSUPPORTED_SVG = "unsupported_svg"
    """An inline SVG the renderer cannot draw."""
    UNSUPPORTED_GENERATED_CONTENT = "unsupported_generated_content"
    """CSS generated content the print profile does not have; it is left out."""
    DUPLICATE_FIELD_NAME = "duplicate_field_name"
    """A duplicate field received a unique PDF name."""
    INVALID_FIELD_NAME = "invalid_field_name"
    """An HTML field name was adjusted for PDF."""
    DUPLICATE_GENERATED_DESTINATION = "duplicate_generated_destination"
    """A generated reference to an HTML ``id`` that several elements have; the first is used."""
    HIDDEN_GENERATED_DESTINATION = "hidden_generated_destination"
    """A generated reference to an element with ``visibility: hidden``."""
    UNSUPPORTED_FOOTNOTE = "unsupported_footnote"
    """A footnote or endnote inside another."""
    HTML_TABLE_GRID = "html-table-grid"
    """A table whose row and column spans cannot be placed: they overlap, or are too many."""
    HTML_GRID_FALLBACK = "html-grid-fallback"
    """A CSS grid the native grid cannot hold, laid out as rows of its column tracks."""
    HTML_MULTICOL_NESTED = "html-multicol-nested"
    """Columns inside other columns, laid out as one column."""
    HTML_MULTICOL_SPAN_NESTED = "html-multicol-span-nested"
    """``column-span: all`` deeper than a child of the columns; the box stays in its column."""
    HTML_MULTICOL_PAGE_BREAK = "html-multicol-page-break"
    """A page break inside columns; it is ignored."""
    HTML_MULTICOL_POSITION = "html-multicol-position"
    """A positioned box in columns without the offsets that place it."""


@dataclass(frozen=True)
class Diagnostic:
    """One problem in a layout report, with its place and its fix."""

    code: str
    """What kind of problem; compare with ``DiagnosticCode``."""
    severity: Literal["error", "warning", "info"]
    """``error``: content is missing or unreadable, or the document cannot be rendered.
    ``warning``: the content is complete but the page looks wrong."""
    pointer: str
    """A JSON Pointer into the document; empty for the document itself."""
    message: str
    """What is wrong."""
    fix: str
    """What to change."""
    source: str | None = None
    line: int | None = None
    element: str | None = None
    page: int | None = None
    """The first page the problem appears on; ``None`` for problems found before layout."""
    characters: list[str] | None = None
    """``missing_glyph``: the first distinct code points without a glyph, as ``U+XXXX``."""
    count: int | None = None
    """``missing_glyph``, ``unsupported_script``: how many characters. ``shadow_budget``: how many
    shadows are left out."""
    overflow: dict[str, float] | None = None
    """``outside_page``, ``overflows_parent``: points past each edge, keyed by side."""
    lines: int | None = None
    """``word_broken``: lines that end inside a word. ``loose_line``: justified lines whose spaces
    stretch too far."""
    width: float | None = None
    """``word_broken``: the width of the text, in points."""
    filled: float | None = None
    """``sparse_last_page``: the share of the page used."""
    dpi: float | None = None
    """``low_resolution_image``: pixels per inch as drawn."""
    line_height: float | None = None
    """``cramped_lines``: the distance between lines, in points."""
    font_size: float | None = None
    """``cramped_lines``: the size of the text, in points."""
    module: float | None = None
    """``barcode_too_small``: the module width as drawn, in millimetres."""
    glyphs: int | None = None
    face: str | None = None
    bytes: int | None = None


@dataclass(frozen=True)
class CheckedPage:
    """One page of a checked document."""

    number: int
    width: float
    """Points."""
    height: float
    """Points."""
    filled: float
    """The share of the page's content height its flowing content reaches, from 0 to 1."""


@dataclass(frozen=True)
class Anchor:
    """Where a node with an ``id`` was placed: the page it first appears on and its box there."""

    id: str
    page: int
    """From 1."""
    x: float
    """Points from the page's left edge."""
    y: float
    """Points from the page's top edge."""
    width: float
    """Points."""
    height: float
    """Points."""


@dataclass(frozen=True)
class Check:
    """The answer of ``check``: what is wrong with a document's layout."""

    ok: bool
    """True when no diagnostic is an error."""
    page_count: int
    """The pages the document renders to; 0 when it cannot be rendered."""
    pages: list[CheckedPage]
    diagnostics: list[Diagnostic]
    """Errors precede warnings and information."""
    compatibility: Mapping[str, object] | None = None
    dropped: int = 0
    """Layout warnings omitted from the report."""
    anchors: list[Anchor] = field(default_factory=list)
    """Where each node with an ``id`` was placed; empty when no node has one."""

    @property
    def errors(self) -> list[Diagnostic]:
        """The diagnostics whose severity is ``error``."""
        return [diagnostic for diagnostic in self.diagnostics if diagnostic.severity == "error"]


@dataclass(frozen=True)
class Verification:
    """The answer of ``verify``: what a scanned verification code says, and whether it holds."""

    valid: bool
    """False when the text is not a verification code, names a page outside ``1…total_pages``,
    or the signature or the document contradicts it."""
    reason: str | None = None
    """Why the text is not a verification code."""
    id: str | None = None
    """The document's reference."""
    digest: str | None = None
    """The first 16 bytes of the SHA-256 of the canonical source, base64url."""
    page: int | None = None
    """The page the code was printed on, from 1."""
    total_pages: int | None = None
    signature: VerificationSignature | None = None
    """A code whose signature is ``absent`` or ``unchecked`` proves only what
    ``document_matches`` says."""
    document_matches: bool | None = None
    """Whether the code was printed from the ``layout`` sent; ``None`` when none was sent."""


TICKET_OPERATIONS = ("generate", "html", "preview", "check", "template-render", "job-pdf")
"""The operations a render ticket may carry."""


class _Operations:
    """Builds each operation's request and parses its answer; shared by both clients."""

    def __init__(
        self,
        api_key: str | None,
        base_url: str | None,
        timeout: float,
        max_retries: int,
        max_response_bytes: int,
        headers: Mapping[str, str] | None,
    ) -> None:
        if timeout <= 0:
            raise ValueError("timeout must be greater than 0")
        if max_retries < 0:
            raise ValueError("max_retries must be 0 or more")
        if max_response_bytes <= 0:
            raise ValueError("max_response_bytes must be greater than 0")
        resolved_url = base_url or os.environ.get("PRESSJET_URL") or DEFAULT_BASE_URL
        self.transport = Transport(
            Settings(
                api_key=api_key if api_key is not None else os.environ.get("PRESSJET_API_KEY"),
                base_url=resolved_url.rstrip("/"),
                timeout=timeout,
                max_retries=max_retries,
                max_response_bytes=max_response_bytes,
                headers=dict(headers or {}),
            )
        )

    @staticmethod
    def generate(document: Document, fonts: Sequence[FontFace] | None) -> Call[bytes]:
        body = _layout_body(document, fonts)
        return Call("POST", "/v1/generate", body, _bytes)

    @staticmethod
    def render_template(id: str, data: Mapping[str, Any]) -> Call[bytes]:
        if re.fullmatch(r"[a-z0-9][a-z0-9-]{0,63}", id) is None:
            raise ValueError("Invalid template ID")
        body = {"version": API_VERSION, "data": dict(data)}
        return Call("POST", f"/v1/templates/{id}/render", body, _bytes)

    @staticmethod
    def html(html: str, settings: HtmlOptions | None) -> Call[bytes]:
        return Call("POST", "/v1/html", _html_body(html, settings), _bytes)

    @staticmethod
    def html_multipart(
        html: str, images: Mapping[str, BinaryData], settings: HtmlOptions | None
    ) -> Call[bytes]:
        boundary = uuid.uuid4().hex
        form = [
            f'--{boundary}\r\nContent-Disposition: form-data; name="request"\r\n\r\n'.encode(),
            _encode_json(_html_body(html, settings)),
            b"\r\n",
        ]
        for name, data in images.items():
            if (
                name == "request"
                or len(name) > 256
                or any(
                    part in (".", "..") or re.fullmatch(r"[a-zA-Z0-9._-]+", part) is None
                    for part in name.split("/")
                )
            ):
                raise ValueError("Invalid image attachment name")
            form.extend(
                [
                    (
                        f"--{boundary}\r\n"
                        f'Content-Disposition: form-data; name="{name}"; filename="image"\r\n\r\n'
                    ).encode(),
                    bytes(data),
                    b"\r\n",
                ]
            )
        form.append(f"--{boundary}--\r\n".encode())
        content_type = f"multipart/form-data; boundary={boundary}"
        return Call("POST", "/v1/html", b"".join(form), _bytes, content_type)

    @staticmethod
    def preview(
        document: Document, options: Options | None, fonts: Sequence[FontFace] | None
    ) -> Call[Preview]:
        body = _layout_body(document, fonts)
        body["options"] = dict(options or {})
        return Call("POST", "/v1/preview", body, _preview)

    @staticmethod
    def check(document: Any, fonts: Sequence[FontFace] | None) -> Call[Check]:
        return Call("POST", "/v1/check", _layout_body(document, fonts), _check)

    @staticmethod
    def check_html(html: str, settings: HtmlCheckOptions | None) -> Call[Check]:
        return Call("POST", "/v1/check", _html_body(html, settings), _check)

    @staticmethod
    def verify(code: str, public_key: str | None, layout: Any) -> Call[Verification]:
        body: dict[str, Any] = {"version": API_VERSION, "code": code}
        if public_key is not None:
            body["publicKey"] = public_key
        if layout is not None:
            body["layout"] = layout
        return Call("POST", "/v1/verify", body, _verification)

    @staticmethod
    def draw(flow: Flow, append_pdfs: Sequence[Binary] | None) -> Call[bytes]:
        body: dict[str, Any] = {"version": API_VERSION, "flow": flow}
        if append_pdfs is not None:
            body["appendPdfs"] = [encode_binary(pdf) for pdf in append_pdfs]
        return Call("POST", "/v1/draw", body, _bytes)

    @staticmethod
    def merge(pdfs: Sequence[Binary]) -> Call[bytes]:
        body = {"version": API_VERSION, "pdfs": [encode_binary(pdf) for pdf in pdfs]}
        return Call("POST", "/v1/merge", body, _bytes)

    @staticmethod
    def overlay(
        pdf: Binary, marks: Sequence[OverlayMark], fonts: Sequence[FontFace] | None
    ) -> Call[bytes]:
        body: dict[str, Any] = {
            "version": API_VERSION,
            "pdf": encode_binary(pdf),
            "marks": list(marks),
        }
        if fonts is not None:
            body["fonts"] = _encode_fonts(fonts)
        return Call("POST", "/v1/overlay", body, _bytes)

    @staticmethod
    def edit_text(
        pdf: Binary,
        edits: Sequence[TextEdit],
        on_missing_glyph: Literal["error", "substitute"] | None,
        fonts: Sequence[FontFace] | None,
    ) -> Call[bytes]:
        body: dict[str, Any] = {
            "version": API_VERSION,
            "pdf": encode_binary(pdf),
            "edits": list(edits),
        }
        if on_missing_glyph is not None:
            body["onMissingGlyph"] = on_missing_glyph
        if fonts is not None:
            body["fonts"] = _encode_fonts(fonts)
        return Call("POST", "/v1/edit-text", body, _bytes)

    @staticmethod
    def read_text(pdf: Binary, pages: Sequence[int] | None) -> Call[list[dict[str, Any]]]:
        body: dict[str, Any] = {"version": API_VERSION, "pdf": encode_binary(pdf)}
        if pages is not None:
            body["options"] = {"pages": list(pages)}
        return Call("POST", "/v1/read-text", body, _text_pages)

    @staticmethod
    def rasterize(data: Binary, options: Options | None) -> Call[Raster]:
        body = {
            "version": API_VERSION,
            "bytes": encode_binary(data),
            "options": dict(options or {}),
        }
        return Call("POST", "/v1/rasterize", body, _raster)

    @staticmethod
    def sign(
        pdf: Binary,
        name: str,
        reason: str,
        signing_time: datetime | None,
        certify: bool | int,
        options: Mapping[str, Any],
    ) -> Call[bytes]:
        signature: dict[str, Any] = {
            "name": name,
            "reason": reason,
        }
        if signing_time is not None:
            signature["signingTime"] = rfc3339(signing_time)
        if certify is True or (not isinstance(certify, bool) and certify in (1, 2, 3)):
            signature["certify"] = certify
        elif certify is not False:
            raise ValueError("certify is True, False, 1, 2 or 3")
        signature.update({key: value for key, value in options.items() if value is not None})
        if "visible" in signature:
            visible = dict(signature["visible"])
            visible["rect"] = list(visible["rect"])
            signature["visible"] = visible
        body = {
            "version": API_VERSION,
            "pdf": encode_binary(pdf),
            "signature": signature,
        }
        return Call("POST", "/v1/sign", body, _bytes)

    @staticmethod
    def validate_signatures(
        pdf: Binary,
        trust_anchors: str | Sequence[str] | None,
        validation_time: datetime | None,
        revocation: RevocationMode | None,
    ) -> Call[SignatureValidationReport]:
        body: dict[str, Any] = {"version": API_VERSION, "pdf": encode_binary(pdf)}
        if trust_anchors is not None:
            body["trustAnchors"] = (
                trust_anchors if isinstance(trust_anchors, str) else list(trust_anchors)
            )
        if validation_time is not None:
            body["validationTime"] = rfc3339(validation_time)
        if revocation is not None:
            body["revocation"] = revocation
        return Call("POST", "/v1/validate-signatures", body, _validation_report)

    @staticmethod
    def encrypt(
        pdf: Binary,
        owner_password: str,
        user_password: str | None,
        permissions: Sequence[EncryptionPermission] | None,
        encrypt_metadata: bool | None,
    ) -> Call[bytes]:
        encryption: dict[str, Any] = {"ownerPassword": owner_password}
        if user_password is not None:
            encryption["userPassword"] = user_password
        if permissions is not None:
            encryption["permissions"] = list(permissions)
        if encrypt_metadata is not None:
            encryption["encryptMetadata"] = encrypt_metadata
        body = {"version": API_VERSION, "pdf": encode_binary(pdf), "encryption": encryption}
        return Call("POST", "/v1/encrypt", body, _bytes)

    @staticmethod
    def info() -> Call[dict[str, Any]]:
        return Call("GET", "/v1/info", None, _object)

    @staticmethod
    def health() -> Call[dict[str, Any]]:
        return Call("GET", "/health", None, _object)

    @staticmethod
    def create_ticket(
        operation: str,
        template: str | None,
        body: Any,
        origin: str | None,
        expires_in: int | None,
        single_use: bool = False,
        link: bool = False,
        job: str | None = None,
        filename: str | None = None,
    ) -> Call[dict[str, Any]]:
        if operation not in TICKET_OPERATIONS:
            raise ValueError(f"a ticket carries one of {', '.join(TICKET_OPERATIONS)}")
        if expires_in is not None and not 1 <= expires_in <= 3600:
            raise ValueError("expires_in is 1 to 3600 seconds")
        request: dict[str, Any] = {"version": 1, "operation": operation}
        for name, value in (
            ("template", template),
            ("body", body),
            ("origin", origin),
            ("expiresIn", expires_in),
            ("singleUse", single_use or None),
            ("link", link or None),
            ("job", job),
            ("filename", filename),
        ):
            if value is not None:
                request[name] = value
        return Call("POST", "/v1/tickets", request, _object)


class Client:
    """A Pressjet client.

    ``api_key`` falls back to ``PRESSJET_API_KEY`` and ``base_url`` to ``PRESSJET_URL``, else
    ``http://localhost:8080``. ``timeout`` (seconds) bounds a whole call including its retries.
    ``max_retries`` retries follow 429, 502, 503, 504 and connection failures. Answers larger
    than ``max_response_bytes`` raise ``ResponseTooLargeError``. ``headers`` go on every request.

    Every method also takes ``timeout`` and ``headers`` to override them for one call.
    """

    def __init__(
        self,
        *,
        api_key: str | None = None,
        base_url: str | None = None,
        timeout: float = DEFAULT_TIMEOUT,
        max_retries: int = DEFAULT_MAX_RETRIES,
        max_response_bytes: int = DEFAULT_MAX_RESPONSE_BYTES,
        headers: Mapping[str, str] | None = None,
    ) -> None:
        self._operations = _Operations(
            api_key, base_url, timeout, max_retries, max_response_bytes, headers
        )

    @property
    def base_url(self) -> str:
        return self._operations.transport.settings.base_url

    @property
    def signing(self) -> Signing:
        """The stateless signing calls (``/v1/signing/*``); see ``Signing``."""
        return Signing(self._run)

    @property
    def documents(self) -> Documents:
        """Saved documents: renders the server keeps for the key's project; see ``Documents``."""
        return Documents(self._run, _Calls(_layout_body, _html_body))

    @property
    def batches(self) -> Batches:
        """Batches: one stored template rendered for many records; see ``Batches``."""
        return Batches(self._run)

    def _run(self, call: Call[T], timeout: float | None, headers: Mapping[str, str] | None) -> T:
        response = self._operations.transport.send(
            call.method,
            call.path,
            call.body,
            timeout=timeout,
            headers=headers,
            content_type=call.content_type,
            redirects=call.redirects,
            presigned=call.presigned,
        )
        return call.parse(response)

    def generate(
        self,
        document: Document,
        *,
        fonts: Sequence[FontFace] | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> bytes:
        """Renders a document to PDF and returns its bytes.

        ``fonts`` are faces the document may name in ``fontFamily``, besides the embedded and
        installed ones.
        """
        return self._run(_Operations.generate(document, fonts), timeout, headers)

    def render_template(
        self,
        id: str,
        data: Mapping[str, Any],
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> bytes:
        """Renders application data against a template installed on the server."""
        return self._run(_Operations.render_template(id, data), timeout, headers)

    def html(
        self,
        html: str,
        settings: HtmlOptions | None = None,
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> bytes:
        """Prints populated HTML and its print CSS with the document engine.

        ``engine="reference"`` uses the server's optional WeasyPrint service instead.
        """
        return self._run(_Operations.html(html, settings), timeout, headers)

    def html_multipart(
        self,
        html: str,
        images: Mapping[str, BinaryData],
        settings: HtmlOptions | None = None,
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> bytes:
        """Prints HTML with binary PNG or JPEG attachments named by their image src."""
        return self._run(_Operations.html_multipart(html, images, settings), timeout, headers)

    def preview(
        self,
        document: Document,
        options: Options | None = None,
        *,
        fonts: Sequence[FontFace] | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> Preview:
        """Renders a document and returns the PDF with one PNG per page."""
        return self._run(_Operations.preview(document, options, fonts), timeout, headers)

    def check(
        self,
        document: Any,
        *,
        fonts: Sequence[FontFace] | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> Check:
        """Reports what is wrong with a document's layout, without rendering it.

        Every problem comes with its place as a JSON Pointer and a stated fix. A document that
        cannot be rendered is a report whose ``ok`` is false, not an error, so ``document`` may be
        any JSON value, such as one written by a model.
        """
        return self._run(_Operations.check(document, fonts), timeout, headers)

    def check_html(
        self,
        html: str,
        settings: HtmlCheckOptions | None = None,
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> Check:
        """Reports what is wrong with HTML printed as ``html`` would print it, without rendering.

        The compiler's findings, such as ignored CSS or a missing resource, come first.
        """
        return self._run(_Operations.check_html(html, settings), timeout, headers)

    def verify(
        self,
        code: str,
        *,
        public_key: str | None = None,
        layout: Document | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> Verification:
        """Reads the text of a scanned verification code, in either of its forms.

        The signature is checked with ``public_key`` (Ed25519, base64url, as ``info()`` lists it
        in ``verificationKey``) or else the server's own key. With ``layout``, the source document
        the issuer kept, the answer says whether the code was printed from it. Codes are public:
        a publishable key may call this.
        """
        return self._run(_Operations.verify(code, public_key, layout), timeout, headers)

    def draw(
        self,
        flow: Flow,
        append_pdfs: Sequence[Binary] | None = None,
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> bytes:
        """Draws a flow on fixed pages, optionally followed by the pages of other PDFs."""
        return self._run(_Operations.draw(flow, append_pdfs), timeout, headers)

    def merge(
        self,
        pdfs: Sequence[Binary],
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> bytes:
        """Joins PDFs into one, in order."""
        return self._run(_Operations.merge(pdfs), timeout, headers)

    def overlay(
        self,
        pdf: Binary,
        marks: Sequence[OverlayMark],
        *,
        fonts: Sequence[FontFace] | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> bytes:
        """Paints marks over the pages of an unsigned PDF, in order.

        Each mark's ``content`` is rendered into its box and drawn upright on the page as a
        reader shows it. ``fonts`` are faces the marks may name in ``fontFamily``.
        """
        return self._run(_Operations.overlay(pdf, marks, fonts), timeout, headers)

    def edit_text(
        self,
        pdf: Binary,
        edits: Sequence[TextEdit],
        *,
        on_missing_glyph: Literal["error", "substitute"] | None = None,
        fonts: Sequence[FontFace] | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> bytes:
        """Changes text an unsigned PDF already shows, in order.

        The new text takes the font, size and color of the old, and what follows it moves.
        ``on_missing_glyph="substitute"`` uses a similar font, or one of ``fonts``, for characters
        the PDF's own font lacks; by default they are refused.
        """
        call = _Operations.edit_text(pdf, edits, on_missing_glyph, fonts)
        return self._run(call, timeout, headers)

    def read_text(
        self,
        pdf: Binary,
        *,
        pages: Sequence[int] | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> list[dict[str, Any]]:
        """Reads the text blocks of a PDF, one item per page as ``spec/openapi.yaml`` describes.

        ``pages`` are numbers from 1; every page when absent.
        """
        return self._run(_Operations.read_text(pdf, pages), timeout, headers)

    def rasterize(
        self,
        data: Binary,
        options: Options | None = None,
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> Raster:
        """Turns a PDF's pages, or an image (set ``mimeType``), into PNG images."""
        return self._run(_Operations.rasterize(data, options), timeout, headers)

    def sign(
        self,
        pdf: Binary,
        *,
        name: str,
        reason: str,
        signing_time: datetime | None = None,
        certify: bool | int = False,
        level: SignatureLevel | None = None,
        field: str | None = None,
        visible: VisibleSignature | None = None,
        lock: FieldLock | None = None,
        digest: SignatureDigest | None = None,
        rsa_padding: RsaPadding | None = None,
        location: str | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> bytes:
        """Signs a PDF with the server's certificate, as a PAdES signature in an incremental
        revision: a signed PDF can be signed again and earlier signatures stay valid.

        ``signing_time`` is optional: leave it out and the server records its own clock (a time
        more than 300 seconds from it is refused). When given it must be timezone-aware and is
        sent as RFC 3339 in UTC. A naive ``datetime`` raises ``ValueError`` because its moment is
        ambiguous.

        ``level`` above ``B-B`` needs a time-stamp authority on the server. ``certify`` is
        ``True`` or ``1`` (no changes allowed afterwards), ``2`` (form filling and signing) or
        ``3`` (also annotations), and only on the first signature. ``visible`` shows the
        signature on a page; ``lock`` locks form fields; ``field`` signs or names a signature
        field.
        """
        options = {
            "level": level,
            "field": field,
            "visible": visible,
            "lock": lock,
            "digest": digest,
            "rsaPadding": rsa_padding,
            "location": location,
        }
        return self._run(
            _Operations.sign(pdf, name, reason, signing_time, certify, options), timeout, headers
        )

    def validate_signatures(
        self,
        pdf: Binary,
        *,
        trust_anchors: str | Sequence[str] | None = None,
        validation_time: datetime | None = None,
        revocation: RevocationMode | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> SignatureValidationReport:
        """Validates every signature and document time-stamp of a PDF, offline, against
        ``trust_anchors`` (PEM text) or the server's configured anchors.

        ``valid`` is true when every entry ``PASSED``. Revocation data comes from the PDF itself,
        so sign at ``B-LT`` or ``B-LTA`` to validate without the network."""
        call = _Operations.validate_signatures(pdf, trust_anchors, validation_time, revocation)
        return self._run(call, timeout, headers)

    def encrypt(
        self,
        pdf: Binary,
        *,
        owner_password: str,
        user_password: str | None = None,
        permissions: Sequence[EncryptionPermission] | None = None,
        encrypt_metadata: bool | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> bytes:
        """Protects an unsigned PDF with AES-256 passwords. ``permissions`` lists what the user
        password allows; none when absent. Signed PDFs are refused."""
        call = _Operations.encrypt(
            pdf, owner_password, user_password, permissions, encrypt_metadata
        )
        return self._run(call, timeout, headers)

    def create_ticket(
        self,
        operation: str,
        *,
        template: str | None = None,
        body: Any = None,
        origin: str | None = None,
        expires_in: int | None = None,
        single_use: bool = False,
        link: bool = False,
        job: str | None = None,
        filename: str | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> dict[str, Any]:
        """A render ticket (``POST /v1/tickets``), asked for with this client's secret key.

        ``operation`` is one of ``generate``, ``html``, ``preview``, ``check``,
        ``template-render`` (which names its ``template``) and ``job-pdf`` (which names its
        ``job``). With ``body`` the ticket accepts that exact request only, and the answer's
        ``body`` is the text the browser must send. ``origin`` is the browser origin, needed for
        CORS. ``single_use`` spends the ticket on its first successful answer. ``link`` makes the
        ticket carry ``body`` and open as the answer's ``url``; ``filename`` names the file a link
        or job PDF suggests. Hand the whole answer to the browser.
        """
        return self._run(
            _Operations.create_ticket(
                operation, template, body, origin, expires_in, single_use, link, job, filename
            ),
            timeout,
            headers,
        )

    def info(
        self,
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> dict[str, Any]:
        """What the server offers and its limits.

        ``verificationKey`` is the public key that signs verification codes (base64url), or
        ``None`` when the server signs none.
        """
        return self._run(_Operations.info(), timeout, headers)

    def health(
        self,
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> dict[str, Any]:
        """Liveness: ``{"status": "ok", "version": ...}``."""
        return self._run(_Operations.health(), timeout, headers)

    def close(self) -> None:
        """Releases resources. Each request uses its own connection, so this holds nothing."""

    def __enter__(self: S) -> S:
        return self

    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        traceback: TracebackType | None,
    ) -> None:
        self.close()


class AsyncClient:
    """The ``asyncio`` Pressjet client, with the same options and methods as ``Client``.

    Each call runs the standard-library HTTP transport in a worker thread with
    ``asyncio.to_thread``, so it never blocks the event loop. Cancelling a call stops waiting
    for it at once; the worker thread finishes the HTTP exchange in the background, bounded by
    the timeout.
    """

    def __init__(
        self,
        *,
        api_key: str | None = None,
        base_url: str | None = None,
        timeout: float = DEFAULT_TIMEOUT,
        max_retries: int = DEFAULT_MAX_RETRIES,
        max_response_bytes: int = DEFAULT_MAX_RESPONSE_BYTES,
        headers: Mapping[str, str] | None = None,
    ) -> None:
        self._operations = _Operations(
            api_key, base_url, timeout, max_retries, max_response_bytes, headers
        )

    @property
    def base_url(self) -> str:
        return self._operations.transport.settings.base_url

    @property
    def signing(self) -> AsyncSigning:
        """The stateless signing calls (``/v1/signing/*``); see ``AsyncSigning``."""
        return AsyncSigning(self._run)

    @property
    def documents(self) -> AsyncDocuments:
        """Saved documents; see ``AsyncDocuments``."""
        return AsyncDocuments(self._run, _Calls(_layout_body, _html_body))

    @property
    def batches(self) -> AsyncBatches:
        """Batches; see ``AsyncBatches``."""
        return AsyncBatches(self._run)

    async def _run(
        self, call: Call[T], timeout: float | None, headers: Mapping[str, str] | None
    ) -> T:
        response = await asyncio.to_thread(
            self._operations.transport.send,
            call.method,
            call.path,
            call.body,
            timeout=timeout,
            headers=headers,
            content_type=call.content_type,
            redirects=call.redirects,
            presigned=call.presigned,
        )
        return call.parse(response)

    async def generate(
        self,
        document: Document,
        *,
        fonts: Sequence[FontFace] | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> bytes:
        """Renders a document to PDF and returns its bytes."""
        return await self._run(_Operations.generate(document, fonts), timeout, headers)

    async def render_template(
        self,
        id: str,
        data: Mapping[str, Any],
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> bytes:
        """Renders application data against a template installed on the server."""
        return await self._run(_Operations.render_template(id, data), timeout, headers)

    async def html(
        self,
        html: str,
        settings: HtmlOptions | None = None,
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> bytes:
        """Prints populated HTML and its print CSS with the document engine.

        ``engine="reference"`` uses the server's optional WeasyPrint service instead.
        """
        return await self._run(_Operations.html(html, settings), timeout, headers)

    async def html_multipart(
        self,
        html: str,
        images: Mapping[str, BinaryData],
        settings: HtmlOptions | None = None,
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> bytes:
        """Prints HTML with binary PNG or JPEG attachments named by their image src."""
        return await self._run(_Operations.html_multipart(html, images, settings), timeout, headers)

    async def preview(
        self,
        document: Document,
        options: Options | None = None,
        *,
        fonts: Sequence[FontFace] | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> Preview:
        """Renders a document and returns the PDF with one PNG per page."""
        return await self._run(_Operations.preview(document, options, fonts), timeout, headers)

    async def check(
        self,
        document: Any,
        *,
        fonts: Sequence[FontFace] | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> Check:
        """Reports what is wrong with a document's layout, without rendering it.

        Every problem comes with its place as a JSON Pointer and a stated fix. A document that
        cannot be rendered is a report whose ``ok`` is false, not an error, so ``document`` may be
        any JSON value, such as one written by a model.
        """
        return await self._run(_Operations.check(document, fonts), timeout, headers)

    async def check_html(
        self,
        html: str,
        settings: HtmlCheckOptions | None = None,
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> Check:
        """Reports what is wrong with HTML printed as ``html`` would print it, without rendering."""
        return await self._run(_Operations.check_html(html, settings), timeout, headers)

    async def verify(
        self,
        code: str,
        *,
        public_key: str | None = None,
        layout: Document | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> Verification:
        """Reads the text of a scanned verification code, in either of its forms."""
        return await self._run(_Operations.verify(code, public_key, layout), timeout, headers)

    async def draw(
        self,
        flow: Flow,
        append_pdfs: Sequence[Binary] | None = None,
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> bytes:
        """Draws a flow on fixed pages, optionally followed by the pages of other PDFs."""
        return await self._run(_Operations.draw(flow, append_pdfs), timeout, headers)

    async def merge(
        self,
        pdfs: Sequence[Binary],
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> bytes:
        """Joins PDFs into one, in order."""
        return await self._run(_Operations.merge(pdfs), timeout, headers)

    async def overlay(
        self,
        pdf: Binary,
        marks: Sequence[OverlayMark],
        *,
        fonts: Sequence[FontFace] | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> bytes:
        """Paints marks over the pages of an unsigned PDF, in order.

        Each mark's ``content`` is rendered into its box and drawn upright on the page as a
        reader shows it. ``fonts`` are faces the marks may name in ``fontFamily``.
        """
        return await self._run(_Operations.overlay(pdf, marks, fonts), timeout, headers)

    async def edit_text(
        self,
        pdf: Binary,
        edits: Sequence[TextEdit],
        *,
        on_missing_glyph: Literal["error", "substitute"] | None = None,
        fonts: Sequence[FontFace] | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> bytes:
        """Changes text an unsigned PDF already shows, in order.

        The new text takes the font, size and color of the old, and what follows it moves.
        ``on_missing_glyph="substitute"`` uses a similar font, or one of ``fonts``, for characters
        the PDF's own font lacks; by default they are refused.
        """
        call = _Operations.edit_text(pdf, edits, on_missing_glyph, fonts)
        return await self._run(call, timeout, headers)

    async def read_text(
        self,
        pdf: Binary,
        *,
        pages: Sequence[int] | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> list[dict[str, Any]]:
        """Reads the text blocks of a PDF, one item per page as ``spec/openapi.yaml`` describes.

        ``pages`` are numbers from 1; every page when absent.
        """
        return await self._run(_Operations.read_text(pdf, pages), timeout, headers)

    async def rasterize(
        self,
        data: Binary,
        options: Options | None = None,
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> Raster:
        """Turns a PDF's pages, or an image (set ``mimeType``), into PNG images."""
        return await self._run(_Operations.rasterize(data, options), timeout, headers)

    async def sign(
        self,
        pdf: Binary,
        *,
        name: str,
        reason: str,
        signing_time: datetime | None = None,
        certify: bool | int = False,
        level: SignatureLevel | None = None,
        field: str | None = None,
        visible: VisibleSignature | None = None,
        lock: FieldLock | None = None,
        digest: SignatureDigest | None = None,
        rsa_padding: RsaPadding | None = None,
        location: str | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> bytes:
        """Signs a PDF with the server's certificate; an optional ``signing_time`` must be aware.

        See ``Client.sign`` for the options.
        """
        options = {
            "level": level,
            "field": field,
            "visible": visible,
            "lock": lock,
            "digest": digest,
            "rsaPadding": rsa_padding,
            "location": location,
        }
        return await self._run(
            _Operations.sign(pdf, name, reason, signing_time, certify, options), timeout, headers
        )

    async def validate_signatures(
        self,
        pdf: Binary,
        *,
        trust_anchors: str | Sequence[str] | None = None,
        validation_time: datetime | None = None,
        revocation: RevocationMode | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> SignatureValidationReport:
        """Validates every signature of a PDF; see ``Client.validate_signatures``."""
        call = _Operations.validate_signatures(pdf, trust_anchors, validation_time, revocation)
        return await self._run(call, timeout, headers)

    async def encrypt(
        self,
        pdf: Binary,
        *,
        owner_password: str,
        user_password: str | None = None,
        permissions: Sequence[EncryptionPermission] | None = None,
        encrypt_metadata: bool | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> bytes:
        """Protects an unsigned PDF with AES-256 passwords; see ``Client.encrypt``."""
        call = _Operations.encrypt(
            pdf, owner_password, user_password, permissions, encrypt_metadata
        )
        return await self._run(call, timeout, headers)

    async def create_ticket(
        self,
        operation: str,
        *,
        template: str | None = None,
        body: Any = None,
        origin: str | None = None,
        expires_in: int | None = None,
        single_use: bool = False,
        link: bool = False,
        job: str | None = None,
        filename: str | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> dict[str, Any]:
        """A render ticket (``POST /v1/tickets``), asked for with this client's secret key.

        ``operation`` is one of ``generate``, ``html``, ``preview``, ``check``,
        ``template-render`` (which names its ``template``) and ``job-pdf`` (which names its
        ``job``). With ``body`` the ticket accepts that exact request only, and the answer's
        ``body`` is the text the browser must send. ``origin`` is the browser origin, needed for
        CORS. ``single_use`` spends the ticket on its first successful answer. ``link`` makes the
        ticket carry ``body`` and open as the answer's ``url``; ``filename`` names the file a link
        or job PDF suggests. Hand the whole answer to the browser.
        """
        return await self._run(
            _Operations.create_ticket(
                operation, template, body, origin, expires_in, single_use, link, job, filename
            ),
            timeout,
            headers,
        )

    async def info(
        self,
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> dict[str, Any]:
        """What the server offers and its limits.

        ``verificationKey`` is the public key that signs verification codes (base64url), or
        ``None`` when the server signs none.
        """
        return await self._run(_Operations.info(), timeout, headers)

    async def health(
        self,
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> dict[str, Any]:
        """Liveness: ``{"status": "ok", "version": ...}``."""
        return await self._run(_Operations.health(), timeout, headers)

    async def aclose(self) -> None:
        """Releases resources. Each request uses its own connection, so this holds nothing."""

    async def __aenter__(self: A) -> A:
        return self

    async def __aexit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        traceback: TracebackType | None,
    ) -> None:
        await self.aclose()


def rfc3339(moment: datetime) -> str:
    """RFC 3339 in UTC, for example ``2026-01-02T03:04:05Z``. Naive datetimes are refused."""
    if moment.tzinfo is None or moment.tzinfo.utcoffset(moment) is None:
        raise ValueError(
            "signing_time must be timezone-aware, for example datetime.now(timezone.utc)"
        )
    utc = moment.astimezone(UTC)
    return utc.isoformat(timespec="microseconds" if utc.microsecond else "seconds").replace(
        "+00:00", "Z"
    )


def _layout_body(document: Any, fonts: Sequence[FontFace] | None) -> dict[str, Any]:
    body: dict[str, Any] = {"version": API_VERSION, "layout": document}
    if fonts is not None:
        body["fonts"] = _encode_fonts(fonts)
    return body


def _html_body(html: str, settings: HtmlCheckOptions | None) -> dict[str, Any]:
    body: dict[str, Any] = dict(settings or {})
    if settings is not None and "images" in settings:
        body["images"] = {url: encode_binary(value) for url, value in settings["images"].items()}
    if settings is not None and "fonts" in settings:
        body["fonts"] = _encode_fonts(settings["fonts"])
    if settings is not None and "conformance" in settings:
        conformance = settings["conformance"]
        body["conformance"] = conformance if isinstance(conformance, str) else list(conformance)
    body.update(version=API_VERSION, html=html)
    return body


def _encode_fonts(fonts: Sequence[FontFace]) -> list[dict[str, Any]]:
    return [{**font, "src": encode_binary(font["src"])} for font in fonts]


def _bytes(response: Response) -> bytes:
    return response.body


def _validation_report(response: Response) -> SignatureValidationReport:
    value = _object(response)
    if not isinstance(value.get("valid"), bool) or not isinstance(value.get("signatures"), list):
        raise PressjetError("the server answered with an invalid validation report")
    return cast(SignatureValidationReport, value)


def _object(response: Response) -> dict[str, Any]:
    value = _json(response)
    if not isinstance(value, dict):
        raise PressjetError("the server answered with JSON that is not an object")
    return value


def _text_pages(response: Response) -> list[dict[str, Any]]:
    pages = _object(response).get("pages")
    if not isinstance(pages, list) or not all(
        isinstance(page, dict) and isinstance(page.get("blocks"), list) for page in pages
    ):
        raise PressjetError("the server answered without the text of its pages")
    return cast("list[dict[str, Any]]", pages)


def _raster(response: Response) -> Raster:
    value = _object(response)
    return Raster(total_pages=_int(value, "totalPages"), pages=_pages(value))


def _preview(response: Response) -> Preview:
    value = _object(response)
    pdf = value.get("pdfBase64")
    if not isinstance(pdf, str):
        raise PressjetError("the preview answer has no pdfBase64")
    return Preview(
        total_pages=_int(value, "totalPages"),
        pages=_pages(value),
        pdf=_decode_base64(pdf, "pdfBase64"),
    )


def _check(response: Response) -> Check:
    value = _object(response)
    ok, pages, diagnostics = value.get("ok"), value.get("pages"), value.get("diagnostics")
    if not isinstance(ok, bool) or not isinstance(pages, list) or not isinstance(diagnostics, list):
        raise PressjetError("the answer is not a layout report")
    dropped = value.get("dropped", 0)
    anchors = value.get("anchors", [])
    if not isinstance(anchors, list):
        raise PressjetError("the layout report's anchors is not a list")
    return Check(
        ok=ok,
        compatibility=value.get("compatibility"),
        page_count=_int(value, "pageCount"),
        pages=[_checked_page(item) for item in pages],
        diagnostics=[_diagnostic(item) for item in diagnostics],
        dropped=dropped if isinstance(dropped, int) and not isinstance(dropped, bool) else 0,
        anchors=[_anchor(item) for item in anchors],
    )


def _anchor(item: Any) -> Anchor:
    if not isinstance(item, dict) or not isinstance(item.get("id"), str):
        raise PressjetError("an anchor is not an object with an id")
    return Anchor(
        id=item["id"],
        page=_int(item, "page"),
        x=_number(item, "x"),
        y=_number(item, "y"),
        width=_number(item, "width"),
        height=_number(item, "height"),
    )


def _checked_page(item: Any) -> CheckedPage:
    if not isinstance(item, dict):
        raise PressjetError("a checked page is not an object")
    return CheckedPage(
        number=_int(item, "number"),
        width=_number(item, "width"),
        height=_number(item, "height"),
        filled=_number(item, "filled"),
    )


def _diagnostic(item: Any) -> Diagnostic:
    if not isinstance(item, dict):
        raise PressjetError("a diagnostic is not an object")
    texts = {key: item.get(key) for key in ("code", "severity", "pointer", "message", "fix")}
    if not all(isinstance(value, str) for value in texts.values()):
        raise PressjetError("a diagnostic lacks its code, severity, pointer, message or fix")
    severity = texts["severity"]
    if severity not in ("error", "warning", "info"):
        raise PressjetError(f"a diagnostic has the unknown severity {severity!r}")
    characters = item.get("characters")
    overflow = item.get("overflow")
    return Diagnostic(
        code=str(texts["code"]),
        severity="error" if severity == "error" else "warning" if severity == "warning" else "info",
        source=item.get("source"),
        line=_optional_int(item.get("line")),
        element=item.get("element"),
        pointer=str(texts["pointer"]),
        message=str(texts["message"]),
        fix=str(texts["fix"]),
        page=_optional_int(item.get("page")),
        characters=[c for c in characters if isinstance(c, str)]
        if isinstance(characters, list)
        else None,
        glyphs=_optional_int(item.get("glyphs")),
        face=item.get("face"),
        bytes=_optional_int(item.get("bytes")),
        count=_optional_int(item.get("count")),
        overflow=(
            {side: float(amount) for side, amount in overflow.items() if _is_number(amount)}
            if isinstance(overflow, dict)
            else None
        ),
        lines=_optional_int(item.get("lines")),
        width=_optional_number(item.get("width")),
        filled=_optional_number(item.get("filled")),
        dpi=_optional_number(item.get("dpi")),
        line_height=_optional_number(item.get("lineHeight")),
        font_size=_optional_number(item.get("fontSize")),
        module=_optional_number(item.get("module")),
    )


def _verification(response: Response) -> Verification:
    value = _object(response)
    valid = value.get("valid")
    if not isinstance(valid, bool):
        raise PressjetError("the answer is not a verification")
    signature = value.get("signature")
    if signature is not None and (not isinstance(signature, str) or signature not in _SIGNATURES):
        raise PressjetError(f"the verification has the unknown signature {signature!r}")
    matches = value.get("documentMatches")
    return Verification(
        valid=valid,
        reason=_optional_str(value.get("reason")),
        id=_optional_str(value.get("id")),
        digest=_optional_str(value.get("digest")),
        page=_optional_int(value.get("page")),
        total_pages=_optional_int(value.get("totalPages")),
        signature=None if signature is None else _SIGNATURES[signature],
        document_matches=matches if isinstance(matches, bool) else None,
    )


def _is_number(value: Any) -> bool:
    return isinstance(value, (int, float)) and not isinstance(value, bool)


def _number(value: Mapping[str, Any], key: str) -> float:
    number = _optional_number(value.get(key))
    if number is None:
        raise PressjetError(f"the answer's {key} is not a number")
    return number


def _optional_number(value: Any) -> float | None:
    return float(value) if _is_number(value) else None


def _optional_int(value: Any) -> int | None:
    return value if isinstance(value, int) and not isinstance(value, bool) else None


def _optional_str(value: Any) -> str | None:
    return value if isinstance(value, str) else None


def _pages(value: Mapping[str, Any]) -> list[PageImage]:
    pages = value.get("pages")
    if not isinstance(pages, list):
        raise PressjetError("the answer has no pages list")
    images: list[PageImage] = []
    for item in pages:
        if not isinstance(item, dict):
            raise PressjetError("a page image is not an object")
        data_url = item.get("dataUrl")
        if not isinstance(data_url, str) or not data_url.startswith(PNG_DATA_URL_PREFIX):
            raise PressjetError("a page image is not a data:image/png;base64, URL")
        images.append(
            PageImage(
                page_number=_int(item, "pageNumber"),
                width=_int(item, "width"),
                height=_int(item, "height"),
                png=_decode_base64(data_url[len(PNG_DATA_URL_PREFIX) :], "dataUrl"),
            )
        )
    return images


def _int(value: Mapping[str, Any], key: str) -> int:
    number = value.get(key)
    if isinstance(number, bool) or not isinstance(number, int):
        raise PressjetError(f"the answer's {key} is not an integer")
    return number


def _json(response: Response) -> Any:
    try:
        return response.json()
    except ValueError as error:
        raise PressjetError("the server answered with something that is not JSON") from error


def _decode_base64(data: str, key: str) -> bytes:
    try:
        return base64.b64decode(data, validate=True)
    except (binascii.Error, ValueError) as error:
        raise PressjetError(f"the answer's {key} is not valid base64") from error
