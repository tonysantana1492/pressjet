#!/usr/bin/env python3
"""Verify a certified PressJet agreement and its attached CMS evidence offline."""

import argparse
from datetime import date
import hashlib
from hashlib import file_digest
import json
from pathlib import Path
import re
import subprocess
import tempfile
import unicodedata

from pyhanko.keys import load_certs_from_pemder
from pyhanko.pdf_utils.misc import PdfError
from pyhanko.sign.validation.errors import SignatureValidationError

from verify_recipient_pdf import verify


def digest(path):
    with path.open("rb") as source:
        return file_digest(source, "sha256").hexdigest()


V1 = "pressjet-signing-evidence-v1"
V2 = "pressjet-signing-evidence-v2"
V3 = "pressjet-signing-evidence-v3"
CLOUD = "pressjet-cloud-evidence-v1"
MAX_CLOUD_RECEIPTS = 128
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
    """Return the evidence format version."""
    if signed.get("format") == V1:
        return 1
    if signed.get("format") == V2:
        return 2
    if signed.get("format") == V3:
        return 3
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
    stages = signed["signingStages"] if version == 3 else list(range(1, len(receipts) + 1))
    if (not isinstance(stages, list) or len(stages) != len(receipts)
            or any(type(stage) is not int for stage in stages)
            or sorted(set(stages)) != list(range(1, len(set(stages)) + 1))):
        raise ValueError("Invalid signing stages in the evidence.")
    # The last role in document order anchors the next stage, regardless of when it signed.
    anchors = {stage: receipt["receiptId"] for stage, receipt in zip(stages, receipts, strict=True)}
    for stage, receipt in zip(stages, receipts, strict=True):
        prior = receipt.get("priorAcceptanceId") if version == 2 else receipt["priorAcceptanceId"]
        if prior != anchors.get(stage - 1):
            raise ValueError("The acceptance does not link to the preceding signing stage.")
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


def read_evidence(evidence, trust_anchor):
    with tempfile.TemporaryDirectory(prefix="pressjet-verify-") as directory:
        signer = Path(directory) / "signer.pem"
        result = subprocess.run(
            ["openssl", "cms", "-verify", "-binary", "-inform", "DER", "-purpose", "any",
             "-CAfile", trust_anchor, "-in", evidence, "-signer", signer],
            capture_output=True, check=True,
        )
        signer_hashes = [cert.sha256.hex() for cert in load_certs_from_pemder([signer])]
        signed = json.loads(result.stdout)
    return signed, signer_hashes


def verify_certified_pdf(pdf, trust, signer_hashes):
    with pdf.open("rb") as source:
        report = verify(source, trust, require_certification=True)
    if len(report["signatures"]) != 1 or not report["accepted"]:
        raise ValueError("The PDF must have one trusted, intact certification covering the whole file.")
    if signer_hashes != [report["signatures"][0]["signerSha256"]]:
        raise ValueError("The PDF and the evidence must be signed by the same certificate.")
    return report


CLOUD_DATA_FIELDS = {"signerName", "signedDate", "date", "text", "number", "email",
                     "checkbox", "dropdown", "radio"}


def valid_cloud_text(value, max_chars=64):
    return (isinstance(value, str) and 1 <= len(value) <= max_chars and value == value.strip()
            and not any(unicodedata.category(char) in {"Cc", "Cf", "Cs", "Zl", "Zp"} for char in value))


def check_form_value(field, value, receipt):
    kind = field["mark"]
    if kind == "checkbox":
        return type(value) is bool and (value or not field.get("required", True))
    if not valid_cloud_text(value):
        return False
    if kind == "signerName":
        return value == receipt["name"]
    if kind == "signedDate" and value != receipt["acceptedAt"][:10]:
        return False
    if kind in ("date", "signedDate"):
        if not re.fullmatch(r"[0-9]{4}-[0-9]{2}-[0-9]{2}", value):
            return False
        try:
            date.fromisoformat(value)
        except ValueError:
            return False
        return True
    if kind == "number":
        return len(value) <= 32 and re.fullmatch(r"-?[0-9]+(?:\.[0-9]+)?", value) is not None
    if kind == "email":
        return re.fullmatch(r'[^@\s()<>"\[\],;:\\]+@[^@\s()<>"\[\],;:\\]+', value, re.ASCII) is not None and value.isascii()
    if kind in ("dropdown", "radio"):
        return value in field["options"]
    return kind == "text"


