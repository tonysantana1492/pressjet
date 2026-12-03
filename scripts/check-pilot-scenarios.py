#!/usr/bin/env python3
"""Pin the signing pilot's observable answers: status and body of every scenario request.

`--write` records the baseline. `--check` runs the same scenarios and fails with a diff when any
answer differs. Ids, instants, hashes and invitation tokens are replaced by placeholders, so two runs
against fresh databases give identical output.

The answers also depend on the `examples/signing/*` templates (their roles and boxes) and on text
metrics (which names and initials fit a box). A change to either shows up as a baseline diff: review
it, and re-run `--write` only deliberately, when the new answers are the intended ones.
"""

import argparse
import base64
import difflib
import hmac
import importlib.util
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import time
from hashlib import sha256

ROOT = Path(__file__).resolve().parents[1]
BASELINE = ROOT / "spec/fixtures/signing/pilot-scenarios.json"

# The pilot's setup lives in check-native-signing.py; its file name is not importable as a module.
_spec = importlib.util.spec_from_file_location("check_native_signing", ROOT / "scripts/check-native-signing.py")
native = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(native)

CONSENT = "I have reviewed this version of the agreement and agree to sign it electronically."
CONSENT_VERSION = "pressjet-en-v1"
AGENT = "Mozilla/5.0 PressJet-Scenarios/1"
OMIT = object()
ID_KEYS = {"envelopeId", "revisionId", "receiptId", "participantId", "priorAcceptanceId"}
SHA_KEYS = {"pdfSha256", "finalPdfSha256", "evidenceSha256", "templateSha256"}


def canonical(value):
    if isinstance(value, dict):
        return {key: canonical(value[key]) for key in sorted(value)}
    if isinstance(value, list):
        return [canonical(item) for item in value]
    return value


def placeholders(value, key=None):
    """Replace every volatile value by a placeholder named after what it is."""
    if isinstance(value, dict):
        return {name: placeholders(item, name) for name, item in value.items()}
    if isinstance(value, list):
        return [placeholders(item) for item in value]
    if value is None:
        return None
    if isinstance(value, str):
        # A malformed value is kept in the placeholder, so it shows up as a diff and not as a traceback.
        if key in ID_KEYS:
            return "<id>" if value else f"<id:BAD {value!r}>"
        if key in SHA_KEYS:
            return "<sha256>" if re.fullmatch(r"[0-9a-f]{64}", value) else f"<sha256:BAD {value!r}>"
        if key == "acceptedAt":
            return "<instant:µs>" if re.search(r"\.\d{6}Z$", value) else f"<instant:BAD {value!r}>"
        value = re.sub(r"/revisions/[0-9a-z]+/pdf", "/revisions/<id>/pdf", value)
        return re.sub(r"#[A-Za-z0-9_-]{43}$", "#<token>", value)
    return value


