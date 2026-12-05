#!/usr/bin/env python3
"""Exercise two independently held certificates using one Cloud envelope."""
import argparse
import base64
from contextlib import contextmanager, nullcontext
from hashlib import sha256
from http.client import HTTPConnection
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
from threading import Thread
from urllib.parse import parse_qs, urlencode, urlsplit

TEAM = runpy.run_path(str(Path(__file__).with_name("check-cloud-team.py")))
CLOUD = TEAM["CLOUD"]
call, process = TEAM["call"], TEAM["process"]
INVITE = CLOUD["INVITE"]
PREPARE = "/cloud/v1/invitation/certificate/prepare"
CSC = "/cloud/v1/invitation/certificate/csc"


def openssl(out, *args, data=None):
    return subprocess.run(["openssl", *args], cwd=out, input=data, capture_output=True, check=True).stdout


def identities(out, qualified=False, crl_url=None):
    openssl(out, "req", "-x509", "-newkey", "rsa:2048", "-noenc", "-days", "2",
            "-subj", "/CN=Certificate Signing Test Root", "-addext", "basicConstraints=critical,CA:TRUE",
            "-addext", "keyUsage=critical,keyCertSign,cRLSign", "-out", "people-ca.pem", "-keyout", "people-ca.key")
    extensions = "basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature,nonRepudiation\n"
    if crl_url:
        extensions += "crlDistributionPoints=URI:" + crl_url + "\n"
    certificates = []
    for key, name in (("alice", "Alice Certificate"), ("bob", "Bob Certificate")):
        values = extensions
        if qualified and key == "alice":
            # ETSI electronic-signature type, qualification, and QSCD statements in a DER SEQUENCE.
            values += "1.3.6.1.5.5.7.1.3=DER:30293008060604008E4601013008060604008E4601043013060604008E4601063009060704008E46010601\n"
        (out / "person-ext").write_text(values)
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


@contextmanager
def csc_provider(out, workspace, alice):
    received = []
    authorization = {}
    exchanged = []

    class Provider(BaseHTTPRequestHandler):
        def answer(self, payload):
            data = json.dumps(payload).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def do_GET(self):
            request = urlsplit(self.path)
            assert request.path == "/oauth2/authorize"
            params = {key: values[0] for key, values in parse_qs(request.query).items()}
            assert params["client_id"] == "fixture-client" and params["scope"] == "credential"
            assert params["response_type"] == "code" and params["code_challenge_method"] == "S256"
            assert params["numSignatures"] == "1" and params["credentialID"] == "alice"
            assert params["hashAlgorithmOID"] == "2.16.840.1.101.3.4.2.1"
            authorization.update(params)
            self.send_response(302)
            self.send_header("Location", params["redirect_uri"] + "?" + urlencode({
                "state": params["state"], "code": "fixture-provider-code",
            }))
            self.end_headers()

        def do_POST(self):
            payload = self.rfile.read(int(self.headers["Content-Length"]))
            if self.path == "/oauth2/token":
                params = {key: values[0] for key, values in parse_qs(payload.decode()).items()}
                challenge = base64.urlsafe_b64encode(sha256(params["code_verifier"].encode()).digest()).decode().rstrip("=")
                assert params["grant_type"] == "authorization_code" and params["code"] == "fixture-provider-code"
                assert params["client_id"] == "fixture-client" and params["client_secret"] == "fixture-secret"
                assert params["redirect_uri"] == authorization["redirect_uri"] and challenge == authorization["code_challenge"]
                exchanged.append(authorization["hashes"])
                self.answer({"access_token": "fixture-credential", "token_type": "Bearer", "scope": "credential"})
                return
            body = json.loads(payload)
            received.append(body)
            assert self.path == "/csc/v2/signatures/signHash"
            bearer = self.headers["Authorization"]
            assert body["credentialID"] == "alice"
            assert body["operationMode"] == "S"
            assert body["hashAlgorithmOID"] == "2.16.840.1.101.3.4.2.1"
            assert body["signAlgo"] == "1.2.840.113549.1.1.1"
            digest, = body["hashes"]
            assert len(base64.b64decode(digest)) == 32
            if bearer == "Bearer fixture-credential":
                assert "SAD" not in body and exchanged == [authorization["hashes"]]
                assert base64.urlsafe_b64encode(base64.b64decode(digest)).decode().rstrip("=") == authorization["hashes"]
            else:
                assert bearer == "Bearer fixture-access"
                if body["SAD"] == "fixture-rejected":
                    self.send_response(400)
                    self.end_headers()
                    return
                assert body["SAD"] == "fixture-authorized"
            self.answer({"signatures": [sign(out, "alice", digest)]})

        def log_message(self, *args):
            pass

    with ThreadingHTTPServer(("127.0.0.1", 0), Provider) as server:
        base = f"http://127.0.0.1:{server.server_port}"
        endpoint = base + "/csc/v2/signatures/signHash"
        config = out / "csc-providers.json"
        config.write_text(json.dumps({
            "fixture": {"signHashUrl": endpoint, "workspaces": [workspace], "oauth": {
                "label": "Fixture CSC", "authorizeUrl": base + "/oauth2/authorize",
                "tokenUrl": base + "/oauth2/token", "clientId": "fixture-client", "clientSecret": "fixture-secret",
                "credentials": {alice["pin"]: {"credentialId": "alice", "certificate": alice["der"]}},
            }},
            "other": {"signHashUrl": endpoint, "workspaces": ["foreign-workspace"]},
        }))
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield config, received
        finally:
            server.shutdown()
            thread.join()


