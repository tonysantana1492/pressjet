#!/usr/bin/env python3
"""Verify hosted and CSC signatures with local timestamp and revocation fixtures."""
import argparse
import base64
from contextlib import contextmanager
from hashlib import sha256
import json
import os
from pathlib import Path
import runpy
import socket
import subprocess
import sys
import tempfile
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from threading import Thread
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parent
CERT = runpy.run_path(str(ROOT / "check-cloud-certificates.py"))
ENTERPRISE = runpy.run_path(str(ROOT / "check-cloud-enterprise.py"))
TSA = runpy.run_path(str(ROOT / "check-cloud-timestamped.py"))
TEAM, CLOUD, call, process = (CERT[key] for key in ("TEAM", "CLOUD", "call", "process"))
BASE = "/cloud/v1"


@contextmanager
def revocation(out):
    class Responder(BaseHTTPRequestHandler):
        def do_GET(self):
            names = {"/signers.crl":"signers.crl", "/authority.crl":"authority.crl"}
            target = names.get(self.path)
            if not target:
                return self.send_error(404)
            data = (out / target).read_bytes()
            self.send_response(200)
            self.send_header("Content-Type", "application/pkix-crl")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def log_message(self, *_):
            pass

    with ThreadingHTTPServer(("127.0.0.1", 0), Responder) as server:
        worker = Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}"
        finally:
            server.shutdown()
            worker.join()


def crl(out, certificate, key, name):
    (out / "empty-index").touch()
    (out / "serial-crl").write_text("01\n")
    (out / "crl.cnf").write_text(f"""
[ca]
default_ca = local
[local]
database = empty-index
certificate = {certificate}
private_key = {key}
default_md = sha256
default_crl_days = 1
crlnumber = serial-crl
""")
    pem = CERT["openssl"](out, "ca", "-gencrl", "-config", "crl.cnf", "-batch")
    (out / name).write_bytes(CERT["openssl"](out, "crl", "-outform", "DER", data=pem))




def der(tag, value):
    size = len(value)
    if size < 128:
        length = bytes([size])
    else:
        encoded = size.to_bytes((size.bit_length() + 7) // 8, "big")
        length = bytes([0x80 + len(encoded)]) + encoded
    return bytes([tag]) + length + value


def sequence(*fields):
    return der(0x30, b"".join(fields))


def items(encoded):
    offset = 0
    while offset < len(encoded):
        start = offset
        tag, size = encoded[offset:offset + 2]
        offset += 2
        if size >= 128:
            width = size - 128
            size = int.from_bytes(encoded[offset:offset + width], "big")
            offset += width
        end = offset + size
        yield tag, encoded[offset:end], encoded[start:end]
        offset = end


def detached_signature(out, signer, digest):
    """Construct CMS signed attributes from a digest, as a hosted signer would."""
    certificate = base64.b64decode(signer["der"])
    _, certificate_fields, _ = next(items(certificate))
    _, body, _ = next(items(certificate_fields))
    fields = list(items(body))
    start = 1 if fields[0][0] == 0xa0 else 0
    serial, _, issuer = (field[2] for field in fields[start:start + 3])
    data_oid = bytes.fromhex("06092a864886f70d010701")
    cms_oid = bytes.fromhex("06092a864886f70d010702")
    digest_alg = sequence(bytes.fromhex("0609608648016503040201"), b"\x05\x00")
    rsa_alg = sequence(bytes.fromhex("06092a864886f70d010101"), b"\x05\x00")
    signed_attrs = b"".join(sorted([
        sequence(bytes.fromhex("06092a864886f70d010903"), der(0x31, data_oid)),
        sequence(bytes.fromhex("06092a864886f70d010904"), der(0x31, der(0x04, digest))),
        sequence(bytes.fromhex("060b2a864886f70d010910022f"),
                 der(0x31, sequence(sequence(sequence(der(0x04, sha256(certificate).digest())))))),
    ]))
    raw = CERT["openssl"](out, "dgst", "-sha256", "-sign", signer["key"] + ".key",
                          data=der(0x31, signed_attrs))
    version = b"\x02\x01\x01"
    signer_info = sequence(version, sequence(issuer, serial), digest_alg,
                           der(0xa0, signed_attrs), rsa_alg, der(0x04, raw))
    return sequence(cms_oid, der(0xa0, sequence(version, der(0x31, digest_alg),
                    sequence(data_oid), der(0xa0, certificate), der(0x31, signer_info))))


@contextmanager
def hosted_provider(out, workspace, signer):
    documents = {}

    class Provider(BaseHTTPRequestHandler):
        def do_POST(self):
            payload = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            assert payload["client_id"] == "hosted-fixture" and payload["secret"] == "local-fixture"
            if self.path.endswith("/prepare-files-for-signing"):
                assert payload["container_type"] == "cades" and payload["noemails"]
                digest = base64.b64decode(payload["files"][0]["fileContent"], validate=True)
                assert len(digest) == 32
                doc = "test-" + str(len(documents))
                documents[doc] = digest, payload["signature_redirect"]
                body = {"status": "OK", "doc_id": doc}
            elif self.path.endswith("/download-signed-file"):
                digest, _ = documents[payload["doc_id"]]
                cms = detached_signature(out, signer, digest)
                body = {"status": "OK", "signed_file_contents": base64.b64encode(cms).decode()}
            else:
                return self.send_error(404)
            encoded = json.dumps(body).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(encoded)))
            self.end_headers()
            self.wfile.write(encoded)

        def log_message(self, *_):
            pass

    with ThreadingHTTPServer(("127.0.0.1", 0), Provider) as server:
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        configuration = out / "hosted.json"
        configuration.write_text(json.dumps({
            "origin": f"http://127.0.0.1:{server.server_port}", "clientId": "hosted-fixture",
            "secret": "local-fixture", "workspaces": [workspace],
            "assuranceAnchorsFile": str(out / "people-ca.pem"),
        }))
        try:
            yield configuration, documents
        finally:
            server.shutdown()
            thread.join()


