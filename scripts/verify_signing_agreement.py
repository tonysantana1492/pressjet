#!/usr/bin/env python3
"""Verify a certified PressJet agreement and its attached CMS evidence offline."""

import argparse
import hashlib
from hashlib import file_digest
import json
from pathlib import Path
import re
import subprocess
import tempfile

from pyhanko.keys import load_certs_from_pemder
from pyhanko.pdf_utils.misc import PdfError
from pyhanko.sign.validation.errors import SignatureValidationError

from verify_recipient_pdf import verify


def digest(path):
    with path.open("rb") as source:
        return file_digest(source, "sha256").hexdigest()


V1 = "pressjet-signing-evidence-v1"
V2 = "pressjet-signing-evidence-v2"
V2_KEYS = ["format", "custody", "envelopeId", "revisionId", "source", "templateId", "templateSha256",
           "originalPdfSha256", "sealedAt", "chainHead", "fields", "acceptances", "finalPdfSha256"]
HEX64 = re.compile(r"[0-9a-f]{64}")
GENESIS = "0" * 64
EVENT_DOMAIN = b"pressjet-signing-event-v1\0"
# The `data` members of each event kind, in the order the engine writes them (chain.rs). Stored
# events may have their members in any order, so the canonical form is rebuilt from this table.
EVENT_DATA = {
    "opened": ["revisionId", "participantIds"],
    "accepted": ["participantId", "receiptId"],
    "declined": ["participantId", "receiptId"],
    "revoked": [],
    "sealed": ["pdfSha256", "evidenceSha256"],
    "voided": ["reason"],
}


def check_format(signed):
    """Return 1 or 2 for a supported evidence format, otherwise refuse."""
    if signed.get("format") == V1:
        return 1
    if signed.get("format") == V2:
        return 2
    raise ValueError("The evidence has an unsupported format.")


def check_v2_shape(signed):
    if list(signed) != V2_KEYS:
        raise ValueError("The v2 evidence must have exactly its defined members, in order.")
    if signed["custody"] != "integrator":
        raise ValueError("The v2 evidence must record integrator custody.")
    if signed["source"] not in ("template", "pdf"):
        raise ValueError("The evidence source must be template or pdf.")
    template = (signed["templateId"], signed["templateSha256"])
    if signed["source"] == "pdf" and template != (None, None):
        raise ValueError("Evidence for a PDF must not name a template.")
    if signed["source"] == "template" and not all(isinstance(value, str) and value for value in template):
        raise ValueError("Evidence for a template must name the template and its digest.")
    for name in ("originalPdfSha256", "chainHead", "finalPdfSha256"):
        if not HEX64.fullmatch(str(signed[name])):
            raise ValueError(f"The evidence member {name} is not a SHA-256 digest.")
    for receipt in signed["acceptances"]:
        if receipt.get("ipAddressSource", "integrator") != "integrator":
            raise ValueError("An acceptance has an IP address source other than the integrator.")
        for name in ("signatureImageSha256", "initialsImageSha256"):
            if name in receipt and not HEX64.fullmatch(str(receipt[name])):
                raise ValueError(f"An acceptance has an invalid {name}.")


def event_hash(event):
    """SHA-256 of the domain tag and the compact canonical event without its hash."""
    members = EVENT_DATA.get(event["type"])
    data = event["data"]
    if members is None or sorted(data) != sorted(members):
        raise ValueError(f"Event {event.get('seq')} has an unexpected type or data members.")
    if type(event["seq"]) is not int:
        raise ValueError(f"Event {event.get('seq')} has a non-integer seq.")
    canonical = {name: event[name] for name in ("envelopeId", "seq", "type", "at", "prevHash")}
    canonical["data"] = {name: data[name] for name in members}
    text = json.dumps(canonical, separators=(",", ":"), ensure_ascii=False)
    return hashlib.sha256(EVENT_DOMAIN + text.encode()).hexdigest()


def check_chain(events, signed, final_pdf_sha256, evidence_sha256):
    """Check the hash chain and its ties to the evidence and the final PDF; no key needed."""
    if not events:
        raise ValueError("The event chain is empty.")
    previous = GENESIS
    for number, event in enumerate(events, 1):
        if event["seq"] != number:
            raise ValueError(f"The event sequence is broken at position {number}.")
        if event["envelopeId"] != signed["envelopeId"]:
            raise ValueError(f"Event {number} belongs to another envelope.")
        if event["prevHash"] != previous:
            raise ValueError(f"Event {number} does not link to the previous hash.")
        if event_hash(event) != event["hash"]:
            raise ValueError(f"Event {number} has a hash that does not match its content.")
        previous = event["hash"]
    sealed_at = [number for number, event in enumerate(events) if event["type"] == "sealed"]
    if len(sealed_at) != 1 or sealed_at[0] < 1:
        raise ValueError("The event chain must contain exactly one sealed event, after the opening.")
    index = sealed_at[0]
    later = [event["type"] for event in events[index + 1:]]
    if later not in ([], ["voided"]):
        raise ValueError("Only a single voided event may follow the sealed event.")
    if events[index - 1]["hash"] != signed["chainHead"]:
        raise ValueError("The evidence chain head is not the event before the sealed event.")
    if events[0]["type"] != "opened" or events[0]["data"]["revisionId"] != signed["revisionId"]:
        raise ValueError("The opening event does not record the evidence revision.")
    accepted = [event["data"]["receiptId"] for event in events[:index] if event["type"] == "accepted"]
    if accepted != [receipt["receiptId"] for receipt in signed["acceptances"]]:
        raise ValueError("The accepted events do not match the evidence acceptances.")
    sealed = events[index]["data"]
    if sealed["pdfSha256"] != final_pdf_sha256:
        raise ValueError("The sealed event does not record the digest of the final PDF.")
    if sealed["evidenceSha256"] != evidence_sha256:
        raise ValueError("The sealed event does not record the digest of the evidence file.")
    return {"events": len(events), "head": events[-1]["hash"], "voided": bool(later)}


