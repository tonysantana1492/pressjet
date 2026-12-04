#!/usr/bin/env python3
"""Verify the signing queue against authenticated SMTP with a private test CA."""
import argparse
import base64
from contextlib import contextmanager
from email import policy
from email.parser import BytesParser
import os
from pathlib import Path
from queue import Queue
import re
import runpy
import secrets
import shutil
import ssl
from socketserver import StreamRequestHandler
import tempfile
from threading import Thread

ROOT = Path(__file__).resolve().parents[1]
CLOUD = runpy.run_path(str(ROOT / "scripts/check-cloud-signing.py"))
NATIVE = CLOUD["FIXTURES"]
call, process, send = (CLOUD[name] for name in ("call", "process", "send"))
openssl = CLOUD["openssl"]
INVITE, ENVELOPES = (CLOUD[name] for name in ("INVITE", "ENVELOPES"))
ORIGIN = "https://signing.example.com"


class Relay(StreamRequestHandler):
    def handle(self):
        tls = self.server.mode == "implicit"
        authenticated = False
        self.wfile.write(b"220 signing.test SMTP fixture\r\n")
        while line := self.rfile.readline(65536):
            command, _, data = line.strip().partition(b" ")
            match command.upper():
                case b"EHLO":
                    if tls:
                        self.wfile.write(b"250-signing.test\r\n250 AUTH PLAIN\r\n")
                    elif self.server.mode == "starttls":
                        self.wfile.write(b"250-signing.test\r\n250 STARTTLS\r\n")
                    else:
                        self.server.cleartext_contact.put(True)
                        self.wfile.write(b"250-signing.test\r\n250 AUTH PLAIN\r\n")
                case b"STARTTLS" if self.server.mode == "starttls" and not tls:
                    self.wfile.write(b"220 Ready for TLS\r\n")
                    self.rfile.close()
                    self.wfile.close()
                    try:
                        self.connection = self.server.tls.wrap_socket(self.connection, server_side=True)
                    except ssl.SSLError as error:
                        self.server.rejected_tls.put(error.reason)
                        return
                    self.request = self.connection
                    self.rfile = self.connection.makefile("rb")
                    self.wfile = self.connection.makefile("wb", buffering=0)
                    tls = True
                case b"AUTH":
                    mechanism, _, encoded = data.partition(b" ")
                    if not tls:
                        self.server.cleartext_auth.put(True)
                    authenticated = bool(tls and mechanism == b"PLAIN" and encoded == self.server.auth)
                    self.wfile.write(b"235 Authenticated\r\n" if authenticated else b"535 Invalid credentials\r\n")
                case b"MAIL" | b"RCPT":
                    self.wfile.write(b"250 OK\r\n" if authenticated else b"530 Authentication required\r\n")
                case b"DATA" if authenticated:
                    self.wfile.write(b"354 End with a dot\r\n")
                    parts = []
                    while item := self.rfile.readline(65536):
                        if item == b".\r\n":
                            break
                        parts.append(item[1:] if item.startswith(b"..") else item)
                    self.server.messages.put(BytesParser(policy=policy.default).parsebytes(b"".join(parts)))
                    self.wfile.write(b"250 Stored in the test inbox\r\n")
                case b"QUIT":
                    self.wfile.write(b"221 Closing\r\n")
                    return
                case _:
                    self.wfile.write(b"500 Unsupported command\r\n")

    def finish(self):
        super().finish()
        self.connection.close()


class Inbox(NATIVE["LocalInbox"]):
    def get_request(self):
        socket, address = super().get_request()
        if self.mode == "implicit":
            socket = self.tls.wrap_socket(socket, server_side=True)
        return socket, address


@contextmanager
def relay(mode, out, password):
    with Inbox() as inbox:
        inbox.RequestHandlerClass = Relay
        inbox.mode = mode
        inbox.auth = base64.b64encode(b"\0fixture-relay\0" + password)
        inbox.tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        inbox.tls.load_cert_chain(out / "smtp.pem", out / "smtp.key")
        inbox.cleartext_auth = Queue()
        inbox.cleartext_contact = Queue()
        inbox.rejected_tls = Queue()
        thread = Thread(target=inbox.serve_forever, daemon=True)
        thread.start()
        try:
            yield inbox
        finally:
            inbox.shutdown()
            thread.join()


def setup_tls(out):
    identity = CLOUD["identity"](out)
    openssl(out, "req", "-new", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=localhost",
            "-keyout", "smtp.key", "-out", "smtp.csr")
    (out / "smtp.ext").write_text("subjectAltName=IP:127.0.0.1\nextendedKeyUsage=serverAuth\n")
    openssl(out, "x509", "-req", "-in", "smtp.csr", "-CA", "cert.pem", "-CAkey", "root.key",
            "-set_serial", "2", "-days", "1", "-sha256", "-extfile", "smtp.ext", "-out", "smtp.pem")
    return identity