def hosted_envelope(url, owner, packet, name, documents, succeeds):
    invite = BASE + "/invitation"
    route = invite + "/certificate/hosted"
    recipient = {k: v for k, v in packet["recipients"][0].items() if k != "certificateSha256"}
    sent = CLOUD["send"](url, owner, BASE + "/envelopes",
                         packet | {"certificateProvider": "eid_easy",
                                   "recipients": [recipient | {"expectedName": name}]}, "hosted-" + name.replace(" ", "-"))
    path = BASE + "/envelopes/" + sent["envelopeId"]
    token = CLOUD["active"](url, owner, path, ["cliente"])["cliente"]
    view = call(url, token, "GET", invite)
    assert view["hostedCertificate"] is True
    decision = CLOUD["decision"](url, token) | {"name": name}
    call(url, token, "POST", invite, decision, 409)
    started, headers = call(url, token, "POST", route, headers=TEAM["panel_origin"](url), with_headers=True)
    assert started["status"] == "waiting"
    browser = {"Cookie": headers["Set-Cookie"].split(";", 1)[0]}
    callback = urlsplit(list(documents.values())[-1][1])
    callback_path = callback.path + "?" + callback.query
    call(url, "", "GET", callback_path, expected=404)
    call(url, "", "GET", callback_path, expected=303, headers=browser)
    status = call(url, token, "GET", route + "/" + started["id"], headers=browser)
    assert status["status"] == ("ready" if succeeds else "failed"), status
    if succeeds:
        response = call(url, token, "POST", invite, decision | {"hostedSignatureId": started["id"]},
                        headers=browser)
        assert response["certificate"]["providerAuthorization"]["provider"] == "eid_easy"
    return path


