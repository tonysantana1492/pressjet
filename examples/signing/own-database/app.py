#!/usr/bin/env python3
"""Sign a PDF with your own SQLite database: a small web app on the PressJet Python SDK.

    python app.py serve --port 8000     owner page and signer pages
    python app.py --self-test           the whole flow without a browser

PressJet keeps no signing state. This app keeps it: every envelope PressJet returns, its events
and every file go into SQLite, following the storage contract of docs/signing-library.md. Only the
PressJet Python SDK and the standard library are used.

It needs PRESSJET_URL and PRESSJET_API_KEY for a server that has the signing key ring and a
certificate (see README.md).
"""

import argparse
import base64
import binascii
import email.parser
import email.policy
import hashlib
import html
import json
import re
import sqlite3
import struct
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request
import zlib
from collections.abc import Callable
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any

import pressjet
from pressjet import APIError

HERE = Path(__file__).resolve().parent
SAMPLE_PDF = HERE / "sample.pdf"
SIGNER_PAGE = HERE / "signer.html"
MAX_UPLOAD = 10 * 2**20
MAX_NAME = 64
RASTER_SCALE = 1.25  # pixels per point; the signer page places boxes by percentages of the page

# Two signature boxes in the blank space near the bottom of page 1 (points from the top-left).
# They fit Letter and A4. Change them, or compute them from your own layout.
FIELDS: list[pressjet.SigningField] = [
    {"role": "signer-1", "mark": "signature", "page": 1, "x": 50, "y": 680, "width": 240, "height": 60},
    {"role": "signer-2", "mark": "signature", "page": 1, "x": 320, "y": 680, "width": 240, "height": 60},
]


# --------------------------------------------------------------------------------------------
# Storage: your database. Four tables belong to the contract, two are the app's own bookkeeping.
# --------------------------------------------------------------------------------------------

SCHEMA = """
CREATE TABLE IF NOT EXISTS envelopes(id TEXT PRIMARY KEY, version INTEGER NOT NULL, body TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS events(envelope_id TEXT NOT NULL, seq INTEGER NOT NULL, body TEXT NOT NULL,
                                  UNIQUE(envelope_id, seq));
CREATE TABLE IF NOT EXISTS files(sha256 TEXT PRIMARY KEY, bytes BLOB NOT NULL);
-- The app's own bookkeeping, not PressJet's: a title for the list, and the effects already done.
CREATE TABLE IF NOT EXISTS agreements(envelope_id TEXT PRIMARY KEY, title TEXT NOT NULL,
                                      created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP);
CREATE TABLE IF NOT EXISTS performed_effects(effect_id TEXT PRIMARY KEY);
"""


class Store:
    """One connection per request. Envelopes, revisions and events are stored as JSON text."""

    def __init__(self, path: str) -> None:
        self.db = sqlite3.connect(path, timeout=30)

    def close(self) -> None:
        self.db.close()

    @staticmethod
    def init(path: str) -> None:
        db = sqlite3.connect(path)
        db.executescript(SCHEMA)
        db.close()

    def load(self, envelope_id: str) -> Any:
        row = self.db.execute("SELECT body FROM envelopes WHERE id = ?", (envelope_id,)).fetchone()
        return json.loads(row[0]) if row else None

    def events(self, envelope_id: str) -> list[Any]:
        rows = self.db.execute(
            "SELECT body FROM events WHERE envelope_id = ? ORDER BY seq", (envelope_id,))
        return [json.loads(row[0]) for row in rows]

    def _append(self, envelope_id: str, events: list[Any]) -> None:
        for event in events:
            self.db.execute("INSERT INTO events(envelope_id, seq, body) VALUES (?, ?, ?)",
                            (envelope_id, event["seq"], json.dumps(event)))

    # Transactions: `with self.db:` commits on success and rolls back on an exception. Python's
    # sqlite3 opens the transaction implicitly at the first INSERT/UPDATE, so the envelope write and
    # the events appended after it commit together or not at all. SQLite allows one writer at a
    # time, which is enough here; on another database use an explicit transaction.

    def insert_if_absent(self, transition: pressjet.Transition, title: str) -> bool:
        """Contract 1, for a new envelope: save it only if none exists. Events go in the same
        transaction."""
        envelope = transition.envelope
        with self.db:
            cursor = self.db.execute(
                "INSERT OR IGNORE INTO envelopes(id, version, body) VALUES (?, ?, ?)",
                (envelope["envelopeId"], envelope["version"], json.dumps(envelope)))
            if cursor.rowcount != 1:
                return False
            self._append(envelope["envelopeId"], transition.events)
            self.db.execute("INSERT INTO agreements(envelope_id, title) VALUES (?, ?)",
                            (envelope["envelopeId"], title))
            return True

    def update_if_version(self, transition: pressjet.Transition, expected_version: int) -> bool:
        """Contract 1, afterwards: save only if the stored version is the one that was loaded.
        Returns False on a mismatch, and then nothing changed (the events are not appended)."""
        envelope = transition.envelope
        with self.db:
            cursor = self.db.execute(
                "UPDATE envelopes SET version = ?, body = ? WHERE id = ? AND version = ?",
                (envelope["version"], json.dumps(envelope), envelope["envelopeId"], expected_version))
            if cursor.rowcount != 1:
                return False
            self._append(envelope["envelopeId"], transition.events)
            return True

    def put_file(self, data: bytes) -> str:
        """Contract 4: files are kept by SHA-256."""
        digest = hashlib.sha256(data).hexdigest()
        with self.db:
            self.db.execute("INSERT OR IGNORE INTO files(sha256, bytes) VALUES (?, ?)", (digest, data))
        return digest

    def get_file(self, digest: str) -> bytes:
        row = self.db.execute("SELECT bytes FROM files WHERE sha256 = ?", (digest,)).fetchone()
        if row is None:
            raise KeyError(f"no stored file {digest}")
        return bytes(row[0])

    def agreements(self) -> list[tuple[str, str, Any]]:
        rows = self.db.execute(
            "SELECT a.envelope_id, a.title, e.body FROM agreements a "
            "JOIN envelopes e ON e.id = a.envelope_id ORDER BY a.created_at DESC, a.rowid DESC")
        return [(row[0], row[1], json.loads(row[2])) for row in rows]

    def envelope_ids(self) -> list[str]:
        return [row[0] for row in self.db.execute("SELECT id FROM envelopes")]

    def performed(self, effect_id: str) -> bool:
        return self.db.execute("SELECT 1 FROM performed_effects WHERE effect_id = ?",
                               (effect_id,)).fetchone() is not None

    def mark_performed(self, effect_id: str) -> None:
        with self.db:
            self.db.execute("INSERT OR IGNORE INTO performed_effects(effect_id) VALUES (?)", (effect_id,))


