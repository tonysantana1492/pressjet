#!/usr/bin/env python3
"""Exercise signing stages, appearance placement and a worker restart."""

import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, contextmanager
from datetime import datetime, timedelta
from email import policy
from email.parser import BytesParser
from hashlib import sha256
from html import escape
from http.client import HTTPConnection
import json
import os
from pathlib import Path
import re
from queue import Empty, Queue
import secrets
import shutil
import socket
import subprocess
import sys
from socketserver import StreamRequestHandler, ThreadingTCPServer
from threading import Lock, Thread
import tempfile
import time
from xml.etree import ElementTree


ROOT = Path(__file__).resolve().parents[1]
CUSTOM_UI = "http://127.0.0.1:8092/review"
CUSTOM_ORIGIN = "http://127.0.0.1:8092"
OTHER_ORIGIN = "http://127.0.0.1:8094"
PROXY_SECRET = "check-proxy-secret-0123456789abcdef"
RESERVED_PORTS = []


def exchange(url, token, method, path, payload=None, headers=None, source_address=None):
    """Send one request and return `(status, response headers, body bytes)` without judging it."""
    host, port = url
    connection = HTTPConnection(host, port, timeout=20, source_address=source_address)
    request_headers = ({"Authorization": f"Bearer {token}"} if token else {}) | (headers or {})
    if payload is not None:
        if not isinstance(payload, bytes):
            payload = json.dumps(payload).encode()
        request_headers.setdefault("Content-Type", "application/json")
    try:
        connection.request(method, path, payload, request_headers)
        response = connection.getresponse()
        return response.status, response.headers, response.read()
    finally:
        connection.close()


def call(url, token, method, path, payload=None, expected=200, headers=None, with_headers=False,
         source_address=None):
    status, response_headers, body = exchange(url, token, method, path, payload, headers, source_address)
    assert status == expected, (path, status, body[:2000])
    result = json.loads(body) if "json" in response_headers.get("Content-Type", "") else body
    return (result, response_headers) if with_headers else result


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


def reserve_port():
    """Reserve a loopback port for a server whose origin must be known before it starts.

    The socket stays bound, and never listens, until the script ends. Linux then gives the port to
    nobody else, while the server, which also sets SO_REUSEADDR, can listen on it and restart.
    """
    reserved = socket.socket()
    reserved.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    reserved.bind(("127.0.0.1", 0))
    RESERVED_PORTS.append(reserved)
    return reserved.getsockname()[1]


@contextmanager
def process(binary, mode, env, directory):
    with (directory / f"{mode}.log").open("a+b") as log:
        start = log.tell()
        child = subprocess.Popen([binary, "signing", mode], env=env, stdout=log, stderr=log)
        try:
            if mode != "serve":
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
    for key in ("PRESSJET_API_KEY", "PRESSJET_SIGNING_EMAIL", "PRESSJET_SIGNING_P12_BASE64",
                "PRESSJET_SIGNING_P12_PASSPHRASE", "PRESSJET_SIGNING_TRUSTED_PROXY_IP", "PRESSJET_SIGNING_PROXY_SECRET"):
        env.pop(key, None)
    return env, first, second


class LocalInbox(ThreadingTCPServer):
    daemon_threads = True

    def __init__(self):
        super().__init__(("127.0.0.1", 0), SmtpFixture)
        self.messages = Queue()
        self.attempts = []
        self.lock = Lock()

    def token(self, recipient, subject, ui):
        return self.tokens({recipient}, subject, ui)[recipient]

    def tokens(self, recipients, subject, ui):
        tokens = {}
        for _ in recipients:
            message = self.messages.get(timeout=15)
            recipient = message["To"].addresses[0].addr_spec
            assert recipient in recipients and recipient not in tokens, message["To"]
            assert str(message["Subject"]) == subject, message["Subject"]
            body = message.get_content()
            match = re.search(re.escape(ui) + r"#([A-Za-z0-9_-]{43})", body)
            assert match, body
            tokens[recipient] = match[1]
        return tokens

    def quiet(self):
        try:
            message = self.messages.get(timeout=.5)
        except Empty:
            return
        raise AssertionError(f"Unexpected message to {message['To']}")