def check_cloud_receipts(signed):
    receipts = signed["acceptances"]
    if not isinstance(receipts, list) or not 1 <= len(receipts) <= MAX_CLOUD_RECEIPTS:
        raise ValueError("Invalid number of Cloud receipts.")
    for key in ("role", "participantId", "receiptId"):
        values = [receipt[key] for receipt in receipts]
        if any(not isinstance(value, str) or not value for value in values) or len(set(values)) != len(values):
            raise ValueError(f"Cloud receipts must carry distinct {key} values.")
    stages = [receipt["signingStage"] for receipt in receipts]
    if any(type(stage) is not int for stage in stages) or sorted(set(stages)) != list(range(1, len(set(stages)) + 1)):
        raise ValueError("Invalid Cloud receipt stages.")
    anchors = {stage: receipt["receiptId"] for stage, receipt in zip(stages, receipts, strict=True)}
    signer_stages = [stage for stage, receipt in zip(stages, receipts, strict=True) if receipt["kind"] == "signer"]
    if not signer_stages or any(stage <= max(signer_stages) for stage, receipt in zip(stages, receipts, strict=True)
                               if receipt["kind"] == "witness"):
        raise ValueError("A Cloud witness must follow all signing stages.")
    signing_roles = {receipt["role"] for receipt in receipts if receipt["kind"] in ("signer", "witness")}
    placed = [((doc["position"], field["anchorId"]), field)
              for doc in signed["documents"] for field in doc["fields"]]
    all_fields = [field for _, field in placed]
    if (not signing_roles or {field["role"] for field in all_fields if field["mark"] == "signature"} != signing_roles
            or any(field["role"] not in signing_roles or field["mark"] not in CLOUD_DATA_FIELDS | {"signature", "initials"}
                   for field in all_fields)):
        raise ValueError("The signed roles do not match the document fields.")
    if len(placed) != len({key for key, _ in placed}):
        raise ValueError("The manifest assigns the same anchor more than once on a document.")
    consent = {
        "signer": ("pressjet-en-v1", "I have reviewed this version of the agreement and agree to sign it electronically."),
        "approver": ("pressjet-approval-en-v1",
                     "I have reviewed these documents and approve this agreement proceeding to the next stage."),
        "witness": ("pressjet-witness-en-v1",
                    "I have reviewed this agreement and attest that the preceding signers completed their recorded signing steps. "
                    "I agree to sign electronically as a witness."),
    }
    initials = {field["role"] for field in all_fields if field["mark"] == "initials"}
    for stage, receipt in zip(stages, receipts, strict=True):
        consent_version, disclosure = receipt["consentVersion"], receipt["consent"]
        standard = consent.get(receipt["kind"])
        custom = (standard is not None and isinstance(disclosure, str)
                  and disclosure.startswith(standard[1] + "\n\n")
                  and consent_version == "workspace-sha256:" + hashlib.sha256(disclosure.encode()).hexdigest())
        if (receipt["action"] != "accept" or receipt["priorAcceptanceId"] != anchors.get(stage - 1)
                or receipt["envelopeId"] != signed["envelopeId"] or receipt["revisionId"] != signed["envelopeId"]
                or receipt["pdfSha256"] != signed["reviewSha256"] or not valid_cloud_text(receipt["name"])
                or receipt["accessMethod"] not in ("invitation-link", "invitation-link+email-otp", "invitation-link+external-code", "invitation-link+eid-easy",
                                               "invitation-link+confirmed-account+authenticator")
                or ((consent_version, disclosure) != standard and not custom)
                or (receipt["role"] in initials and not valid_cloud_text(receipt.get("initials"), 12))):
            raise ValueError("A Cloud receipt does not match the recorded review.")
        if signed.get("regulatedRecords"):
            purposes = {"signer": {"signature", "authorship", "responsibility", "review"},
                        "witness": {"witness"}, "approver": {"approval", "review"}}
            if (receipt.get("regulatedRecords") is not True or not receipt.get("confirmedMemberId")
                    or receipt["accessMethod"] != "invitation-link+confirmed-account+authenticator"
                    or receipt.get("signatureMeaning") not in purposes.get(receipt["kind"], set())
                    or not HEX64.fullmatch(receipt.get("verifiedDecisionSha256", ""))):
                raise ValueError("A regulated receipt has inconsistent account or signature evidence.")
        elif "signatureMeaning" in receipt or "verifiedDecisionSha256" in receipt:
            meaning = {"signer": "signature", "approver": "approval", "witness": "witness"}
            if (receipt.get("signatureMeaning") != meaning.get(receipt["kind"])
                    or receipt["accessMethod"] == "invitation-link"
                    or not HEX64.fullmatch(receipt.get("verifiedDecisionSha256", ""))):
                raise ValueError("A verified decision has inconsistent signature evidence.")
        if signed.get("certificatePolicy"):
            provider = receipt.get("certificate", {}).get("providerAuthorization", {})
            minimum = {"advanced": {"B-LT", "B-LTA"}, "qualified": {"B-LTA"}}
            if (provider.get("policy") != signed["certificatePolicy"] or not provider.get("id")
                    or provider.get("provider") != signed.get("certificateProvider")
                    or signed.get("certificateArchiveProfile") not in minimum.get(provider.get("policy"), set())):
                raise ValueError("The configured certificate policy and provider evidence do not match.")
        assigned = {key: field for key, field in placed if field["role"] == receipt["role"]
                    and field["mark"] in CLOUD_DATA_FIELDS}
        values = receipt.get("fieldValues", [])
        if not isinstance(values, list):
            raise ValueError("Cloud field values must be an array.")
        for value in values:
            key = (value["document"], value["anchorId"])
            field = assigned.pop(key, None)
            if type(value["document"]) is not int or not field or not check_form_value(field, value["value"], receipt):
                raise ValueError("A Cloud receipt contains an invalid or unassigned field value.")
        if any(field.get("required", True) for field in assigned.values()):
            raise ValueError("A Cloud receipt is missing a required field.")


