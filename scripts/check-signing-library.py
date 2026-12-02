#!/usr/bin/env python3
"""End-to-end check of the stateless /v1/signing routes with the integrator's own SQLite.

PressJet keeps no signing state. This script plays the integrator: it designs its own tables,
loads the envelope from them before every call and saves each transition back following the
storage contract (insert-if-absent for `open`, `UPDATE ... WHERE version = ?` afterwards, events
appended in the same transaction, files stored by SHA-256).

    scripts/check-signing-library.py --server http://127.0.0.1:18080 --key <secret> --out DIR

The server needs the signing key ring and a certificate (see scripts/test-server.sh). The script
writes sealed.pdf, evidence.p7m, envelope.json, events.json and original.pdf to --out, prints a
JSON summary and exits non-zero on the first failure. It does not void the agreement, so the
artifacts describe a sealed one.
"""

import argparse
import base64
import hashlib
import json
import socket
import sqlite3
import struct
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PDF_PATH = ROOT / "spec" / "fixtures" / "stamp" / "reportlab.pdf"
SIGNER_P12 = ROOT / "spec" / "fixtures" / "test-signer.p12"
SIGNER_PASSPHRASE = "pressjet-test"
VERIFIER = ROOT / "scripts" / "verify_signing_agreement.py"
SIGNERS = ["ana@example.test", "luis@example.test"]
FIELDS = [
    {"role": "cliente", "mark": "signature", "page": 1, "x": 50, "y": 20, "width": 200, "height": 20},
    {"role": "empresa", "mark": "signature", "page": 1, "x": 50, "y": 44, "width": 200, "height": 20},
]


class StepFailed(Exception):
    pass


CURRENT = ["start"]


def step(name):
    CURRENT[0] = name


def check(condition, step, message):
    if not condition:
        raise StepFailed(f"{step}: {message}")


def b64(data):
    return base64.b64encode(data).decode()


def png(width, height, rgb):
    """A small solid-colour RGB PNG, written with zlib and struct."""
    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    rows = b"".join(b"\x00" + bytes(rgb) * width for _ in range(height))
    return (b"\x89PNG\r\n\x1a\n"
            + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows))
            + chunk(b"IEND", b""))


class Client:
    def __init__(self, server, key):
        self.server = server.rstrip("/")
        self.key = key
        self.last_raw = ""

    def call(self, route, payload, step):
        CURRENT[0] = step
        request = urllib.request.Request(
            f"{self.server}/v1/signing/{route}", json.dumps(payload).encode(), method="POST",
            headers={"Authorization": f"Bearer {self.key}", "Content-Type": "application/json"})
        try:
            with urllib.request.urlopen(request, timeout=60) as response:
                self.last_raw = response.read().decode()
                return json.loads(self.last_raw)
        except urllib.error.HTTPError as error:
            raise StepFailed(f"{step}: /v1/signing/{route} answered {error.code}: "
                             f"{error.read()[:600].decode(errors='replace')}") from None
        except urllib.error.URLError as error:
            raise StepFailed(f"{step}: /v1/signing/{route} unreachable: {error.reason}") from None
        except (socket.timeout, ConnectionResetError, OSError) as error:
            raise StepFailed(f"{step}: /v1/signing/{route} failed: {type(error).__name__}: {error}") from None


class Store:
    """The integrator's database: three tables and the storage contract."""

    def __init__(self, path):
        self.db = sqlite3.connect(path)
        self.db.executescript("""
            CREATE TABLE envelopes(id TEXT PRIMARY KEY, version INTEGER NOT NULL, body TEXT NOT NULL);
            CREATE TABLE events(envelope_id TEXT NOT NULL, seq INTEGER NOT NULL, body TEXT NOT NULL,
                                UNIQUE(envelope_id, seq));
            CREATE TABLE files(sha256 TEXT PRIMARY KEY, bytes BLOB NOT NULL);
        """)

    @staticmethod
    def text(value):
        return json.dumps(value, sort_keys=True, indent=1)

    def load(self, envelope_id):
        row = self.db.execute("SELECT body FROM envelopes WHERE id = ?", (envelope_id,)).fetchone()
        return json.loads(row[0]) if row else None

    def events(self, envelope_id):
        rows = self.db.execute(
            "SELECT body FROM events WHERE envelope_id = ? ORDER BY seq", (envelope_id,))
        return [json.loads(row[0]) for row in rows]

    def _append(self, envelope_id, events):
        for event in events:
            self.db.execute("INSERT INTO events(envelope_id, seq, body) VALUES (?, ?, ?)",
                            (envelope_id, event["seq"], self.text(event)))

    def save_open(self, transition):
        """Insert when absent. Returns the number of rows written (0 if it already exists)."""
        envelope = transition["envelope"]
        with self.db:
            cursor = self.db.execute(
                "INSERT OR IGNORE INTO envelopes(id, version, body) VALUES (?, ?, ?)",
                (envelope["envelopeId"], envelope["version"], self.text(envelope)))
            if cursor.rowcount == 1:
                self._append(envelope["envelopeId"], transition["events"])
            return cursor.rowcount

    def update(self, transition, expected_version):
        """Optimistic update. Returns the number of rows changed (0 on a stale version)."""
        envelope = transition["envelope"]
        with self.db:
            cursor = self.db.execute(
                "UPDATE envelopes SET version = ?, body = ? WHERE id = ? AND version = ?",
                (envelope["version"], self.text(envelope), envelope["envelopeId"], expected_version))
            if cursor.rowcount == 1:
                self._append(envelope["envelopeId"], transition["events"])
            return cursor.rowcount

    def put_file(self, data):
        digest = hashlib.sha256(data).hexdigest()
        with self.db:
            self.db.execute("INSERT OR IGNORE INTO files(sha256, bytes) VALUES (?, ?)", (digest, data))
        return digest

    def get_file(self, digest):
        row = self.db.execute("SELECT bytes FROM files WHERE sha256 = ?", (digest,)).fetchone()
        return bytes(row[0])