# --------------------------------------------------------------------------------------------
# The application: PressJet calls, saves and effects.
# --------------------------------------------------------------------------------------------


class Refused(Exception):
    """A request the app turns down; the signer page shows the message."""

    def __init__(self, status: int, message: str, code: str = "refused") -> None:
        super().__init__(message)
        self.status, self.message, self.code = status, message, code


class App:
    def __init__(self, client: pressjet.Client, db_path: str, public_url: str,
                 log: Callable[[str], None] = lambda line: print(line, flush=True)) -> None:
        self.client = client
        self.db_path = db_path
        self.public_url = public_url.rstrip("/")
        self.log = log
        # Only the self-test sets this, to read the links it would otherwise get by email. `serve`
        # keeps no token in memory.
        self.on_link: Callable[[str, str], None] | None = None
        self.rasters: dict[str, pressjet.Raster] = {}
        self.lock = threading.Lock()  # only guards the small in-memory caches above
        Store.init(db_path)

    def store(self) -> Store:
        return Store(self.db_path)

    # -- the save loop of the storage contract ------------------------------------------------

    def advance(self, envelope_id: str,
                call: Callable[[Any], tuple[Any, pressjet.Transition | None]]) -> Any:
        """Run `call` on the stored envelope and save its transition. On a version conflict,
        reload and repeat the call: it then answers for the new state."""
        for _ in range(10):
            store = self.store()
            try:
                envelope = store.load(envelope_id)
                if envelope is None:
                    raise Refused(404, "This agreement does not exist.", "not_found")
                result, transition = call(envelope)
                if transition is None:
                    # Nothing to store: an identical repeat, or nothing to do. A repeat is also the
                    # signer's retry after an effect failed, so do what the envelope still calls for.
                    self.perform_pending(envelope_id, envelope)
                    return result
                if store.update_if_version(transition, envelope["version"]):
                    # Saved. A failing effect must not turn the saved decision into an error: it
                    # is logged, and `recover` (or a retry) performs it later.
                    self.perform(envelope_id, transition.effects)
                    return result
            finally:
                store.close()
        raise Refused(409, "The agreement keeps changing; try again.", "conflict")

    # -- effects: what the application owes --------------------------------------------------

    def perform_pending(self, envelope_id: str, envelope: Any) -> None:
        """Perform what PressJet says the stored envelope still calls for. Never raises."""
        try:
            self.perform(envelope_id, self.client.signing.effects(envelope))
        except Exception as error:
            self.log(f"[effects] {envelope_id}: could not list the effects: {type(error).__name__}: {error}")

    def perform(self, envelope_id: str, effects: list[pressjet.Effect]) -> None:
        """Perform each effect not yet done. A failure is logged (never with a token) and the next
        effect still runs; the failed one is retried by `recover` or by the signer's retry."""
        for effect in effects:
            try:
                self.perform_one(envelope_id, effect)
            except Exception as error:
                self.log(f"[effect failed] {effect.get('kind')} for {envelope_id}: "
                         f"{type(error).__name__}: {error}")

    def perform_one(self, envelope_id: str, effect: pressjet.Effect) -> None:
        store = self.store()
        try:
            if store.performed(effect["effectId"]):
                return
            kind = effect["kind"]
            if kind == "invite":
                self.invite(effect)
            elif kind == "seal":
                self.seal(envelope_id)
            elif kind == "notifyCompletion":
                self.log(f"[effect] notifyCompletion: tell {effect['email']} "
                         f"({effect['role']}) the agreement is complete")
            else:
                return  # an effect kind this app does not know: leave it for a later version
            store.mark_performed(effect["effectId"])
        finally:
            store.close()

    def invite(self, effect: pressjet.Effect) -> None:
        """A real application emails this. The token is a secret for that signer only, so it goes
        in the URL fragment: browsers do not send it to servers, logs or Referer headers."""
        envelope_id = effect["token"].split(".", 1)[0]
        link = f"{self.public_url}/sign/{envelope_id}#{effect['token']}"
        if self.on_link is not None:
            self.on_link(effect["email"], link)
        self.log(f"[effect] invite {effect['email']} ({effect['role']}): {link}")

    def seal(self, envelope_id: str) -> None:
        """Seal the finalizing envelope: the exact PDF and every drawn image go back to PressJet,
        and the sealed PDF and the evidence file are kept by hash."""
        def call(envelope: Any) -> tuple[None, pressjet.Transition | None]:
            if envelope["status"] != "finalizing":
                return None, None  # sealed already (a repeat after a lost response)
            store = self.store()
            try:
                pdf = store.get_file(envelope["revision"]["pdfSha256"])
                images = [store.get_file(digest) for digest in drawn_image_hashes(envelope)]
                sealed = self.client.signing.seal(envelope, pdf, images=images)
                # Keep the files before saving the envelope that names them. A pair from a seal
                # whose save loses the race is not part of the agreement, only an unused file.
                store.put_file(sealed.pdf)
                store.put_file(sealed.evidence)
            finally:
                store.close()
            return None, sealed.transition

        self.advance(envelope_id, call)

    def recover(self) -> None:
        """Effects can always be recomputed: after a crash between saving and performing, ask
        PressJet what each envelope still calls for. Effects already performed are skipped."""
        store = self.store()
        try:
            ids = store.envelope_ids()
        finally:
            store.close()
        for envelope_id in ids:
            store = self.store()
            try:
                envelope = store.load(envelope_id)
            finally:
                store.close()
            self.perform_pending(envelope_id, envelope)

    # -- owner side ---------------------------------------------------------------------------

    def create_agreement(self, pdf: bytes, title: str, emails: list[str]) -> str:
        if not pdf.startswith(b"%PDF-"):
            raise Refused(400, "That file is not a PDF.", "not_a_pdf")
        if len(emails) != 2 or any("@" not in email for email in emails):
            raise Refused(400, "Enter the email addresses of the two signers.", "recipients_invalid")
        revision = self.client.signing.prepare_pdf(pdf, FIELDS)
        opened = self.client.signing.open(revision, emails)
        store = self.store()
        try:
            store.put_file(pdf)  # `seal` needs these exact bytes later
            if not store.insert_if_absent(opened, title):
                raise Refused(409, "That agreement already exists.", "exists")
        finally:
            store.close()
        self.perform(opened.envelope["envelopeId"], opened.effects)
        return opened.envelope["envelopeId"]

    # -- signer side --------------------------------------------------------------------------

    def view(self, envelope_id: str, token: str) -> pressjet.SignerView:
        store = self.store()
        try:
            envelope = store.load(envelope_id)
        finally:
            store.close()
        if envelope is None:
            raise Refused(404, "This agreement does not exist.", "not_found")
        return self.client.signing.view(envelope, token)

    def page_image(self, envelope_id: str, token: str, page: int) -> bytes:
        view = self.view(envelope_id, token)  # refuses an invalid token first
        digest = view["pdfSha256"]
        with self.lock:
            raster = self.rasters.get(digest)
        if raster is None:
            store = self.store()
            try:
                pdf = store.get_file(digest)
            finally:
                store.close()
            raster = self.client.rasterize(pdf, {"scale": RASTER_SCALE})
            with self.lock:
                if len(self.rasters) >= 8:
                    self.rasters.pop(next(iter(self.rasters)))
                self.rasters[digest] = raster
        if not 1 <= page <= len(raster.pages):
            raise Refused(404, "There is no such page.", "not_found")
        return raster.pages[page - 1].png

    def decide(self, envelope_id: str, token: str, body: dict[str, Any],
               ip_address: str, user_agent: str) -> pressjet.Receipt:
        action = body.get("action")
        if action not in ("accept", "decline"):
            raise Refused(400, "Choose to sign or to decline.", "action_invalid")
        image: bytes | None = None
        if action == "accept" and body.get("signatureImage"):
            try:
                image = base64.b64decode(str(body["signatureImage"]), validate=True)
            except (binascii.Error, ValueError):
                raise Refused(400, "The drawn signature is not valid.", "signature_image_invalid") from None

        # The decision is bound to what the signer saw: the page echoes the values of its own view
        # and they go to PressJet unchanged. PressJet refuses a decision whose revision, PDF digest,
        # consent version or prior acceptance differ from the envelope's. The reload-and-repeat loop
        # in `advance` is for version conflicts only; it never refreshes these values.
        seen = {key: body.get(key) for key in ("revisionId", "pdfSha256")}
        if not all(isinstance(value, str) and value for value in seen.values()):
            raise Refused(400, "The page did not say which document it showed.", "view_missing")
        prior = body.get("priorAcceptanceId")
        if prior is not None and not isinstance(prior, str):
            raise Refused(400, "The earlier signature is not valid.", "prior_invalid")
        decision: pressjet.Decision = {
            "action": action,
            "revisionId": seen["revisionId"],
            "pdfSha256": seen["pdfSha256"],
            "priorAcceptanceId": prior,
            "consent": action == "accept" and body.get("consent") is True,
        }
        if action == "accept":
            name = str(body.get("name", "")).strip()
            if not 1 <= len(name) <= MAX_NAME:
                raise Refused(400, f"Enter your full name, up to {MAX_NAME} characters.", "name_invalid")
            decision["name"] = name
            version = body.get("consentVersion")
            if not isinstance(version, str) or not version:
                raise Refused(400, "The page did not say which consent it showed.", "view_missing")
            decision["consentVersion"] = version
        if image is not None:
            # Keep the drawn PNG by hash before saving the envelope that mentions it.
            store = self.store()
            try:
                store.put_file(image)
            finally:
                store.close()

        def call(envelope: Any) -> tuple[pressjet.Receipt, pressjet.Transition | None]:
            decided = self.client.signing.decide(
                envelope, token, decision,
                client={"ipAddress": ip_address, "userAgent": user_agent},
                signature_image=image)
            return decided.receipt, decided.transition

        return self.advance(envelope_id, call)

    def download(self, envelope_id: str, what: str) -> tuple[bytes, str, str] | None:
        store = self.store()
        try:
            envelope = store.load(envelope_id)
            final = (envelope or {}).get("final")
            if not final:
                return None
            # The saved envelope's `final` names the sealed PDF and the evidence that count.
            members = {"sealed.pdf": ("pdfSha256", "application/pdf"),
                       "evidence.p7m": ("evidenceSha256", "application/pkcs7-mime")}
            if what not in members:
                return None
            key, content_type = members[what]
            return store.get_file(final[key]), content_type, what
        finally:
            store.close()


