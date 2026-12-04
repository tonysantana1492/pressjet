#!/usr/bin/env python3
"""Exercise two independently held certificates using one Cloud envelope."""
import argparse
import base64
from hashlib import sha256
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile

METERING = runpy.run_path(str(Path(__file__).with_name("check-cloud-metering.py")))
TEAM = METERING["TEAM"]
CLOUD = TEAM["CLOUD"]
call, process = TEAM["call"], TEAM["process"]
INVITE = CLOUD["INVITE"]
PREPARE = "/cloud/v1/invitation/certificate/prepare"


def openssl(out, *args, data=None):
    return subprocess.run(["openssl", *args], cwd=out, input=data, capture_output=True, check=True).stdout


def identities(out):
    openssl(out, "req", "-x509", "-newkey", "rsa:2048", "-noenc", "-days", "2",
            "-subj", "/CN=Certificate Signing Test Root", "-addext", "basicConstraints=critical,CA:TRUE",
            "-addext", "keyUsage=critical,keyCertSign,cRLSign", "-out", "people-ca.pem", "-keyout", "people-ca.key")
    (out / "person-ext").write_text("basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature,nonRepudiation\n")
    certificates = []
    for key, name in (("alice", "Alice Certificate"), ("bob", "Bob Certificate")):
        openssl(out, "req", "-new", "-newkey", "rsa:2048", "-noenc", "-subj", f"/CN={name}",
                "-out", f"{key}.csr", "-keyout", f"{key}.key")
        openssl(out, "x509", "-req", "-in", f"{key}.csr", "-CA", "people-ca.pem", "-CAkey", "people-ca.key",
                "-CAcreateserial", "-days", "1", "-extfile", "person-ext", "-out", f"{key}.pem")
        der = openssl(out, "x509", "-in", f"{key}.pem", "-outform", "DER")
        certificates.append({"key": key, "name": name, "pin": sha256(der).hexdigest(), "der": b64(der)})
    return certificates


def b64(bytes_value):
    return base64.b64encode(bytes_value).decode()


def sign(out, key, digest):
    return b64(openssl(out, "pkeyutl", "-sign", "-inkey", key + ".key",
                       "-pkeyopt", "digest:sha256", "-pkeyopt", "rsa_padding_mode:pkcs1",
                       data=base64.b64decode(digest)))


def run(binary, database, out, verify_evidence=False):
    alice, bob = identities(out)
    env, owner, _, _, _ = TEAM["fixture"](out, database)
    p12 = CLOUD["identity"](out)
    worker = env | {"PRESSJET_SIGNING_P12_BASE64": p12, "PRESSJET_SIGNING_P12_PASSPHRASE": "local-fixture"}
    with process(binary, "serve", env, out) as url:
        contents = METERING["contents"](url, owner, 1)
        for recipient, identity in zip(contents["recipients"], (alice, bob)):
            recipient["certificateSha256"] = identity["pin"]
        try_parallel = json.loads(json.dumps(contents))
        try_parallel["recipients"][1]["stage"] = 1
        CLOUD["send"](url, owner, TEAM["ENVELOPES"], try_parallel, "certificate-parallel", 422)
        sealed = CLOUD["send"](url, owner, TEAM["ENVELOPES"], contents, "certificate-staged")
        path = f"{TEAM['ENVELOPES']}/{sealed['envelopeId']}"
        for role, identity, wrong in (("cliente", alice, bob), ("empresa", bob, alice)):
            tokens = CLOUD["active"](url, owner, path, [role])
            token = tokens[role]
            view = call(url, token, "GET", INVITE)
            assert view["certificateSha256"] == identity["pin"]
            consent = CLOUD["decision"](url, token) | {"name": identity["name"]}
            call(url, token, "POST", INVITE, consent, expected=409)
            payload = {"reviewSha256": view["pdfSha256"], "name": identity["name"], "certificate": identity["der"]}
            call(url, token, "POST", PREPARE, payload | {"certificate": wrong["der"]}, expected=409)
            request = call(url, token, "POST", PREPARE, payload)
            assert request == call(url, token, "POST", PREPARE, payload)
            assert request["algorithm"] == "rsa-pkcs1-sha256"
            submission = {"requestId": request["requestId"], "signature": sign(out, wrong["key"], request["digest"])}
            call(url, token, "POST", INVITE, consent | {"certificateSignature": submission}, expected=422)
            submission["signature"] = sign(out, identity["key"], request["digest"])
            body = consent | {"certificateSignature": submission}
            receipt = call(url, token, "POST", INVITE, body)
            assert receipt["certificate"]["sha256"] == identity["pin"]
            assert receipt == call(url, token, "POST", INVITE, body)
        with process(binary, "worker", worker, out):
            CLOUD["until_ready"](url, owner, path)
            result = call(url, owner, "GET", path + "/documents/1/pdf")
            final = out / "individual-certificates.pdf"
            final.write_bytes(result)
            original = call(url, owner, "GET", path + "/documents/1/original")
            assert result.startswith(original)
            validation = subprocess.check_output([binary, "signatures", "validate", final, "--trust",
                                                  out / "people-ca.pem", "--revocation", "off", "--json"])
            report = json.loads(validation)
            assert report["valid"] and len(report["signatures"]) == 2
            assert all(identity["name"] in str(validation) for identity in (alice, bob))
            completion = call(url, owner, "GET", path + "/certificate")
            assert completion.startswith(b"%PDF-")
            if verify_evidence:
                evidence = out / "envelope.p7m"
                evidence.write_bytes(call(url, owner, "GET", path + "/evidence"))
                certificate = out / "completion.pdf"
                certificate.write_bytes(completion)
                proof = subprocess.check_output([
                    sys.executable, str(Path(__file__).with_name("verify_signing_agreement.py")),
                    final, evidence, "--trust-anchor", out / "cert.pem", "--certificate", certificate,
                    "--signer-trust-anchor", out / "people-ca.pem",
                ])
                assert json.loads(proof)["accepted"]
            offline = out / "offline-original.pdf"
            offline.write_bytes(original)
            for identity in (alice, bob):
                name = identity["key"]
                request_file = out / f"offline-{name}.json"
                signature_file = out / f"offline-{name}.sig"
                signed = out / f"offline-{name}.pdf"
                subprocess.run([binary, "signatures", "prepare", offline, "--certificate",
                                out / f"{name}.pem", "--algorithm", "rsa-pkcs1-sha256", "-o", request_file], check=True)
                challenge = json.loads(request_file.read_bytes())["signingDigest"]
                signature_file.write_bytes(base64.b64decode(sign(out, name, challenge)))
                subprocess.run([binary, "signatures", "complete", request_file,
                                "--signature", signature_file, "-o", signed], check=True)
                offline = signed
            offline_report = json.loads(subprocess.check_output([binary, "signatures", "validate", offline,
                                                                   "--trust", out / "people-ca.pem", "--revocation", "off", "--json"]))
            assert offline_report["valid"] and len(offline_report["signatures"]) == 2
    print("Verified two independent PAdES signatures, exact certificate pins, idempotent decisions and final artifacts.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--verify-evidence", action="store_true", help="Also verify the evidence independently with pyHanko")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="pressjet-personal-") as out:
        run(args.binary.resolve(), os.environ["PRESSJET_SIGNING_DATABASE_URL"], Path(out), args.verify_evidence)