class SmtpFixture(StreamRequestHandler):
    def handle(self):
        self.wfile.write(b"220 pressjet.test SMTP fixture\r\n")
        while line := self.rfile.readline(65536):
            command = line.split(None, 1)[0].upper()
            if command == b"DATA":
                self.wfile.write(b"354 End with a dot\r\n")
                parts = []
                while item := self.rfile.readline(65536):
                    if item == b".\r\n":
                        break
                    parts.append(item[1:] if item.startswith(b"..") else item)
                message = BytesParser(policy=policy.default).parsebytes(b"".join(parts))
                with self.server.lock:
                    self.server.attempts.append(str(message["Message-ID"]))
                    reject_once = len(self.server.attempts) == 1
                if reject_once:
                    self.wfile.write(b"451 Try again later\r\n")
                else:
                    self.server.messages.put(message)
                    self.wfile.write(b"250 Stored in the test inbox\r\n")
            elif command == b"QUIT":
                self.wfile.write(b"221 Closing\r\n")
                return
            else:
                self.wfile.write(b"250 pressjet.test\r\n")


@contextmanager
def inbox():
    with LocalInbox() as mailbox:
        thread = Thread(target=mailbox.serve_forever, daemon=True)
        thread.start()
        try:
            yield mailbox
        finally:
            mailbox.shutdown()
            thread.join()


def mail_environment(env, url, mailbox):
    return env | {
        "PRESSJET_SIGNING_ORIGIN": f"http://{url[0]}:{url[1]}",
        "PRESSJET_SIGNING_SMTP_PORT": str(mailbox.server_address[1]),
    }