def drawn_image_hashes(envelope: Any) -> list[str]:
    """The `signatureImageSha256` and `initialsImageSha256` of the participants' decisions."""
    hashes: list[str] = []
    for participant in envelope["participants"]:
        decision = participant.get("decision") or {}
        for key in ("signatureImageSha256", "initialsImageSha256"):
            if decision.get(key):
                hashes.append(decision[key])
    return hashes


# --------------------------------------------------------------------------------------------
# HTTP
# --------------------------------------------------------------------------------------------

OWNER_PAGE = """<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Agreements</title>
<style>
body{font:16px/1.5 system-ui,sans-serif;margin:0;color:#1b1f24;background:#f6f7f9}
main{max-width:46rem;margin:0 auto;padding:1.5rem 1rem 3rem}
h1{font-size:1.5rem;margin:0 0 .25rem} h2{font-size:1.1rem;margin:2rem 0 .5rem}
p.note{color:#59636e;margin:.25rem 0 1rem}
form,table{background:#fff;border:1px solid #d8dde3;border-radius:8px}
form{padding:1rem;display:grid;gap:.75rem}
label{display:grid;gap:.25rem;font-weight:600;font-size:.9rem}
input{font:inherit;padding:.5rem;border:1px solid #b9c0c8;border-radius:6px;font-weight:400}
button{font:inherit;font-weight:600;padding:.55rem 1rem;border:0;border-radius:6px;background:#1f5fbf;color:#fff;cursor:pointer;justify-self:start}
table{width:100%;border-collapse:collapse;overflow:hidden}
th,td{text-align:left;padding:.6rem .75rem;border-bottom:1px solid #e6e9ed;vertical-align:top}
tr:last-child td{border-bottom:0} th{font-size:.8rem;color:#59636e;text-transform:uppercase}
.status{display:inline-block;padding:.05rem .5rem;border-radius:99px;background:#e6e9ed;font-size:.85rem}
.status.available{background:#d6f1de;color:#14532d}
a{color:#1f5fbf}
</style></head><body><main>
<h1>Agreements</h1>
<p class="note">Signing links are printed in the console where <code>app.py</code> runs, in place of email.</p>
<h2>New agreement</h2>
<form method="post" action="/agreements" enctype="multipart/form-data">
<label>PDF (leave empty to use the sample)<input type="file" name="pdf" accept="application/pdf"></label>
<label>First signer's email<input type="email" name="email1" required value="ana@example.test"></label>
<label>Second signer's email<input type="email" name="email2" required value="luis@example.test"></label>
<button type="submit">Create and invite</button>
</form>
<h2>Agreements</h2>
@@LIST@@
</main></body></html>
"""