def run(args):
    client = Client(args.server, args.key)
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="signing-library-") as directory:
        store = Store(Path(directory) / "integrator.sqlite")
        try:
            return flow(client, store, out, Path(directory))
        finally:
            store.db.close()


def flow(client, store, out, workdir):
    # 1. An own PDF, kept by hash.
    original = PDF_PATH.read_bytes()
    original_sha = store.put_file(original)
    prepared = client.call("prepare", {"pdf": b64(original), "fields": FIELDS}, "prepare")
    revision = prepared["revision"]
    check(revision["pdfSha256"] == original_sha, "prepare", "revision hash differs from the PDF's SHA-256")

    # 2. Open with two signers.
    opened = client.call("open", {"revision": revision, "recipients": SIGNERS}, "open")
    envelope_id = opened["envelope"]["envelopeId"]
    check(store.save_open(opened) == 1, "open", "insert-if-absent did not insert")
    # The stored text is the integrator's own serialisation, not the bytes PressJet returned.
    stored_text = store.db.execute("SELECT body FROM envelopes WHERE id = ?", (envelope_id,)).fetchone()[0]
    check(stored_text != client.last_raw and stored_text not in client.last_raw, "open",
          "the stored envelope text equals PressJet's raw response text; re-serialisation is not exercised")
    check(store.load(envelope_id) == opened["envelope"], "open", "the re-serialised envelope differs semantically")
    check(store.save_open(opened) == 0, "open", "a second insert was not ignored")
    check(opened["envelope"]["version"] == 1 and len(store.events(envelope_id)) == 1,
          "open", "expected version 1 with one event")
    tokens = {}

    def collect(effects):
        for effect in effects:
            if effect["kind"] == "invite":
                tokens[effect["participantId"]] = effect["token"]

    collect(opened["effects"])
    participants = {p["email"]: p["id"] for p in opened["envelope"]["participants"]}

    def token_for(email):
        return tokens[participants[email]]

    def decide(email, decision, step, **extra):
        envelope = store.load(envelope_id)
        token = token_for(email)
        view = client.call("view", {"envelope": envelope, "token": token}, step + " (view)")
        body = {"revisionId": view["revisionId"], "pdfSha256": view["pdfSha256"],
                "consentVersion": view["consentVersion"], "consent": True,
                "priorAcceptanceId": decision.pop("priorAcceptanceId", None)} | decision
        result = client.call("decide", {
            "envelope": envelope, "token": token, "decision": body,
            "client": {"ipAddress": "203.0.113.9", "userAgent": "check-signing-library/1"},
        } | extra, step)
        return envelope, result

    # 3. Signer 1 decides with a drawn PNG.
    step("decide signer 1")
    drawn_sha = store.put_file(png(60, 20, (20, 40, 160)))
    drawn = store.get_file(drawn_sha)
    before, first = decide(SIGNERS[0], {"action": "accept", "name": "Ana Ruiz"}, "decide signer 1",
                           signatureImage=b64(drawn))
    check(first["transition"] is not None, "decide signer 1", "no transition on the first decision")
    check(store.update(first["transition"], before["version"]) == 1,
          "decide signer 1", "optimistic update changed no row")
    collect(first["transition"]["effects"])
    receipt_one = first["receipt"]

    # 4. A lost response: the same decide again answers the same receipt and changes nothing.
    envelope = store.load(envelope_id)
    view = client.call("view", {"envelope": envelope, "token": token_for(SIGNERS[0])}, "repeat view")
    check(view["decision"] is not None, "repeat view", "view of a decided signer shows no decision")
    _, repeat = decide(SIGNERS[0], {"action": "accept", "name": "Ana Ruiz"}, "repeat decide signer 1",
                       signatureImage=b64(drawn))
    check(repeat["receipt"] == receipt_one, "repeat decide signer 1", "the receipt changed on a repeat")
    check(repeat["transition"] is None, "repeat decide signer 1", "an identical repeat produced a transition")

    # 5. Signer 2 decides with a typed name.
    before, second = decide(SIGNERS[1], {"action": "accept", "name": "Luis Prado",
                                         "priorAcceptanceId": receipt_one["receiptId"]},
                            "decide signer 2")
    check(second["transition"] is not None, "decide signer 2", "no transition")
    check(store.update(second["transition"], before["version"]) == 1,
          "decide signer 2", "optimistic update changed no row")
    receipt_two = second["receipt"]

    # 6. Seal, storing the PDF and the evidence by hash.
    envelope = store.load(envelope_id)
    version_before_seal = envelope["version"]
    # The drawn images are the integrator's to keep; seal takes them back.
    sealed = client.call("seal", {"envelope": envelope, "pdf": b64(store.get_file(original_sha)),
                                  "images": [b64(store.get_file(drawn_sha))]}, "seal")
    check(store.update(sealed["transition"], version_before_seal) == 1, "seal", "optimistic update changed no row")
    sealed_pdf = base64.b64decode(sealed["pdf"])
    evidence = base64.b64decode(sealed["evidence"])
    check(sealed_pdf.startswith(b"%PDF-") and evidence, "seal", "sealed PDF or evidence is empty")
    sealed_sha = store.put_file(sealed_pdf)
    evidence_sha = store.put_file(evidence)
    final = store.load(envelope_id)
    check(final["status"] == "available", "seal", f"status is {final['status']}, expected available (sealed)")

    # 7. Verify with the stored events.
    events = store.events(envelope_id)
    check([e["seq"] for e in events] == list(range(1, len(events) + 1)), "verify", "stored events have gaps")
    verdict = client.call("verify", {"envelope": final, "events": events}, "verify")
    check(verdict == {"valid": True}, "verify", f"unexpected verdict {verdict}")

    # 8. A concurrent-save conflict: replaying a stale version updates nothing.
    stale = store.update(sealed["transition"], version_before_seal)
    check(stale == 0, "conflict", f"a stale version changed {stale} row(s)")
    check(store.events(envelope_id) == events, "conflict", "a rejected update appended events")
    check(store.load(envelope_id) == final, "conflict", "a rejected update changed the envelope")

    step("artifacts")
    # Artifacts for the offline verifier.
    (out / "original.pdf").write_bytes(store.get_file(original_sha))
    (out / "sealed.pdf").write_bytes(store.get_file(sealed_sha))
    (out / "evidence.p7m").write_bytes(store.get_file(evidence_sha))
    (out / "envelope.json").write_text(Store.text(final))
    (out / "events.json").write_text(json.dumps(events, sort_keys=True, indent=1))

    offline = verify_offline(out, workdir)

    return {
        "ok": True,
        "envelopeId": envelope_id,
        "status": final["status"],
        "version": final["version"],
        "events": [e["type"] for e in events],
        "receipts": [receipt_one["receiptId"], receipt_two["receiptId"]],
        "lostResponseRepeatedReceipt": True,
        "staleUpdateRows": stale,
        "verify": verdict,
        "offlineVerifier": offline,
        "originalSha256": original_sha,
        "sealedSha256": sealed_sha,
        "evidenceSha256": evidence_sha,
        "out": str(out),
    }