def check_panel_sessions(url, first, second, directory):
    origin = f"http://{url[0]}:{url[1]}"
    links = "/v1/signing/panel-links"
    session = "/v1/signing/panel-session"
    templates = "/v1/signing/templates"
    panel = {"Origin": origin}
    assert b'<html lang="en">' in call(url, "", "GET", "/")
    assert b"Sign-in link or code" in call(url, "", "GET", "/")
    assert b"<svg " in call(url, "", "GET", "/pressjet-icon.svg")
    signer_page = call(url, "", "GET", "/sign")
    assert b'<html lang="en">' in signer_page
    assert call(url, "", "GET", "/firmar") == signer_page
    for path, destination in [("/workspace", "workspace"), ("/workspace/signing", "signing")]:
        for token in ("", first):
            _, headers = call(url, token, "GET", path, expected=303, with_headers=True)
            assert headers["Location"] == f"/?next={destination}"
            assert headers["Cache-Control"] == "no-store"
    call(url, "", "GET", templates, expected=401)
    issued = call(url, first, "POST", links, expected=201)
    assert issued["expiresIn"] == 300
    prefix = origin + "/#login="
    assert issued["url"].startswith(prefix)
    body = {"ticket": issued["url"].removeprefix(prefix)}
    preview_origin = {"Origin": "https://preview.example"}
    for site in [{}, {"Sec-Fetch-Site": "same-site"}, {"Sec-Fetch-Site": "cross-site"}]:
        call(url, "", "POST", links + "/inspect", body, 403, preview_origin | site)
    call(url, "", "POST", links + "/inspect", body, 403,
         {"Origin": "null", "Sec-Fetch-Site": "same-origin"})
    preview = preview_origin | {"Sec-Fetch-Site": "same-origin"}
    marker = {"X-PressJet-Panel": "1"}
    call(url, "", "POST", links + "/inspect", body, 403,
         preview_origin | marker | {"Sec-Fetch-Site": "cross-site"})
    call(url, "", "POST", links + "/inspect", body, 403, {"Origin": "null"} | marker)
    call(url, "", "POST", links + "/inspect", body, 403, {"Origin": "http://untrusted.example"} | marker)
    _, preflight = call(url, "", "OPTIONS", session, expected=405, with_headers=True,
                        headers=preview_origin | {"Access-Control-Request-Method": "POST",
                                                  "Access-Control-Request-Headers": "x-pressjet-panel"})
    assert preflight.get("Access-Control-Allow-Origin") is None
    inspection = call(url, "", "POST", links + "/inspect", body, headers=panel)

    with ThreadPoolExecutor(max_workers=2) as executor:
        def redeem():
            try:
                return call(url, "", "POST", session, body, headers=panel, with_headers=True)
            except AssertionError as error:
                assert error.args[0][1] == 401, error
                return None

        outcomes = list(executor.map(lambda _: redeem(), range(2)))
    accepted = [result for result in outcomes if result is not None]
    assert len(accepted) == 1
    project, response_headers = accepted[0]
    assert project == inspection
    attributes = response_headers["Set-Cookie"]
    assert all(attribute in attributes for attribute in ("Path=/", "HttpOnly", "SameSite=Strict", "Max-Age=28800"))
    cookie = {"Cookie": attributes.split(";", 1)[0]}
    call(url, "", "POST", links, expected=401, headers=cookie)
    assert call(url, "", "GET", session, headers=cookie) == project
    assert call(url, "", "GET", templates, headers=cookie) == call(url, first, "GET", templates)
    workspace = call(url, "", "GET", "/workspace", headers=cookie)
    assert b'href="/workspace/signing">Send for signature' in workspace
    assert f'<strong>{escape(project["project"], quote=False)}</strong>'.encode() in workspace
    sender = call(url, "", "GET", "/workspace/signing", headers=cookie)
    assert b'<h2>Prepare agreement</h2>' in sender

    template = (directory / "templates/servicio.template.json").read_bytes()
    request = {"templateId": "servicio", "templateSha256": sha256(template).hexdigest(),
               "data": {"clausulas": "Local session test."}}
    intent = {"Idempotency-Key": "cookie-session-revision"}
    call(url, "", "POST", "/v1/signing/revisions", request, 403, cookie | intent)
    revision = call(url, "", "POST", "/v1/signing/revisions", request, 201, cookie | panel | intent)
    assert call(url, "", "GET", revision["pdfUrl"], headers=cookie).startswith(b"%PDF-")
    call(url, second, "GET", revision["pdfUrl"], expected=404)
    call(url, "", "DELETE", session, expected=403, headers=cookie)
    call(url, "", "DELETE", session, expected=204, headers=cookie | panel)
    call(url, "", "GET", templates, expected=401, headers=cookie)
    call(url, "", "POST", session, body, 401, panel)
    manual, response = call(url, second, "POST", session, headers=panel, with_headers=True)
    assert manual != project
    other = {"Cookie": response["Set-Cookie"].split(";", 1)[0]}
    workspace = call(url, "", "GET", "/workspace", headers=other)
    assert f'<strong>{escape(manual["project"], quote=False)}</strong>'.encode() in workspace
    assert f'<strong>{escape(project["project"], quote=False)}</strong>'.encode() not in workspace
    call(url, "", "GET", "/workspace", expected=303, headers=cookie)
    call(url, "", "GET", revision["pdfUrl"], expected=404, headers=other)
    call(url, "", "DELETE", session, expected=204, headers=other | panel)
    issued = call(url, first, "POST", links, expected=201)
    preview_body = {"ticket": issued["url"].removeprefix(prefix)}
    assert call(url, "", "POST", links + "/inspect", preview_body, headers=preview) == project
    assert call(url, "", "POST", links + "/inspect", preview_body, headers=preview_origin | marker) == project
    preview_project, headers = call(url, "", "POST", session, preview_body, headers=marker, with_headers=True)
    secure_cookie = headers["Set-Cookie"]
    assert preview_project == project and secure_cookie.startswith("__Host-pressjet-panel=")
    assert all(attribute in secure_cookie for attribute in ("; Secure", "HttpOnly", "SameSite=Strict", "Path=/"))
    preview_cookie = {"Cookie": secure_cookie.split(";", 1)[0]}
    assert call(url, "", "GET", session, headers=preview_cookie) == project
    call(url, "", "POST", "/v1/signing/revisions", request, 403, preview_cookie | preview_origin | intent)
    call(url, "", "POST", "/v1/signing/revisions", request, 201, preview_cookie | preview | intent)
    call(url, "", "DELETE", session, expected=204, headers=preview_cookie | marker)
    call(url, "", "GET", session, expected=401, headers=preview_cookie)
    print("Verified one-time panel access, secure preview cookies, project isolation, origin checks and logout.")


def preparation(url, first, second, directory):
    template = (directory / "templates/servicio.template.json").read_bytes()
    entries = call(url, first, "GET", "/v1/signing/templates")
    assert next(entry for entry in entries if entry["id"] == "servicio")["textFields"] == ["clausulas"]
    data = {"templateId": "servicio", "templateSha256": sha256(template).hexdigest(),
            "data": {"clausulas": "The parties agree to these service terms."}}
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
    call(url, first, "POST", path, data | {"data": {"clausulas": "Another agreement"}}, 409, key)
    longer = {"clausulas": "The parties have reviewed this agreement clause in detail. " * 100}
    long = call(url, first, "POST", path, data | {"data": longer},
                201, {"Idempotency-Key": "long-contract"})
    assert long["fields"][0]["page"] > a["fields"][0]["page"], long["fields"]
    for bad_file in (directory / "templates").glob("bad-*.template.json"):
        template_id = bad_file.name.removesuffix(".template.json")
        call(url, first, "POST", path, data | {
            "templateId": template_id, "templateSha256": sha256(bad_file.read_bytes()).hexdigest(),
        }, 422, {"Idempotency-Key": template_id})
    return data, a, original


