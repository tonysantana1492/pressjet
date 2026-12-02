"""The stateless signing calls (``/v1/signing/*``), sync and async.

You keep the envelope and its events in your own storage and pass the envelope back with each
call; PressJet keeps nothing. A call that changes the envelope answers a ``Transition``: store
its envelope and events in one transaction, then perform its effects. Refusals raise ``APIError``.
The routes are stateless, so the client's retries apply.
"""

import base64
import binascii
from collections.abc import Awaitable, Callable, Mapping, Sequence
from dataclasses import dataclass, field
from datetime import UTC, datetime
from typing import Any, TypeVar

from ._builders import BinaryData, encode_binary
from ._errors import PressjetError
from ._transport import Call, Response
from ._types import (
    ClientFacts,
    Decision,
    Effect,
    Envelope,
    Receipt,
    Revision,
    SignerView,
    SigningEvent,
    SigningField,
)

T = TypeVar("T")
Bytes = BinaryData | str
"""Bytes (encoded as base64 by the SDK), or a string that is already base64."""

_Run = Callable[[Call[T], float | None, Mapping[str, str] | None], T]
_AsyncRun = Callable[[Call[T], float | None, Mapping[str, str] | None], Awaitable[T]]


@dataclass(frozen=True)
class Transition:
    """What a call that changes the envelope answers. ``envelope`` and ``events`` are the very
    values the server sent: store them as they are."""

    envelope: Envelope
    events: list[SigningEvent]
    effects: list[Effect]


@dataclass(frozen=True)
class PreparedTemplate:
    """The answer of ``prepare_template``. Keep the PDF: every later step and the seal need the
    same bytes."""

    revision: Revision
    pdf: bytes = field(repr=False)


@dataclass(frozen=True)
class Decided:
    """The answer of ``decide``."""

    receipt: Receipt
    transition: Transition | None
    """``None`` when the same decision was already recorded: there is nothing to store."""


@dataclass(frozen=True)
class Sealed:
    """The answer of ``seal``: the transition, the sealed PDF and the evidence file."""

    transition: Transition
    pdf: bytes = field(repr=False)
    evidence: bytes = field(repr=False)


class _Operations:
    """Builds each call and parses its answer; shared by ``Signing`` and ``AsyncSigning``."""

    @staticmethod
    def prepare_template(
        template_id: str, data: Mapping[str, Any] | None, template_sha256: str | None
    ) -> Call[PreparedTemplate]:
        body: dict[str, Any] = {"templateId": template_id, "data": dict(data or {})}
        if template_sha256:
            body["templateSha256"] = template_sha256
        return Call("POST", "/v1/signing/prepare", body, _prepared_template)

    @staticmethod
    def prepare_pdf(pdf: Bytes, fields: Sequence[SigningField]) -> Call[Revision]:
        body = {"pdf": encode_binary(pdf), "fields": list(fields)}
        return Call("POST", "/v1/signing/prepare", body, _revision)

    @staticmethod
    def open(
        revision: Revision, recipients: Sequence[str], expires_at: datetime | None
    ) -> Call[Transition]:
        body: dict[str, Any] = {"revision": revision, "recipients": list(recipients)}
        if expires_at is not None:
            body["expiresAt"] = _instant(expires_at)
        return Call("POST", "/v1/signing/open", body, _transition)

    @staticmethod
    def view(envelope: Envelope, token: str) -> Call[SignerView]:
        body = {"envelope": envelope, "token": token}
        return Call("POST", "/v1/signing/view", body, _view)

    @staticmethod
    def decide(
        envelope: Envelope,
        token: str,
        decision: Decision,
        client: ClientFacts | None,
        signature_image: Bytes | None,
        initials_image: Bytes | None,
    ) -> Call[Decided]:
        body: dict[str, Any] = {"envelope": envelope, "token": token, "decision": decision}
        if client:
            body["client"] = client
        if signature_image is not None:
            body["signatureImage"] = encode_binary(signature_image)
        if initials_image is not None:
            body["initialsImage"] = encode_binary(initials_image)
        return Call("POST", "/v1/signing/decide", body, _decided)

    @staticmethod
    def revoke(envelope: Envelope) -> Call[Transition]:
        return Call("POST", "/v1/signing/revoke", {"envelope": envelope}, _transition)

    @staticmethod
    def seal(envelope: Envelope, pdf: Bytes, images: Sequence[Bytes]) -> Call[Sealed]:
        body: dict[str, Any] = {"envelope": envelope, "pdf": encode_binary(pdf)}
        if images:
            body["images"] = [encode_binary(image) for image in images]
        return Call("POST", "/v1/signing/seal", body, _sealed)

    @staticmethod
    def void(envelope: Envelope, reason: str) -> Call[Transition]:
        body = {"envelope": envelope, "reason": reason}
        return Call("POST", "/v1/signing/void", body, _transition)

    @staticmethod
    def void_copy(envelope: Envelope, pdf: Bytes, label: str | None) -> Call[bytes]:
        body: dict[str, Any] = {"envelope": envelope, "pdf": encode_binary(pdf)}
        if label:
            body["label"] = label
        return Call("POST", "/v1/signing/void-copy", body, _void_copy)

    @staticmethod
    def effects(envelope: Envelope) -> Call[list[Effect]]:
        return Call("POST", "/v1/signing/effects", {"envelope": envelope}, _effects)

    @staticmethod
    def verify(envelope: Envelope, events: Sequence[SigningEvent] | None) -> Call[None]:
        body: dict[str, Any] = {"envelope": envelope}
        if events is not None:
            body["events"] = list(events)
        return Call("POST", "/v1/signing/verify", body, _verified)