def render_list(rows: list[tuple[str, str, Any]]) -> str:
    if not rows:
        return '<p class="note">None yet.</p>'
    lines = ["<table><tr><th>Agreement</th><th>Status</th><th>Signers</th><th>Files</th></tr>"]
    for envelope_id, title, envelope in rows:
        signers = "<br>".join(
            f"{html.escape(p['email'])} &middot; "
            + ("signed" if (p.get("decision") or {}).get("action") == "accept"
               else "declined" if p.get("decision") else "waiting")
            for p in envelope["participants"])
        files = ""
        if envelope.get("final"):
            files = (f'<a href="/download/{envelope_id}/sealed.pdf">Sealed PDF</a><br>'
                     f'<a href="/download/{envelope_id}/evidence.p7m">Evidence</a>')
        lines.append(
            f"<tr><td>{html.escape(title)}</td>"
            f'<td><span class="status {html.escape(envelope["status"])}">'
            f'{html.escape(envelope["status"])}</span></td><td>{signers}</td><td>{files}</td></tr>')
    lines.append("</table>")
    return "".join(lines)


def parse_multipart(content_type: str, body: bytes) -> dict[str, tuple[str, bytes]]:
    """A form's parts as {name: (filename, bytes)}, with the standard library's email parser."""
    message = email.parser.BytesParser(policy=email.policy.HTTP).parsebytes(
        b"Content-Type: " + content_type.encode("latin-1") + b"\r\n\r\n" + body)
    fields: dict[str, tuple[str, bytes]] = {}
    for part in message.iter_parts() if message.is_multipart() else []:
        name = part.get_param("name", header="content-disposition")
        if isinstance(name, str):
            payload = part.get_payload(decode=True)
            fields[name] = (part.get_filename() or "", payload if isinstance(payload, bytes) else b"")
    return fields