def multipage_preparation(url, sender, fixture, count):
    data = {f"page_{page}": f"The parties agree to the terms on page {page}."
            for page in range(1, 6)}
    body = {"templateId": "multipage", "templateSha256": sha256(fixture.read_bytes()).hexdigest(),
            "data": data}
    route = "/v1/signing/revisions"
    revision = call(url, sender, "POST", route, body, 201, {"Idempotency-Key": "same-contract"})
    assert len(revision["pages"]) == 5
    assert len(revision["fields"]) == count * 5
    for index in range(1, count + 1):
        fields = [field for field in revision["fields"] if field["role"] == f"signer-{index}"]
        assert [(field["page"], field["mark"]) for field in fields] == [
            (1, "initials"), (2, "initials"), (3, "initials"), (4, "initials"), (5, "signature"),
        ]
    for bad in fixture.parent.glob("bad-multipage-*.template.json"):
        template_id = bad.name.removesuffix(".template.json")
        call(url, sender, "POST", route, body | {
            "templateId": template_id, "templateSha256": sha256(bad.read_bytes()).hexdigest(),
        }, 422, {"Idempotency-Key": template_id})
    return body, revision, call(url, sender, "GET", revision["pdfUrl"])


def check_preflights(url, route):
    headers = {"Origin": CUSTOM_ORIGIN, "Access-Control-Request-Method": "POST",
               "Access-Control-Request-Headers": "authorization,content-type"}
    _, allowed = call(url, "", "OPTIONS", route, expected=204, headers=headers, with_headers=True)
    assert allowed["Access-Control-Allow-Origin"] == CUSTOM_ORIGIN
    assert "Authorization" in allowed["Access-Control-Allow-Headers"]
    assert "Origin" in allowed["Vary"]
    assert not allowed.get("Access-Control-Allow-Credentials")
    call(url, "", "OPTIONS", route, expected=403, headers=headers | {"Origin": "https://unknown.example"})
    call(url, "", "OPTIONS", route + "/original", expected=403, headers=headers)
    _, sender = call(url, "", "OPTIONS", "/v1/signing/envelopes",
                     expected=405, headers=headers, with_headers=True)
    assert not sender.get("Access-Control-Allow-Origin")