def run(binary, db, out):
    templates = out / "templates"
    templates.mkdir()
    shutil.copyfile(ROOT / "examples/signing/servicio.template.json", templates / "servicio.template.json")
    env, sender, _ = CLOUD["environment"](out, db)
    password = secrets.token_hex(24).encode()
    (out / "password.txt").write_bytes(password + b"\n")
    identity = setup_tls(out)
    smtp = env | {
        "PRESSJET_SIGNING_EMAIL": "smtp",
        "PRESSJET_SIGNING_ORIGIN": ORIGIN,
        "PRESSJET_SIGNING_SMTP_HOST": "127.0.0.1",
        "PRESSJET_SIGNING_SMTP_FROM": "PressJet Fixture <notifications@example.com>",
        "PRESSJET_SIGNING_SMTP_USERNAME": "fixture-relay",
        "PRESSJET_SIGNING_SMTP_PASSWORD_FILE": str(out / "password.txt"),
        "PRESSJET_SIGNING_SMTP_CA_FILE": str(out / "cert.pem"),
    }
    local = env | {"PRESSJET_SIGNING_EMAIL": "local"}
    sent = "Agreement ready for your signature"
    with process(binary, "serve", local, out) as url:
        template = call(url, sender, "GET", "/cloud/v1/templates")[0]
        document = send(url, sender, "/cloud/v1/documents:render", {
            "templateId": template["id"], "templateSha256": template["sha256"],
            "data": {"clausulas": "Authenticated mail fixture."},
        }, "source")
        recipients = [
            {"role": "cliente", "kind": "signer", "stage": 1, "email": "first@example.test"},
            {"role": "empresa", "kind": "signer", "stage": 2, "email": "second@example.test"},
        ]
        draft = {"documents": [CLOUD["reference"](document)], "recipients": recipients}
        sent_local = send(url, sender, ENVELOPES, draft, "local")
    with process(binary, "serve", smtp, out) as url:
        assert send(url, sender, ENVELOPES, draft, "local") == sent_local
        assert send(url, sender, ENVELOPES, draft, "reject-test-address", 400)["error"]["code"] == "smtp_email_required"
        recipients = [item | {"email": item["email"].replace(".test", ".com")} for item in recipients]
        recipients[0]["auth"] = "email_otp"
        envelope = send(url, sender, ENVELOPES, draft | {"recipients": recipients}, "smtp")
        path = f"{ENVELOPES}/{envelope['envelopeId']}"
        reassign = path + "/recipients/empresa/reassign"
        assigned = {"expectedEmail": "second@example.com", "email": "replacement@example.com"}
        assert call(url, sender, "POST", reassign, assigned | {"email": "replacement@example.test"},
                    expected=400)["error"]["code"] == "smtp_email_required"
        assert call(url, sender, "POST", reassign, assigned)["email"] == assigned["email"]
        with NATIVE["inbox"]() as sink:
            with process(binary, "mail", NATIVE["mail_environment"](local, url, sink), out):
                sink.token("first@example.test", sent, f"http://{url[0]}:{url[1]}/sign")
                sink.quiet()
                tracking = call(url, sender, "GET", path)
                assert tracking["participants"][0]["invitationEmailStatus"] == "queued"
        with relay("cleartext", out, password) as sink:
            attempt = smtp | {"PRESSJET_SIGNING_SMTP_PORT": str(sink.server_address[1]),
                              "PRESSJET_SIGNING_SMTP_TLS": "starttls"}
            with process(binary, "mail", attempt, out):
                sink.cleartext_contact.get(timeout=10)
                sink.quiet()
                assert sink.cleartext_auth.empty()
        with relay("starttls", out, password) as sink:
            attempt = smtp | {"PRESSJET_SIGNING_SMTP_PORT": str(sink.server_address[1]),
                              "PRESSJET_SIGNING_SMTP_TLS": "starttls"}
            untrusted = {key: value for key, value in attempt.items() if key != "PRESSJET_SIGNING_SMTP_CA_FILE"}
            with process(binary, "mail", untrusted, out):
                assert "UNKNOWN_CA" in sink.rejected_tls.get(timeout=10)
                sink.quiet()
            with process(binary, "mail", attempt, out):
                token = sink.token("first@example.com", sent, ORIGIN + "/sign")
                call(url, token, "GET", INVITE, expected=403)
                call(url, token, "POST", INVITE + "/challenge", expected=202)
                otp = sink.messages.get(timeout=10)
                assert str(otp["Subject"]) == "Your PressJet verification code"
                assert otp["From"].addresses[0].addr_spec == "notifications@example.com"
                assert str(otp["Message-ID"]).endswith("@example.com>")
                code = re.search(r"\b[0-9]{8}\b", otp.get_content()).group()
                proof = call(url, token, "POST", INVITE + "/challenge/verify", {"code": code})
                headers = {"X-PressJet-Access": proof["accessToken"]}
                view = call(url, token, "GET", INVITE, headers=headers)
        with relay("implicit", out, password) as sink:
            attempt = smtp | {"PRESSJET_SIGNING_SMTP_PORT": str(sink.server_address[1]),
                              "PRESSJET_SIGNING_SMTP_TLS": "implicit"}
            with process(binary, "mail", attempt, out):
                call(url, token, "POST", INVITE, {
                    "revisionId": view["revisionId"], "pdfSha256": view["pdfSha256"],
                    "action": "accept", "consent": True, "name": "First Signer",
                    "consentVersion": view["consentVersion"],
                }, headers=headers)
                second = sink.token("replacement@example.com", sent, ORIGIN + "/sign")
                call(url, second, "POST", INVITE, CLOUD["decision"](url, second))
                worker = smtp | {"PRESSJET_SIGNING_P12_BASE64": identity,
                                 "PRESSJET_SIGNING_P12_PASSPHRASE": "local-fixture"}
                with process(binary, "worker", worker, out):
                    final = sink.tokens({"first@example.com", "replacement@example.com"},
                                        "Your signed agreement is ready", ORIGIN + "/sign")
                    assert final == {"first@example.com": token, "replacement@example.com": second}
                    assert call(url, sender, "GET", path + "/documents/1/pdf").startswith(b"%PDF-")
    print("Verified isolated queues, mandatory TLS, SMTP authentication, OTP and completion emails.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="pressjet-smtp-") as out:
        run(args.binary.resolve(), os.environ["PRESSJET_SIGNING_DATABASE_URL"], Path(out))
