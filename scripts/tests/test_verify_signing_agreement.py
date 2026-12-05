"""Tests for scripts/verify_signing_agreement.py: evidence v2 and the offline event chain.

Run with pyHanko and pytest installed:  python3 -m pytest scripts/tests -q
The trust anchor is derived at runtime from the test signer's PKCS#12; no key material is written
to the repository.
"""

import copy
import hashlib
import json
from pathlib import Path
import subprocess
import sys

import pytest

SCRIPTS = Path(__file__).resolve().parents[1]
ROOT = SCRIPTS.parent
sys.path.insert(0, str(SCRIPTS))

import verify_signing_agreement as verifier  # noqa: E402

AGREEMENT = ROOT / "spec" / "fixtures" / "envelope" / "agreement-v2"
PHASE2_EVENTS = ROOT / "spec" / "fixtures" / "envelope" / "events.json"
P12 = ROOT / "spec" / "fixtures" / "test-signer.p12"


@pytest.fixture(scope="module")
def anchor(tmp_path_factory):
    path = tmp_path_factory.mktemp("anchor") / "root.pem"
    command = ["openssl", "pkcs12", "-in", str(P12), "-passin", "pass:pressjet-test", "-nokeys"]
    result = subprocess.run(command, capture_output=True)
    if result.returncode:
        result = subprocess.run(command + ["-legacy"], capture_output=True, check=True)
    path.write_bytes(result.stdout)
    return path


def run_cli(anchor, events, directory=AGREEMENT):
    command = [sys.executable, "-B", str(SCRIPTS / "verify_signing_agreement.py"),
               str(directory / "sealed.pdf"), str(directory / "evidence.p7m"),
               "--trust-anchor", str(anchor), "--original", str(directory / "original.pdf")]
    if events is not None:
        command += ["--events", str(events)]
    return subprocess.run(command, capture_output=True, text=True)


def stored_events():
    return json.loads((AGREEMENT / "events.json").read_text())


def test_event_hash_matches_the_phase_two_fixture():
    events = json.loads(PHASE2_EVENTS.read_text())
    assert [verifier.event_hash(event) for event in events] == [event["hash"] for event in events]


def test_v2_agreement_is_accepted_with_events(anchor):
    result = run_cli(anchor, AGREEMENT / "events.json")
    assert result.returncode == 0, result.stdout + result.stderr
    report = json.loads(result.stdout)
    assert report["accepted"] is True
    assert report["evidence"]["format"] == "pressjet-signing-evidence-v2"
    assert report["chain"]["events"] == 4


def test_v2_agreement_is_accepted_without_events(anchor):
    assert run_cli(anchor, None).returncode == 0


def test_a_mutated_event_is_refused(anchor, tmp_path):
    events = stored_events()
    first_accept = next(event for event in events if event["type"] == "accepted")
    first_accept["data"]["receiptId"] = "x" + first_accept["data"]["receiptId"][1:]
    path = tmp_path / "events.json"
    path.write_text(json.dumps(events))
    result = run_cli(anchor, path)
    assert result.returncode == 1
    assert "hash" in json.loads(result.stdout)["error"]


def test_a_reordered_chain_is_refused(anchor, tmp_path):
    events = stored_events()
    events[1], events[2] = events[2], events[1]
    path = tmp_path / "events.json"
    path.write_text(json.dumps(events))
    assert run_cli(anchor, path).returncode == 1


def stored_evidence():
    """The signed evidence content; the signature itself is checked by the CLI tests."""
    raw = subprocess.run(["openssl", "cms", "-verify", "-noverify", "-binary", "-inform", "DER",
                          "-in", str(AGREEMENT / "evidence.p7m")], capture_output=True, check=True).stdout
    return json.loads(raw)


def digest(name):
    return hashlib.sha256((AGREEMENT / name).read_bytes()).hexdigest()


def chain(events, evidence=None):
    return verifier.check_chain(events, evidence or stored_evidence(), digest("sealed.pdf"),
                                digest("evidence.p7m"))


def rehash(events, envelope_id=None):
    """Rebuild a consistent chain after a change, as an attacker without the key could."""
    previous = "0" * 64
    for event in events:
        event["envelopeId"] = envelope_id or event["envelopeId"]
        event["prevHash"] = previous
        event["hash"] = previous = verifier.event_hash(event)
    return events


def test_the_chain_checks_pass_on_the_stored_events():
    assert chain(stored_events())["events"] == 4


def test_a_swapped_chain_head_is_refused():
    evidence = stored_evidence()
    evidence["chainHead"] = stored_events()[1]["hash"]
    with pytest.raises(ValueError, match="chain head"):
        chain(stored_events(), evidence)


def test_a_wrong_pdf_digest_in_the_sealed_event_is_refused():
    with pytest.raises(ValueError, match="PDF"):
        verifier.check_chain(stored_events(), stored_evidence(), "0" * 64, digest("evidence.p7m"))


def test_a_voided_agreement_still_verifies():
    events = stored_events()
    events.append({"envelopeId": events[0]["envelopeId"], "seq": 5, "type": "voided",
                   "at": "2026-12-03T09:00:00.000Z", "prevHash": events[-1]["hash"],
                   "data": {"reason": "Sustituido por una v\u00e1lida"}, "hash": ""})
    events[-1]["hash"] = verifier.event_hash(events[-1])
    assert chain(events) == {"events": 5, "head": events[-1]["hash"], "voided": True}


