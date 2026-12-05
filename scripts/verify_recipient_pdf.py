#!/usr/bin/env python3
"""Verify the delivered PDF against the recipient's public trust anchors."""

import argparse
import hashlib
import json
from pathlib import Path

from pyhanko.keys import load_certs_from_pemder
from pyhanko.pdf_utils.misc import PdfError
from pyhanko.pdf_utils.reader import PdfFileReader
from pyhanko.sign.fields import MDPPerm
from pyhanko.sign.validation import validate_pdf_signature, validate_pdf_timestamp
from pyhanko.sign.validation.errors import SignatureValidationError
from pyhanko.sign.validation.pdf_embedded import read_certification_data
from pyhanko.sign.validation.status import SignatureCoverageLevel
from pyhanko_certvalidator import ValidationContext


def verify(source, trust_roots, require_certification=False, revision_hashes=False,
           archive_profile=None, timestamp_trust=()):
    reader = PdfFileReader(source)
    certification = read_certification_data(reader)
    permission = certification.permission if certification else None
    author_reference = certification.author_sig.container_ref if certification else None
    results = []
    for signature in reader.embedded_regular_signatures:
        context = ValidationContext(trust_roots=trust_roots, allow_fetching=False)
        status = validate_pdf_signature(signature, context)
        coverage = status.coverage
        results.append({
            "field": signature.field_name,
            "signerSha256": status.signing_cert.sha256.hex(),
            "authorSignature": author_reference is not None
            and signature.sig_object.container_ref == author_reference,
            "integrity": status.intact and status.valid,
            "trusted": status.trusted,
            "modificationPolicy": status.docmdp_ok,
            "coverage": coverage.name if coverage is not None else None,
            "valid": status.bottom_line,
        })
        if revision_hashes and coverage in (SignatureCoverageLevel.ENTIRE_FILE, SignatureCoverageLevel.ENTIRE_REVISION):
            remaining = int(signature.byte_range[2]) + int(signature.byte_range[3])
            source.seek(0)
            revision = hashlib.sha256()
            while remaining:
                chunk = source.read(min(remaining, 65536))
                if not chunk:
                    raise ValueError("A signature revision ends outside the delivered PDF.")
                revision.update(chunk)
                remaining -= len(chunk)
            results[-1]["revisionSha256"] = revision.hexdigest()

    complete = any(item["coverage"] == SignatureCoverageLevel.ENTIRE_FILE.name for item in results)
    if archive_profile:
        stamps = reader.embedded_timestamp_signatures
        required = 2 if archive_profile == "B-LTA" else 1
        if archive_profile not in ("B-T", "B-LT", "B-LTA") or len(stamps) < required:
            raise ValueError("The PDF has insufficient document timestamps for its archive profile.")
        stamp = validate_pdf_timestamp(stamps[-1], ValidationContext(
            trust_roots=timestamp_trust, allow_fetching=False))
        coverage = (SignatureCoverageLevel.ENTIRE_REVISION if archive_profile == "B-LT"
                    else SignatureCoverageLevel.ENTIRE_FILE)
        complete = (bool(results) and stamp.intact and stamp.valid and stamp.trusted
                    and stamp.docmdp_ok is not False and stamp.coverage >= coverage)
    certified = permission == MDPPerm.NO_CHANGES and any(
        item["authorSignature"] and item["modificationPolicy"] for item in results
    )
    accepted = complete and all(item["valid"] for item in results) and (
        not require_certification or certified
    )
    return {
        "accepted": accepted,
        "certification": permission.name if permission is not None else None,
        "signatures": results,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("pdf", type=Path)
    parser.add_argument("--trust-anchor", type=Path, action="append", required=True,
                        help="Recipient-approved public root in PEM or DER format. Repeat for multiple roots")
    parser.add_argument("--require-certification", action="store_true",
                        help="Require the final-document certification policy that permits no edits")
    args = parser.parse_args()
    try:
        trust_roots = list(load_certs_from_pemder(args.trust_anchor))
        if not trust_roots:
            raise ValueError("No certificates in the trust anchors")
        with args.pdf.open("rb") as source:
            report = verify(source, trust_roots, args.require_certification)
    except (OSError, ValueError, PdfError, SignatureValidationError) as error:
        print(json.dumps({"accepted": False, "error": str(error)}, indent=2))
        return 1
    print(json.dumps(report, indent=2))
    return 0 if report["accepted"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