class Signing:
    """The signing calls of a ``Client``: ``client.signing``.

    Envelopes, revisions and events are opaque: pass back the values you received, as parsed.
    Every method also takes ``timeout`` and ``headers`` to override them for one call.
    """

    def __init__(self, run: _Run[Any]) -> None:
        self._run = run

    def prepare_template(
        self,
        template_id: str,
        data: Mapping[str, Any] | None = None,
        *,
        template_sha256: str | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> PreparedTemplate:
        """Renders a template of the server's registry and fixes the revision. With
        ``template_sha256`` set, refuses with ``template_changed`` unless the registry template
        has that digest."""
        call = _Operations.prepare_template(template_id, data, template_sha256)
        return self._run(call, timeout, headers)  # type: ignore[no-any-return]

    def prepare_pdf(
        self,
        pdf: Bytes,
        fields: Sequence[SigningField],
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> Revision:
        """Prepares your own PDF with 1 to 256 signing fields and returns the revision."""
        return self._run(_Operations.prepare_pdf(pdf, fields), timeout, headers)  # type: ignore[no-any-return]

    def open(
        self,
        revision: Revision,
        recipients: Sequence[str],
        *,
        expires_at: datetime | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> Transition:
        """Opens an envelope for the recipients, one email address per signing slot in signing
        order. ``expires_at`` must be timezone-aware; ``None`` is the server's default."""
        call = _Operations.open(revision, recipients, expires_at)
        return self._run(call, timeout, headers)  # type: ignore[no-any-return]

    def view(
        self,
        envelope: Envelope,
        token: str,
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> SignerView:
        """What the holder of an invitation token sees of the envelope."""
        return self._run(_Operations.view(envelope, token), timeout, headers)  # type: ignore[no-any-return]

    def decide(
        self,
        envelope: Envelope,
        token: str,
        decision: Decision,
        *,
        client: ClientFacts | None = None,
        signature_image: Bytes | None = None,
        initials_image: Bytes | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> Decided:
        """Records a signer's decision. ``Decided.transition`` is ``None`` when the same decision
        was already recorded."""
        call = _Operations.decide(
            envelope, token, decision, client, signature_image, initials_image
        )
        return self._run(call, timeout, headers)  # type: ignore[no-any-return]

    def revoke(
        self,
        envelope: Envelope,
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> Transition:
        """Withdraws the invitations."""
        return self._run(_Operations.revoke(envelope), timeout, headers)  # type: ignore[no-any-return]

    def seal(
        self,
        envelope: Envelope,
        pdf: Bytes,
        *,
        images: Sequence[Bytes] = (),
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> Sealed:
        """Seals the signed PDF (the exact bytes of the revision) and builds the evidence file.
        ``images`` are the signers' drawn images, when they drew any."""
        return self._run(_Operations.seal(envelope, pdf, images), timeout, headers)  # type: ignore[no-any-return]

    def void(
        self,
        envelope: Envelope,
        reason: str,
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> Transition:
        """Voids the envelope."""
        return self._run(_Operations.void(envelope, reason), timeout, headers)  # type: ignore[no-any-return]

    def void_copy(
        self,
        envelope: Envelope,
        pdf: Bytes,
        *,
        label: str | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> bytes:
        """Returns the PDF marked as void; ``label`` is the text across every page."""
        return self._run(_Operations.void_copy(envelope, pdf, label), timeout, headers)  # type: ignore[no-any-return]

    def effects(
        self,
        envelope: Envelope,
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> list[Effect]:
        """The effects the envelope still calls for."""
        return self._run(_Operations.effects(envelope), timeout, headers)  # type: ignore[no-any-return]

    def verify(
        self,
        envelope: Envelope,
        *,
        events: Sequence[SigningEvent] | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> None:
        """Checks the envelope's seal, and its event chain when ``events`` is given. Returns
        nothing; a refusal raises ``APIError``."""
        self._run(_Operations.verify(envelope, events), timeout, headers)


class AsyncSigning:
    """The signing calls of an ``AsyncClient``: ``client.signing``, with the methods of
    ``Signing`` as coroutines."""

    def __init__(self, run: _AsyncRun[Any]) -> None:
        self._run = run

    async def prepare_template(
        self,
        template_id: str,
        data: Mapping[str, Any] | None = None,
        *,
        template_sha256: str | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> PreparedTemplate:
        """See ``Signing.prepare_template``."""
        call = _Operations.prepare_template(template_id, data, template_sha256)
        return await self._run(call, timeout, headers)  # type: ignore[no-any-return]

    async def prepare_pdf(
        self,
        pdf: Bytes,
        fields: Sequence[SigningField],
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> Revision:
        """See ``Signing.prepare_pdf``."""
        return await self._run(_Operations.prepare_pdf(pdf, fields), timeout, headers)  # type: ignore[no-any-return]

    async def open(
        self,
        revision: Revision,
        recipients: Sequence[str],
        *,
        expires_at: datetime | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> Transition:
        """See ``Signing.open``."""
        call = _Operations.open(revision, recipients, expires_at)
        return await self._run(call, timeout, headers)  # type: ignore[no-any-return]

    async def view(
        self,
        envelope: Envelope,
        token: str,
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> SignerView:
        """See ``Signing.view``."""
        return await self._run(_Operations.view(envelope, token), timeout, headers)  # type: ignore[no-any-return]

    async def decide(
        self,
        envelope: Envelope,
        token: str,
        decision: Decision,
        *,
        client: ClientFacts | None = None,
        signature_image: Bytes | None = None,
        initials_image: Bytes | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> Decided:
        """See ``Signing.decide``."""
        call = _Operations.decide(
            envelope, token, decision, client, signature_image, initials_image
        )
        return await self._run(call, timeout, headers)  # type: ignore[no-any-return]

    async def revoke(
        self,
        envelope: Envelope,
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> Transition:
        """See ``Signing.revoke``."""
        return await self._run(_Operations.revoke(envelope), timeout, headers)  # type: ignore[no-any-return]

    async def seal(
        self,
        envelope: Envelope,
        pdf: Bytes,
        *,
        images: Sequence[Bytes] = (),
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> Sealed:
        """See ``Signing.seal``."""
        return await self._run(_Operations.seal(envelope, pdf, images), timeout, headers)  # type: ignore[no-any-return]

    async def void(
        self,
        envelope: Envelope,
        reason: str,
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> Transition:
        """See ``Signing.void``."""
        return await self._run(_Operations.void(envelope, reason), timeout, headers)  # type: ignore[no-any-return]

    async def void_copy(
        self,
        envelope: Envelope,
        pdf: Bytes,
        *,
        label: str | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> bytes:
        """See ``Signing.void_copy``."""
        call = _Operations.void_copy(envelope, pdf, label)
        return await self._run(call, timeout, headers)  # type: ignore[no-any-return]

    async def effects(
        self,
        envelope: Envelope,
        *,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> list[Effect]:
        """See ``Signing.effects``."""
        return await self._run(_Operations.effects(envelope), timeout, headers)  # type: ignore[no-any-return]

    async def verify(
        self,
        envelope: Envelope,
        *,
        events: Sequence[SigningEvent] | None = None,
        timeout: float | None = None,
        headers: Mapping[str, str] | None = None,
    ) -> None:
        """See ``Signing.verify``."""
        await self._run(_Operations.verify(envelope, events), timeout, headers)


def _instant(moment: datetime) -> str:
    if moment.tzinfo is None or moment.tzinfo.utcoffset(moment) is None:
        raise ValueError(
            "expires_at must be timezone-aware, for example datetime.now(timezone.utc)"
        )
    utc = moment.astimezone(UTC)
    return utc.isoformat(timespec="milliseconds" if utc.microsecond else "seconds").replace(
        "+00:00", "Z"
    )


def _object(value: Any, what: str) -> dict[str, Any]:
    if not isinstance(value, dict):
        raise PressjetError(f"the signing answer's {what} is not an object")
    return value


def _answer(response: Response) -> dict[str, Any]:
    try:
        value = response.json()
    except ValueError as error:
        raise PressjetError("the server answered with something that is not JSON") from error
    return _object(value, "body")


def _member(value: Mapping[str, Any], key: str) -> Any:
    if key not in value:
        raise PressjetError(f'the signing answer has no "{key}"')
    return value[key]


def _bytes_member(value: Mapping[str, Any], key: str) -> bytes:
    text = _member(value, key)
    if not isinstance(text, str):
        raise PressjetError(f'the signing answer\'s "{key}" is not a string')
    try:
        return base64.b64decode(text, validate=True)
    except (binascii.Error, ValueError) as error:
        raise PressjetError(f'the signing answer\'s "{key}" is not valid base64') from error


def _transition_of(value: Any) -> Transition:
    parts = _object(value, "transition")
    envelope = _object(_member(parts, "envelope"), "envelope")
    events, effects = _member(parts, "events"), _member(parts, "effects")
    if not isinstance(events, list) or not isinstance(effects, list):
        raise PressjetError("the signing transition's events and effects must be lists")
    # The values are passed through as parsed, never rebuilt.
    return Transition(envelope=envelope, events=events, effects=effects)  # type: ignore[arg-type]


def _transition(response: Response) -> Transition:
    return _transition_of(_answer(response))


def _prepared_template(response: Response) -> PreparedTemplate:
    body = _answer(response)
    revision = _object(_member(body, "revision"), "revision")
    return PreparedTemplate(revision=revision, pdf=_bytes_member(body, "pdf"))  # type: ignore[arg-type]


def _revision(response: Response) -> Revision:
    return _object(_member(_answer(response), "revision"), "revision")  # type: ignore[return-value]


def _view(response: Response) -> SignerView:
    return _answer(response)  # type: ignore[return-value]


def _decided(response: Response) -> Decided:
    body = _answer(response)
    receipt = _object(_member(body, "receipt"), "receipt")
    # Only an explicit null means "already recorded"; a missing member is a broken answer.
    inner = _member(body, "transition")
    return Decided(
        receipt=receipt,  # type: ignore[arg-type]
        transition=None if inner is None else _transition_of(inner),
    )


def _sealed(response: Response) -> Sealed:
    body = _answer(response)
    return Sealed(
        transition=_transition_of(_member(body, "transition")),
        pdf=_bytes_member(body, "pdf"),
        evidence=_bytes_member(body, "evidence"),
    )


def _void_copy(response: Response) -> bytes:
    return _bytes_member(_answer(response), "pdf")


def _effects(response: Response) -> list[Effect]:
    effects = _member(_answer(response), "effects")
    if not isinstance(effects, list):
        raise PressjetError('the signing answer\'s "effects" is not a list')
    return effects


def _verified(response: Response) -> None:
    return None
