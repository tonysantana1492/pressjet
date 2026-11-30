#!/usr/bin/env python3
"""Exercise the local signing service with two senders, two signers and a worker restart."""

import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from hashlib import sha256
from http.client import HTTPConnection
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import subprocess
import tempfile
import time
from xml.etree import ElementTree


ROOT = Path(__file__).resolve().parents[1]


def call(url, token, method, path, payload=None, expected=200, headers=None):
    host, port = url
    connection = HTTPConnection(host, port, timeout=20)
    request_headers = {"Authorization": f"Bearer {token}", **(headers or {})}
    if payload is not None:
        payload = json.dumps(payload).encode()
        request_headers["Content-Type"] = "application/json"
    try:
        connection.request(method, path, payload, request_headers)
        response = connection.getresponse()
        body = response.read()
        assert response.status == expected, (path, response.status, body[:2000])
        return json.loads(body) if "json" in response.getheader("Content-Type", "") else body
    finally:
        connection.close()


def openssl(directory, *args, capture=True):
    return subprocess.run(["openssl", *args], cwd=directory, check=True, capture_output=capture)


def identity(directory):
    openssl(directory, "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2",
            "-subj", "/CN=PressJet Local Test Root", "-addext", "basicConstraints=critical,CA:TRUE,pathlen:0",
            "-addext", "keyUsage=critical,keyCertSign,cRLSign",
            "-keyout", "root.key", "-out", "cert.pem")
    openssl(directory, "req", "-new", "-newkey", "rsa:2048", "-nodes",
            "-subj", "/CN=PressJet Local Test Seal", "-keyout", "leaf.key", "-out", "leaf.csr")
    (directory / "leaf.ext").write_text(
        "basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature,nonRepudiation\n"
    )
    openssl(directory, "x509", "-req", "-in", "leaf.csr", "-CA", "cert.pem", "-CAkey", "root.key",
            "-set_serial", "1", "-days", "1", "-sha256", "-extfile", "leaf.ext", "-out", "leaf.pem")
    openssl(directory, "pkcs12", "-export", "-inkey", "leaf.key", "-in", "leaf.pem",
            "-certfile", "cert.pem", "-passout", "pass:local-fixture", "-out", "signer.p12")
    return base64.b64encode((directory / "signer.p12").read_bytes()).decode()


@contextmanager
def process(binary, mode, env, directory):
    with (directory / f"{mode}.log").open("a+b") as log:
        start = log.tell()
        child = subprocess.Popen([binary, "signing", mode], env=env, stdout=log, stderr=log)
        try:
            if mode == "worker":
                yield child
                return
            for _ in range(200):
                log.seek(start)
                address = re.search(rb"listening on (127\.0\.0\.1):(\d+)", log.read())
                if address:
                    yield (address[1].decode(), int(address[2]))
                    return
                if child.poll() is not None:
                    break
                time.sleep(.05)
            log.seek(start)
            raise RuntimeError(log.read().decode())
        finally:
            if child.poll() is None:
                child.terminate()
                try:
                    child.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    child.kill()
                    child.wait()


def environment(directory, database):
    first = "pj_sk_" + secrets.token_urlsafe(32)
    second = "pj_sk_" + secrets.token_urlsafe(32)
    prefix = "trial-" + secrets.token_hex(8)
    keys = directory / "keys.json"
    keys.write_text(json.dumps({"keys": [
        {"id": "first", "hash": f"sha256:{sha256(first.encode()).hexdigest()}"},
        {"id": "second", "hash": f"sha256:{sha256(second.encode()).hexdigest()}"},
    ]}))
    templates = [path.name.removesuffix(".template.json")
                 for path in (directory / "templates").glob("*.template.json")]
    projects = {role: {"project": prefix + "-" + role, "templates": templates}
                for role in ("first", "second")}
    env = os.environ | {
        "PRESSJET_API_KEYS_FILE": str(keys),
        "PRESSJET_PORT": "0",
        "PRESSJET_WORKERS": "1",
        "PRESSJET_TEMPLATE_DIR": str(directory / "templates"),
        "PRESSJET_SIGNING_PROJECTS": json.dumps(projects),
        "PRESSJET_SIGNING_LINK_SECRET": secrets.token_urlsafe(32),
        "PRESSJET_SIGNING_DATABASE_URL": database,
    }
    for key in ("PRESSJET_API_KEY", "PRESSJET_SIGNING_P12_BASE64", "PRESSJET_SIGNING_P12_PASSPHRASE"):
        env.pop(key, None)
    return env, first, second


