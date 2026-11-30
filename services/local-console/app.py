"""Run the PressJet console locally with the standard Python library."""
from contextlib import contextmanager
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import re
import secrets
import sqlite3
import subprocess
import tempfile
import threading
import time
import uuid

DB = Path(os.getenv("PRESSJET_CONSOLE_DB", "console.sqlite3"))
ADMIN = os.getenv("PRESSJET_CONSOLE_KEY", "")
CLI = os.getenv("PRESSJET_BINARY", "pressjet")
ID = re.compile(r"[a-z0-9][a-z0-9-]{0,63}")
WORKERS = threading.BoundedSemaphore(2)
LIMIT = 1024 * 1024


class Problem(Exception):
    def __init__(self, status, message):
        self.status = status
        super().__init__(message)


@contextmanager
def database():
    connection = sqlite3.connect(DB)
    connection.execute("PRAGMA foreign_keys = ON")
    try:
        with connection:
            yield connection
    finally:
        connection.close()


def digest(value):
    return hashlib.sha256(value.encode()).hexdigest()


def compact(value):
    return json.dumps(value, ensure_ascii=False, allow_nan=False, separators=(",", ":"))


def reject_number(_value):
    raise ValueError("Nonfinite number")


def job(template, data, *, check_only=False):
    if not WORKERS.acquire(blocking=False):
        raise Problem(503, "Local workers are busy")
    try:
        with tempfile.TemporaryDirectory(prefix="pressjet-local-") as folder:
            source = Path(folder) / "template.json"
            source.write_text(template, encoding="utf-8")
            args = [CLI, "template", "check", source, "-"]
            payload = compact(data).encode()
            check = subprocess.run(args, input=payload, capture_output=True, timeout=15)
            if check.returncode:
                raise Problem(422, "PressJet could not render this template and data")
            pages = json.loads(check.stdout)["pageCount"]
            if check_only:
                return pages, b""
            args[2] = "render"
            pdf = subprocess.run([*args, "-"], input=payload, capture_output=True, timeout=15)
            if pdf.returncode or not pdf.stdout.startswith(b"%PDF-"):
                raise Problem(422, "PressJet could not render this template and data")
            return pages, pdf.stdout
    except subprocess.TimeoutExpired as error:
        raise Problem(504, "Render deadline exceeded") from error
    finally:
        WORKERS.release()