class Pilot:
    """One running pilot, the way to reach its database, and the log of what each scenario saw."""

    def __init__(self, url, env, first, second, directory, sql, templates):
        self.url, self.env, self.first, self.second = url, env, first, second
        self.directory, self.sql, self.templates = directory, sql, templates
        encoded = env["PRESSJET_SIGNING_LINK_SECRET"]
        self.secret = base64.urlsafe_b64decode(encoded + "=" * (-len(encoded) % 4))
        self.counter = 0
        self.steps = None

    # -- recording -------------------------------------------------------------------------------

    def send(self, label, token, method, path, payload=None, headers=None, same_as=None):
        status, response_headers, body = native.exchange(
            self.url, token, method, path, payload, headers,
        )
        if "json" in response_headers.get("Content-Type", ""):
            raw = json.loads(body)
            shown = canonical(placeholders(raw))
        else:
            raw, shown = body, f"<{response_headers.get('Content-Type', 'no content type')}>"
        step = {"step": label, "status": status, "body": shown}
        if same_as is not None:
            step["sameBodyAsStep"] = same_as["step"]
            step["sameBody"] = raw == same_as["raw"]
        self.steps.append(step)
        return {"step": label, "status": status, "raw": raw}

    def scenario(self):
        self.steps = []
        return self.steps

    # -- fixtures --------------------------------------------------------------------------------

    def revision(self, kind="servicio"):
        self.counter += 1
        template = self.templates[kind]
        if kind == "servicio":
            data = {"clausulas": f"Scenario agreement number {self.counter}."}
        else:
            data = {f"page_{page}": f"Terms on page {page}, agreement {self.counter}."
                    for page in range(1, 6)}
        body = {"templateId": kind, "templateSha256": sha256(template).hexdigest(), "data": data}
        return native.call(self.url, self.first, "POST", "/v1/signing/revisions", body, 201,
                           {"Idempotency-Key": f"scenario-{self.counter}"})

    def envelope(self, kind="servicio"):
        revision = self.revision(kind)
        roles = list(dict.fromkeys(field["role"] for field in revision["fields"]))
        recipients = [f"{role}@example.test" for role in roles]
        opened = native.call(self.url, self.first, "POST", "/v1/signing/envelopes", {
            "revisionId": revision["revisionId"], "pdfSha256": revision["pdfSha256"],
            "recipients": recipients,
        }, 201)
        envelope = {"id": opened["envelopeId"], "path": f"/v1/signing/envelopes/{opened['envelopeId']}",
                    "revision": revision, "recipients": recipients, "roles": roles}
        ids = self.sql(f"SELECT id FROM signing_participants WHERE envelope_id = '{envelope['id']}' "
                       "ORDER BY position").split()
        envelope["tokens"] = [self.token(participant) for participant in ids]
        first = native.call(self.url, self.first, "GET", envelope["path"])
        assert first["invitation"]["path"].endswith("#" + envelope["tokens"][0]), first
        return envelope

    def token(self, participant):
        mac = hmac.new(self.secret, b"pressjet-signing-invitation-v1\0" + participant.encode(), "sha256")
        return base64.urlsafe_b64encode(mac.digest()).decode().rstrip("=")

    def decision(self, envelope, action="accept", **fields):
        revision = envelope["revision"]
        body = {"revisionId": revision["revisionId"], "pdfSha256": revision["pdfSha256"],
                "action": action, "consent": action == "accept", "priorAcceptanceId": None}
        if action == "accept":
            body |= {"name": "Ana Núñez", "consentVersion": CONSENT_VERSION}
        body |= fields
        return {key: value for key, value in body.items() if value is not OMIT}

    def decide(self, label, envelope, signer, body=None, same_as=None, headers=None):
        body = self.decision(envelope) if body is None else body
        result = self.send(label, envelope["tokens"][signer], "POST", "/v1/signing/invitation", body,
                           {"User-Agent": AGENT} | (headers or {}), same_as)
        receipt = result["raw"]
        if result["status"] == 200 and "receiptId" in receipt:
            received = envelope.setdefault("received", {})
            previous = received.get(signer - 1)
            revision = envelope["revision"]
            self.steps[-1]["receiptChecks"] = {
                "revisionIdIsTheRevisions": receipt["revisionId"] == revision["revisionId"],
                "pdfSha256IsTheRevisions": receipt["pdfSha256"] == revision["pdfSha256"],
                "envelopeIdIsTheEnvelopes": receipt["envelopeId"] == envelope["id"],
                "priorAcceptanceIsThePreviousAcceptance": receipt["priorAcceptanceId"] == (
                    previous["receiptId"] if previous and previous["action"] == "accept" else None),
            }
            received.setdefault(signer, receipt)
        return result

    def view(self, label, envelope, signer):
        return self.send(label, envelope["tokens"][signer], "GET", "/v1/signing/invitation")

    def tracking(self, label, envelope):
        return self.send(label, self.first, "GET", envelope["path"])

    def accept_first(self, label, envelope, **fields):
        return self.decide(label, envelope, 0, self.decision(envelope, **fields))

    def accept_second(self, envelope, receipt, label="signer 2 accepts", **fields):
        defaults = {"name": "Luis García", "priorAcceptanceId": receipt["raw"]["receiptId"]}
        return self.decide(label, envelope, 1, self.decision(envelope, **(defaults | fields)))


# -- scenarios ------------------------------------------------------------------------------------


