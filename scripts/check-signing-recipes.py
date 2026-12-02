#!/usr/bin/env python3
"""Proves the signing storage recipes on real PostgreSQL, MySQL and MongoDB.

PressJet keeps no signing state; the integrator stores the envelope. Each database re-serialises
JSON in its own way (key order, whitespace, number spelling). This script runs the stateless
flow, stores every transition the way that engine would idiomatically hold it, reads the
envelope back from the database's own JSON output before each next call, and finishes with
`verify` over the stored envelope and events. If a database altered a sealed value, `verify`
(or the next call) answers `envelope_seal_invalid` and the script stops there.

It starts each database in docker (`--rm`, random 127.0.0.1 port) and removes it on exit, so the
container that runs it needs the docker CLI and socket. The Python drivers are installed inside a
`python:3.12-slim` container at runtime; nothing is added to the repository's dependency files.

    # 1. a server with the signing key ring (PRESSJET_SIGNING_KEYS, see docs/self-hosting.md) and
    #    certificate, e.g. scripts/test-server.sh on :18080
    # 2. from the repository root:
    docker run --rm --network host \\
      --group-add "$(getent group docker | cut -d: -f3)" \\
      -v /var/run/docker.sock:/var/run/docker.sock -v "$(command -v docker)":/usr/bin/docker:ro \\
      -v "$PWD":/repo:ro -w /repo -e PYTHONDONTWRITEBYTECODE=1 python:3.12-slim sh -c \\
      'pip install -q "psycopg[binary]" pymysql pymongo && python scripts/check-signing-recipes.py \\
         --server http://127.0.0.1:18080 --key pj_sk_test_0123456789abcdef0123456789abcdef --engine all'

Every request splices the database's own JSON text for the envelope and events into the body; the
script never parses and re-serialises them. PostgreSQL gives `body::text`, MySQL `CAST(body AS
CHAR)`, MongoDB `bson.json_util.dumps(..., RELAXED_JSON_OPTIONS)` of the returned sub-document.
MongoDB holds the events inside the envelope document: a single-document write is atomic even on a
standalone server. A separate events collection is only valid on a replica set, with both writes
inside `with_transaction`.

Without docker access, point it at databases you already run with --postgres-url, --mysql-url
(mysql://user:password@host:port/db) or --mongodb-url, which are used instead of starting one.
Images: postgres:18, mysql:9, mongo:8. Exits non-zero on the first failure.
"""

import argparse
import base64
import json
import os
import struct
import subprocess
import sys
import time
import urllib.error
import urllib.request
import zlib
from pathlib import Path
from urllib.parse import urlparse

ROOT = Path(__file__).resolve().parents[1]
PDF_PATH = ROOT / "spec" / "fixtures" / "stamp" / "reportlab.pdf"
SIGNERS = ["ana@example.test", "luis@example.test"]
FIELDS = [
    {"role": "cliente", "mark": "signature", "page": 1, "x": 50.5, "y": 0.3, "width": 200.25, "height": 20},
    {"role": "empresa", "mark": "signature", "page": 1, "x": 50.5, "y": 44.75, "width": 200.25, "height": 20},
]
IMAGES = {"postgres": "postgres:18", "mysql": "mysql:9", "mongodb": "mongo:8"}


class StepFailed(Exception):
    pass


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


# --- Spelling comparison -------------------------------------------------------------------

def tokens(text):
    """Parse JSON keeping object member order and the exact spelling of every number."""
    return json.loads(text, object_pairs_hook=lambda pairs: ("o", pairs),
                      parse_int=lambda s: ("n", s), parse_float=lambda s: ("n", s))


def member(node, key):
    return next(v for k, v in node[1] if k == key)


def render(node):
    """PressJet's text of a tokenised value: compact, members in order, numbers as written."""
    if isinstance(node, tuple):
        if node[0] == "n":
            return node[1]
        return "{" + ",".join(f"{json.dumps(k, ensure_ascii=False)}:{render(v)}" for k, v in node[1]) + "}"
    if isinstance(node, list):
        return "[" + ",".join(render(v) for v in node) + "]"
    return json.dumps(node, ensure_ascii=False)


