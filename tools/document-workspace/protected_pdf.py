#!/usr/bin/env python3
"""Local pilot for password-protected signatures and readable signature reports."""

import argparse
import base64
import getpass
import hashlib
import html
import io
import json
import os
import subprocess
import tempfile
from pathlib import Path

from pyhanko.keys import load_certs_from_pemder
from pyhanko.pdf_utils.crypt.standard import AuthStatus
from pyhanko.pdf_utils.incremental_writer import IncrementalPdfFileWriter
from pyhanko.pdf_utils.misc import PdfError
from pyhanko.pdf_utils.reader import PdfFileReader
from pyhanko.sign.fields import SigSeedSubFilter
from pyhanko.sign.signers import PdfSignatureMetadata, SimpleSigner, sign_pdf
from pyhanko.sign.validation import validate_pdf_signature
from pyhanko_certvalidator import ValidationContext

MAX_SOURCE_BYTES = 8 * 1024 * 1024
MAX_REVIEW_BYTES = 16 * 1024 * 1024
FIELD = "PressJetApproval"
PERMISSIONS = (
    "print", "printHighQuality", "modify", "copy", "annotate", "fillForms", "accessibility", "assemble",
)


def read_pdf(path, budget):
    with path.open("rb") as stream:
        result = stream.read(budget + 1)
    if len(result) > budget or not result.startswith(b"%PDF-"):
        raise ValueError("Choose a PDF within the pilot input limit.")
    return result


def save_exclusive(path, data):
    with tempfile.NamedTemporaryFile(dir=path.parent, prefix=".pressjet-", delete=False) as stream:
        temporary = Path(stream.name)
        try:
            stream.write(data)
            stream.flush()
            os.link(temporary, path)
        finally:
            temporary.unlink(missing_ok=True)


def password_option(file, prompt):
    if file is None:
        return getpass.getpass(prompt)
    with file.open(encoding="utf-8") as stream:
        value = stream.read(514)
    if len(value) > 513:
        raise ValueError("The password file exceeds the pilot limit.")
    return value.removesuffix("\n")


def validate_pdf(pdf, roots, password=None):
    reader = PdfFileReader(io.BytesIO(pdf))
    encrypted = reader.encrypted
    if encrypted:
        if password is None or reader.decrypt(password).status == AuthStatus.FAILED:
            raise ValueError("Enter a valid PDF opening password.")
    anchors = list(load_certs_from_pemder([str(path) for path in roots]))
    context = ValidationContext(trust_roots=anchors, allow_fetching=False, revocation_mode="soft-fail")
    signatures = []
    for entry in reader.embedded_signatures:
        result = validate_pdf_signature(entry, context)
        # A present invalid signature and an untrusted signer are distinct review outcomes.
        indication = "PASSED" if result.bottom_line else (
            "FAILED" if not result.intact or not result.valid or result.revoked or result.docmdp_ok is False else "INDETERMINATE"
        )
        signatures.append({
            "field": entry.field_name,
            "signer": entry.signer_cert.subject.human_friendly,
            "digestAlgorithm": entry.md_algorithm,
            "indication": indication,
            "intact": result.intact,
            "cryptographicallyValid": result.valid,
            "trusted": result.trusted,
            "covers": result.coverage.name if result.coverage else "UNKNOWN",
            "modifications": result.modification_level.name if result.modification_level is not None else "UNKNOWN",
            "revoked": result.revoked,
        })
    return {
        "sha256": hashlib.sha256(pdf).hexdigest(),
        "bytes": len(pdf),
        "encrypted": encrypted,
        "valid": bool(signatures) and all(item["indication"] == "PASSED" for item in signatures),
        "signatures": signatures,
    }


def protect_pdf(pdf, identity, identity_password, owner, user, permissions, roots, pressjet):
    if not user or not owner or owner == user:
        raise ValueError("Choose distinct, non-empty opening and owner passwords.")
    request = {
        "version": 1,
        "pdf": base64.b64encode(pdf).decode("ascii"),
        "encryption": {"ownerPassword": owner, "userPassword": user, "permissions": permissions},
    }
    encrypted = subprocess.run(
        [pressjet, "render", "-", "--operation", "encrypt", "--quiet"],
        input=json.dumps(request).encode(), capture_output=True, timeout=30, check=False,
    )
    if encrypted.returncode or not encrypted.stdout.startswith(b"%PDF-"):
        raise ValueError("PressJet refused encryption. Use an unsigned and unencrypted input PDF.")
    writer = IncrementalPdfFileWriter(io.BytesIO(encrypted.stdout))
    if writer.encrypt(owner).status != AuthStatus.OWNER:
        raise ValueError("The new copy could not be opened with owner permissions.")
    signer = SimpleSigner.load_pkcs12(str(identity), passphrase=identity_password.encode("utf-8"))
    if signer is None:
        raise ValueError("The PKCS#12 identity could not be loaded.")
    metadata = PdfSignatureMetadata(field_name=FIELD, subfilter=SigSeedSubFilter.PADES, md_algorithm="sha256")
    signed = sign_pdf(writer, metadata, signer=signer).getvalue()
    if len(signed) > MAX_REVIEW_BYTES or not signed.startswith(encrypted.stdout):
        raise ValueError("The signed output does not preserve the protected revision.")
    report = validate_pdf(signed, roots, user)
    signatures = report["signatures"]
    if not report["encrypted"] or not report["valid"] or len(signatures) != 1 or (
        signatures[0]["field"] != FIELD or signatures[0]["covers"] != "ENTIRE_FILE"
    ):
        raise ValueError("The signed copy did not pass opening-password and signature verification.")
    return signed, report