def make_handler(app: App) -> type[BaseHTTPRequestHandler]:
    class Handler(BaseHTTPRequestHandler):
        server_version = "own-database-example"

        def log_message(self, format: str, *args: Any) -> None:
            # The default access log would print the request line; it never holds a token here,
            # but keep the console for the signing links.
            return

        # -- helpers --
        def send(self, status: int, body: bytes, content_type: str,
                 extra: dict[str, str] | None = None) -> None:
            self.send_response(status)
            self.send_header("Content-Type", content_type)
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Cache-Control", "no-store")
            self.send_header("Referrer-Policy", "no-referrer")
            self.send_header("X-Content-Type-Options", "nosniff")
            for name, value in (extra or {}).items():
                self.send_header(name, value)
            self.end_headers()
            self.wfile.write(body)

        def send_json(self, status: int, value: Any) -> None:
            self.send(status, json.dumps(value).encode(), "application/json")

        def read_body(self, limit: int, required: bool = False) -> bytes:
            header = self.headers.get("Content-Length")
            if header is None:
                if required:
                    raise Refused(411, "The request has no Content-Length.", "length_required")
                return b""
            if not header.isascii() or not header.isdigit():  # an integer >= 0
                raise Refused(400, "The Content-Length is not valid.", "length_invalid")
            length = int(header)
            if length > limit:
                raise Refused(413, "That file is too large for this example.", "too_large")
            return self.rfile.read(length)

        def read_json(self) -> dict[str, Any]:
            try:
                value = json.loads(self.read_body(1_000_000) or b"{}")
            except ValueError:
                raise Refused(400, "The request is not JSON.", "invalid_json") from None
            if not isinstance(value, dict):
                raise Refused(400, "The request is not a JSON object.", "invalid_json")
            return value

        def guard(self, handle: Callable[[], None]) -> None:
            try:
                handle()
            except Refused as refusal:
                self.send_json(refusal.status, {"error": refusal.code, "message": refusal.message})
            except APIError as error:
                # PressJet's refusals reach the signer as they are: the code says what happened.
                status = error.status if 400 <= error.status < 500 else 502
                self.send_json(status, {"error": error.code, "message": error.detail or error.title})
            except pressjet.PressjetError as error:
                self.send_json(502, {"error": "pressjet_unreachable", "message": str(error)})
            except Exception as error:
                # Anything else (a bug, a database error): log it here, answer a fixed message and
                # keep the connection from dropping. Never put the cause in the answer.
                app.log(f"[error] {self.command} {self.path.split('?', 1)[0]}: "
                        f"{type(error).__name__}: {error}")
                try:
                    self.send_json(500, {"error": "internal_error",
                                         "message": "Something went wrong. Try again."})
                except OSError:
                    pass

        # -- routes --
        def do_GET(self) -> None:
            self.guard(self.get)

        def do_POST(self) -> None:
            self.guard(self.post)

        def get(self) -> None:
            path = self.path.split("?", 1)[0]
            if path == "/":
                store = app.store()
                try:
                    rows = store.agreements()
                finally:
                    store.close()
                page = OWNER_PAGE.replace("@@LIST@@", render_list(rows))
                self.send(200, page.encode(), "text/html; charset=utf-8")
            elif re.fullmatch(r"/sign/[\w-]+", path):
                self.send(200, SIGNER_PAGE.read_bytes(), "text/html; charset=utf-8", {
                    "Content-Security-Policy": "default-src 'none'; script-src 'unsafe-inline'; "
                                               "style-src 'unsafe-inline'; img-src blob: data:; "
                                               "connect-src 'self'; base-uri 'none'; form-action 'none'"})
            elif match := re.fullmatch(r"/download/([\w-]+)/([\w.]+)", path):
                found = app.download(match[1], match[2])
                if found is None:
                    raise Refused(404, "That file is not available (yet).", "not_found")
                data, content_type, name = found
                self.send(200, data, content_type,
                          {"Content-Disposition": f'attachment; filename="{name}"'})
            else:
                raise Refused(404, "Not found.", "not_found")

        def post(self) -> None:
            path = self.path.split("?", 1)[0]
            if path == "/agreements":
                self.create()
            elif match := re.fullmatch(r"/api/(view|page|decide)/([\w-]+)", path):
                self.signer_api(match[1], match[2])
            else:
                raise Refused(404, "Not found.", "not_found")

        def create(self) -> None:
            body = self.read_body(MAX_UPLOAD + 100_000, required=True)
            fields = parse_multipart(self.headers.get("Content-Type", ""), body)
            filename, pdf = fields.get("pdf", ("", b""))
            title = filename or "sample.pdf"
            if not pdf:
                pdf = SAMPLE_PDF.read_bytes()
                title = "sample.pdf"
            emails = [fields.get(name, ("", b""))[1].decode("utf-8", "replace").strip()
                      for name in ("email1", "email2")]
            app.create_agreement(pdf, title, emails)
            self.send(303, b"", "text/plain", {"Location": "/"})

        def signer_api(self, route: str, envelope_id: str) -> None:
            body = self.read_json()
            token = body.get("token")
            if not isinstance(token, str) or not token:
                raise Refused(400, "The signing link is incomplete.", "token_missing")
            if route == "view":
                view = app.view(envelope_id, token)
                self.send_json(200, view)
            elif route == "page":
                page = body.get("page")
                png = app.page_image(envelope_id, token, page if isinstance(page, int) else 0)
                self.send(200, png, "image/png")
            else:
                receipt = app.decide(envelope_id, token, body, self.client_address[0],
                                     self.headers.get("User-Agent", ""))
                self.send_json(200, {"receipt": receipt})

    return Handler


