"""The signing group over the shared wire fixture, for the sync and the async client."""

import asyncio
import base64
import copy
import json
import typing
from collections.abc import Callable, Sequence
from datetime import UTC, datetime, timedelta, timezone
from typing import Any

import pytest
from conftest import SPEC, FakeServer, Reply

from pressjet import (
    APIError,
    AsyncClient,
    AsyncSigning,
    Client,
    ErrorCode,
    PressjetError,
    Signing,
    SigningFieldInput,
    Transition,
)

FIXTURE: dict[str, Any] = json.loads(
    (SPEC / "fixtures" / "signing" / "wire.json").read_text(encoding="utf-8")
)
TOKEN = "03cMzxu51-goM3UuZKSNkJZTxIlxnok9.dGVzdA"


def expand(value: Any) -> Any:
    """Replaces each ``{"$ref": name}`` object by the top-level value of that name."""
    if isinstance(value, dict):
        if set(value) == {"$ref"}:
            return copy.deepcopy(FIXTURE[value["$ref"]])
        return {key: expand(item) for key, item in value.items()}
    if isinstance(value, list):
        return [expand(item) for item in value]
    return value


CASES: dict[str, dict[str, Any]] = {case["name"]: case for case in FIXTURE["cases"]}
ENVELOPE: Any = expand({"$ref": "envelope"})
EVENTS: list[dict[str, Any]] = expand({"$ref": "events"})


def b64(text: str) -> bytes:
    return base64.b64decode(text, validate=True)


class Runner:
    """Calls a signing method on the sync client, or on the async one through ``asyncio.run``."""

    def __init__(self, mode: str, server: FakeServer) -> None:
        self.mode = mode
        self.server = server

    def __call__(self, name: str, *args: Any, **kwargs: Any) -> Any:
        if self.mode == "sync":
            with Client(api_key="pj_sk_unit", base_url=self.server.url, max_retries=0) as client:
                return getattr(client.signing, name)(*args, **kwargs)

        async def go() -> Any:
            async with AsyncClient(
                api_key="pj_sk_unit", base_url=self.server.url, max_retries=0
            ) as client:
                return await getattr(client.signing, name)(*args, **kwargs)

        return asyncio.run(go())


@pytest.fixture(params=["sync", "async"])
def run(request: pytest.FixtureRequest, server: FakeServer) -> Runner:
    return Runner(request.param, server)


def answer(server: FakeServer, case_name: str) -> dict[str, Any]:
    """Queues the canned reply of a case and returns the case, request and response expanded."""
    case = CASES[case_name]
    response = expand(case["response"])
    status = case.get("status", 200)
    headers = {"Content-Type": "application/problem+json" if status != 200 else "application/json"}
    server.reply(Reply(status, json.dumps(response).encode(), headers))
    return {"path": case["path"], "request": expand(case["request"]), "response": response}


def sent(server: FakeServer, case: dict[str, Any]) -> None:
    [request] = server.received
    assert request.method == "POST"
    assert request.path == case["path"]
    assert request.json() == case["request"]
    assert "version" not in request.json()


def transition_matches(result: Transition, response: dict[str, Any]) -> None:
    assert isinstance(result, Transition)
    assert result.envelope == response["envelope"]
    assert result.events == response["events"]
    assert result.effects == response["effects"]


def case_prepare_template(run: Runner, server: FakeServer) -> None:
    case = answer(server, "prepareTemplate")
    request = case["request"]
    result = run(
        "prepare_template",
        request["templateId"],
        request["data"],
        template_sha256=request["templateSha256"],
    )
    sent(server, case)
    assert result.revision == case["response"]["revision"]
    assert result.pdf == b64(FIXTURE["pdf"])


def test_prepare_template_omits_empty_optionals(run: Runner, server: FakeServer) -> None:
    answer(server, "prepareTemplate")
    run("prepare_template", "agreement", template_sha256="")
    [request] = server.received
    assert request.json() == {"templateId": "agreement", "data": {}}


def case_prepare_pdf(run: Runner, server: FakeServer) -> None:
    case = answer(server, "preparePdf")
    revision = run("prepare_pdf", b64(FIXTURE["pdf"]), case["request"]["fields"])
    sent(server, case)
    assert revision == case["response"]["revision"]


def case_open(run: Runner, server: FakeServer) -> None:
    case = answer(server, "open")
    result = run("open", case["request"]["revision"], case["request"]["recipients"])
    sent(server, case)
    transition_matches(result, case["response"])


def case_open_with_expiry(run: Runner, server: FakeServer) -> None:
    case = answer(server, "openWithExpiry")
    expires = datetime(2026, 12, 9, 17, 57, 2, 785000, tzinfo=UTC)
    result = run(
        "open", case["request"]["revision"], case["request"]["recipients"], expires_at=expires
    )
    sent(server, case)
    transition_matches(result, case["response"])


