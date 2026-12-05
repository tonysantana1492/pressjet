#!/usr/bin/env python3
"""Timestamp two signed Cloud documents before publishing their final evidence."""
import argparse
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
from threading import Thread

SCRIPTS = Path(__file__).resolve().parent
TEAM = runpy.run_path(str(SCRIPTS / "check-cloud-team.py"))
CLOUD = TEAM["CLOUD"]
call, process = TEAM["call"], TEAM["process"]


@contextmanager
def timestamp_authority(out, crl_url=None):
    def openssl(*arguments):
        return subprocess.run(["openssl", *arguments], cwd=out, capture_output=True, check=True).stdout

    openssl("req", "-new", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=Local Cloud TSA",
            "-keyout", "tsa.key", "-out", "tsa.csr")
    (out / "tsa.ext").write_text("basicConstraints=critical,CA:FALSE\n"
                                 "keyUsage=critical,digitalSignature\n"
                                 "extendedKeyUsage=critical,timeStamping\n"
                                 + (f"crlDistributionPoints=URI:{crl_url}\n" if crl_url else ""))
    openssl("x509", "-req", "-in", "tsa.csr", "-CA", "cert.pem", "-CAkey", "root.key", "-set_serial",
            "2", "-days", "1", "-sha256", "-extfile", "tsa.ext", "-out", "tsa.pem")
    (out / "tsaserial").write_text("01\n")
    (out / "tsa.cnf").write_text("""
[tsa]
default_tsa = local
[local]
serial = tsaserial
signer_cert = tsa.pem
signer_key = tsa.key
certs = cert.pem
signer_digest = sha256
default_policy = 1.3.6.1.4.1.55555.1
digests = sha256
accuracy = secs:1
ordering = yes
tsa_name = yes
ess_cert_id_chain = no
ess_cert_id_alg = sha256
""")

    class Timestamp(BaseHTTPRequestHandler):
        def do_POST(self):
            assert self.path == "/tsa"
            assert self.headers["Content-Type"].startswith("application/timestamp-query")
            query = self.rfile.read(int(self.headers["Content-Length"]))
            (out / "timestamp.query").write_bytes(query)
            reply = openssl("ts", "-reply", "-config", "tsa.cnf", "-queryfile", "timestamp.query")
            self.server.queries.append(query)
            self.send_response(200)
            self.send_header("Content-Type", "application/timestamp-reply")
            self.send_header("Content-Length", str(len(reply)))
            self.end_headers()
            self.wfile.write(reply)

        def log_message(self, *_):
            pass

    with HTTPServer(("127.0.0.1", 0), Timestamp) as server:
        server.queries = []
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}/tsa", server.queries
        finally:
            server.shutdown()
            thread.join()


def run(binary, database, out, verify_evidence):
    env, owner, *_ = TEAM["fixture"](out, database)
    worker = env | {
        "PRESSJET_SIGNING_P12_BASE64": CLOUD["identity"](out),
        "PRESSJET_SIGNING_P12_PASSPHRASE": "local-fixture",
        "PRESSJET_CLOUD_SEAL_LEVEL": "B-T",
    }
    with timestamp_authority(out) as (authority, queries), process(binary, "serve", env, out) as url:
        contents = CLOUD["contents"](url, owner, 2)
        opened = CLOUD["send"](url, owner, CLOUD["ENVELOPES"], contents, "timestamp-packet")
        path = f"{CLOUD['ENVELOPES']}/{opened['envelopeId']}"
        for role in ("cliente", "empresa"):
            token = CLOUD["active"](url, owner, path, [role])[role]
            call(url, token, "POST", CLOUD["INVITE"], CLOUD["decision"](url, token))
        with process(binary, "worker", worker | {"PRESSJET_TSA_URL": authority}, out):
            CLOUD["until_ready"](url, owner, path)
        assert len(queries) == 2
        files = []
        for position in (1, 2):
            pdf = out / f"timestamped-{position}.pdf"
            pdf.write_bytes(call(url, owner, "GET", f"{path}/documents/{position}/pdf"))
            result = json.loads(subprocess.check_output([binary, "signatures", "validate", pdf,
                                                        "--trust", out / "cert.pem", "--revocation", "off", "--json"]))
            assert result["valid"] and result["signatures"][0]["level"] == "B-T", result
            files.append(pdf)
        if verify_evidence:
            evidence = out / "timestamped.p7m"
            evidence.write_bytes(call(url, owner, "GET", path + "/evidence"))
            certificate = out / "completion.pdf"
            certificate.write_bytes(call(url, owner, "GET", path + "/certificate"))
            proof = subprocess.check_output([sys.executable, SCRIPTS / "verify_signing_agreement.py",
                                            files[0], evidence, "--document", files[1], "--trust-anchor",
                                            out / "cert.pem", "--certificate", certificate])
            assert json.loads(proof)["accepted"]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--verify-evidence", action="store_true")
    arguments = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="pressjet-cloud-timestamped-") as out:
        run(arguments.binary.resolve(), os.environ["PRESSJET_SIGNING_DATABASE_URL"], Path(out), arguments.verify_evidence)
    print("Verified PAdES B-T certification on both documents in one Cloud envelope.")