def verify_offline(out, workdir):
    """Last step: the offline verifier checks this script's own output, chain included."""
    step("offline verifier")
    anchor = workdir / "root.pem"
    command = ["openssl", "pkcs12", "-in", str(SIGNER_P12), "-passin", f"pass:{SIGNER_PASSPHRASE}", "-nokeys"]
    result = subprocess.run(command, capture_output=True)
    if result.returncode:  # OpenSSL 3 needs -legacy for older PKCS#12 encryption
        result = subprocess.run(command + ["-legacy"], capture_output=True)
    check(result.returncode == 0 and result.stdout, "offline verifier",
          "could not extract the trust anchor from the test signer")
    anchor.write_bytes(result.stdout)
    result = subprocess.run(
        [sys.executable, "-B", str(VERIFIER), str(out / "sealed.pdf"), str(out / "evidence.p7m"),
         "--trust-anchor", str(anchor), "--original", str(out / "original.pdf"),
         "--events", str(out / "events.json")],
        capture_output=True, text=True)
    check(result.returncode == 0, "offline verifier",
          f"the verifier rejected the output: {(result.stdout or result.stderr)[:600]}")
    report = json.loads(result.stdout)
    check(report.get("accepted") is True, "offline verifier", "the verifier did not accept")
    return {"accepted": True, "events": report["chain"]["events"]}


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--server", required=True, help="base URL, e.g. http://127.0.0.1:18080")
    parser.add_argument("--key", required=True, help="secret API key allowed to use signing")
    parser.add_argument("--out", required=True, help="directory for the artifacts")
    args = parser.parse_args()
    try:
        summary = run(args)
    except StepFailed as error:
        print(f"FAILED at {error}", file=sys.stderr)
        return 1
    except (socket.timeout, ConnectionResetError, sqlite3.Error, OSError) as error:
        print(f"FAILED at {CURRENT[0]}: {type(error).__name__}: {error}", file=sys.stderr)
        return 1
    except (KeyError, TypeError, ValueError) as error:
        print(f"FAILED unexpected response shape: {type(error).__name__}: {error}", file=sys.stderr)
        return 1
    print(json.dumps(summary, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