def key_orders(node, path="$", out=None):
    out = {} if out is None else out
    if isinstance(node, tuple) and node[0] == "o":
        out[path] = [k for k, _ in node[1]]
        for k, v in node[1]:
            key_orders(v, f"{path}.{k}", out)
    elif isinstance(node, list):
        for i, v in enumerate(node):
            key_orders(v, f"{path}[{i}]", out)
    return out


def numbers(node, path="$", out=None):
    out = {} if out is None else out
    if isinstance(node, tuple) and node[0] == "n":
        out[path] = node[1]
    elif isinstance(node, tuple):
        for k, v in node[1]:
            numbers(v, f"{path}.{k}", out)
    elif isinstance(node, list):
        for i, v in enumerate(node):
            numbers(v, f"{path}[{i}]", out)
    return out


class Spelling:
    """What the database changed in the stored text compared with PressJet's, over a whole run."""

    def __init__(self):
        self.compared = 0
        self.text_differs = 0
        self.key_order = []
        self.numbers = []

    def observe(self, label, pressjet_node, stored_text):
        self.compared += 1
        stored = tokens(stored_text)
        if render(pressjet_node) != stored_text:
            self.text_differs += 1
        before, after = key_orders(pressjet_node), key_orders(stored)
        for path in before:
            if before[path] != after.get(path) and len(self.key_order) < 3:
                self.key_order.append(f"{label} {path}: {before[path]} -> {after.get(path)}")
        before, after = numbers(pressjet_node), numbers(stored)
        for path in before:
            if before[path] != after.get(path) and len(self.numbers) < 3:
                self.numbers.append(f"{label} {path}: {before[path]} -> {after.get(path)}")

    def summary(self):
        return {"valuesCompared": self.compared,
                "textIdenticalToPressJet": self.text_differs == 0,
                "valuesWithDifferentText": self.text_differs,
                "keyOrderChanged": bool(self.key_order), "keyOrderExamples": self.key_order,
                "numberSpellingChanged": bool(self.numbers), "numberExamples": self.numbers}


# --- HTTP ----------------------------------------------------------------------------------

class Raw:
    """JSON text exactly as the database returned it."""

    def __init__(self, text):
        self.text = text


class Client:
    def __init__(self, server, key):
        self.server = server.rstrip("/")
        self.key = key
        self.last_raw = ""

    def call(self, route, payload, step):
        """POST a body; Raw values are spliced in as given, everything else is serialised."""
        body = "{" + ",".join(f"{json.dumps(k)}:{v.text if isinstance(v, Raw) else json.dumps(v)}"
                              for k, v in payload.items()) + "}"
        request = urllib.request.Request(
            f"{self.server}/v1/signing/{route}", body.encode(), method="POST",
            headers={"Authorization": f"Bearer {self.key}", "Content-Type": "application/json"})
        try:
            with urllib.request.urlopen(request, timeout=60) as response:
                self.last_raw = response.read().decode()
                return json.loads(self.last_raw)
        except urllib.error.HTTPError as error:
            raise StepFailed(f"{step}: /v1/signing/{route} answered {error.code}: "
                             f"{error.read()[:600].decode(errors='replace')}") from None
        except OSError as error:
            raise StepFailed(f"{step}: /v1/signing/{route} failed: {type(error).__name__}: {error}") from None

    def raw_transition(self):
        """PressJet's own spelling of the transition in the last response (decide wraps it)."""
        node = tokens(self.last_raw)
        check(render(node) == self.last_raw, "response", "PressJet's response is not compact JSON as assumed")
        keys = [k for k, _ in node[1]]
        return member(node, "transition") if "transition" in keys else node


# --- The integrator's stores ---------------------------------------------------------------
# Every store reads from the database's own JSON output, as text. `raw` is the tokenised
# transition from PressJet, so the SQL stores save PressJet's own text of each value.

def envelope_event_texts(raw):
    return [(int(member(e, "seq")[1]), render(e)) for e in member(raw, "events")]


class Store:
    def save_open(self, transition, raw):  # -> rows inserted
        raise NotImplementedError

    def update(self, transition, expected_version, raw):  # -> rows changed
        raise NotImplementedError

    def envelope_text(self, envelope_id):
        raise NotImplementedError

    def event_texts(self, envelope_id):  # ordered by seq
        raise NotImplementedError

    def load(self, envelope_id):  # for reading fields only; never sent back
        return json.loads(self.envelope_text(envelope_id))

    def events(self, envelope_id):
        return [json.loads(t) for t in self.event_texts(envelope_id)]

    def close(self):
        pass