def two_signers_accept(pilot, binary):
    envelope = pilot.envelope()
    revision = envelope["revision"]
    body = {"revisionId": revision["revisionId"], "pdfSha256": revision["pdfSha256"],
            "recipients": envelope["recipients"]}
    opened = pilot.send("open", pilot.first, "POST", "/v1/signing/envelopes", body)
    pilot.send("open again with the same recipients", pilot.first, "POST", "/v1/signing/envelopes",
               body, same_as=opened)
    pilot.tracking("sender status before any decision", envelope)
    pilot.view("signer 1 views the agreement", envelope, 0)
    pilot.view("signer 2 views before signer 1 signed", envelope, 1)
    one = pilot.accept_first("signer 1 accepts", envelope)
    pilot.tracking("sender status after signer 1", envelope)
    pilot.view("signer 2 views after signer 1 signed", envelope, 1)
    two = pilot.accept_second(envelope, one)
    stored = native.call(pilot.url, pilot.first, "GET", envelope["path"])["participants"]
    pilot.tracking("sender status after both accepted", envelope)
    pilot.send("sender revokes a finalizing envelope", pilot.first, "POST", envelope["path"] + "/revoke")
    pilot.send("sender downloads the PDF before sealing", pilot.first, "GET", envelope["path"] + "/pdf")
    for signer, name, receipt in ((0, "Ana Núñez", one), (1, "Luis García", two)):
        raw = receipt["raw"]
        assert re.search(r"\.\d{6}Z$", raw["acceptedAt"]), raw
        # A loopback connection without a trusted proxy has no address of its own to record.
        assert raw["ipAddress"] is None and raw["ipAddressSource"] == "unavailable", raw
        assert raw["consent"] == CONSENT, raw
        assert raw["name"] == name and stored[signer]["decision"] == raw, (raw, stored[signer])
    pilot.steps.append({"step": "receipt shape", "receiptKeys": sorted(one["raw"]),
                        "acceptedAtMicroseconds": True, "ipAddressSource": "unavailable",
                        "consentIsTheText": True, "receiptsStoredAsReturned": True})
    worker_env = pilot.env | {"PRESSJET_SIGNING_P12_BASE64": pilot.certificate,
                              "PRESSJET_SIGNING_P12_PASSPHRASE": "local-fixture"}
    with native.process(binary, "worker", worker_env, pilot.directory) as worker:
        for _ in range(300):
            if native.call(pilot.url, pilot.first, "GET", envelope["path"])["status"] == "available":
                break
            assert worker.poll() is None, (pilot.directory / "worker.log").read_text()
            time.sleep(.1)
        else:
            raise RuntimeError((pilot.directory / "worker.log").read_text())
    final = pilot.tracking("sender status after sealing", envelope)
    assert final["raw"]["finalPdfSha256"] and final["raw"]["evidenceSha256"]
    pilot.send("sender downloads the sealed PDF", pilot.first, "GET", envelope["path"] + "/pdf")
    pilot.send("sender downloads the evidence", pilot.first, "GET", envelope["path"] + "/evidence")
    pilot.view("signer 1 views the sealed agreement", envelope, 0)
    pilot.send("signer 2 downloads the sealed PDF", envelope["tokens"][1], "GET", "/v1/signing/invitation/pdf")
    pilot.send("sender revokes an available envelope", pilot.first, "POST", envelope["path"] + "/revoke")


def second_signer_declines(pilot, binary):
    envelope = pilot.envelope()
    one = pilot.accept_first("signer 1 accepts", envelope)
    pilot.decide("signer 2 declines", envelope, 1, pilot.decision(
        envelope, "decline", priorAcceptanceId=one["raw"]["receiptId"]))
    pilot.tracking("sender status after the decline", envelope)
    pilot.view("signer 2 views after declining", envelope, 1)
    pilot.send("sender revokes a declined envelope", pilot.first, "POST", envelope["path"] + "/revoke")
    pilot.send("signer 1 downloads the evidence of a declined envelope", envelope["tokens"][0],
               "GET", "/v1/signing/invitation/evidence")


def sender_revokes(pilot, binary):
    envelope = pilot.envelope()
    one = pilot.accept_first("signer 1 accepts", envelope)
    first = pilot.send("sender revokes", pilot.first, "POST", envelope["path"] + "/revoke")
    pilot.send("sender revokes again", pilot.first, "POST", envelope["path"] + "/revoke", same_as=first)
    pilot.tracking("sender status after revoking", envelope)
    pilot.view("signer 2 views a revoked envelope", envelope, 1)
    pilot.accept_second(envelope, one, "signer 2 accepts a revoked envelope")
    pilot.decide("signer 1 repeats the accepted decision", envelope, 0, pilot.decision(envelope),
                 same_as=one)
    pilot.send("another project revokes", pilot.second, "POST", envelope["path"] + "/revoke")
    pilot.send("revoke an unknown envelope", pilot.first, "POST", "/v1/signing/envelopes/unknown/revoke")
    pilot.send("revoke without a key", "", "POST", envelope["path"] + "/revoke")


def out_of_turn(pilot, binary):
    envelope = pilot.envelope()
    pilot.decide("signer 2 decides first", envelope, 1, pilot.decision(envelope, name="Luis García"))
    pilot.decide("signer 2 decides first with a made-up prior", envelope, 1,
                 pilot.decision(envelope, name="Luis García", priorAcceptanceId="made-up"))
    pilot.decide("signer 2 declines first", envelope, 1, pilot.decision(envelope, "decline"))
    pilot.tracking("sender status after the refused attempts", envelope)
    one = pilot.decide("signer 1 declines", envelope, 0, pilot.decision(envelope, "decline"))
    pilot.accept_second(envelope, one, "signer 2 accepts after signer 1 declined")
    pilot.decide("signer 2 declines after signer 1 declined", envelope, 1, pilot.decision(
        envelope, "decline"))


