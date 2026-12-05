#!/usr/bin/env python3
"""Verify a qualified-policy send and archive with local CSC, TSA and revocation fixtures."""
import argparse
import base64
from contextlib import contextmanager
import json
import os
from pathlib import Path
import runpy
import subprocess
import tempfile
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from threading import Thread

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


def run(binary, database, out):
    env, owner, outsider, _, grants = TEAM["fixture"](out, database)
    p12 = CLOUD["identity"](out)
    with revocation(out) as revocations:
        alice, bob = CERT["identities"](out, qualified=True, crl_url=revocations + "/signers.crl")
        crl(out, "people-ca.pem", "people-ca.key", "signers.crl")
        crl(out, "cert.pem", "root.key", "authority.crl")
        trust = out / "approved.pem"
        trust.write_bytes((out / "people-ca.pem").read_bytes() + (out / "cert.pem").read_bytes())
        with TSA["timestamp_authority"](out, crl_url=revocations + "/authority.crl") as (authority, _), \
                CERT["csc_provider"](out, grants["first"]["project"], alice) as (configuration, received):
            config = json.loads(configuration.read_bytes())
            provider = "fixture"
            config[provider]["assuranceAnchorsFile"] = str(out / "people-ca.pem")
            config[provider]["oauth"]["credentials"][bob["pin"]] = {
                "credentialId": "bob", "certificate": bob["der"], "chain": [],
            }
            configuration.write_text(json.dumps(config))
            configured = env | {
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
                with process(binary,"worker",worker,out):
                    CLOUD["until_ready"](url,owner,path)
                output = out / "qualified.pdf"
                output.write_bytes(call(url,owner,"GET",path+"/documents/1/pdf"))
                report = json.loads(subprocess.check_output([binary,"signatures","validate",output,
                                                              "--trust",trust,"--json"]))
                assert report["valid"] and report["signatures"][0]["level"] == "B-LTA", report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary",required=True,type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="pressjet-qualified-") as scratch:
        run(args.binary.resolve(),os.environ["PRESSJET_SIGNING_DATABASE_URL"],Path(scratch))
    print("Verified qualified certificate statements, approved remote authorization, and a B-LTA archive with local revocation evidence.")