def preparation(url, first, second, directory):
    template = (directory / "templates/servicio.template.json").read_bytes()
    data = {"templateId": "servicio", "templateSha256": sha256(template).hexdigest(),
            "data": {"clausulas": "Las partes acuerdan los términos del servicio."}}
    key = {"Idempotency-Key": "same-contract"}
    path = "/v1/signing/revisions"
    with ThreadPoolExecutor(max_workers=2) as executor:
        jobs = [executor.submit(call, url, first, "POST", path, data, 201, key)
                for _ in range(2)]
        a, b = (job.result() for job in jobs)
    assert a == b
    assert [field["role"] for field in a["fields"]] == ["cliente", "empresa"]
    original = call(url, first, "GET", a["pdfUrl"])
    assert sha256(original).hexdigest() == a["pdfSha256"]
    call(url, second, "GET", a["pdfUrl"], expected=404)
    call(url, first, "POST", path, data | {"data": {"clausulas": "Otro contrato"}}, 409, key)
    longer = {"clausulas": "Las partes han revisado esta cláusula del contrato con detalle. " * 100}
    long = call(url, first, "POST", path, data | {"data": longer},
                201, {"Idempotency-Key": "long-contract"})
    assert long["fields"][0]["page"] > a["fields"][0]["page"], long["fields"]
    for bad_file in (directory / "templates").glob("bad-*.template.json"):
        template_id = bad_file.name.removesuffix(".template.json")
        call(url, first, "POST", path, data | {
            "templateId": template_id, "templateSha256": sha256(bad_file.read_bytes()).hexdigest(),
        }, 422, {"Idempotency-Key": template_id})
    return data, a, original


def acceptances(url, first, second, revision, original):
    body = {"revisionId": revision["revisionId"], "pdfSha256": revision["pdfSha256"],
            "recipients": ["cliente@example.test", "empresa@example.test"]}
    opened = call(url, first, "POST", "/v1/signing/envelopes", body, 201)
    assert call(url, first, "POST", "/v1/signing/envelopes", body, 201) == opened
    path = f"/v1/signing/envelopes/{opened['envelopeId']}"
    call(url, second, "GET", path, expected=404)
    invitation = "/v1/signing/invitation"
    prior = None
    tokens = []
    for role, name in [("cliente", "Ana Núñez"), ("empresa", "Luis García")]:
        tracking = call(url, first, "GET", path)
        assert tracking["invitation"]["role"] == role
        token = tracking["invitation"]["path"].split("#", 1)[1]
        tokens.append(token)
        first_view = call(url, token, "GET", invitation)
        assert call(url, token, "GET", invitation) == first_view
        assert first_view["decision"] is None and first_view["role"] == role
        assert call(url, token, "GET", invitation + "/original") == original
        attempt = {"revisionId": revision["revisionId"], "pdfSha256": revision["pdfSha256"],
                   "action": "accept", "name": name, "consent": True,
                   "consentVersion": first_view["consentVersion"], "priorAcceptanceId": prior}
        call(url, token, "POST", invitation, attempt | {"pdfSha256": "wrong"}, 409)
        call(url, token, "POST", invitation, attempt | {"consent": False}, 422)
        with ThreadPoolExecutor(max_workers=2) as executor:
            jobs = [executor.submit(call, url, token, "POST", invitation, attempt) for _ in range(2)]
            a, b = (job.result() for job in jobs)
        assert a == b
        prior = a["receiptId"]
        call(url, token, "POST", invitation, attempt | {"name": "Otra persona"}, 409)
    assert call(url, first, "GET", path)["status"] == "finalizing"
    call(url, first, "GET", path + "/pdf", expected=404)
    call(url, first, "POST", path + "/revoke", expected=409)
    return path, tokens