def remote_signature(url, token, request, received):
    payload = {"provider": "fixture", "requestId": request["requestId"], "credentialId": "alice",
               "accessToken": "fixture-access", "sad": "fixture-authorized"}
    call(url, token, "POST", CSC, payload | {"provider": "other"}, 404)
    rejected = payload | {"sad": "fixture-rejected"}
    call(url, token, "POST", CSC, rejected, 502)
    call(url, token, "POST", CSC, rejected, 409)
    signature = call(url, token, "POST", CSC, payload)
    assert call(url, token, "POST", CSC, payload) == signature
    assert [item["SAD"] for item in received] == ["fixture-rejected", "fixture-authorized"]
    assert all(item["hashes"] == [request["digest"]] and item["clientData"] == request["requestId"]
               for item in received)
    return signature


def oauth_signature(url, token, request, received):
    payload = {"provider": "fixture", "requestId": request["requestId"]}
    call(url, token, "POST", CSC + "/authorize", payload | {"provider": "other"}, 404)
    started = call(url, token, "POST", CSC + "/authorize", payload)
    result_path = CSC + "/authorizations/" + started["id"]
    call(url, "wrong-invitation", "GET", result_path, expected=404)
    assert call(url, token, "GET", result_path)["status"] == "waiting"
    provider = urlsplit(started["url"])
    connection = HTTPConnection(provider.hostname, provider.port, timeout=10)
    connection.request("GET", provider.path + "?" + provider.query)
    response = connection.getresponse()
    assert response.status == 302
    location = urlsplit(response.getheader("Location"))
    connection.close()
    assert (location.hostname, location.port) == url
    callback = location.path + "?" + location.query
    count = len(received)
    call(url, "", "GET", location.path + "?code=wrong&state=" + "A" * 32, expected=404)
    _, headers = call(url, "", "GET", callback, expected=303, with_headers=True)
    assert headers["Location"] == "/cloud/csc/return"
    assert b"Return to your agreement" in call(url, "", "GET", headers["Location"])
    call(url, "", "GET", callback, expected=404)
    assert len(received) == count + 1
    assert call(url, token, "POST", CSC + "/authorize", payload) == {"id": started["id"], "url": None}
    signature = call(url, token, "GET", result_path)
    assert signature.pop("status") == "ready"
    return signature



def run(binary, database, out, verify_evidence=False, archive=False):
    alice, bob = identities(out)
    env, owner, _, _, grants = TEAM["fixture"](out, database)
    p12 = CLOUD["identity"](out)
    worker = env | {"PRESSJET_SIGNING_P12_BASE64": p12, "PRESSJET_SIGNING_P12_PASSPHRASE": "local-fixture"}
    timestamp = runpy.run_path(str(Path(__file__).with_name("check-cloud-timestamped.py")))
    authority_context = timestamp["timestamp_authority"](out) if archive else nullcontext((None, []))
    with authority_context as (authority, queries), csc_provider(out, grants["first"]["project"], alice) as (config, received), process(
        binary, "serve", env | {"PRESSJET_CLOUD_CSC_PROVIDERS_FILE": str(config)}, out,
    ) as url:
        contents = CLOUD["contents"](url, owner, 1)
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
            if identity == alice:
                assert view["remoteCertificates"][0]["certificate"] == alice["der"]
                manual = remote_signature(url, token, request, received)
                submission = oauth_signature(url, token, request, received)
                assert manual == submission
            else:
                submission["signature"] = sign(out, identity["key"], request["digest"])
            body = consent | {"certificateSignature": submission}
            receipt = call(url, token, "POST", INVITE, body)
            assert receipt["certificate"]["sha256"] == identity["pin"]
            assert receipt == call(url, token, "POST", INVITE, body)
        trust = out / "people-ca.pem"
        if archive:
            worker.update(PRESSJET_CLOUD_PERSONAL_ARCHIVE_LEVEL="B-T", PRESSJET_TSA_URL=authority)
            trust = out / "archive-ca.pem"
            trust.write_bytes((out / "people-ca.pem").read_bytes() + (out / "cert.pem").read_bytes())
        with process(binary, "worker", worker, out):
            CLOUD["until_ready"](url, owner, path)
            result = call(url, owner, "GET", path + "/documents/1/pdf")
            final = out / "individual-certificates.pdf"
            final.write_bytes(result)
            original = call(url, owner, "GET", path + "/documents/1/original")
            assert result.startswith(original)
            validation = subprocess.check_output([binary, "signatures", "validate", final, "--trust",
                                                  trust, "--revocation", "off", "--json"])
            report = json.loads(validation)
            assert report["valid"] and len(report["signatures"]) == (3 if archive else 2), report
            if archive:
                assert len(queries) == 1
                assert sum(entry["level"] == "B-T" for entry in report["signatures"]) >= 2, report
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
    print("Verified CSC OAuth authorization, remote signatures and independent PAdES signatures, exact certificate pins, idempotent decisions and final artifacts.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--verify-evidence", action="store_true", help="Also verify the evidence independently with pyHanko")
    parser.add_argument("--archive", action="store_true", help="Append a locally trusted archive timestamp")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="pressjet-personal-") as out:
        run(args.binary.resolve(), os.environ["PRESSJET_SIGNING_DATABASE_URL"], Path(out), args.verify_evidence, args.archive)