class Console(BaseHTTPRequestHandler):
    def log_message(self, *_args):
        pass

    def bearer(self):
        scheme, _, token = self.headers.get("Authorization", "").partition(" ")
        return token if scheme.lower() == "bearer" else ""

    def body(self):
        if self.headers.get_content_type() != "application/json":
            raise Problem(415, "Send application/json")
        try:
            length = int(self.headers.get("Content-Length", "0"))
        except ValueError as error:
            raise Problem(400, "Invalid Content-Length") from error
        if not 0 < length <= LIMIT:
            raise Problem(413, "Send a JSON object up to 1 MiB")
        try:
            value = json.loads(self.rfile.read(length), parse_constant=reject_number)
        except (ValueError, RecursionError) as error:
            raise Problem(400, "Invalid JSON") from error
        if not isinstance(value, dict):
            raise Problem(400, "Expected a JSON object")
        return value

    def send(self, status, content, media="application/json", headers=None):
        if media == "application/json":
            content = compact(content).encode()
        self.send_response(status)
        self.send_header("Content-Type", media)
        self.send_header("Content-Length", str(len(content)))
        self.send_header("Cache-Control", "no-store")
        self.send_header("X-Content-Type-Options", "nosniff")
        self.send_header("X-Frame-Options", "DENY")
        for name, value in (headers or {}).items():
            self.send_header(name, value)
        self.end_headers()
        self.wfile.write(content)

    def dispatch(self):
        try:
            expected = f"127.0.0.1:{self.server.public_port}"
            if self.headers.get("Host") != expected or self.headers.get("Origin") not in (None, f"http://{expected}"):
                raise Problem(403, "Open the console at its loopback address")
            if self.command == "GET" and self.path == "/":
                return self.send(200, Path(__file__).with_name("index.html").read_bytes(), "text/html; charset=utf-8")
            parts = self.path.split("/")[1:]
            if self.command == "POST" and len(parts) == 3 and parts[0] == "render":
                return self.render(*parts[1:])
            if not secrets.compare_digest(self.bearer().encode(), ADMIN.encode()):
                raise Problem(401, "Console key required")
            if parts == ["projects"]:
                return self.projects()
            if len(parts) >= 3 and parts[0] == "projects":
                return self.manage(*parts[1:])
            raise Problem(404, "Unknown route")
        except Problem as error:
            self.send(error.status, {"error": str(error)})
        except (ValueError, RecursionError):
            self.send(400, {"error": "Invalid request"})
        except sqlite3.Error:
            self.send(500, {"error": "Local database could not complete the request"})
        except OSError:
            self.send(500, {"error": "Local renderer could not complete the request"})

    do_GET = do_POST = do_DELETE = dispatch

    def projects(self):
        with database() as db:
            if self.command == "GET":
                return self.send(200, [row[0] for row in db.execute("SELECT id FROM project ORDER BY id")])
            if self.command != "POST":
                raise Problem(405, "Use GET or POST")
            project = self.body().get("id")
            if not isinstance(project, str) or not ID.fullmatch(project):
                raise Problem(400, "Use a lowercase project ID")
            if not db.execute("INSERT OR IGNORE INTO project VALUES (?)", (project,)).rowcount:
                raise Problem(409, "Project already exists")
        self.send(201, {"id": project})

    def manage(self, project, *path):
        with database() as db:
            if not db.execute("SELECT 1 FROM project WHERE id=?", (project,)).fetchone():
                raise Problem(404, "Unknown project")
            if self.command == "POST" and path == ("keys",):
                key, ident = "pj_sk_" + secrets.token_urlsafe(32), uuid.uuid4().hex
                db.execute("INSERT INTO credential VALUES (?, ?, ?)", (ident, project, digest(key)))
                db.commit()
                return self.send(201, {"id": ident, "key": key})
            if self.command == "DELETE" and len(path) == 2 and path[0] == "keys":
                result = db.execute("DELETE FROM credential WHERE project=? AND id=?", (project, path[1]))
                if not result.rowcount:
                    raise Problem(404, "Unknown key")
                db.commit()
                return self.send(200, {"revoked": path[1]})
            if self.command == "GET" and path == ("usage",):
                db.execute("DELETE FROM usage WHERE created < ?", (int(time.time()) - 604800,))
                total, passed = db.execute(
                    "SELECT COUNT(*), COALESCE(SUM(status=200),0) FROM usage WHERE project=?", (project,),
                ).fetchone()
                rows = db.execute(
                    "SELECT id,digest,status,pages,ms,created FROM usage WHERE project=? "
                    "ORDER BY created DESC LIMIT 100", (project,),
                )
                logs = [dict(zip(("id", "digest", "status", "pages", "ms", "created"), row)) for row in rows]
                return self.send(200, {"attempted": total, "succeeded": passed, "failed": total-passed, "requests": logs})
        if self.command == "POST" and len(path) == 2 and path[0] == "templates" and ID.fullmatch(path[1]):
            return self.activate(project, path[1])
        raise Problem(404, "Unknown management route")

    def activate(self, project, template_id):
        body = self.body()
        pages = None
        if set(body) == {"template", "sample"} and all(isinstance(v, dict) for v in body.values()):
            source = compact(body["template"])
            pages, _ = job(source, body["sample"], check_only=True)
            version = digest(source)
        elif set(body) == {"digest"} and isinstance(body["digest"], str):
            version = body["digest"]
        else:
            raise Problem(400, "Send template and sample objects or a previously stored digest")
        with database() as db:
            if pages is not None:
                db.execute("INSERT OR IGNORE INTO template VALUES (?, ?, ?, ?)", (project, template_id, version, source))
            result = db.execute(
                "INSERT OR REPLACE INTO active SELECT project,id,digest FROM template WHERE project=? AND id=? AND digest=?",
                (project, template_id, version),
            )
            if not result.rowcount:
                raise Problem(404, "Unknown template revision")
        self.send(200, {"digest": version, "samplePages": pages})

    def render(self, project, template_id):
        with database() as db:
            if not db.execute("SELECT 1 FROM credential WHERE project=? AND digest=?",
                              (project, digest(self.bearer()))).fetchone():
                raise Problem(401, "Project key required")
            row = db.execute("SELECT digest,source FROM active JOIN template USING(project,id,digest) "
                             "WHERE project=? AND id=?", (project, template_id)).fetchone()
        if not row:
            raise Problem(404, "Unknown template")
        version, source = row
        request = uuid.uuid4().hex
        started = time.monotonic()
        pages = None
        try:
            pages, result = job(source, self.body())
            status, media = 200, "application/pdf"
        except Problem as error:
            status, result, media = error.status, {"error": str(error)}, "application/json"
        headers = {"PressJet-Template-Digest": version, "X-Request-Id": request}
        try:
            with database() as db:
                db.execute("INSERT OR IGNORE INTO usage VALUES (?, ?, ?, ?, ?, ?, ?)",
                           (request, project, version, status, pages,
                            round((time.monotonic()-started)*1000), int(time.time())))
        except sqlite3.Error:
            headers["X-PressJet-Usage"] = "incomplete"
        self.send(status, result, media, headers)


def main():
    if len(ADMIN) < 32:
        raise SystemExit("Set PRESSJET_CONSOLE_KEY to at least 32 characters")
    os.umask(0o077)
    DB.parent.mkdir(parents=True, exist_ok=True)
    with database() as db:
        db.executescript("""
            CREATE TABLE IF NOT EXISTS project (id TEXT PRIMARY KEY);
            CREATE TABLE IF NOT EXISTS credential (
                id TEXT PRIMARY KEY, project TEXT REFERENCES project, digest TEXT UNIQUE);
            CREATE TABLE IF NOT EXISTS template (project TEXT REFERENCES project,
                id TEXT, digest TEXT, source TEXT, PRIMARY KEY(project,id,digest));
            CREATE TABLE IF NOT EXISTS active (project TEXT, id TEXT, digest TEXT,
                PRIMARY KEY(project,id), FOREIGN KEY(project,id,digest) REFERENCES template);
            CREATE TABLE IF NOT EXISTS usage (id TEXT PRIMARY KEY, project TEXT REFERENCES project,
                digest TEXT, status INTEGER, pages INTEGER, ms INTEGER, created INTEGER);
            CREATE INDEX IF NOT EXISTS usage_by_project ON usage (project,created);
        """)
    port = int(os.getenv("PRESSJET_CONSOLE_PORT", "8789"))
    server = ThreadingHTTPServer((os.getenv("PRESSJET_CONSOLE_BIND", "127.0.0.1"), port), Console)
    server.public_port = server.server_port
    print(f"http://127.0.0.1:{server.public_port}", flush=True)
    server.serve_forever()


if __name__ == "__main__":
    main()