def acceptances(url, first, second, revision, original, mailbox=None, custom_ui=False, trusted_proxy=False):
    roles = list(dict.fromkeys(field["role"] for field in revision["fields"]))
    emails = [f"{role}@example.test" for role in roles]
    body = {"revisionId": revision["revisionId"], "pdfSha256": revision["pdfSha256"],
            "recipients": emails}
    wrong_count = emails[:-1] if len(emails) == 32 else [*emails, "extra@example.test"]
    call(url, first, "POST", "/v1/signing/envelopes", body | {"recipients": wrong_count}, 422)
    if len(emails) > 1:
        call(url, first, "POST", "/v1/signing/envelopes",
             body | {"recipients": [emails[0], emails[0].upper(), *emails[2:]]}, 400)
    if mailbox:
        call(url, first, "POST", "/v1/signing/envelopes",
             body | {"recipients": ["blocked@example.org", *emails[1:]]}, 400)
    opened = call(url, first, "POST", "/v1/signing/envelopes", body, 201)
    assert call(url, first, "POST", "/v1/signing/envelopes", body, 201) == opened
    assert call(url, first, "POST", "/v1/signing/envelopes",
                body | {"signingStages": list(range(1, len(roles) + 1))}, 201) == opened
    path = f"/v1/signing/envelopes/{opened['envelopeId']}"
    call(url, second, "GET", path, expected=404)
    invitation = "/v1/signing/invitation"
    invite_headers = {"Origin": CUSTOM_ORIGIN} if custom_ui else None
    if custom_ui:
        check_preflights(url, invitation)
    prior = None
    tokens = []
    receipts = []
    for index, role in enumerate(roles):
        name = {"cliente": "Ana Núñez", "empresa": "Luis García"}.get(role, f"Signer {index + 1} García")
        source_ip = "127.0.0.2" if index == 1 else "127.0.0.1"
        browser = f"Mozilla/5.0 PressJet-Browser-Fixture/{index + 1}"
        needs_initials = any(field["role"] == role and field.get("mark") == "initials"
                             for field in revision["fields"])
        tracking = call(url, first, "GET", path)
        assert tracking["status"] == "open"
        assert [p["role"] for p in tracking["participants"] if p["decision"] is None] == roles[index:]
        call(url, first, "GET", path + "/evidence", expected=404)
        if mailbox:
            assert tracking["notifyByEmail"] and tracking["invitation"] is None
            token = mailbox.token(f"{role}@example.test", "Agreement ready for your signature",
                                  CUSTOM_UI if custom_ui else f"http://{url[0]}:{url[1]}/sign")
            mailbox.quiet()
        else:
            assert tracking["invitation"]["role"] == role
            link = tracking["invitation"]["url" if custom_ui else "path"]
            assert link.startswith(CUSTOM_UI + "#" if custom_ui else "/sign#"), link
            token = link.split("#", 1)[1]
        tokens.append(token)
        first_view, response_headers = call(
            url, token, "GET", invitation, headers=invite_headers, with_headers=True,
        )
        if custom_ui:
            assert response_headers["Access-Control-Allow-Origin"] == CUSTOM_ORIGIN
            call(url, token, "GET", invitation, expected=404, headers={"Origin": OTHER_ORIGIN})
            call(url, token, "GET", invitation + "/original", expected=404, headers={"Origin": OTHER_ORIGIN})
        assert call(url, token, "GET", invitation, headers=invite_headers) == first_view
        assert first_view["decision"] is None and first_view["role"] == role
        if prior:
            assert first_view["priorAcceptance"] == {
                key: receipts[-1][key] for key in ("receiptId", "name", "role")
            }
        else:
            assert first_view["priorAcceptance"] is None
        assert call(url, token, "GET", invitation + "/original", headers=invite_headers) == original
        attempt = {"revisionId": revision["revisionId"], "pdfSha256": revision["pdfSha256"],
                   "action": "accept", "name": name, "consent": True,
                   "consentVersion": first_view["consentVersion"], "priorAcceptanceId": prior}
        if needs_initials:
            call(url, token, "POST", invitation, attempt, 422, invite_headers)
            attempt["initials"] = f"S{index + 1}"
        if prior:
            call(url, token, "POST", invitation, attempt | {"priorAcceptanceId": None}, 409, invite_headers)
        if custom_ui:
            call(url, token, "POST", invitation, attempt, 404, {"Origin": OTHER_ORIGIN})
        call(url, token, "POST", invitation, attempt | {"pdfSha256": "wrong"}, 409, invite_headers)
        call(url, token, "POST", invitation, attempt | {"consent": False}, 422, invite_headers)
        call(url, token, "POST", invitation, attempt | {"ipAddress": "203.0.113.1"}, 400, invite_headers)
        source_address = (source_ip, 0)
        from_proxy = trusted_proxy and index == 1
        forwarded_ip = "2001:db8::42" if from_proxy else "203.0.113.1"
        signing_headers = (invite_headers or {}) | {
            "User-Agent": browser,
            "X-Real-IP": forwarded_ip,
            **({"X-Pressjet-Proxy-Secret": PROXY_SECRET} if from_proxy else {}),
            "X-Forwarded-For": "192.0.2.50",
            "Forwarded": "for=192.0.2.51",
        }
        with ThreadPoolExecutor(max_workers=2) as executor:
            jobs = [
                executor.submit(call, url, token, "POST", invitation, attempt,
                                headers=signing_headers, source_address=source_address)
                for _ in range(2)
            ]
            a, b = (job.result() for job in jobs)
        assert a == b
        # Loopback peers have no address of their own; only the proxy's secret authenticates one.
        assert a["ipAddress"] == (forwarded_ip if from_proxy else None)
        assert a["ipAddressSource"] == ("trusted-proxy" if from_proxy else "unavailable")
        assert a["userAgent"] == browser
        assert a.get("initials") == attempt.get("initials")
        assert a["acceptedAt"].endswith("Z")
        assert datetime.fromisoformat(a["acceptedAt"]).utcoffset() == timedelta(0)
        replay = call(url, token, "POST", invitation, attempt,
                      headers=(invite_headers or {}) | {"User-Agent": "Changed on retry"})
        assert replay == a
        receipts.append(a)
        prior = a["receiptId"]
        call(url, token, "POST", invitation, attempt | {"name": "Otra persona"}, 409, invite_headers)
    assert call(url, first, "GET", path)["status"] == "finalizing"
    call(url, first, "GET", path + "/pdf", expected=404)
    call(url, first, "POST", path + "/revoke", expected=409)
    return path, tokens, receipts


