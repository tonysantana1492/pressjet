#!/usr/bin/env python3
"""Verify a certified PressJet agreement and its attached CMS evidence offline."""

import argparse
from hashlib import file_digest
import json
from pathlib import Path
import subprocess
import tempfile

from pyhanko.keys import load_certs_from_pemder
from pyhanko.pdf_utils.misc import PdfError
from pyhanko.sign.validation.errors import SignatureValidationError

from verify_recipient_pdf import verify


def digest(path):
    with path.open("rb") as source:
        return file_digest(source, "sha256").hexdigest()


def check(pdf, evidence, trust_anchor, original):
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
    if signed["format"] != "pressjet-signing-evidence-v1" or signed["finalPdfSha256"] != digest(pdf):
        raise ValueError("The signed evidence does not match the final PDF.")
    original_hash = signed["originalPdfSha256"]
    if original and original_hash != digest(original):
        raise ValueError("The original PDF does not match the recorded review.")
    first, second = signed["acceptances"]
    if [first["role"], second["role"]] != ["cliente", "empresa"]:
        raise ValueError("Unexpected signing roles.")
    if first["priorAcceptanceId"] is not None or second["priorAcceptanceId"] != first["receiptId"]:
        raise ValueError("The second receipt does not reference the first acceptance.")
    for receipt in (first, second):
        if (receipt["envelopeId"] != signed["envelopeId"]
                or receipt["revisionId"] != signed["revisionId"]
                or receipt["pdfSha256"] != original_hash
                or receipt["action"] != "accept"
                or not receipt["consentVersion"] or not receipt["consent"]):
            raise ValueError("A receipt does not match the recorded agreement.")
    if first["participantId"] == second["participantId"] or first["receiptId"] == second["receiptId"]:
        raise ValueError("The agreement must contain two distinct acceptances.")
    return {"accepted": True, "pdf": report, "evidence": signed}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("pdf", type=Path)
    parser.add_argument("evidence", type=Path)
    parser.add_argument("--trust-anchor", type=Path, required=True, help="Trusted public root in PEM format")
    parser.add_argument("--original", type=Path, help="Optional original PDF reviewed by the signers")
    args = parser.parse_args()
    try:
        report = check(args.pdf, args.evidence, args.trust_anchor, args.original)
    except (OSError, ValueError, TypeError, KeyError, PdfError, SignatureValidationError,
            subprocess.CalledProcessError) as error:
        print(json.dumps({"accepted": False, "error": str(error)}, indent=2))
        return 1
    print(json.dumps(report, indent=2, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