class PostgresStore(Store):
    SCHEMA = """
CREATE TABLE IF NOT EXISTS envelopes (
  id      text    PRIMARY KEY,
  version integer NOT NULL,
  body    jsonb   NOT NULL
);
CREATE TABLE IF NOT EXISTS events (
  envelope_id text    NOT NULL REFERENCES envelopes (id),
  seq         integer NOT NULL,
  body        jsonb   NOT NULL,
  UNIQUE (envelope_id, seq)
);"""
    INSERT_ENVELOPE = ("INSERT INTO envelopes (id, version, body) VALUES (%s, %s, %s::jsonb) "
                       "ON CONFLICT (id) DO NOTHING")
    UPDATE_ENVELOPE = "UPDATE envelopes SET version = %s, body = %s::jsonb WHERE id = %s AND version = %s"
    INSERT_EVENT = "INSERT INTO events (envelope_id, seq, body) VALUES (%s, %s, %s::jsonb)"
    SELECT_ENVELOPE = "SELECT body::text FROM envelopes WHERE id = %s"
    SELECT_EVENTS = "SELECT body::text FROM events WHERE envelope_id = %s ORDER BY seq"

    def __init__(self, url):
        import psycopg
        self.conn = psycopg.connect(url, autocommit=True)
        for statement in self.SCHEMA.split(";"):
            if statement.strip():
                self.conn.execute(statement)

    def _write(self, statement, params, envelope_id, raw):
        with self.conn.transaction(), self.conn.cursor() as cur:
            cur.execute(statement, params)
            rows = cur.rowcount  # the envelope write's count, before the events are appended
            if rows == 1:
                for seq, text in envelope_event_texts(raw):
                    cur.execute(self.INSERT_EVENT, (envelope_id, seq, text))
            return rows

    def save_open(self, transition, raw):
        e = transition["envelope"]
        return self._write(self.INSERT_ENVELOPE, (e["envelopeId"], e["version"], render(member(raw, "envelope"))),
                           e["envelopeId"], raw)

    def update(self, transition, expected_version, raw):
        e = transition["envelope"]
        return self._write(self.UPDATE_ENVELOPE, (e["version"], render(member(raw, "envelope")),
                                                  e["envelopeId"], expected_version), e["envelopeId"], raw)

    def envelope_text(self, envelope_id):
        return self.conn.execute(self.SELECT_ENVELOPE, (envelope_id,)).fetchone()[0]

    def event_texts(self, envelope_id):
        return [r[0] for r in self.conn.execute(self.SELECT_EVENTS, (envelope_id,)).fetchall()]

    def close(self):
        self.conn.close()