def recover_forever(app: App, every: float = 30.0) -> None:
    """Perform effects that failed or were lost to a crash, while `serve` runs. A failed round
    (the database or PressJet unreachable, say) is logged and the next round runs anyway."""
    while True:
        time.sleep(every)
        try:
            app.recover()
        except Exception as error:
            app.log(f"[recover failed] {type(error).__name__}: {error}")


def serve(app: App, host: str, port: int) -> ThreadingHTTPServer:
    return ThreadingHTTPServer((host, port), make_handler(app))


# --------------------------------------------------------------------------------------------
# --self-test: the whole flow over HTTP, with no browser.
# --------------------------------------------------------------------------------------------


def png_rgba(width: int, height: int) -> bytes:
    """A drawn-looking signature: a dark diagonal stroke on a transparent 600x200 canvas."""
    def chunk(kind: bytes, data: bytes) -> bytes:
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    rows = bytearray()
    for y in range(height):
        rows.append(0)
        for x in range(width):
            near = abs((x * height // width) - (height - 1 - y)) < 5 and 40 < x < width - 40
            rows += bytes((20, 30, 110, 255)) if near else b"\x00\x00\x00\x00"
    return (b"\x89PNG\r\n\x1a\n"
            + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(bytes(rows)))
            + chunk(b"IEND", b""))


class SelfTestFailed(Exception):
    pass


def expect(condition: bool, message: str) -> None:
    if not condition:
        raise SelfTestFailed(message)


def self_test(client: pressjet.Client, out: Path) -> None:
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="own-database-") as directory:
        db_path = str(Path(directory) / "agreements.sqlite")
        app = App(client, db_path, "http://127.0.0.1:0", log=lambda line: print(line, flush=True))
        httpd = serve(app, "127.0.0.1", 0)
        base = f"http://127.0.0.1:{httpd.server_port}"
        app.public_url = base
        threading.Thread(target=httpd.serve_forever, daemon=True).start()
        try:
            run_flow(client, app, base, db_path, out)
        finally:
            httpd.shutdown()
            httpd.server_close()


def post_json(url: str, value: dict[str, Any]) -> tuple[int, bytes]:
    request = urllib.request.Request(url, json.dumps(value).encode(), method="POST",
                                     headers={"Content-Type": "application/json",
                                              "User-Agent": "own-database-self-test/1"})
    try:
        with urllib.request.urlopen(request, timeout=60) as response:
            return response.status, response.read()
    except urllib.error.HTTPError as error:
        return error.code, error.read()