def repeated_decisions(pilot, binary):
    envelope = pilot.envelope()
    body = pilot.decision(envelope)
    one = pilot.decide("signer 1 accepts", envelope, 0, body)
    pilot.decide("the identical decision again", envelope, 0, body, same_as=one)
    pilot.decide("the identical decision with another user agent", envelope, 0, body, same_as=one,
                 headers={"User-Agent": "Changed on retry"})
    pilot.decide("the same token with another name", envelope, 0, body | {"name": "Otra persona"})
    pilot.decide("the same token declining", envelope, 0, pilot.decision(envelope, "decline"))
    pilot.decide("the same values with the keys in another order", envelope, 0,
                 dict(reversed(body.items())))
    pilot.decide("the same values with a field added", envelope, 0, body | {"initials": None})
    declined = pilot.envelope()
    first = pilot.decide("signer 1 declines", declined, 0, pilot.decision(declined, "decline"))
    pilot.decide("the identical decline again", declined, 0, pilot.decision(declined, "decline"),
                 same_as=first)
    pilot.decide("the same token accepting after a decline", declined, 0, pilot.decision(declined))


def stale_prior(pilot, binary):
    envelope = pilot.envelope()
    pilot.decide("signer 1 with a prior id that does not exist", envelope, 0,
                 pilot.decision(envelope, priorAcceptanceId="made-up"))
    one = pilot.accept_first("signer 1 accepts", envelope)
    pilot.accept_second(envelope, one, "signer 2 without a prior id", priorAcceptanceId=None)
    pilot.accept_second(envelope, one, "signer 2 with a stale prior id", priorAcceptanceId="made-up")
    pilot.accept_second(envelope, one, "signer 2 with signer 2's own role as the prior id",
                        priorAcceptanceId=envelope["roles"][1])
    pilot.decide("signer 2 declines without a prior id", envelope, 1, pilot.decision(
        envelope, "decline"))
    pilot.accept_second(envelope, one, "signer 2 accepts with the right prior id")


def wrong_revision(pilot, binary):
    envelope = pilot.envelope()
    pilot.decide("a wrong revision id", envelope, 0, pilot.decision(envelope, revisionId="made-up"))
    pilot.decide("a wrong pdf hash", envelope, 0, pilot.decision(envelope, pdfSha256="wrong"))
    pilot.decide("a wrong pdf hash in the form of a sha256", envelope, 0,
                 pilot.decision(envelope, pdfSha256="0" * 64))
    pilot.decide("both wrong", envelope, 0, pilot.decision(
        envelope, revisionId="made-up", pdfSha256="wrong"))
    pilot.decide("both wrong and a name that does not fit", envelope, 0, pilot.decision(
        envelope, revisionId="made-up", pdfSha256="wrong", name=OMIT))
    pilot.decide("a wrong hash on a decline", envelope, 0, pilot.decision(
        envelope, "decline", pdfSha256="wrong"))
    other = pilot.envelope()
    pilot.decide("the revision of another envelope", envelope, 0, pilot.decision(
        envelope, revisionId=other["revision"]["revisionId"], pdfSha256=other["revision"]["pdfSha256"]))
    revision = pilot.revision()
    body = {"revisionId": revision["revisionId"], "pdfSha256": revision["pdfSha256"],
            "recipients": ["cliente@example.test", "empresa@example.test"]}
    pilot.send("open with a wrong pdf hash", pilot.first, "POST", "/v1/signing/envelopes",
               body | {"pdfSha256": "wrong"})
    pilot.send("open with an unknown revision", pilot.first, "POST", "/v1/signing/envelopes",
               body | {"revisionId": "made-up"})
    pilot.send("open with the revision of another project", pilot.second, "POST",
               "/v1/signing/envelopes", body)
    pilot.send("open with a wrong hash and the wrong number of recipients", pilot.first, "POST",
               "/v1/signing/envelopes", body | {"pdfSha256": "wrong", "recipients": ["a@example.test"]})


def names(pilot, binary):
    envelope = pilot.envelope()
    for label, name in [
        ("a name that does not fit the box", "A" * 49),
        ("a name over 64 characters", "A" * 65),
        ("a name outside Latin-1", "Ana Ω"),
        ("a name with an emoji", "Ana 😀"),
        ("a name with a soft hyphen", "Ana­Núñez"),
        ("a name with a tab", "Ana\tNúñez"),
        ("a name with a leading space", " Ana"),
        ("a name with a trailing space", "Ana "),
        ("an empty name", ""),
        ("a null name", None),
    ]:
        pilot.accept_first(label, envelope, name=name)
    pilot.accept_first("a missing name", envelope, name=OMIT)
    pilot.accept_first("a name and no consent version", envelope, consentVersion=OMIT)
    pilot.accept_first("a name of 48 characters, the widest that fits", envelope, name="A" * 48)