class MySqlStore(Store):
    SCHEMA = """
CREATE TABLE IF NOT EXISTS envelopes (
  id      VARCHAR(64) CHARACTER SET ascii COLLATE ascii_bin PRIMARY KEY,
  version INT         NOT NULL,
  body    JSON        NOT NULL
);
CREATE TABLE IF NOT EXISTS events (
  envelope_id VARCHAR(64) CHARACTER SET ascii COLLATE ascii_bin NOT NULL,
  seq         INT         NOT NULL,
  body        JSON        NOT NULL,
  UNIQUE KEY events_envelope_seq (envelope_id, seq),
  FOREIGN KEY (envelope_id) REFERENCES envelopes (id)
);"""
    INSERT_ENVELOPE = "INSERT INTO envelopes (id, version, body) VALUES (%s, %s, %s)"
    UPDATE_ENVELOPE = "UPDATE envelopes SET version = %s, body = %s WHERE id = %s AND version = %s"
    INSERT_EVENT = "INSERT INTO events (envelope_id, seq, body) VALUES (%s, %s, %s)"
    SELECT_ENVELOPE = "SELECT CAST(body AS CHAR) FROM envelopes WHERE id = %s"
    SELECT_EVENTS = "SELECT CAST(body AS CHAR) FROM events WHERE envelope_id = %s ORDER BY seq"
    DUPLICATE_KEY = 1062

    def __init__(self, url):
        import pymysql
        self.pymysql = pymysql
        parts = urlparse(url)
        self.conn = pymysql.connect(host=parts.hostname, port=parts.port or 3306, user=parts.username or "root",
                                    password=parts.password or "", database=parts.path.lstrip("/"),
                                    charset="utf8mb4", autocommit=False)
        with self.conn.cursor() as cur:
            for statement in self.SCHEMA.split(";"):
                if statement.strip():
                    cur.execute(statement)
        self.conn.commit()

    def _write(self, statement, params, envelope_id, raw, ignore_duplicate=False):
        try:
            with self.conn.cursor() as cur:
                rows = cur.execute(statement, params)
                if rows == 1:
                    for seq, text in envelope_event_texts(raw):
                        cur.execute(self.INSERT_EVENT, (envelope_id, seq, text))
            self.conn.commit()
            return rows
        except self.pymysql.err.IntegrityError as error:
            self.conn.rollback()
            if ignore_duplicate and error.args[0] == self.DUPLICATE_KEY:
                return 0  # the envelope already exists
            raise
        except BaseException:
            self.conn.rollback()
            raise

    def save_open(self, transition, raw):
        e = transition["envelope"]
        return self._write(self.INSERT_ENVELOPE, (e["envelopeId"], e["version"], render(member(raw, "envelope"))),
                           e["envelopeId"], raw, ignore_duplicate=True)

    def update(self, transition, expected_version, raw):
        e = transition["envelope"]
        return self._write(self.UPDATE_ENVELOPE, (e["version"], render(member(raw, "envelope")),
                                                  e["envelopeId"], expected_version), e["envelopeId"], raw)

    def _select(self, statement, envelope_id):
        with self.conn.cursor() as cur:
            cur.execute(statement, (envelope_id,))
            rows = cur.fetchall()
        self.conn.commit()  # end the read snapshot so the next read sees later commits
        return [r[0] for r in rows]

    def envelope_text(self, envelope_id):
        return self._select(self.SELECT_ENVELOPE, envelope_id)[0]

    def event_texts(self, envelope_id):
        return self._select(self.SELECT_EVENTS, envelope_id)

    def close(self):
        self.conn.close()


class MongoStore(Store):
    """One document per envelope: {_id, envelope, events: [...]}. Each transition is one atomic
    write, so the envelope and its events can never disagree, even on a standalone server."""

    def __init__(self, url):
        import pymongo
        from bson import json_util
        from pymongo.errors import DuplicateKeyError
        self.DuplicateKeyError = DuplicateKeyError
        self.json_util = json_util
        self.client = pymongo.MongoClient(url, serverSelectionTimeoutMS=30000)
        self.client.admin.command("ping")
        self.envelopes = self.client["pressjet_recipes"]["envelopes"]

    def _text(self, value):
        # MongoDB's own extended-JSON output, relaxed mode (plain numbers).
        return self.json_util.dumps(value, json_options=self.json_util.RELAXED_JSON_OPTIONS)

    def save_open(self, transition, raw):
        e = transition["envelope"]
        try:
            self.envelopes.insert_one({"_id": e["envelopeId"], "envelope": e, "events": transition["events"]})
        except self.DuplicateKeyError:
            return 0
        return 1

    def update(self, transition, expected_version, raw):
        e = transition["envelope"]
        result = self.envelopes.update_one(
            {"_id": e["envelopeId"], "envelope.version": expected_version},
            {"$set": {"envelope": e}, "$push": {"events": {"$each": transition["events"]}}})
        return result.matched_count

    def envelope_text(self, envelope_id):
        return self._text(self.envelopes.find_one({"_id": envelope_id})["envelope"])

    def event_texts(self, envelope_id):
        events = self.envelopes.find_one({"_id": envelope_id})["events"]
        return [self._text(e) for e in sorted(events, key=lambda e: e["seq"])]

    def close(self):
        self.client.close()


# --- Containers ----------------------------------------------------------------------------

CONTAINERS = []


def docker(*args):
    return subprocess.run(["docker", *args], capture_output=True, text=True)


def start_container(engine, image, port, env):
    name = f"pj-recipes-{engine}-{os.getpid()}"
    command = ["run", "-d", "--rm", "--name", name, "-p", f"127.0.0.1::{port}"]
    for pair in env:
        command += ["-e", pair]
    result = docker(*command, image)
    check(result.returncode == 0, f"{engine} setup", f"docker run failed: {result.stderr.strip()[:400]}")
    CONTAINERS.append(name)
    mapped = docker("port", name, f"{port}/tcp").stdout.split()[0]
    return int(mapped.rsplit(":", 1)[1])