def staged_acceptances(url, first, second, revision, original, mailbox, custom_ui):
    roles = list(dict.fromkeys(field["role"] for field in revision["fields"]))
    emails = {role: f"{role}@example.test" for role in roles}
    stages = [2, 1, 2, 1]
    earlier, later = ([role for role, assigned in zip(roles, stages) if assigned == stage]
                      for stage in (1, 2))
    envelopes = "/v1/signing/envelopes"
    invitation = "/v1/signing/invitation"
    body = {"revisionId": revision["revisionId"], "pdfSha256": revision["pdfSha256"],
            "recipients": list(emails.values()), "signingStages": stages}
    for invalid in ([1, 1], [0, 1, 1, 2], [1, 1, 3, 3], [2, 2, 2, 2]):
        error = call(url, first, "POST", envelopes, body | {"signingStages": invalid}, 422)
        assert error["error"]["code"] == "signing_stages_invalid"
    opened = call(url, first, "POST", envelopes, body, 201)
    assert call(url, first, "POST", envelopes, body, 201) == opened
    call(url, first, "POST", envelopes, body | {"signingStages": [1, 1, 1, 1]}, 409)
    path = f"{envelopes}/{opened['envelopeId']}"
    call(url, second, "GET", path, expected=404)
    headers = {"Origin": CUSTOM_ORIGIN} if custom_ui else None
    ui = CUSTOM_UI if custom_ui else f"http://{url[0]}:{url[1]}/sign"
    tokens = {}
    receipts = {}

    def active_roles(expected):
        tracking = call(url, first, "GET", path)
        assert tracking["status"] == "open"
        assert [p["signingStage"] for p in tracking["participants"]] == stages
        assert [p["role"] for p in tracking["participants"] if p["active"]] == expected
        assert [i["role"] for i in tracking["invitations"]] == ([] if mailbox else expected)
        assert tracking["invitation"] == next(iter(tracking["invitations"]), None)
        return tracking["invitations"]

    def invite(expected):
        invitations = active_roles(expected)
        if mailbox:
            delivered = mailbox.tokens({emails[role] for role in expected},
                                       "Agreement ready for your signature", ui)
            tokens.update({role: delivered[emails[role]] for role in expected})
            mailbox.quiet()
        else:
            tokens.update({i["role"]: (i.get("url") or i["path"]).split("#", 1)[1]
                           for i in invitations})

    def decision(role, prior):
        view = call(url, tokens[role], "GET", invitation, headers=headers)
        assert view["role"] == role and view["decision"] is None
        assert view["priorAcceptance"] == (
            {key: prior[key] for key in ("receiptId", "name", "role")} if prior else None
        )
        assert call(url, tokens[role], "GET", invitation + "/original", headers=headers) == original
        index = roles.index(role) + 1
        payload = {"revisionId": view["revisionId"], "pdfSha256": view["pdfSha256"], "action": "accept",
                   "name": f"Signer {index} García", "consent": True, "consentVersion": view["consentVersion"],
                   "priorAcceptanceId": prior["receiptId"] if prior else None}
        if any(field["role"] == role and field.get("mark") == "initials" for field in view["fields"]):
            payload["initials"] = f"S{index}"
        return payload

    invite(earlier)
    # Accept the document's last role first. The second stage still waits for the other signer,
    # and both eventual invitations reference the same deterministic receipt.
    for index, role in enumerate(reversed(earlier)):
        payload = decision(role, None)
        receipts[role] = call(url, tokens[role], "POST", invitation, payload, headers=headers)
        if index == 0:
            active_roles(earlier[:1])
            if mailbox:
                mailbox.quiet()
            call(url, first, "GET", path + "/pdf", expected=404)
    invite(later)
    prior = receipts[earlier[-1]]
    payloads = {role: decision(role, prior) for role in later}
    for role in later:
        error = call(url, tokens[role], "POST", invitation,
                     payloads[role] | {"priorAcceptanceId": receipts[earlier[0]]["receiptId"]},
                     409, headers)
        assert error["error"]["code"] == "prior_acceptance_changed"
    with ThreadPoolExecutor(max_workers=2) as executor:
        results = {role: executor.submit(call, url, tokens[role], "POST", invitation, payloads[role],
                                         headers=headers) for role in later}
        receipts.update({role: result.result() for role, result in results.items()})
    assert len({receipt["receiptId"] for receipt in receipts.values()}) == len(roles)
    for role in later:
        assert call(url, tokens[role], "POST", invitation, payloads[role], headers=headers) == receipts[role]
    tracking = call(url, first, "GET", path)
    assert tracking["status"] == "finalizing" and not tracking["invitations"]
    return path, [tokens[role] for role in roles], [receipts[role] for role in roles], stages