def initials(pilot, binary):
    plain = pilot.envelope()
    pilot.accept_first("initials sent to a template with no initials boxes", plain, initials="AN")
    pilot.accept_first("empty initials sent to a template with no initials boxes", plain, initials="")
    pilot.accept_first("accepting without initials where there are no boxes", plain, name="Ana")
    boxed = pilot.envelope("multipage")
    signed = {"name": "Ana Núñez"}
    pilot.accept_first("missing initials where the template has them", boxed, **signed)
    pilot.accept_first("null initials", boxed, initials=None, **signed)
    pilot.accept_first("empty initials", boxed, initials="", **signed)
    pilot.accept_first("initials too wide for the box", boxed, initials="ABCDEFG", **signed)
    pilot.accept_first("initials with a character outside Latin-1", boxed, initials="Ω", **signed)
    pilot.accept_first("initials with surrounding spaces", boxed, initials=" AN ", **signed)
    pilot.accept_first("initials and a missing name", boxed, initials="AN", name=OMIT)
    pilot.accept_first("initials and a name over 64 characters", boxed, initials="AN", name="A" * 65)
    pilot.accept_first("initials of the widest size that fits", boxed, initials="ABCDEF", **signed)


def consent(pilot, binary):
    envelope = pilot.envelope()
    pilot.accept_first("consent false", envelope, consent=False)
    pilot.accept_first("consent false and no consent version", envelope, consent=False,
                       consentVersion=OMIT)
    pilot.accept_first("a wrong consent version", envelope, consentVersion="pressjet-en-v0")
    pilot.accept_first("a null consent version", envelope, consentVersion=None)
    pilot.accept_first("an empty consent version", envelope, consentVersion="")
    pilot.accept_first("a missing consent version", envelope, consentVersion=OMIT)
    pilot.accept_first("a consent version in another case", envelope, consentVersion="PRESSJET-EN-V1")
    pilot.accept_first("a name that does not fit and no consent", envelope, name="A" * 49, consent=False)
    pilot.accept_first("a missing consent member", envelope, consent=OMIT)
    pilot.accept_first("consent as a string", envelope, consent="true")
    pilot.accept_first("accepting with consent", envelope)


def declines(pilot, binary):
    envelope = pilot.envelope()
    pilot.accept_first("a decline that carries a name", envelope, action="decline", consent=False,
                       name="Ana Núñez")
    pilot.accept_first("a decline that carries consent", envelope, action="decline", consent=True)
    pilot.accept_first("a decline that carries a consent version", envelope, action="decline",
                       consent=False, consentVersion=CONSENT_VERSION)
    pilot.accept_first("a decline that carries initials", envelope, action="decline", consent=False,
                       initials="AN")
    pilot.accept_first("a decline that carries everything", envelope, action="decline", consent=True,
                       name="Ana", initials="AN", consentVersion=CONSENT_VERSION)
    pilot.accept_first("a decline with an empty name", envelope, action="decline", consent=False, name="")
    pilot.accept_first("a decline with an unknown action", envelope, action="reject", consent=False)
    pilot.accept_first("a decline with a stale prior id", envelope, action="decline", consent=False,
                       priorAcceptanceId="made-up")
    pilot.accept_first("a clean decline", envelope, action="decline", consent=False)
    pilot.tracking("sender status after the decline", envelope)


def opening(pilot, binary):
    revision = pilot.revision()
    body = {"revisionId": revision["revisionId"], "pdfSha256": revision["pdfSha256"]}
    route = "/v1/signing/envelopes"
    cliente, empresa = "cliente@example.test", "empresa@example.test"
    cases = [
        ("0 recipients", []),
        ("33 recipients", [f"signer{i}@example.test" for i in range(33)]),
        ("33 recipients with an invalid one", [f"signer{i}@example.test" for i in range(32)] + ["x"]),
        ("a duplicate email differing only in case", [cliente, cliente.upper()]),
        ("a duplicate email, identical", [cliente, cliente]),
        ("an invalid email", [cliente, "not-an-email"]),
        ("an email without a local part", ["@example.test", empresa]),
        ("an email without a domain", ["cliente@", empresa]),
        ("an email with two at signs", ["a@b@example.test", empresa]),
        ("an email with a space", ["cli ente@example.test", empresa]),
        ("an email of 255 characters", ["a" * 242 + "@example.test", empresa]),
        ("one recipient for two roles", [cliente]),
        ("three recipients for two roles", [cliente, empresa, "extra@example.test"]),
        ("32 recipients for two roles", [f"signer{i}@example.test" for i in range(32)]),
        ("an invalid email and the wrong count", ["x"]),
    ]
    for label, recipients in cases:
        pilot.send(f"open with {label}", pilot.first, "POST", route, body | {"recipients": recipients})
    pilot.send("open without recipients", pilot.first, "POST", route, body)
    pilot.send("open with recipients that are not a list", pilot.first, "POST", route,
               body | {"recipients": cliente})
    pilot.send("open with an unknown member", pilot.first, "POST", route,
               body | {"recipients": [cliente, empresa], "extra": 1})
    pilot.send("open without credentials", "", "POST", route, body | {"recipients": [cliente, empresa]})
    pilot.send("open with wrong content type", pilot.first, "POST", route,
               body | {"recipients": [cliente, empresa]}, {"Content-Type": "text/plain"})
    pilot.send("open with invalid JSON", pilot.first, "POST", route, b"{", )
    valid = body | {"recipients": [cliente, empresa]}
    opened = pilot.send("open with two recipients", pilot.first, "POST", route, valid)
    pilot.send("open the same revision again", pilot.first, "POST", route, valid, same_as=opened)
    pilot.send("open the same revision with other recipients", pilot.first, "POST", route,
               body | {"recipients": [cliente, "otra@example.test"]})
    pilot.send("open the same revision with the recipients reversed", pilot.first, "POST", route,
               body | {"recipients": [empresa, cliente]})
    pilot.send("open the same revision with the first email in upper case", pilot.first, "POST", route,
               body | {"recipients": [cliente.upper(), empresa]})
    pilot.send("another project reads the envelope", pilot.second, "GET",
               f"{route}/{opened['raw']['envelopeId']}")