def connect(make_store, engine, started):
    """A fresh container needs time to start; a database the caller named must answer at once."""
    deadline = time.time() + (120 if started else 0)
    while True:
        try:
            return make_store()
        except Exception as error:
            if time.time() >= deadline:
                what = "never became ready" if started else "could not be reached or set up"
                raise StepFailed(f"{engine} setup: the database {what}: {type(error).__name__}: {error}") from None
            time.sleep(1)


def open_store(engine, args):
    """A store on a fresh docker database, or on the URL given."""
    if engine == "postgres":
        url = args.postgres_url
        if not url:
            port = start_container(engine, IMAGES[engine], 5432,
                                   ["POSTGRES_PASSWORD=pj", "POSTGRES_DB=pressjet"])
            url = f"postgresql://postgres:pj@127.0.0.1:{port}/pressjet"
        return connect(lambda: PostgresStore(url), engine, not args.postgres_url)
    if engine == "mysql":
        url = args.mysql_url
        if not url:
            port = start_container(engine, IMAGES[engine], 3306,
                                   ["MYSQL_ALLOW_EMPTY_PASSWORD=yes", "MYSQL_DATABASE=pressjet"])
            url = f"mysql://root@127.0.0.1:{port}/pressjet"
        return connect(lambda: MySqlStore(url), engine, not args.mysql_url)
    url = args.mongodb_url
    if not url:
        port = start_container(engine, IMAGES[engine], 27017, [])
        url = f"mongodb://127.0.0.1:{port}"
    return connect(lambda: MongoStore(url), engine, not args.mongodb_url)


def remove_containers():
    for name in CONTAINERS:
        docker("rm", "-f", name)
    CONTAINERS.clear()


# --- The flow ------------------------------------------------------------------------------