def run_flow(client: pressjet.Client, app: App, base: str, db_path: str, out: Path) -> None:
    links: dict[tuple[str, str], str] = {}  # (envelope id, email) -> signing link

    def on_link(email: str, link: str) -> None:
        links[(link.split("/sign/", 1)[1].split("#", 1)[0], email)] = link

    app.on_link = on_link

    class NoRedirect(urllib.request.HTTPRedirectHandler):
        def redirect_request(self, *args: Any, **kwargs: Any) -> None:
            return None

    def create_agreement(email1: bytes, email2: bytes) -> str:
        """The owner uploads a PDF and names two signers (a multipart form, as the page sends it)."""
        boundary = "----own-database-self-test"
        parts = []
        for name, value, filename in (("pdf", SAMPLE_PDF.read_bytes(), "sample.pdf"),
                                      ("email1", email1, None), ("email2", email2, None)):
            disposition = f'form-data; name="{name}"' + (f'; filename="{filename}"' if filename else "")
            parts.append(f"--{boundary}\r\nContent-Disposition: {disposition}\r\n\r\n".encode() + value + b"\r\n")
        form = b"".join(parts) + f"--{boundary}--\r\n".encode()
        request = urllib.request.Request(
            base + "/agreements", form, method="POST",
            headers={"Content-Type": f"multipart/form-data; boundary={boundary}"})
        try:
            urllib.request.build_opener(NoRedirect).open(request, timeout=60)
            raise SelfTestFailed("creating the agreement did not redirect")
        except urllib.error.HTTPError as error:
            expect(error.code == 303, f"creating the agreement answered {error.code}")
        store = app.store()
        try:
            return store.agreements()[0][0]
        finally:
            store.close()

    envelope_id = create_agreement(b"ana@example.test", b"luis@example.test")
    expect({email for (_, email) in links} == {"ana@example.test"}, "only the first signer is invited at first")

    def signer(email: str) -> tuple[str, str]:
        link = links[(envelope_id, email)]
        fragment = link.split("#", 1)[1]
        expect(link.startswith(f"{base}/sign/{envelope_id}#"), "the link carries the token in the fragment")
        return link, fragment

    def seen(token: str) -> dict[str, Any]:
        """What the signer page echoes back: the values of its own view."""
        status, body = post_json(f"{base}/api/view/{envelope_id}", {"token": token})
        expect(status == 200, f"view answered {status}")
        view = json.loads(body)
        prior = view.get("priorAcceptance")
        return {"token": token, "revisionId": view["revisionId"], "pdfSha256": view["pdfSha256"],
                "consentVersion": view["consentVersion"],
                "priorAcceptanceId": prior["receiptId"] if prior else None}

    # 2. Signer 1 follows the link: view, page image, then a drawn signature.
    _, token = signer("ana@example.test")
    status, body = post_json(f"{base}/api/view/{envelope_id}", {"token": token})
    expect(status == 200 and json.loads(body)["role"] == "signer-1", f"view answered {status}")
    status, body = post_json(f"{base}/api/page/{envelope_id}", {"token": token, "page": 1})
    expect(status == 200 and body.startswith(b"\x89PNG"), f"page image answered {status}")
    status, _ = post_json(f"{base}/api/view/{envelope_id}", {"token": token[:-3] + "xyz"})
    expect(400 <= status < 500, "a wrong token was not refused")
    drawn = png_rgba(600, 200)
    drawn_body = seen(token) | {"action": "accept", "name": "Ana Ruiz", "consent": True,
                                "signatureImage": base64.b64encode(drawn).decode()}
    # A token is good for its own envelope only: another agreement's URL refuses it.
    other_id = create_agreement(b"eva@example.test", b"omar@example.test")
    status, _ = post_json(f"{base}/api/view/{other_id}", {"token": token})
    expect(400 <= status < 500, f"a token of one envelope was accepted on another ({status})")
    status, _ = post_json(f"{base}/api/decide/{other_id}", drawn_body)
    expect(400 <= status < 500, f"a decision with a token of another envelope was accepted ({status})")
    # The decision is bound to what the signer saw: a stale digest is refused, nothing is stored.
    status, _ = post_json(f"{base}/api/decide/{envelope_id}", drawn_body | {"pdfSha256": "0" * 64})
    expect(400 <= status < 500, f"a decision for a document the signer did not see was accepted ({status})")
    status, body = post_json(f"{base}/api/decide/{envelope_id}", drawn_body)
    expect(status == 200, f"signer 1's decision answered {status}: {body[:200]!r}")
    receipt_one = json.loads(body)["receipt"]
    expect(receipt_one["ipAddress"] == "127.0.0.1" and receipt_one["userAgent"] == "own-database-self-test/1",
           "the receipt does not carry the client's address and user agent")
    expect(receipt_one["signatureImageSha256"] == hashlib.sha256(drawn).hexdigest(),
           "the receipt names another image")

    # 3. The invitation of the second signer was performed by the effect.
    expect({e for (i, e) in links if i == envelope_id} == {"ana@example.test", "luis@example.test"},
           "the second signer was not invited")

    # 4. A lost response: signer 1's identical request again answers the same receipt.
    status, body = post_json(f"{base}/api/decide/{envelope_id}", drawn_body)
    expect(status == 200 and json.loads(body)["receipt"] == receipt_one, "a repeated decision changed the receipt")
    store = app.store()
    expect(len(store.events(envelope_id)) == 2, "a repeated decision appended events")
    store.close()

    # 5. Signer 2 types a name.
    _, token_two = signer("luis@example.test")
    status, body = post_json(f"{base}/api/decide/{envelope_id}", seen(token_two) | {
        "action": "accept", "name": "Luis Prado", "consent": True})
    expect(status == 200, f"signer 2's decision answered {status}: {body[:200]!r}")
    receipt_two = json.loads(body)["receipt"]
    expect("signatureImageSha256" not in receipt_two, "a typed name has no image")

    # 6. The seal effect ran inside that request: the agreement is available, with its files.
    store = app.store()
    try:
        final = store.load(envelope_id)
        events = store.events(envelope_id)
        expect(final["status"] == "available", f"status is {final['status']}, expected available")
        expect([e["seq"] for e in events] == list(range(1, len(events) + 1)), "stored events have gaps")
        sealed_pdf = store.get_file(final["final"]["pdfSha256"])
        evidence = store.get_file(final["final"]["evidenceSha256"])
        stale = store.update_if_version(pressjet.Transition(final, [], []), final["version"] - 1)
        expect(not stale, "a stale version was saved")
        expect(store.load(envelope_id) == final, "a refused update changed the envelope")
    finally:
        store.close()
    expect(sealed_pdf.startswith(b"%PDF-") and evidence, "the sealed PDF or the evidence is empty")

    # 7. Verify with PressJet, with the stored events: the chain must be whole.
    client.signing.verify(final, events=events)
    print(f"verify: ok ({len(events)} events: {', '.join(e['type'] for e in events)})")

    # 8. The sealed PDF over HTTP, and the artifacts.
    request = urllib.request.Request(f"{base}/download/{envelope_id}/sealed.pdf")
    with urllib.request.urlopen(request, timeout=60) as response:
        expect(response.read() == sealed_pdf, "the download differs from the stored sealed PDF")
    (out / "sealed.pdf").write_bytes(sealed_pdf)
    (out / "evidence.p7m").write_bytes(evidence)
    (out / "events.json").write_text(json.dumps(events, indent=1))
    raster = client.rasterize(sealed_pdf, {"scale": 1.5, "maximumPages": 1})
    (out / "sealed-page-1.png").write_bytes(raster.pages[0].png)
    print(f"sealed PDF: {out / 'sealed.pdf'}")
    print(f"page 1 as PNG: {out / 'sealed-page-1.png'}")
    print(f"database used: {db_path} (deleted when the test ends)")


