"""Tests for scripts/verify_signing_agreement.py: evidence v2 and the offline event chain.

Run with pyHanko and pytest installed:  python3 -m pytest scripts/tests -q
The trust anchor is derived at runtime from the test signer's PKCS#12; no key material is written
to the repository.
"""

import copy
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


def test_a_swapped_chain_head_is_refused():
    events = stored_events()
    evidence = {"envelopeId": events[0]["envelopeId"], "chainHead": events[-2]["prevHash"]}
    with pytest.raises(ValueError, match="chain head"):
        verifier.check_chain(events, evidence, events[-1]["data"]["pdfSha256"],
                             events[-1]["data"]["evidenceSha256"])


def test_a_wrong_pdf_digest_in_the_sealed_event_is_refused():
    events = stored_events()
    evidence = {"envelopeId": events[0]["envelopeId"], "chainHead": events[-2]["hash"]}
    with pytest.raises(ValueError, match="PDF"):
        verifier.check_chain(events, evidence, "0" * 64, events[-1]["data"]["evidenceSha256"])


def test_the_chain_checks_pass_on_the_stored_events():
    events = stored_events()
    evidence = {"envelopeId": events[0]["envelopeId"], "chainHead": events[-2]["hash"]}
    verifier.check_chain(copy.deepcopy(events), evidence, events[-1]["data"]["pdfSha256"],
                         events[-1]["data"]["evidenceSha256"])


def test_v1_branch_is_dispatched_on_the_format_string():
    # No v1 fixture exists in the repository; the v1 code path is left untouched, so this only
    # guards that an unknown format is still refused.
    with pytest.raises(ValueError, match="format"):
        verifier.check_format({"format": "pressjet-signing-evidence-v3"})