def verify(url, first, path, tokens, directory, original):
    report = call(url, first, "GET", path)
    pdf = call(url, first, "GET", path + "/pdf")
    evidence = call(url, first, "GET", path + "/evidence")
    assert sha256(pdf).hexdigest() == report["finalPdfSha256"]
    assert sha256(evidence).hexdigest() == report["evidenceSha256"]
    for token in tokens:
        assert call(url, token, "GET", "/v1/signing/invitation/pdf") == pdf
        assert call(url, token, "GET", "/v1/signing/invitation/evidence") == evidence
    (directory / "signed.pdf").write_bytes(pdf)
    (directory / "evidence.p7m").write_bytes(evidence)
    (directory / "original.pdf").write_bytes(original)
    output = subprocess.check_output(["pdfsig", directory / "signed.pdf"], text=True)
    assert "Signature is Valid" in output and "Total document signed" in output, output
    openssl(directory, "cms", "-verify", "-binary", "-inform", "DER", "-purpose", "any",
            "-CAfile", "cert.pem", "-in", "evidence.p7m", "-out", "evidence.json")
    decoded = json.loads((directory / "evidence.json").read_bytes())
    assert decoded["originalPdfSha256"] == sha256(original).hexdigest()
    assert decoded["finalPdfSha256"] == sha256(pdf).hexdigest()
    a, b = decoded["acceptances"]
    assert a["role"] == "cliente" and b["role"] == "empresa"
    assert a["name"] == "Ana Núñez" and b["name"] == "Luis García"
    assert b["priorAcceptanceId"] == a["receiptId"]
    assert decoded["sealedAt"] >= b["acceptedAt"]
    xml = subprocess.check_output(["pdftotext", "-bbox", directory / "signed.pdf", "-"])
    pages = ElementTree.fromstring(xml).findall(".//{*}page")
    for field, receipt in zip(decoded["fields"], decoded["acceptances"], strict=True):
        page = pages[field["page"] - 1]
        words = [
            word.text for word in page.findall("{*}word")
            if field["x"] <= float(word.attrib["xMin"])
            and field["y"] <= float(word.attrib["yMin"])
            and float(word.attrib["xMax"]) <= field["x"] + field["width"]
            and float(word.attrib["yMax"]) <= field["y"] + field["height"]
        ]
        assert " ".join(words) == receipt["name"], (field, words)


def run(binary, database, directory):
    templates = directory / "templates"
    templates.mkdir()
    fixture = templates / "servicio.template.json"
    shutil.copyfile(ROOT / "examples/signing/servicio.template.json", fixture)
    source = fixture.read_text()
    variants = {
        "fixed": source.replace('"id": "sig:empresa"', '"id": "sig:empresa", "fixed": true'),
        "missing": source.replace("sig:empresa", "draft:empresa"),
        "duplicate": source.replace("sig:empresa", "sig:cliente"),
        "outside": source.replace('"width": 330', '"width": 740'),
        "translated": source.replace('"width": 330', '"width": 330, "transform": "translate(10pt, 10pt)"'),
    }
    for label, template in variants.items():
        (templates / f"bad-{label}.template.json").write_text(template)
    env, first, second = environment(directory, database)
    certificate = identity(directory)
    with process(binary, "serve", env, directory) as url:
        data, revision, original = preparation(url, first, second, directory)
        path, tokens = acceptances(url, first, second, revision, original)
    # The first server exits while the durable close job still awaits a worker.
    fixture.write_text(fixture.read_text() + "\n")
    with process(binary, "serve", env, directory) as url:
        assert call(url, first, "POST", "/v1/signing/revisions", data, 201,
                    {"Idempotency-Key": "same-contract"}) == revision
        assert call(url, first, "GET", revision["pdfUrl"]) == original
        call(url, first, "POST", "/v1/signing/revisions", data, 409,
             {"Idempotency-Key": "new-intent-after-template-update"})
        worker_env = env | {"PRESSJET_SIGNING_P12_BASE64": certificate,
                            "PRESSJET_SIGNING_P12_PASSPHRASE": "local-fixture"}
        with process(binary, "worker", worker_env, directory) as worker:
            for _ in range(160):
                if call(url, first, "GET", path)["status"] == "available":
                    break
                if worker.poll() is not None:
                    break
                time.sleep(.1)
            else:
                raise RuntimeError((directory / "worker.log").read_text())
            verify(url, first, path, tokens, directory, original)
    print("Verified two identical recipient packages, durable receipts, replay, restart and visible PDF signatures.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--output", type=Path, help="Empty directory for test files and diagnostics")
    args = parser.parse_args()
    database = os.environ["PRESSJET_SIGNING_DATABASE_URL"]
    if args.output:
        args.output.mkdir(parents=True, exist_ok=False)
        run(args.binary.resolve(), database, args.output.resolve())
    else:
        with tempfile.TemporaryDirectory(prefix="pressjet-signing-") as directory:
            run(args.binary.resolve(), database, Path(directory))


if __name__ == "__main__":
    main()