def check_receipts(signed, version):
    """Shape and receipt checks that need no PDF."""
    original_hash = signed["originalPdfSha256"]
    fields = signed["fields"]
    roles = list(dict.fromkeys(field["role"] for field in fields))
    receipts = signed["acceptances"]
    if not roles or [receipt["role"] for receipt in receipts] != roles:
        raise ValueError("The signing roles must match the prepared fields in order.")
    if len(receipts) != len({receipt["participantId"] for receipt in receipts}):
        raise ValueError("Each signer must have a distinct participant ID.")
    if len(receipts) != len({receipt["receiptId"] for receipt in receipts}):
        raise ValueError("Each acceptance must have a distinct receipt ID.")
    previous = None
    for receipt in receipts:
        prior = receipt["priorAcceptanceId"] if version == 1 else receipt.get("priorAcceptanceId")
        if prior != previous:
            raise ValueError("The acceptance sequence does not link to the previous receipt.")
        previous = receipt["receiptId"]
        if (receipt["envelopeId"] != signed["envelopeId"]
                or receipt["revisionId"] != signed["revisionId"]
                or receipt["pdfSha256"] != original_hash
                or receipt["action"] != "accept"
                or not receipt["consentVersion"] or not receipt["consent"]):
            raise ValueError("A receipt does not match the recorded agreement.")
    initials_roles = {field["role"] for field in fields if field.get("mark") == "initials"}
    if any(not receipt.get("initials") and not (version == 2 and receipt.get("initialsImageSha256"))
           for receipt in receipts if receipt["role"] in initials_roles):
        raise ValueError("An acceptance is missing the initials for its prepared fields.")


def check(pdf, evidence, trust_anchor, original, events=None):
    trust = list(load_certs_from_pemder([trust_anchor]))
    if not trust:
        raise ValueError("The trust anchor contains no certificates.")
    with pdf.open("rb") as source:
        report = verify(source, trust, require_certification=True)
    with tempfile.TemporaryDirectory(prefix="pressjet-verify-") as directory:
        signer = Path(directory) / "signer.pem"
        result = subprocess.run(
            ["openssl", "cms", "-verify", "-binary", "-inform", "DER", "-purpose", "any",
             "-CAfile", trust_anchor, "-in", evidence, "-signer", signer],
            capture_output=True, check=True,
        )
        signer_hashes = [cert.sha256.hex() for cert in load_certs_from_pemder([signer])]
        signed = json.loads(result.stdout)
    if len(report["signatures"]) != 1 or not report["accepted"]:
        raise ValueError("The PDF must have one trusted, intact certification covering the whole file.")
    if signer_hashes != [report["signatures"][0]["signerSha256"]]:
        raise ValueError("The PDF and the evidence must be signed by the same certificate.")
    version = check_format(signed)
    if version == 2:
        check_v2_shape(signed)
    if signed["finalPdfSha256"] != digest(pdf):
        raise ValueError("The signed evidence does not match the final PDF.")
    original_hash = signed["originalPdfSha256"]
    if original and original_hash != digest(original):
        raise ValueError("The original PDF does not match the recorded review.")
    check_receipts(signed, version)
    result = {"accepted": True, "pdf": report, "evidence": signed}
    if events is not None:
        if version != 2:
            raise ValueError("Event chains are recorded only by v2 evidence.")
        result["chain"] = check_chain(events, signed, digest(pdf), digest(evidence))
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("pdf", type=Path)
    parser.add_argument("evidence", type=Path)
    parser.add_argument("--trust-anchor", type=Path, required=True, help="Trusted public root in PEM format")
    parser.add_argument("--original", type=Path, help="Optional original PDF reviewed by the signers")
    parser.add_argument("--events", type=Path, help="Optional events.json of a v2 agreement; checks the hash chain")
    args = parser.parse_args()
    try:
        events = json.loads(args.events.read_text()) if args.events else None
        report = check(args.pdf, args.evidence, args.trust_anchor, args.original, events)
    except (OSError, ValueError, TypeError, KeyError, PdfError, SignatureValidationError,
            subprocess.CalledProcessError, json.JSONDecodeError) as error:
        print(json.dumps({"accepted": False, "error": str(error)}, indent=2))
        return 1
    print(json.dumps(report, indent=2, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