def run(binary, database, out, verify_evidence):
    env, owner, outsider, _, grants = TEAM["fixture"](out, database)
    p12 = CLOUD["identity"](out)
    with revocation(out) as revocations:
        alice, bob = CERT["identities"](out, qualified=True, crl_url=revocations + "/signers.crl")
        crl(out, "people-ca.pem", "people-ca.key", "signers.crl")
        crl(out, "cert.pem", "root.key", "authority.crl")
        trust = out / "approved.pem"
        trust.write_bytes((out / "people-ca.pem").read_bytes() + (out / "cert.pem").read_bytes())
        with TSA["timestamp_authority"](out, crl_url=revocations + "/authority.crl") as (authority, _), \
                CERT["csc_provider"](out, grants["first"]["project"], alice) as (configuration, received), \
                hosted_provider(out, grants["first"]["project"], alice) as (hosted, documents):
            config = json.loads(configuration.read_bytes())
            provider = "fixture"
            config[provider]["assuranceAnchorsFile"] = str(out / "people-ca.pem")
            config[provider]["oauth"]["credentials"][bob["pin"]] = {
                "credentialId": "bob", "certificate": bob["der"], "chain": [],
            }
            configuration.write_text(json.dumps(config))
            with socket.socket() as reserved:
                reserved.bind(("127.0.0.1", 0))
                port = reserved.getsockname()[1]
            configured = env | {
                "PRESSJET_PORT": str(port),
                "PRESSJET_SIGNING_PANEL_ORIGIN": f"http://127.0.0.1:{port}",
                "PRESSJET_CLOUD_EIDEASY_SIGNING_FILE": str(hosted),
                "PRESSJET_CLOUD_CSC_PROVIDERS_FILE": str(configuration),
                "PRESSJET_CLOUD_PERSONAL_ARCHIVE_LEVEL": "B-LTA",
                "PRESSJET_TSA_URL": authority,
                "PRESSJET_REVOCATION_HOSTS": "127.0.0.1",
                "PRESSJET_TRUST_ANCHORS": str(trust),
            }
            with process(binary, "serve", configured, out) as url:
                options = call(url, owner, "GET", BASE + "/certificate-policies")["options"]
                assert {option["policy"] for option in options} == {"advanced", "qualified"}
                assert not call(url, outsider, "GET", BASE + "/certificate-policies")["options"]
                document = call(url, owner, "POST", BASE + "/documents", {
                    "pdf": base64.b64encode(ENTERPRISE["pdf_with_padding"](0)).decode(),
                    "fields": [{"anchorId":"sig","role":"cliente","page":1,"x":30,"y":60,"width":200,"height":30}],
                }, 201, {"Idempotency-Key":"assurance-document"})
                packet = {"documents":[{"revisionId":document["revisionId"],"pdfSha256":document["pdfSha256"]}],
                          "recipients":[{"email":"qualified@example.test","role":"cliente","kind":"signer","stage":1,
                                         "certificateSha256":alice["pin"]}],
                          "certificatePolicy":"qualified","certificateProvider":provider}
                unknown = packet | {"recipients":[packet["recipients"][0] | {"certificateSha256":bob["pin"]}]}
                error = CLOUD["send"](url, owner, BASE + "/envelopes", unknown, "unqualified-leaf", 400)
                assert error["error"]["code"] == "certificate_assurance_not_verified"
                sent = CLOUD["send"](url, owner, BASE + "/envelopes", packet, "qualified-envelope")
                path = BASE + "/envelopes/" + sent["envelopeId"]
                duplicate = call(url, owner, "POST", path + "/duplicate", expected=201)
                contents = call(url, owner, "GET", BASE + "/drafts/" + duplicate["draftId"])["contents"]
                assert contents["certificatePolicy"] == "qualified"
                assert contents["certificateProvider"] == provider
                assert contents["recipients"][0]["certificateSha256"] == alice["pin"]
                token = CLOUD["active"](url,owner,path,["cliente"])["cliente"]
                assert token.startswith("v3_")
                view = call(url, token, "GET", BASE + "/invitation")
                assert view["certificatePolicy"] == "qualified"
                prepare = call(url, token, "POST", CERT["PREPARE"],
                               {"reviewSha256":view["pdfSha256"],"name":alice["name"],"certificate":alice["der"]})
                manual = {"requestId":prepare["requestId"],"signature":CERT["sign"](out,alice["key"],prepare["digest"])}
                decision = CLOUD["decision"](url, token) | {"name":alice["name"]}
                denied = call(url,token,"POST",BASE+"/invitation",decision | {"certificateSignature":manual},409)
                assert denied["error"]["code"] == "approved_certificate_authorization_required"
                approved = CERT["oauth_signature"](url, token, prepare, received)
                receipt = call(url,token,"POST",BASE+"/invitation",decision | {"certificateSignature":approved})
                assert receipt["certificate"]["providerAuthorization"]["policy"] == "qualified"
                worker = configured | {"PRESSJET_SIGNING_P12_BASE64":p12,
                                       "PRESSJET_SIGNING_P12_PASSPHRASE":"local-fixture"}
                call(url, owner, "PUT", BASE + "/security/agreement-policy", {
                    "version": 0, "consent": "Retain the signed agreement with this workspace.",
                    "requireRegulatedRecords": False,
                })
                hosted_path = hosted_envelope(url, owner, packet, alice["name"], documents, True)
                hosted_envelope(url, owner, packet, bob["name"], documents, False)
                with process(binary,"worker",worker,out):
                    CLOUD["until_ready"](url,owner,path)
                    CLOUD["until_ready"](url,owner,hosted_path)
                hosted_pdf = out / "hosted.pdf"
                hosted_pdf.write_bytes(call(url, owner, "GET", hosted_path + "/documents/1/pdf"))
                hosted_report = json.loads(subprocess.check_output(
                    [binary, "signatures", "validate", hosted_pdf, "--trust", trust, "--json"]))
                assert hosted_report["valid"] and hosted_report["signatures"][0]["level"] == "B-LTA", hosted_report
                if verify_evidence:
                    evidence = out / "hosted.p7m"
                    evidence.write_bytes(call(url, owner, "GET", hosted_path + "/evidence"))
                    proof = subprocess.check_output([
                        sys.executable, ROOT / "verify_signing_agreement.py", hosted_pdf, evidence,
                        "--trust-anchor", out / "cert.pem", "--signer-trust-anchor", out / "people-ca.pem",
                    ])
                    assert json.loads(proof)["accepted"]
                output = out / "qualified.pdf"
                output.write_bytes(call(url,owner,"GET",path+"/documents/1/pdf"))
                report = json.loads(subprocess.check_output([binary,"signatures","validate",output,
                                                              "--trust",trust,"--json"]))
                assert report["valid"] and report["signatures"][0]["level"] == "B-LTA", report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary",required=True,type=Path)
    parser.add_argument("--verify-evidence", action="store_true", help="Check the hosted archive and consent with pyHanko")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="pressjet-qualified-") as scratch:
        run(args.binary.resolve(), os.environ["PRESSJET_SIGNING_DATABASE_URL"], Path(scratch), args.verify_evidence)
    print("Verified hosted and CSC qualification, signer-name binding, and B-LTA archives with local revocation evidence.")