def format_report(report):
    def safe(value):
        return html.escape(str(value), quote=True)

    def field(label, value):
        text = ("Yes" if value else "No") if isinstance(value, bool) else safe(value)
        return f"<dt>{label}</dt><dd>{text}</dd>"

    summary = "".join((
        field("Document SHA-256", report["sha256"]),
        field("Bytes", report["bytes"]),
        field("Password protected", report["encrypted"]),
        field("All signatures passed", report["valid"]),
    ))
    details = []
    for signature in report["signatures"]:
        values = "".join((
            field("Status", signature["indication"]),
            field("Signer", signature["signer"]),
            field("Signed bytes intact", signature["intact"]),
            field("Cryptographically valid", signature["cryptographicallyValid"]),
            field("Certificate trusted", signature["trusted"]),
            field("Coverage", signature["covers"]),
            field("Changes after signing", signature["modifications"]),
            field("Digest algorithm", signature["digestAlgorithm"]),
        ))
        details.append(f'<section><h2>{safe(signature["field"])}</h2><dl>{values}</dl></section>')
    entries = "".join(details) if details else "<p>No digital signatures found.</p>"
    return f"""<!doctype html>
<html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width">
<title>PressJet signature review</title>
<style>
body{{max-width:55rem;margin:3rem auto;padding:0 1rem;font:16px system-ui;color:#132e25;background:#f7f5ee}}
section{{padding:1rem;margin-block:1rem;border:1px solid #c9d4ce;border-radius:.6rem;background:white}}
dl{{display:grid;grid-template-columns:minmax(0, 11rem) minmax(0, 1fr);gap:.5rem 1rem}}
dt{{font-weight:600}}dd{{margin:0;overflow-wrap:anywhere}}
@media(max-width:33rem){{dl{{display:block}}dd{{margin-block:0 .7rem}}}}
</style>
<main><h1>PressJet signature review</h1><p>Offline certificate and signed revision review.</p>
<dl>{summary}</dl>{entries}</main></html>
""".encode("utf-8")


def parse_args():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    protect = commands.add_parser("protect", help="encrypt with PressJet, then sign incrementally")
    protect.add_argument("input", type=Path)
    protect.add_argument("output", type=Path)
    protect.add_argument("--identity", type=Path, required=True)
    protect.add_argument("--identity-password-file", type=Path)
    protect.add_argument("--owner-password-file", type=Path)
    protect.add_argument("--opening-password-file", type=Path)
    protect.add_argument("--allow", choices=PERMISSIONS, action="append", default=[])
    protect.add_argument("--pressjet", default="pressjet")
    review = commands.add_parser("review", help="review signed encrypted or unencrypted PDFs offline")
    review.add_argument("input", type=Path)
    review.add_argument("--opening-password-file", type=Path)
    for command in (protect, review):
        command.add_argument("--trust", type=Path, action="append", required=True)
        command.add_argument("--report-html", type=Path)
    return parser.parse_args()


def main():
    args = parse_args()
    try:
        if args.command == "protect":
            source = read_pdf(args.input, MAX_SOURCE_BYTES)
            owner = password_option(args.owner_password_file, "New owner password: ")
            user = password_option(args.opening_password_file, "New opening password: ")
            p12 = password_option(args.identity_password_file, "Identity password: ")
            signed, report = protect_pdf(source, args.identity, p12, owner, user, args.allow, args.trust, args.pressjet)
            save_exclusive(args.output, signed)
        else:
            source = read_pdf(args.input, MAX_REVIEW_BYTES)
            reader = PdfFileReader(io.BytesIO(source))
            user = password_option(args.opening_password_file, "PDF opening password: ") if reader.encrypted else None
            report = validate_pdf(source, args.trust, user)
        if args.report_html:
            save_exclusive(args.report_html, format_report(report))
        print(json.dumps(report, ensure_ascii=False, indent=2))
        return 0 if report["valid"] else 1
    except (OSError, ValueError, PdfError, subprocess.TimeoutExpired) as error:
        raise SystemExit(f"Signature pilot: {error}") from None


if __name__ == "__main__":
    raise SystemExit(main())