def expiry(pilot, binary):
    # Not covered: `decide` also answers 409 envelope_expired when the clock passes `expires_at`
    # between its first query and its last. No test can place a request in that window, so it stays
    # unpinned.
    envelope = pilot.envelope()
    one = pilot.accept_first("signer 1 accepts", envelope)
    changed = pilot.sql("UPDATE signing_envelopes SET expires_at = now() - interval '1 second' "
                        f"WHERE id = '{envelope['id']}'")
    assert changed.strip() == "UPDATE 1", changed
    pilot.accept_second(envelope, one, "signer 2 accepts after the expiry")
    pilot.decide("signer 2 declines after the expiry", envelope, 1, pilot.decision(
        envelope, "decline", priorAcceptanceId=one["raw"]["receiptId"]))
    pilot.decide("signer 1 repeats the accepted decision after the expiry", envelope, 0,
                 pilot.decision(envelope))
    pilot.view("signer 1 views after the expiry", envelope, 0)
    pilot.view("signer 2 views after the expiry", envelope, 1)
    pilot.send("signer 2 downloads the original after the expiry", envelope["tokens"][1],
               "GET", "/v1/signing/invitation/original")
    pilot.tracking("sender status after the expiry", envelope)
    pilot.send("sender revokes after the expiry", pilot.first, "POST", envelope["path"] + "/revoke")
    pilot.tracking("sender status after the refused revoke", envelope)
    early = pilot.envelope()
    pilot.sql("UPDATE signing_envelopes SET expires_at = now() - interval '1 second' "
              f"WHERE id = '{early['id']}'")
    pilot.accept_first("signer 1 accepts an expired envelope", early)
    pilot.send("sender revokes an envelope that expired before any decision", pilot.first, "POST",
               early["path"] + "/revoke")
    revoked = pilot.envelope()
    pilot.send("sender revokes", pilot.first, "POST", revoked["path"] + "/revoke")
    pilot.sql("UPDATE signing_envelopes SET expires_at = now() - interval '1 second' "
              f"WHERE id = '{revoked['id']}'")
    pilot.send("sender revokes a revoked envelope that has expired", pilot.first, "POST",
               revoked["path"] + "/revoke")
    pilot.tracking("sender status of a revoked envelope that has expired", revoked)