def test_events_after_the_seal_other_than_one_void_are_refused():
    events = stored_events()
    for number in (5, 6):
        events.append({"envelopeId": events[0]["envelopeId"], "seq": number, "type": "voided",
                       "at": "2026-12-03T09:00:00.000Z", "prevHash": events[-1]["hash"],
                       "data": {"reason": "x"}, "hash": ""})
        events[-1]["hash"] = verifier.event_hash(events[-1])
    with pytest.raises(ValueError, match="voided"):
        chain(events)


def test_events_of_another_envelope_are_refused():
    events = rehash(stored_events(), "x" * 32)
    with pytest.raises(ValueError, match="another envelope"):
        chain(events)


def test_a_chain_truncated_at_the_tail_is_refused():
    with pytest.raises(ValueError, match="sealed"):
        chain(stored_events()[:-1])


def test_a_chain_truncated_at_the_head_is_refused():
    with pytest.raises(ValueError):
        chain(stored_events()[1:])


def test_a_chain_with_a_wrong_opening_revision_or_receipts_is_refused():
    for edit, message in ((lambda e: e[0]["data"].update(revisionId="other"), "revision"),
                          (lambda e: e[1]["data"].update(receiptId="other"), "acceptances")):
        events = stored_events()
        edit(events)
        rehash(events)
        evidence = stored_evidence()
        evidence["chainHead"] = events[-2]["hash"]  # consistent, so only the tie to the evidence fails
        with pytest.raises(ValueError, match=message):
            chain(events, evidence)


def test_v2_evidence_without_custody_is_refused():
    evidence = stored_evidence()
    del evidence["custody"]
    with pytest.raises(ValueError, match="members"):
        verifier.check_v2_shape(evidence)


def test_v2_evidence_with_a_project_member_is_refused():
    evidence = stored_evidence()
    evidence["project"] = "pilot"
    with pytest.raises(ValueError, match="members"):
        verifier.check_v2_shape(evidence)


def test_an_acceptance_with_a_short_image_hash_is_refused():
    evidence = stored_evidence()
    evidence["acceptances"][0]["signatureImageSha256"] = "a" * 63
    with pytest.raises(ValueError, match="signatureImageSha256"):
        verifier.check_v2_shape(evidence)


def test_stored_v2_evidence_passes_the_shape_check():
    verifier.check_v2_shape(stored_evidence())


def reference_hash(envelope_id, seq, kind, at, prev, data_json):
    """The design's formula written out by hand, with the member order spelled out."""
    text = ('{"envelopeId":"%s","seq":%d,"type":"%s","at":"%s","prevHash":"%s","data":%s}'
            % (envelope_id, seq, kind, at, prev, data_json))
    return hashlib.sha256(b"pressjet-signing-event-v1\0" + text.encode()).hexdigest()


@pytest.mark.parametrize("kind, data, data_json", [
    ("declined", {"receiptId": "r1", "participantId": "p1"},
     '{"participantId":"p1","receiptId":"r1"}'),
    ("revoked", {}, "{}"),
    ("voided", {"reason": "a \"quoted\" \u00f1"}, '{"reason":"a \\"quoted\\" \u00f1"}'),
])
def test_other_event_kinds_hash_like_the_formula(kind, data, data_json):
    event = {"hash": "", "data": data, "prevHash": "0" * 64, "at": "2026-12-02T10:00:00.123Z",
             "type": kind, "seq": 3, "envelopeId": "env"}
    expected = reference_hash("env", 3, kind, "2026-12-02T10:00:00.123Z", "0" * 64, data_json)
    assert verifier.event_hash(event) == expected


def test_an_unknown_format_is_refused():
    with pytest.raises(ValueError, match="format"):
        verifier.check_format({"format": "pressjet-signing-evidence-unknown"})


def v1_evidence():
    receipt = {"receiptId": "r1", "role": "cliente", "participantId": "p1", "priorAcceptanceId": None,
               "envelopeId": "e", "revisionId": "v", "pdfSha256": "h", "action": "accept",
               "consentVersion": "c1", "consent": "I agree", "initials": "AR"}
    return {"format": "pressjet-signing-evidence-v1", "envelopeId": "e", "revisionId": "v",
            "originalPdfSha256": "h", "acceptances": [receipt],
            "fields": [{"role": "cliente", "mark": "initials"}]}


def test_v1_evidence_passes_the_receipt_checks():
    evidence = v1_evidence()
    assert verifier.check_format(evidence) == 1
    verifier.check_receipts(evidence, 1)


def test_v1_evidence_keeps_its_strict_receipt_rules():
    evidence = v1_evidence()
    del evidence["acceptances"][0]["priorAcceptanceId"]
    with pytest.raises(KeyError):
        verifier.check_receipts(evidence, 1)
    evidence = v1_evidence()
    del evidence["acceptances"][0]["initials"]
    with pytest.raises(ValueError, match="initials"):
        verifier.check_receipts(evidence, 1)
