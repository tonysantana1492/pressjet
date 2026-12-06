#!/usr/bin/env python3
"""Validates the PDFs written by `cargo run -p pressjet-pades --example interop` with independent
implementations: pyHanko (integrity, trust, PAdES level, modification analysis) and, when
available, poppler's pdfsig (NSS).

Usage: check-pades-interop.py DIRECTORY [--pdfsig]

Requires pyhanko==0.38.2. Exits non-zero when any expectation fails.
"""

import argparse
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

import asyncio

from asn1crypto import pem, x509
from pyhanko.pdf_utils.reader import PdfFileReader
from pyhanko.sign.ades.report import AdESStatus
from pyhanko.sign.validation import validate_pdf_signature, validate_pdf_timestamp
from pyhanko.sign.validation.dss import DocumentSecurityStore
from pyhanko.sign.validation.ades import ades_lta_validation
from pyhanko.sign.validation.policy_decl import (
    PdfSignatureValidationSpec,
    RevinfoOnlineFetchingRule,
    RevocationInfoGatheringSpec,
    SignatureValidationSpec,
)
from pyhanko.sign.validation.settings import KeyUsageConstraints
from pyhanko_certvalidator import ValidationContext
from pyhanko_certvalidator.context import CertValidationPolicySpec
from pyhanko_certvalidator.policy_decl import (
    CertRevTrustPolicy,
    RevocationCheckingPolicy,
    RevocationCheckingRule,
)
from pyhanko_certvalidator.registry import SimpleTrustManager

# file -> (number of signatures incl. document time-stamps, mode)
# "basic": integrity and trust, revocation soft-fail (the test responder is not online);
# "lt": revocation hard-fail from the PDF's DSS only; "lta": ETSI AdES LTA validation offline.
EXPECTED = {
    "b-b-rsa.pdf": (1, "basic"),
    "b-b-rsa-pss.pdf": (1, "basic"),
    "b-b-p384.pdf": (1, "basic"),
    "b-t.pdf": (1, "basic"),
    "b-t-sha384.pdf": (1, "basic"),
    "b-lt.pdf": (1, "lt"),
    "b-lta.pdf": (2, "lta"),
    "two-signers.pdf": (2, "lt"),
    "certified.pdf": (1, "basic"),
    "visible.pdf": (1, "basic"),
    "nss-trust.pdf": (1, "basic"),
}


def lta_spec(trust):
    """Offline validation from the PDF's own DSS, with revocation required for every certificate."""
    rule = RevocationCheckingRule.CRL_OR_OCSP_REQUIRED
    policy = CertValidationPolicySpec(
        trust_manager=SimpleTrustManager.build(trust_roots=[trust]),
        revinfo_policy=CertRevTrustPolicy(RevocationCheckingPolicy(ee_certificate_rule=rule, intermediate_ca_cert_rule=rule)),
    )
    return PdfSignatureValidationSpec(
        SignatureValidationSpec(
            cert_validation_policy=policy,
            revinfo_gathering_policy=RevocationInfoGatheringSpec(online_fetching_rule=RevinfoOnlineFetchingRule.LOCAL_ONLY),
            key_usage_settings=KeyUsageConstraints(key_usage={"digital_signature"}, match_all_key_usages=False),
        )
    )


def root(directory):
    data = (directory / "root.pem").read_bytes()
    _, _, der = pem.unarmor(data)
    return x509.Certificate.load(der)


def check_sha384_timestamp(signature, status, label):
    """Require SHA-384 for both the PDF digest and its RFC 3161 signature imprint."""
    signer = signature.signer_info
    tokens = [
        value
        for attribute in signer["unsigned_attrs"]
        if attribute["type"].native == "signature_time_stamp_token"
        for value in attribute["values"]
    ]
    if len(tokens) != 1:
        print(f"{label}: expected one signature time-stamp, got {len(tokens)}")
        return False
    tst_info = tokens[0]["content"]["encap_content_info"]["content"].parsed
    imprint = tst_info["message_imprint"]["hash_algorithm"]["algorithm"].native
    digest = signer["digest_algorithm"]["algorithm"].native
    timestamp = status.timestamp_validity
    valid = bool(timestamp and timestamp.intact and timestamp.valid and timestamp.trusted)
    print(f"{label}: digest={digest} timestamp_imprint={imprint} timestamp_valid={valid}")
    return digest == imprint == "sha384" and valid