def test_open_sends_a_zoned_expiry_in_utc_and_refuses_a_naive_one(
    run: Runner, server: FakeServer
) -> None:
    answer(server, "openWithExpiry")
    zone = timezone(timedelta(hours=2))
    run(
        "open",
        ENVELOPE["revision"],
        ["a@example.test"],
        expires_at=datetime(2026, 12, 9, 19, tzinfo=zone),
    )
    assert server.received[0].json()["expiresAt"] == "2026-12-09T17:00:00Z"
    with pytest.raises(ValueError, match="timezone"):
        run("open", ENVELOPE["revision"], ["a@example.test"], expires_at=datetime(2026, 12, 9))
    assert len(server.received) == 1


def case_view(run: Runner, server: FakeServer) -> None:
    case = answer(server, "view")
    view = run("view", case["request"]["envelope"], TOKEN)
    sent(server, case)
    assert view == case["response"]
    assert view["status"] == "open"
    assert view["decision"] is None


def case_decide(run: Runner, server: FakeServer) -> None:
    case = answer(server, "decide")
    request = case["request"]
    result = run(
        "decide",
        request["envelope"],
        TOKEN,
        request["decision"],
        client=request["client"],
        signature_image=b64(FIXTURE["png"]),
        initials_image=b64(FIXTURE["png"]),
    )
    sent(server, case)
    assert result.receipt == case["response"]["receipt"]
    assert result.transition is not None
    transition_matches(result.transition, case["response"]["transition"])


def case_decide_repeat_has_no_transition(run: Runner, server: FakeServer) -> None:
    case = answer(server, "decideRepeat")
    request = case["request"]
    result = run("decide", request["envelope"], TOKEN, request["decision"])
    sent(server, case)
    assert result.receipt == case["response"]["receipt"]
    assert result.transition is None


def test_decide_omits_empty_optionals(run: Runner, server: FakeServer) -> None:
    case = answer(server, "decide")
    decision = case["request"]["decision"]
    run("decide", ENVELOPE, TOKEN, decision)
    [request] = server.received
    assert set(request.json()) == {"envelope", "token", "decision"}


def test_decide_without_a_transition_member_is_unexpected(run: Runner, server: FakeServer) -> None:
    response = expand(CASES["decideRepeat"]["response"])
    del response["transition"]
    server.reply(Reply(200, json.dumps(response).encode(), {"Content-Type": "application/json"}))
    with pytest.raises(PressjetError, match="transition"):
        run("decide", ENVELOPE, TOKEN, CASES["decide"]["request"]["decision"])


def case_revoke(run: Runner, server: FakeServer) -> None:
    case = answer(server, "revoke")
    result = run("revoke", case["request"]["envelope"])
    sent(server, case)
    transition_matches(result, case["response"])


def case_seal(run: Runner, server: FakeServer) -> None:
    case = answer(server, "seal")
    result = run(
        "seal",
        case["request"]["envelope"],
        b64(FIXTURE["pdf"]),
        images=[b64(FIXTURE["png"]), b64(FIXTURE["png"])],
    )
    sent(server, case)
    transition_matches(result.transition, case["response"]["transition"])
    assert result.pdf == b64(FIXTURE["pdf"])
    assert result.evidence == b64(FIXTURE["evidence"])


def test_seal_omits_empty_images(run: Runner, server: FakeServer) -> None:
    answer(server, "seal")
    run("seal", ENVELOPE, b64(FIXTURE["pdf"]))
    [request] = server.received
    assert set(request.json()) == {"envelope", "pdf"}


def case_void(run: Runner, server: FakeServer) -> None:
    case = answer(server, "void")
    result = run("void", case["request"]["envelope"], case["request"]["reason"])
    sent(server, case)
    transition_matches(result, case["response"])


def case_void_copy(run: Runner, server: FakeServer) -> None:
    case = answer(server, "voidCopy")
    pdf = run("void_copy", case["request"]["envelope"], b64(FIXTURE["pdf"]), label="CANCELLED")
    sent(server, case)
    assert pdf == b64(FIXTURE["pdf"])


def test_void_copy_omits_an_empty_label(run: Runner, server: FakeServer) -> None:
    answer(server, "voidCopy")
    run("void_copy", ENVELOPE, b64(FIXTURE["pdf"]), label="")
    [request] = server.received
    assert set(request.json()) == {"envelope", "pdf"}


def case_effects(run: Runner, server: FakeServer) -> None:
    case = answer(server, "effects")
    effects = run("effects", case["request"]["envelope"])
    sent(server, case)
    assert effects == case["response"]["effects"]


def case_verify(run: Runner, server: FakeServer) -> None:
    case = answer(server, "verify")
    assert run("verify", case["request"]["envelope"], events=case["request"]["events"]) is None
    sent(server, case)


def test_verify_omits_events_when_none_are_given(run: Runner, server: FakeServer) -> None:
    answer(server, "verify")
    run("verify", ENVELOPE)
    [request] = server.received
    assert set(request.json()) == {"envelope"}


def test_verify_sends_an_empty_event_list(run: Runner, server: FakeServer) -> None:
    answer(server, "verify")
    run("verify", ENVELOPE, events=[])
    [request] = server.received
    assert b'"events":[]' in request.body
    assert request.json()["events"] == []


