"""Run the PressJet console locally with the standard Python library."""
from contextlib import contextmanager
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import ipaddress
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
import urllib.error
import urllib.parse
import urllib.request
import uuid

DB = Path(os.getenv("PRESSJET_CONSOLE_DB", "console.sqlite3"))
ADMIN = os.getenv("PRESSJET_CONSOLE_KEY", "")
CLI = os.getenv("PRESSJET_BINARY", "pressjet")
ID = re.compile(r"[a-z0-9][a-z0-9-]{0,63}")
WORKERS = threading.BoundedSemaphore(2)
LIMIT = 1024 * 1024
# Admin mode: the console is a server-side proxy, so the admin token never reaches the browser.
ADMIN_URL = os.getenv("PRESSJET_ADMIN_URL", "").rstrip("/")
ADMIN_TOKEN_FILE = os.getenv("PRESSJET_ADMIN_TOKEN_FILE", "")
ADMIN_TOKEN = ""
UPSTREAM_LIMIT = 24 * 1024 * 1024
SEGMENT = r"[A-Za-z0-9_-]{1,80}"
# (method, console path after /admin/, upstream path, query names that are forwarded)
ADMIN_ROUTES = [
    ("GET", "orgs", "orgs", ("limit", "after")),
    ("POST", "orgs", "orgs", ()),
    ("GET", "projects", "projects", ("org", "limit", "after")),
    ("POST", "projects", "projects", ()),
    ("GET", "keys", "keys", ("project", "limit", "after")),
    ("POST", "keys", "keys", ()),
    ("DELETE", f"keys/({SEGMENT})", "keys/{}", ()),
    ("GET", f"projects/({SEGMENT})/templates", "projects/{}/templates", ("limit", "after")),
    ("GET", f"projects/({SEGMENT})/templates/({SEGMENT})", "projects/{}/templates/{}", ("revision",)),
    ("PUT", f"projects/({SEGMENT})/templates/({SEGMENT})", "projects/{}/templates/{}", ("activate",)),
    ("POST", f"projects/({SEGMENT})/templates/({SEGMENT})/activate", "projects/{}/templates/{}/activate", ()),
    ("POST", f"projects/({SEGMENT})/templates/preview", "projects/{}/templates/preview", ()),
    ("GET", f"projects/({SEGMENT})/usage", "projects/{}/usage", ("from", "to")),
]
QUERY_VALUE = re.compile(r"[A-Za-z0-9_.:-]{1,200}")
# Seconds a connected client may stay silent before the console drops it.
CLIENT_TIMEOUT = float(os.getenv("PRESSJET_CONSOLE_CLIENT_TIMEOUT", "30"))
# Hosts a plain http admin URL may name: the admin token never leaves this machine on the way there.
LOCAL_HOSTS = {"localhost", "host.docker.internal"}


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *_args, **_kwargs):
        return None


OPENER = urllib.request.build_opener(NoRedirect)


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


def upstream(method, path, *, token, body=None):
    """One bounded call to the Pressjet server; returns (status, bytes, content type)."""
    data = None if body is None else compact(body).encode()
    headers = {"Authorization": f"Bearer {token}"}
    if data is not None or method in ("POST", "PUT"):
        headers["Content-Type"] = "application/json"
        data = data or b""
    request = urllib.request.Request(ADMIN_URL + path, data, headers, method=method)
    try:
        response = OPENER.open(request, timeout=30)
    except urllib.error.HTTPError as error:
        response = error
    except (urllib.error.URLError, OSError) as error:
        raise Problem(502, "The Pressjet server could not be reached") from error
    with response:
        try:
            content = response.read(UPSTREAM_LIMIT + 1)
        except OSError as error:
            raise Problem(502, "The Pressjet server stopped answering") from error
        if len(content) > UPSTREAM_LIMIT:
            raise Problem(502, "The Pressjet server answered with too much data")
        return response.status, content, response.headers.get_content_type()


def usage_per_day(report):
    """Sum every operation of each day, so the console shows one row per day."""
    days = []
    for day in report.get("days", []):
        total = {"operations": 0, "pages": 0, "bytes": 0}
        for counts in day.get("byOperation", {}).values():
            for name in total:
                total[name] += int(counts.get(name, 0))
        days.append({"day": day.get("day"), **total})
    return days


def admin_url_problem(url):
    """Why an admin URL is refused, or None. The admin token travels in every request to it."""
    try:
        parts = urllib.parse.urlsplit(url)
        host = parts.hostname
        parts.port
    except ValueError:
        return "PRESSJET_ADMIN_URL is not a valid URL"
    if parts.scheme not in ("http", "https") or not parts.netloc or not host:
        return "PRESSJET_ADMIN_URL must be an http or https URL with a host, such as https://pressjet.example.com"
    if parts.username or parts.password or parts.query or parts.fragment:
        return "PRESSJET_ADMIN_URL must not hold credentials, a query or a fragment"
    if parts.scheme == "http":
        try:
            local = ipaddress.ip_address(host).is_loopback
        except ValueError:
            local = host.lower() in LOCAL_HOSTS
        if not local:
            return "PRESSJET_ADMIN_URL must be https unless it names this machine: the admin token would travel in clear"
    return None