def flow(client, store, spelling):
    original = PDF_PATH.read_bytes()
    prepared = client.call("prepare", {"pdf": b64(original), "fields": FIELDS}, "prepare")

    opened = client.call("open", {"revision": prepared["revision"], "recipients": SIGNERS}, "open")
    open_raw = client.raw_transition()
    envelope_id = opened["envelope"]["envelopeId"]
    check(store.save_open(opened, open_raw) == 1, "open", "insert-if-absent did not insert")
    check(store.save_open(opened, open_raw) == 0, "open", "a second insert was not ignored")
    check(len(store.events(envelope_id)) == 1, "open", "expected one stored event")

    def observe(label, transition_node):
        """Compare the database's text with PressJet's, for the envelope and each new event."""
        spelling.observe(f"{label} envelope", member(transition_node, "envelope"),
                         store.envelope_text(envelope_id))
        stored_events = {member(tokens(t), "seq")[1]: t for t in store.event_texts(envelope_id)}
        for event in member(transition_node, "events"):
            seq = member(event, "seq")[1]
            spelling.observe(f"{label} event {seq}", event, stored_events[seq])

    observe("open", open_raw)

    tokens_by_participant = {}

    def collect(effects):
        for effect in effects:
            if effect["kind"] == "invite":
                tokens_by_participant[effect["participantId"]] = effect["token"]

    collect(opened["effects"])
    participants = {p["email"]: p["id"] for p in opened["envelope"]["participants"]}

    def decide(email, decision, step, **extra):
        envelope_text = store.envelope_text(envelope_id)  # the database's JSON output, sent as is
        version = json.loads(envelope_text)["version"]
        token = tokens_by_participant[participants[email]]
        view = client.call("view", {"envelope": Raw(envelope_text), "token": token}, step + " (view)")
        body = {"revisionId": view["revisionId"], "pdfSha256": view["pdfSha256"],
                "consentVersion": view["consentVersion"], "consent": True,
                "priorAcceptanceId": decision.pop("priorAcceptanceId", None)} | decision
        result = client.call("decide", {
            "envelope": Raw(envelope_text), "token": token, "decision": body,
            "client": {"ipAddress": "203.0.113.9", "userAgent": "check-signing-recipes/1"},
        } | extra, step)
        return version, result

    drawn = png(60, 20, (20, 40, 160))
    version, first = decide(SIGNERS[0], {"action": "accept", "name": "Ana Ruiz"}, "decide signer 1",
                            signatureImage=b64(drawn))
    check(first["transition"] is not None, "decide signer 1", "no transition on the first decision")
    raw = client.raw_transition()
    check(store.update(first["transition"], version, raw) == 1, "decide signer 1", "optimistic update changed no row")
    observe("decide 1", raw)
    collect(first["transition"]["effects"])  # the second signer's invitation is issued now
    receipt_one = first["receipt"]

    version, second = decide(SIGNERS[1], {"action": "accept", "name": "José Peña",
                                          "priorAcceptanceId": receipt_one["receiptId"]}, "decide signer 2")
    check(second["transition"] is not None, "decide signer 2", "no transition")
    raw = client.raw_transition()
    check(store.update(second["transition"], version, raw) == 1, "decide signer 2", "optimistic update changed no row")
    observe("decide 2", raw)

    envelope_text = store.envelope_text(envelope_id)
    version_before_seal = json.loads(envelope_text)["version"]
    sealed = client.call("seal", {"envelope": Raw(envelope_text), "pdf": b64(original), "images": [b64(drawn)]}, "seal")
    seal_raw = client.raw_transition()
    check(store.update(sealed["transition"], version_before_seal, seal_raw) == 1, "seal",
          "optimistic update changed no row")
    observe("seal", seal_raw)
    check(base64.b64decode(sealed["pdf"]).startswith(b"%PDF-") and sealed["evidence"], "seal", "empty sealed PDF or evidence")

    final_text = store.envelope_text(envelope_id)
    final = json.loads(final_text)
    check(final["status"] == "available", "seal", f"status is {final['status']}, expected available (sealed)")
    event_texts = store.event_texts(envelope_id)
    events = [json.loads(t) for t in event_texts]
    check([e["seq"] for e in events] == list(range(1, len(events) + 1)), "verify", "stored events have gaps")
    verdict = client.call("verify", {"envelope": Raw(final_text), "events": Raw("[" + ",".join(event_texts) + "]")},
                          "verify")
    check(verdict == {"valid": True}, "verify", f"unexpected verdict {verdict}")

    # A concurrent save: replaying a stale version changes nothing.
    stale = store.update(sealed["transition"], version_before_seal, seal_raw)
    check(stale == 0, "conflict", f"a stale version changed {stale} row(s)")
    check(store.event_texts(envelope_id) == event_texts and store.envelope_text(envelope_id) == final_text,
          "conflict", "a rejected update changed the stored data")

    return {"ok": True, "envelopeId": envelope_id, "status": final["status"], "version": final["version"],
            "events": [e["type"] for e in events], "staleUpdateRows": stale, "verify": verdict,
            "spelling": spelling.summary()}


def run_engine(engine, client, args):
    spelling = Spelling()
    try:
        store = open_store(engine, args)
        try:
            return flow(client, store, spelling)
        finally:
            store.close()
    except Exception as error:  # StepFailed, driver and shape errors alike
        # Keep what was gathered: when a database breaks the seal, these are the changed values.
        failure = str(error) if isinstance(error, StepFailed) else f"{type(error).__name__}: {error}"
        return {"ok": False, "failure": failure, "spelling": spelling.summary()}


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--server", required=True, help="base URL, e.g. http://127.0.0.1:18080")
    parser.add_argument("--key", required=True, help="secret API key allowed to use signing")
    parser.add_argument("--engine", default="all", choices=["postgres", "mysql", "mongodb", "all"])
    parser.add_argument("--postgres-url", help="use this database instead of starting postgres:18")
    parser.add_argument("--mysql-url", help="use this database instead of starting mysql:9")
    parser.add_argument("--mongodb-url", help="use this database instead of starting mongo:8")
    args = parser.parse_args()
    engines = ["postgres", "mysql", "mongodb"] if args.engine == "all" else [args.engine]
    client = Client(args.server, args.key)
    results = {}
    try:
        for engine in engines:
            results[engine] = run_engine(engine, client, args)
            if not results[engine]["ok"]:
                break  # an engine that breaks the seal is a finding; do not go on
    finally:
        remove_containers()
    print(json.dumps(results, indent=2, ensure_ascii=False))
    return 0 if all(r["ok"] for r in results.values()) else 1


if __name__ == "__main__":
    sys.exit(main())