def verify(url, first, path, tokens, receipts, directory, original, custom_ui=False, stages=None):
    report = call(url, first, "GET", path)
    pdf = call(url, first, "GET", path + "/pdf")
    evidence = call(url, first, "GET", path + "/evidence")
    assert sha256(pdf).hexdigest() == report["finalPdfSha256"]
    assert sha256(evidence).hexdigest() == report["evidenceSha256"]
    for token in tokens:
        headers = {"Origin": CUSTOM_ORIGIN} if custom_ui else None
        assert call(url, token, "GET", "/v1/signing/invitation/pdf", headers=headers) == pdf
        assert call(url, token, "GET", "/v1/signing/invitation/evidence", headers=headers) == evidence
        if custom_ui:
            call(url, token, "GET", "/v1/signing/invitation/pdf", expected=404,
                 headers={"Origin": OTHER_ORIGIN})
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
    assert decoded["acceptances"] == receipts
    assert decoded["format"] == f"pressjet-signing-evidence-v{3 if stages else 1}"
    assert decoded.get("signingStages") == stages
    positions = stages or list(range(1, len(receipts) + 1))
    anchors = {stage: receipt["receiptId"] for stage, receipt in zip(positions, receipts, strict=True)}
    for stage, receipt in zip(positions, receipts, strict=True):
        assert receipt["priorAcceptanceId"] == anchors.get(stage - 1)
        assert receipt["consentVersion"] == "pressjet-en-v1"
        assert receipt["consent"] == (
            "I have reviewed this version of the agreement and agree to sign it electronically."
        )
    assert decoded["sealedAt"] >= max(receipt["acceptedAt"] for receipt in receipts)
    xml = subprocess.check_output(["pdftotext", "-bbox", directory / "signed.pdf", "-"])
    pages = ElementTree.fromstring(xml).findall(".//{*}page")
    by_role = {receipt["role"]: receipt for receipt in receipts}
    for field in decoded["fields"]:
        receipt = by_role[field["role"]]
        page = pages[field["page"] - 1]
        words = [
            word.text for word in page.findall("{*}word")
            if field["x"] <= float(word.attrib["xMin"])
            and field["y"] <= float(word.attrib["yMin"])
            and float(word.attrib["xMax"]) <= field["x"] + field["width"]
            and float(word.attrib["yMax"]) <= field["y"] + field["height"]
        ]
        expected = receipt["initials"] if field.get("mark") == "initials" else receipt["name"]
        assert " ".join(words) == expected, (field, words)