def check(directory):
    trust = root(directory)
    failures = []
    usage = KeyUsageConstraints(key_usage={"digital_signature"}, match_all_key_usages=False)
    for name, (count, mode) in EXPECTED.items():
        with open(directory / name, "rb") as handle:
            reader = PdfFileReader(handle)
            embedded = reader.embedded_signatures
            if len(embedded) != count:
                failures.append(f"{name}: {len(embedded)} signatures, expected {count}")
                continue
            for signature in embedded:
                label = f"{name}:{signature.field_name}"
                if signature.sig_object_type == "/DocTimeStamp":
                    context = ValidationContext(trust_roots=[trust], allow_fetching=False, revocation_mode="soft-fail")
                    status = validate_pdf_timestamp(signature, validation_context=context)
                    ok = status.intact and status.valid and status.trusted
                    print(f"{label}: document time-stamp intact={status.intact} valid={status.valid} trusted={status.trusted}")
                elif mode == "lta":
                    result = asyncio.run(ades_lta_validation(signature, lta_spec(trust)))
                    ok = result.ades_subindic.status == AdESStatus.PASSED
                    print(f"{label}: AdES LTA offline -> {result.ades_subindic}")
                else:
                    if mode == "lt":
                        dss = DocumentSecurityStore.read_dss(reader)
                        context = dss.as_validation_context(
                            {"trust_roots": [trust], "allow_fetching": False, "revocation_mode": "hard-fail"}
                        )
                    else:
                        context = ValidationContext(trust_roots=[trust], allow_fetching=False, revocation_mode="soft-fail")
                    status = validate_pdf_signature(signature, context, key_usage_settings=usage)
                    ok = status.intact and status.valid and status.trusted
                    diff = status.diff_result
                    level = getattr(diff, "modification_level", None)
                    print(
                        f"{label} [{mode}]: intact={status.intact} valid={status.valid} trusted={status.trusted} "
                        f"coverage={status.coverage.name} modifications={level.name if level else None} "
                        f"docmdp_ok={status.docmdp_ok} timestamp={status.timestamp_validity is not None}"
                    )
                    if name == "b-t-sha384.pdf":
                        ok = check_sha384_timestamp(signature, status, label) and ok
                    if status.docmdp_ok is False:
                        ok = False
                if not ok:
                    failures.append(label)
    return failures


def pdfsig(directory):
    """Every CMS signature must verify in NSS. NSS also checks revocation online from the URLs
    in the certificates (it ignores the DSS), so trust is only expected for nss-trust.pdf, whose
    signer names no revocation URL. pdfsig does not verify ETSI.RFC3161 document time-stamps."""
    if shutil.which("pdfsig") is None or shutil.which("certutil") is None:
        print("pdfsig or certutil not found; skipping NSS")
        return []
    failures = []
    with tempfile.TemporaryDirectory() as nss:
        subprocess.run(["certutil", "-N", "-d", f"sql:{nss}", "--empty-password"], check=True)
        subprocess.run(
            ["certutil", "-A", "-d", f"sql:{nss}", "-n", "pressjet-test-root", "-t", "CT,C,C", "-i", str(directory / "root.pem")],
            check=True,
        )
        for name, (count, _) in EXPECTED.items():
            output = subprocess.run(["pdfsig", "-nssdir", nss, str(directory / name)], capture_output=True, text=True).stdout
            valid = output.count("Signature Validation: Signature is Valid.")
            trusted = output.count("Certificate Validation: Certificate is Trusted.")
            timestamps = 1 if name == "b-lta.pdf" else 0
            print(f"pdfsig {name}: {valid} valid signatures, {trusted} trusted")
            if valid != count - timestamps or (name == "nss-trust.pdf" and trusted != 1):
                failures.append(f"pdfsig {name}")
                print(output)
    return failures


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    parser.add_argument("--pdfsig", action="store_true")
    arguments = parser.parse_args()
    failures = check(arguments.directory)
    if arguments.pdfsig:
        failures += pdfsig(arguments.directory)
    if failures:
        print("FAILED:", *failures, sep="\n  ")
        sys.exit(1)
    print("All interoperability checks passed.")


if __name__ == "__main__":
    main()