def combined_failures(pilot, binary):
    """Which error wins when a request breaks several rules at once."""
    waiting = pilot.envelope()
    invalid = {"name": "Ω"}
    for label, fields in [
        ("out of turn with an invalid name", invalid),
        ("out of turn with no consent", {"consent": False}),
        ("out of turn with a wrong hash", {"pdfSha256": "wrong"}),
        ("out of turn with a wrong revision id", {"revisionId": "made-up"}),
        ("out of turn with a wrong hash and an invalid name", {"pdfSha256": "wrong"} | invalid),
        ("out of turn with a stale prior id and an invalid name", {"priorAcceptanceId": "made-up"} | invalid),
        ("out of turn with a stale prior id and no consent",
         {"priorAcceptanceId": "made-up", "consent": False}),
    ]:
        pilot.decide(label, waiting, 1, pilot.decision(waiting, **fields))
    for label, fields in [
        ("out of turn declining with a name", {"name": "Ana"}),
        ("out of turn declining with consent", {"consent": True}),
        ("out of turn declining with a name and a stale prior id", {"name": "Ana", "priorAcceptanceId": "made-up"}),
        ("out of turn declining with a name and a wrong hash", {"name": "Ana", "pdfSha256": "wrong"}),
    ]:
        pilot.decide(label, waiting, 1, pilot.decision(waiting, "decline", **({"consent": False} | fields)))
    turn = pilot.envelope()
    one = pilot.accept_first("signer 1 accepts", turn)
    prior = one["raw"]["receiptId"]
    for label, fields in [
        ("signer 2 with no prior id and an invalid name", {"priorAcceptanceId": None} | invalid),
        ("signer 2 with a stale prior id and an invalid name", {"priorAcceptanceId": "made-up"} | invalid),
        ("signer 2 with a stale prior id and no consent", {"priorAcceptanceId": "made-up", "consent": False}),
        ("signer 2 with no prior id and a missing name", {"priorAcceptanceId": None, "name": OMIT}),
        ("signer 2 with a stale prior id and a wrong hash", {"priorAcceptanceId": "made-up", "pdfSha256": "wrong"}),
        ("signer 2 with an invalid name and no consent", {"priorAcceptanceId": prior, "name": "Ω", "consent": False}),
        ("signer 2 with an invalid name and a wrong consent version",
         {"priorAcceptanceId": prior, "name": "Ω", "consentVersion": "x"}),
    ]:
        pilot.decide(label, turn, 1, pilot.decision(turn, **({"name": "Luis García"} | fields)))
    for label, fields in [
        ("signer 2 declining with a name and a stale prior id", {"name": "Luis", "priorAcceptanceId": "made-up"}),
        ("signer 2 declining with a name and no prior id", {"name": "Luis", "priorAcceptanceId": None}),
        ("signer 2 declining with a name and the right prior id", {"name": "Luis", "priorAcceptanceId": prior}),
        ("signer 2 declining with a name and a wrong hash", {"name": "Luis", "priorAcceptanceId": prior,
                                                              "pdfSha256": "wrong"}),
    ]:
        pilot.decide(label, turn, 1, pilot.decision(turn, "decline", **({"consent": False} | fields)))
    boxed = pilot.envelope("multipage")
    signed = {"name": "Ana Núñez"}
    for label, fields in [
        ("bad initials with no consent", {"initials": "ABCDEFG", "consent": False}),
        ("bad initials with a wrong consent version", {"initials": "ABCDEFG", "consentVersion": "x"}),
        ("missing initials with no consent", {"consent": False}),
        ("bad initials, an invalid name and no consent", {"initials": "ABCDEFG", "name": "Ω", "consent": False}),
        ("good initials, an invalid name and no consent", {"initials": "AN", "name": "Ω", "consent": False}),
        ("good initials, a good name and no consent", {"initials": "AN", "consent": False}),
        ("bad initials and a stale prior id", {"initials": "ABCDEFG", "priorAcceptanceId": "made-up"}),
        ("bad initials and a wrong hash", {"initials": "ABCDEFG", "pdfSha256": "wrong"}),
    ]:
        pilot.accept_first(label, boxed, **(signed | fields))
    plain = pilot.envelope()
    pilot.accept_first("initials on a template without boxes and no consent", plain, initials="AN",
                       consent=False)
    pilot.accept_first("an invalid name and initials on a template without boxes", plain, initials="AN",
                       name="Ω")
    closed = pilot.envelope()
    pilot.decide("signer 1 declines", closed, 0, pilot.decision(closed, "decline"))
    pilot.decide("signer 2 on a closed envelope with a wrong hash", closed, 1,
                 pilot.decision(closed, pdfSha256="wrong"))
    pilot.decide("signer 2 on a closed envelope with an invalid name", closed, 1,
                 pilot.decision(closed, name="Ω"))
    pilot.decide("signer 1 repeating a decline with a wrong hash", closed, 0,
                 pilot.decision(closed, "decline", pdfSha256="wrong"))


def malformed(pilot, binary):
    envelope = pilot.envelope()
    route = "/v1/signing/invitation"
    token = envelope["tokens"][0]
    body = pilot.decision(envelope)
    pilot.send("decide without a token", "", "POST", route, body)
    pilot.send("decide with a short token", "short", "POST", route, body)
    pilot.send("decide with an unknown token", "A" * 43, "POST", route, body)
    pilot.send("decide with the sender's key", pilot.first, "POST", route, body)
    pilot.send("decide with the wrong content type", token, "POST", route, body,
               {"Content-Type": "text/plain"})
    pilot.send("decide with invalid JSON", token, "POST", route, b"{")
    pilot.send("decide with an empty body", token, "POST", route, b"")
    pilot.send("decide with an unknown member", token, "POST", route, body | {"ipAddress": "203.0.113.1"})
    pilot.send("decide with a missing revision id", token, "POST", route,
               {key: value for key, value in body.items() if key != "revisionId"})
    pilot.send("decide with an unknown action in a different case", token, "POST", route,
               body | {"action": "ACCEPT"})
    pilot.send("decide with a number as the name", token, "POST", route, body | {"name": 7})
    pilot.send("view without a token", "", "GET", route)
    pilot.send("view with an unknown token", "A" * 43, "GET", route)
    pilot.send("view with the sender's key", pilot.first, "GET", route)
    pilot.send("status of an unknown envelope", pilot.first, "GET", "/v1/signing/envelopes/unknown")
    pilot.send("status of another project's envelope", pilot.second, "GET", envelope["path"])
    pilot.send("status without credentials", "", "GET", envelope["path"])