def verify_individual_signatures(pdf, receipts, trust, archive_profile=None, timestamp_trust=()):
    if not trust:
        raise ValueError("Supply the signers' trust anchors with --signer-trust-anchor.")
    with pdf.open("rb") as source:
        report = verify(source, trust, revision_hashes=True, archive_profile=archive_profile,
                        timestamp_trust=timestamp_trust)
    if not report["accepted"]:
        raise ValueError("An individual certificate or its PDF revision did not verify.")
    fields = {item["field"]: item for item in report["signatures"]}
    pins = set()
    for receipt in receipts:
        certificate = receipt.get("certificate", {})
        expected = certificate.get("sha256", "")
        entry = fields.get(f"PressJet-{receipt['signingStage']}", {})
        if (receipt["kind"] != "signer" or not HEX64.fullmatch(expected) or expected in pins
                or entry.get("signerSha256") != expected
                or entry.get("revisionSha256") != certificate.get("signedPdfSha256")):
            raise ValueError("An individual certificate signature does not match its receipt.")
        pins.add(expected)
    return report


def check_cloud(signed, pdfs, originals, trust, signer_hashes, personal_trust=()):
    documents = signed["documents"]
    if not isinstance(documents, list) or not 1 <= len(documents) <= 16 or len(pdfs) != len(documents):
        raise ValueError("Supply every final document in envelope order.")
    if originals and len(originals) != len(documents):
        raise ValueError("Supply every original document in envelope order.")
    review = []
    reports = []
    check_cloud_receipts(signed)
    personal = any("certificate" in receipt for receipt in signed["acceptances"])
    if personal and len(documents) != 1:
        raise ValueError("Individual certificate evidence must cover one PDF.")
    for position, (doc, pdf) in enumerate(zip(documents, pdfs, strict=True), 1):
        original_sha = doc["originalPdfSha256"]
        if (doc["position"] != position or not HEX64.fullmatch(str(original_sha))
                or not isinstance(doc["revisionId"], str) or not doc["revisionId"]):
            raise ValueError("The document manifest has an invalid position, revision or digest.")
        review.append({"revisionId": doc["revisionId"], "pdfSha256": original_sha})
        if doc["finalPdfSha256"] != digest(pdf):
            raise ValueError(f"Document {position} does not match its final digest.")
        if originals and original_sha != digest(originals[position - 1]):
            raise ValueError(f"Original document {position} does not match the recorded review.")
        reports.append(verify_individual_signatures(pdf, signed["acceptances"], personal_trust,
                                                     signed.get("certificateArchiveProfile"), [*trust, *personal_trust])
                       if personal else verify_certified_pdf(pdf, trust, signer_hashes))
    if len({item["revisionId"] for item in review}) != len(review):
        raise ValueError("Duplicate revision in the document manifest.")
    review_sha = hashlib.sha256(json.dumps(review, separators=(",", ":"), ensure_ascii=False).encode()).hexdigest()
    if review_sha != signed["reviewSha256"]:
        raise ValueError("The review hash does not match the document manifest.")
    return {"accepted": True, "pdfs": reports, "evidence": signed}