# --------------------------------------------------------------------------------------------


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("command", nargs="?", choices=["serve"], help="serve: run the web app")
    parser.add_argument("--self-test", action="store_true", help="run the whole flow without a browser")
    parser.add_argument("--port", type=int, default=8000)
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--db", default="agreements.sqlite", help="SQLite file for `serve`")
    parser.add_argument("--public-url", help="origin used in signing links (default http://HOST:PORT)")
    parser.add_argument("--out", help="--self-test: directory for the sealed PDF and its page 1 PNG")
    args = parser.parse_args()
    if not args.self_test and args.command != "serve":
        parser.error("choose `serve` or --self-test")

    client = pressjet.Client()  # PRESSJET_URL and PRESSJET_API_KEY
    if args.self_test:
        out = Path(args.out) if args.out else Path(tempfile.mkdtemp(prefix="own-database-out-"))
        try:
            self_test(client, out)
        except SelfTestFailed as error:
            print(f"SELF-TEST FAILED: {error}", file=sys.stderr)
            return 1
        except pressjet.PressjetError as error:
            print(f"SELF-TEST FAILED: PressJet answered: {error}", file=sys.stderr)
            return 1
        print(f"SELF-TEST OK. Output in {out}")
        return 0

    public_url = args.public_url or f"http://{args.host}:{args.port}"
    app = App(client, args.db, public_url)
    app.recover()
    httpd = serve(app, args.host, args.port)
    threading.Thread(target=recover_forever, args=(app,), daemon=True).start()
    print(f"Owner page: http://{args.host}:{args.port}/   (database: {args.db})", flush=True)
    print("Signing links appear here when an agreement is created. Ctrl+C stops the app.", flush=True)
    try:
        httpd.serve_forever()
    except KeyboardInterrupt:
        pass
    return 0


if __name__ == "__main__":
    sys.exit(main())