SCENARIOS = [
    ("1 two signers accept", two_signers_accept),
    ("2 the second signer declines", second_signer_declines),
    ("3 the sender revokes after the first acceptance", sender_revokes),
    ("4 an out-of-turn decision", out_of_turn),
    ("5 repeated decisions", repeated_decisions),
    ("6 a stale priorAcceptanceId", stale_prior),
    ("7 a wrong revisionId or pdfSha256", wrong_revision),
    ("8 names", names),
    ("9 initials", initials),
    ("10 consent", consent),
    ("11 declines with signature values", declines),
    ("12 open with bad recipients", opening),
    ("13 expiry between signers", expiry),
    ("14 malformed requests", malformed),
    ("15 the order of combined failures", combined_failures),
]


# -- harness --------------------------------------------------------------------------------------


def make_sql(database, container):
    settings = dict(part.split("=", 1) for part in database.split() if "=" in part)

    def sql(statement):
        if container:
            command = ["docker", "exec", "-i", container, "psql", "-U", settings.get("user", "postgres"),
                       "-d", settings.get("dbname", "postgres")]
        else:
            command = ["psql", database]
        result = subprocess.run([*command, "-At", "-v", "ON_ERROR_STOP=1", "-c", statement],
                                check=True, capture_output=True, text=True)
        return result.stdout

    return sql


def run(binary, database, container, directory):
    templates = directory / "templates"
    templates.mkdir()
    shutil.copyfile(ROOT / "examples/signing/servicio.template.json", templates / "servicio.template.json")
    (templates / "multipage.template.json").write_bytes(subprocess.check_output([
        sys.executable, ROOT / "examples/signing/multi-page-template.py", "--signers", "2",
    ]))
    contents = {name.removesuffix(".template.json"): (templates / name).read_bytes()
                for name in os.listdir(templates)}
    env, first, second = native.environment(directory, database)
    # The scenarios send hundreds of requests from one address in a few seconds; the pilot's
    # per-address and per-credential rate limit is raised so it does not answer them instead.
    env |= {"PRESSJET_SIGNING_RATE_LIMIT_PER_MINUTE": "1000000"}
    certificate = native.identity(directory)
    baseline = {}
    with native.process(binary, "serve", env, directory) as url:
        pilot = Pilot(url, env, first, second, directory, make_sql(database, container), contents)
        pilot.certificate = certificate
        for name, scenario in SCENARIOS:
            pilot.scenario()
            scenario(pilot, binary)
            baseline[name] = pilot.steps
    return baseline


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--write", action="store_true", help="Record the baseline")
    mode.add_argument("--check", action="store_true", help="Compare with the recorded baseline")
    parser.add_argument("--database-container",
                        help="Run psql inside this container, for when the host has no psql")
    args = parser.parse_args()
    database = os.environ["PRESSJET_SIGNING_DATABASE_URL"]
    with tempfile.TemporaryDirectory(prefix="pressjet-pilot-") as directory:
        baseline = run(args.binary.resolve(), database, args.database_container, Path(directory))
    text = json.dumps(baseline, indent=2, ensure_ascii=False) + "\n"
    steps = sum(len(items) for items in baseline.values())
    if args.write:
        BASELINE.parent.mkdir(parents=True, exist_ok=True)
        BASELINE.write_text(text, encoding="utf-8")
        print(f"Wrote {steps} answers in {len(baseline)} scenarios to {BASELINE.relative_to(ROOT)}.")
        return
    if not BASELINE.exists():
        sys.exit(f"No baseline at {BASELINE.relative_to(ROOT)}; record it with --write first.")
    recorded = BASELINE.read_text(encoding="utf-8")
    if recorded != text:
        sys.stdout.writelines(difflib.unified_diff(
            recorded.splitlines(True), text.splitlines(True), "recorded", "current",
        ))
        sys.exit(1)
    print(f"Verified {steps} pilot answers in {len(baseline)} scenarios against the baseline.")


if __name__ == "__main__":
    main()