def check(pdf, evidence, trust_anchor, original, events=None, documents=(), original_documents=(),
          certificate=None, signer_trust_anchors=()):
    trust = list(load_certs_from_pemder([trust_anchor]))
    if not trust:
        raise ValueError("The trust anchor contains no certificates.")
    signed, signer_hashes = read_evidence(evidence, trust_anchor)
    originals = ([original] if original else []) + list(original_documents)
    if signed.get("format") == CLOUD:
        if events is not None:
            raise ValueError("The Cloud manifest carries its own acceptance receipts.")
        personal_trust = list(load_certs_from_pemder(signer_trust_anchors))
        report = check_cloud(signed, [pdf, *documents], originals, trust, signer_hashes, personal_trust)
        if certificate:
            if signed.get("certificateSha256") != digest(certificate):
                raise ValueError("The completion certificate does not match the manifest.")
            report["certificate"] = verify_certified_pdf(certificate, trust, signer_hashes)
        return report
    if documents or original_documents or certificate:
        raise ValueError("This evidence format covers a single PDF.")
    report = verify_certified_pdf(pdf, trust, signer_hashes)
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
    parser.add_argument("--document", type=Path, action="append", default=[],
                        help="Additional final Cloud PDF, in envelope order")
    parser.add_argument("--original-document", type=Path, action="append", default=[],
                        help="Additional original Cloud PDF, in envelope order")
    parser.add_argument("--certificate", type=Path, help="Optional Cloud completion certificate PDF")
    parser.add_argument("--signer-trust-anchor", type=Path, action="append", default=[],
                        help="Trust anchor for an individual signer. Repeat to trust multiple issuing roots.")
    args = parser.parse_args()
    try:
        events = json.loads(args.events.read_text()) if args.events else None
        if args.original_document and not args.original:
            raise ValueError("Supply the first original PDF with --original.")
        report = check(args.pdf, args.evidence, args.trust_anchor, args.original, events,
                       args.document, args.original_document, args.certificate, args.signer_trust_anchor)
    except (OSError, ValueError, TypeError, KeyError, PdfError, SignatureValidationError,
            subprocess.CalledProcessError, json.JSONDecodeError) as error:
        print(json.dumps({"accepted": False, "error": str(error)}, indent=2))
        return 1
    print(json.dumps(report, indent=2, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