def run(binary, database, directory, email=False, custom_ui=False, trusted_proxy=False, signer_count=2,
        staged=False):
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
    if signer_count != 2:
        fixture = templates / "multipage.template.json"
        fixture.write_bytes(subprocess.check_output([
            sys.executable, ROOT / "examples/signing/multi-page-template.py", "--signers", str(signer_count),
        ]))
        source = fixture.read_text()
        invalid = {
            "overlap": source.replace('"bottom": 45', '"bottom": 83', 1) if signer_count > 8 else
                source.replace('"left": 107', '"left": 45', 1),
            "missing-signature": source.replace("sig:1:signature:page-5", "sig:1:initials:page-5"),
            "out-of-order": source.replace("sig:1:", "sig:32:"),
        }
        for label, template in invalid.items():
            if source != template:
                (templates / f"bad-multipage-{label}.template.json").write_text(template)
    env, first, second = environment(directory, database)
    if trusted_proxy:
        env["PRESSJET_SIGNING_TRUSTED_PROXY_IP"] = "127.0.0.2"
        env["PRESSJET_SIGNING_PROXY_SECRET"] = PROXY_SECRET
    if custom_ui:
        grants = json.loads(env["PRESSJET_SIGNING_PROJECTS"])
        grants["first"]["signerUi"] = CUSTOM_UI
        grants["second"]["signerUi"] = OTHER_ORIGIN + "/review"
        env["PRESSJET_SIGNING_PROJECTS"] = json.dumps(grants)
    certificate = identity(directory)
    with ExitStack() as test:
        mailbox = test.enter_context(inbox()) if email else None
        if mailbox:
            env["PRESSJET_SIGNING_EMAIL"] = "local"
        with process(binary, "serve", env, directory) as url, ExitStack() as phase:
            if mailbox:
                phase.enter_context(process(binary, "mail", mail_environment(env, url, mailbox), directory))
            check_panel_sessions(url, first, second, directory)
            if signer_count == 2:
                data, revision, original = preparation(url, first, second, directory)
            else:
                data, revision, original = multipage_preparation(url, first, fixture, signer_count)
            stages = None
            if staged:
                path, tokens, receipts, stages = staged_acceptances(
                    url, first, second, revision, original, mailbox, custom_ui,
                )
            else:
                path, tokens, receipts = acceptances(
                    url, first, second, revision, original, mailbox, custom_ui, trusted_proxy,
                )
            if mailbox:
                mailbox.quiet()
        # The first server exits while the durable close job still awaits a worker.
        fixture.write_text(fixture.read_text() + "\n")
        with process(binary, "serve", env, directory) as url, ExitStack() as phase:
            assert call(url, first, "POST", "/v1/signing/revisions", data, 201,
                        {"Idempotency-Key": "same-contract"}) == revision
            assert call(url, first, "GET", revision["pdfUrl"]) == original
            call(url, first, "POST", "/v1/signing/revisions", data, 409,
                 {"Idempotency-Key": "new-intent-after-template-update"})
            if mailbox:
                phase.enter_context(process(binary, "mail", mail_environment(env, url, mailbox), directory))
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
                verify(url, first, path, tokens, receipts, directory, original, custom_ui, stages)
                if mailbox:
                    links = {receipt["email"]: token for receipt, token in zip(receipts, tokens, strict=True)}
                    completed = set()
                    for _ in tokens:
                        message = mailbox.messages.get(timeout=15)
                        recipient = message["To"].addresses[0].addr_spec
                        assert str(message["Subject"]) == "Your signed agreement is ready"
                        ui = CUSTOM_UI if custom_ui else f"http://{url[0]}:{url[1]}/sign"
                        assert f"{ui}#{links[recipient]}" in message.get_content()
                        completed.add(recipient)
                    assert completed == set(links)
                    mailbox.quiet()
                    assert len(mailbox.attempts) == 2 * len(tokens) + 1
                    assert mailbox.attempts.count(mailbox.attempts[0]) == 2
                    assert len(set(mailbox.attempts)) == 2 * len(tokens)
                    status = call(url, first, "GET", path)
                    for signer in status["participants"]:
                        assert signer["invitationEmailStatus"] == "accepted"
                        assert signer["completionEmailStatus"] == "accepted"
                    print("Verified email invitations by stage, all final copies and a retry with the same Message-ID.")
    print(f"Verified {signer_count} signers, signed receipts, replay, restart and visible PDF marks.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--output", type=Path, help="Empty directory for test files and diagnostics")
    parser.add_argument("--email", action="store_true", help="Exercise SMTP with a local fixture")
    parser.add_argument("--custom-ui", action="store_true", help="Verify scoped CORS and custom landing URLs")
    parser.add_argument("--trusted-proxy", action="store_true", help="Verify trusted client IP forwarding")
    parser.add_argument("--signers", type=int, choices=range(1, 33), default=2,
                        help="Use the legacy template for two signers, or test a five-page template.")
    parser.add_argument("--staged", action="store_true", help="Test two stages of two parallel signers.")
    args = parser.parse_args()
    if args.staged:
        args.signers = 4
    database = os.environ["PRESSJET_SIGNING_DATABASE_URL"]
    if args.output:
        args.output.mkdir(parents=True, exist_ok=False)
        run(args.binary.resolve(), database, args.output.resolve(), args.email, args.custom_ui,
            args.trusted_proxy, args.signers, args.staged)
    else:
        with tempfile.TemporaryDirectory(prefix="pressjet-signing-") as directory:
            run(args.binary.resolve(), database, Path(directory), args.email, args.custom_ui,
                args.trusted_proxy, args.signers, args.staged)


if __name__ == "__main__":
    main()