class Console(BaseHTTPRequestHandler):
    timeout = CLIENT_TIMEOUT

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
                page = "admin.html" if ADMIN_TOKEN else "index.html"
                return self.send(200, Path(__file__).with_name(page).read_bytes(), "text/html; charset=utf-8")
            if ADMIN_TOKEN:
                return self.admin_mode()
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
        except TimeoutError:
            # A client that stalled: nothing more is read from it or written to it.
            self.close_connection = True
        except sqlite3.Error:
            self.send(500, {"error": "Local database could not complete the request"})
        except OSError:
            self.send(500, {"error": "Local renderer could not complete the request"})

    do_GET = do_POST = do_PUT = do_DELETE = dispatch

    def admin_mode(self):
        if not secrets.compare_digest(self.bearer().encode(), ADMIN.encode()):
            raise Problem(401, "Console key required")
        url = urllib.parse.urlsplit(self.path)
        path, query = url.path, urllib.parse.parse_qs(url.query, keep_blank_values=True)
        if path.startswith("/key/"):
            return self.project_key_route(path[5:], query)
        if not path.startswith("/admin/"):
            raise Problem(404, "Unknown route")
        known = False
        for method, pattern, target, names in ADMIN_ROUTES:
            match = re.fullmatch(pattern, path[7:])
            if not match:
                continue
            known = True
            if method != self.command:
                continue
            pairs = []
            for name in names:
                for value in query.get(name, [])[:1]:
                    if not QUERY_VALUE.fullmatch(value):
                        raise Problem(400, f"Invalid {name}")
                    pairs.append((name, value))
            upstream_path = "/admin/v1/" + target.format(*match.groups()) + ("?" + urllib.parse.urlencode(pairs) if pairs else "")
            body = self.body() if method in ("POST", "PUT") else None
            status, content, kind = upstream(method, upstream_path, token=ADMIN_TOKEN, body=body)
            return self.pass_through(status, content, kind, path)
        raise Problem(405 if known else 404, "Unknown route")

    def pass_through(self, status, content, kind, path=""):
        if 200 <= status < 300 and not content.strip():
            # 204 and other empty successes (a revoked key) have no JSON to relay.
            return self.send(200, {})
        if kind not in ("application/json", "application/problem+json"):
            return self.send(502 if status < 400 else status, {"error": "The Pressjet server did not answer with JSON"})
        try:
            answer = json.loads(content) if content else {}
            if status == 200 and path.endswith("/usage"):
                answer["perDay"] = usage_per_day(answer)
        except (ValueError, TypeError, AttributeError, RecursionError) as error:
            raise Problem(502, "The Pressjet server answered with an unexpected shape") from error
        self.send(status, answer)

    def project_key(self):
        key = self.headers.get("X-Project-Key", "")
        if not re.fullmatch(r"pj_[a-z]{2}_[A-Za-z0-9_-]{20,80}", key):
            raise Problem(400, "Paste a project key (pj_sk_...) first")
        return key

    def project_key_route(self, path, query):
        key = self.project_key()
        if self.command == "GET" and path == "documents":
            pairs = []
            for name in ("limit", "after"):
                for value in query.get(name, [])[:1]:
                    if not QUERY_VALUE.fullmatch(value):
                        raise Problem(400, f"Invalid {name}")
                    pairs.append((name, value))
            status, content, kind = upstream("GET", "/v1/documents" + ("?" + urllib.parse.urlencode(pairs) if pairs else ""), token=key)
            return self.pass_through(status, content, kind)
        if self.command == "GET" and re.fullmatch(r"batches/bat_[0-9a-f]{32}", path):
            status, content, kind = upstream("GET", "/v1/" + path, token=key)
            return self.pass_through(status, content, kind)
        raise Problem(404, "Unknown route")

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
    global ADMIN_TOKEN
    if len(ADMIN) < 32:
        raise SystemExit("Set PRESSJET_CONSOLE_KEY to at least 32 characters")
    os.umask(0o077)
    if bool(ADMIN_URL) != bool(ADMIN_TOKEN_FILE):
        raise SystemExit("Set both PRESSJET_ADMIN_URL and PRESSJET_ADMIN_TOKEN_FILE, or neither")
    if ADMIN_URL:
        if problem := admin_url_problem(ADMIN_URL):
            raise SystemExit(problem)
        with open(ADMIN_TOKEN_FILE, "rb") as handle:
            ADMIN_TOKEN = handle.read(1025).decode().strip()
        if not 32 <= len(ADMIN_TOKEN) <= 1024:
            raise SystemExit("The admin token file must hold 32 to 1024 characters")
        return serve()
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
    serve()


def serve():
    port = int(os.getenv("PRESSJET_CONSOLE_PORT", "8789"))
    server = ThreadingHTTPServer((os.getenv("PRESSJET_CONSOLE_BIND", "127.0.0.1"), port), Console)
    server.public_port = server.server_port
    print(f"http://127.0.0.1:{server.public_port}", flush=True)
    server.serve_forever()


if __name__ == "__main__":
    main()