def test_prepare_pdf_takes_fields_with_a_required_mark() -> None:
    assert SigningFieldInput.__required_keys__ == {
        "role",
        "mark",
        "page",
        "x",
        "y",
        "width",
        "height",
    }
    assert "anchorId" not in SigningFieldInput.__annotations__
    hints = typing.get_type_hints(Signing.prepare_pdf)
    assert hints["fields"] == Sequence[SigningFieldInput]
    assert typing.get_type_hints(AsyncSigning.prepare_pdf)["fields"] == hints["fields"]


def test_the_envelope_goes_back_untouched(run: Runner, server: FakeServer) -> None:
    envelope = copy.deepcopy(ENVELOPE)
    events = copy.deepcopy(EVENTS)
    events.append(
        {**events[0], "seq": 5, "type": "revoked", "data": {}},
    )
    assert envelope["futureField"] == {"a": 1.5}
    envelope["revision"]["nestedFuture"] = {"keep": [], "empty": {}}
    events[0]["data"]["nestedFuture"] = {"empty": {}}
    answer(server, "verify")
    run("verify", envelope, events=events)
    [request] = server.received
    body = request.json()
    assert body["envelope"] == envelope
    assert body["envelope"]["revision"]["nestedFuture"] == {"keep": [], "empty": {}}
    assert body["events"][0]["data"]["nestedFuture"] == {"empty": {}}
    assert body["envelope"]["futureField"] == ENVELOPE["futureField"]
    assert body["events"][-1]["data"] == {}
    assert body["events"] == events


def test_what_comes_back_goes_back_untouched(run: Runner, server: FakeServer) -> None:
    case = answer(server, "open")
    opened = run("open", case["request"]["revision"], ["ana@example.test", "luis@example.test"])
    assert opened.envelope["futureField"] == ENVELOPE["futureField"]
    server.received.clear()
    answer(server, "revoke")
    run("revoke", opened.envelope)
    assert server.received[0].json()["envelope"] == ENVELOPE


def case_refusals_keep_their_code_and_details(run: Runner, server: FakeServer) -> None:
    case = answer(server, "signerCountInvalid")
    with pytest.raises(APIError) as caught:
        run("open", case["request"]["revision"], case["request"]["recipients"])
    error = caught.value
    assert error.status == 422
    assert error.code == ErrorCode.SIGNER_COUNT_INVALID
    assert error.code == "signer_count_invalid"
    assert error.title == "An envelope needs 1 to 32 signers"
    assert error.request_id == "req_signer_count_invalid"
    assert error.extensions["max"] == 32
    assert error.extensions == {"max": 32}


def case_a_seal_refusal_raises(run: Runner, server: FakeServer) -> None:
    case = answer(server, "envelopeSealInvalid")
    with pytest.raises(APIError) as caught:
        run("view", case["request"]["envelope"], TOKEN)
    assert caught.value.code == ErrorCode.ENVELOPE_SEAL_INVALID
    assert caught.value.extensions == {}


def test_signing_routes_are_retried(server: FakeServer, sleeps: list[float]) -> None:
    case = CASES["revoke"]
    server.reply(
        Reply(503, b"{}", {"Retry-After": "0"}),
        Reply(200, json.dumps(expand(case["response"])).encode(), {}),
    )
    with Client(api_key="pj_sk_unit", base_url=server.url) as client:
        client.signing.revoke(ENVELOPE)
    assert len(server.received) == 2


HANDLED: dict[str, Callable[[Runner, FakeServer], None]] = {
    "prepareTemplate": case_prepare_template,
    "preparePdf": case_prepare_pdf,
    "open": case_open,
    "openWithExpiry": case_open_with_expiry,
    "view": case_view,
    "decide": case_decide,
    "decideRepeat": case_decide_repeat_has_no_transition,
    "revoke": case_revoke,
    "seal": case_seal,
    "void": case_void,
    "voidCopy": case_void_copy,
    "effects": case_effects,
    "verify": case_verify,
    "signerCountInvalid": case_refusals_keep_their_code_and_details,
    "envelopeSealInvalid": case_a_seal_refusal_raises,
}


def test_every_fixture_case_is_handled() -> None:
    assert set(HANDLED) == set(CASES)


@pytest.mark.parametrize("name", list(CASES))
def test_fixture_case(name: str, run: Runner, server: FakeServer) -> None:
    HANDLED[name](run, server)


def test_the_new_codes_exist() -> None:
    codes = {
        "clock_behind", "consent_required", "decision_already_recorded",
        "decline_has_signature_values", "distinct_recipients_required", "envelope_closed",
        "envelope_expired", "envelope_seal_invalid", "envelope_version_unsupported",
        "event_chain_broken", "expiry_invalid", "incompatible_template", "invitation_invalid",
        "layout_invalid", "prepared_pdf_too_large", "prior_acceptance_changed",
        "recipient_count_mismatch", "revision_hash_mismatch", "signature_image_invalid",
        "signature_image_missing", "signature_initials_invalid", "signature_name_invalid",
        "signer_count_invalid", "signing_failed", "signing_field_invalid",
        "signing_keys_not_configured", "template_changed", "void_reason_invalid",
        "waiting_for_previous_signer",
    }  # fmt: skip
    assert codes <= {code.value for code in ErrorCode}
