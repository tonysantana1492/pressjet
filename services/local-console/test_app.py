"""Console in admin mode against a stub admin API: python3 -m unittest services/local-console/test_app.py"""
import json
import os
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import unittest
from urllib.error import HTTPError
from urllib.request import Request, urlopen

APP = Path(__file__).with_name("app.py")
CONSOLE_KEY = "c" * 40
ADMIN_TOKEN = "a" * 40
SECRET = "pj_sk_" + "s" * 43
SEEN = []


class Stub(BaseHTTPRequestHandler):
    def log_message(self, *_args):
        pass

    def reply(self, status, value):
        data = json.dumps(value).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def handle_any(self):
        length = int(self.headers.get("Content-Length") or 0)
        body = json.loads(self.rfile.read(length)) if length else None
        SEEN.append((self.command, self.path, self.headers.get("Authorization"), body))
        path = self.path.split("?")[0]
        if path.startswith("/admin/") and self.headers.get("Authorization") != f"Bearer {ADMIN_TOKEN}":
            return self.reply(401, {"code": "unauthorized"})
        if path == "/admin/v1/projects" and self.command == "GET":
            return self.reply(200, {"projects": [{"id": "prj_1", "org": "org_1", "name": "Billing", "createdAt": "2026-12-01T00:00:00Z"}], "next": None})
        if path == "/admin/v1/keys" and self.command == "POST":
            return self.reply(201, {"id": "key_1", "project": body["project"], "name": "ci", "kind": "secret", "secret": SECRET})
        if path == "/admin/v1/keys" and self.command == "GET":
            return self.reply(200, {"keys": [{"id": "key_1", "name": "ci", "kind": "secret", "revokedAt": None}], "next": None})
        if path.startswith("/admin/v1/projects/prj_1/templates/invoice") and self.command == "PUT":
            if body.get("broken"):
                return self.reply(422, {"code": "invalid_template", "status": 422, "detail": "/root/1: unknown node \"bogus\""})
            return self.reply(201, {"revision": 2, "digest": "d" * 64, "active": "activate=true" in self.path})
        if path.endswith("/activate"):
            return self.reply(200, {"revision": 1, "active": True})
        if path == "/admin/v1/projects/prj_1/usage":
            day = lambda d, **ops: {"day": d, "byOperation": {k: {"operations": v, "pages": v, "bytes": v * 10} for k, v in ops.items()}}
            return self.reply(200, {"project": "prj_1", "from": "2026-12-01", "to": "2026-12-02", "totals": {"operations": 10, "pages": 10, "bytes": 100},
                                    "days": [day("2026-12-01", generate=3, html=4), day("2026-12-02", generate=3)]})
        if path == "/v1/documents":
            return self.reply(200, {"documents": [], "next": None, "seenKey": self.headers.get("Authorization")})
        self.reply(404, {"code": "not_found"})

    do_GET = do_POST = do_PUT = do_DELETE = handle_any


class ConsoleTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.stub = ThreadingHTTPServer(("127.0.0.1", 0), Stub)
        threading.Thread(target=cls.stub.serve_forever, daemon=True).start()
        cls.folder = tempfile.TemporaryDirectory()
        token = Path(cls.folder.name, "admin-token")
        token.write_text(ADMIN_TOKEN + "\n")
        env = {**os.environ, "PRESSJET_CONSOLE_KEY": CONSOLE_KEY, "PRESSJET_CONSOLE_PORT": "0",
               "PRESSJET_ADMIN_URL": f"http://127.0.0.1:{cls.stub.server_port}", "PRESSJET_ADMIN_TOKEN_FILE": str(token),
               "PRESSJET_CONSOLE_DB": str(Path(cls.folder.name, "unused.sqlite3"))}
        cls.process = subprocess.Popen([sys.executable, str(APP)], env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        cls.origin = cls.process.stdout.readline().strip()
        assert cls.origin.startswith("http://"), cls.process.stderr.read()

    @classmethod
    def tearDownClass(cls):
        cls.process.terminate()
        cls.process.wait(timeout=10)
        cls.stub.shutdown()
        cls.folder.cleanup()

    def call(self, method, path, body=None, key=CONSOLE_KEY, headers=None):
        request = Request(self.origin + path, None if body is None else json.dumps(body).encode(), method=method,
                          headers={"Content-Type": "application/json", **({"Authorization": f"Bearer {key}"} if key else {}), **(headers or {})})
        try:
            with urlopen(request, timeout=20) as response:
                return response.status, response.read()
        except HTTPError as error:
            return error.code, error.read()

    def test_the_page_never_holds_the_admin_token(self):
        status, page = self.call("GET", "/", key=None)
        self.assertEqual(status, 200)
        self.assertNotIn(ADMIN_TOKEN.encode(), page)
        self.assertNotIn(b"innerHTML", page)

    def test_the_console_key_is_required(self):
        self.assertEqual(self.call("GET", "/admin/projects", key=None)[0], 401)
        self.assertEqual(self.call("GET", "/admin/projects", key="x" * 40)[0], 401)

    def test_lists_projects_with_the_admin_token_added_server_side(self):
        status, body = self.call("GET", "/admin/projects")
        self.assertEqual(status, 200)
        self.assertEqual(json.loads(body)["projects"][0]["id"], "prj_1")
        self.assertIn(("GET", "/admin/v1/projects", f"Bearer {ADMIN_TOKEN}", None), SEEN)

    def test_a_key_secret_is_shown_once_and_never_kept(self):
        status, body = self.call("POST", "/admin/keys", {"project": "prj_1", "name": "ci"})
        self.assertEqual((status, json.loads(body)["secret"]), (201, SECRET))
        status, listing = self.call("GET", "/admin/keys?project=prj_1")
        self.assertEqual(status, 200)
        self.assertNotIn(SECRET.encode(), listing)
        for path in Path(self.folder.name).rglob("*"):
            if path.is_file():
                self.assertNotIn(SECRET.encode(), path.read_bytes())

    def test_an_invalid_template_shows_the_servers_diagnostic(self):
        status, body = self.call("PUT", "/admin/projects/prj_1/templates/invoice?activate=true", {"broken": True})
        self.assertEqual(status, 422)
        problem = json.loads(body)
        self.assertEqual(problem["code"], "invalid_template")
        self.assertIn("unknown node", problem["detail"])
        status, _ = self.call("PUT", "/admin/projects/prj_1/templates/invoice?activate=true", {"root": []})
        self.assertEqual(status, 201)

    def test_usage_sums_operations_per_day(self):
        status, body = self.call("GET", "/admin/projects/prj_1/usage?from=2026-12-01&to=2026-12-02")
        self.assertEqual(status, 200)
        days = {row["day"]: row["operations"] for row in json.loads(body)["perDay"]}
        self.assertEqual(days, {"2026-12-01": 7, "2026-12-02": 3})

    def test_only_listed_admin_routes_and_queries_pass(self):
        self.assertEqual(self.call("GET", "/admin/plans/../keys")[0], 404)
        self.assertEqual(self.call("DELETE", "/admin/projects")[0], 405)
        self.call("GET", "/admin/projects?org=org_1&evil=1")
        self.assertEqual(SEEN[-1][1], "/admin/v1/projects?org=org_1")

    def test_a_project_key_is_forwarded_for_documents_and_not_the_admin_token(self):
        status, body = self.call("GET", "/key/documents", headers={"X-Project-Key": SECRET})
        self.assertEqual(status, 200)
        self.assertEqual(json.loads(body)["seenKey"], f"Bearer {SECRET}")
        self.assertEqual(self.call("GET", "/key/documents")[0], 400)

    def test_oversized_bodies_are_refused(self):
        request = Request(self.origin + "/admin/keys", b"{}", method="POST", headers={
            "Content-Type": "application/json", "Authorization": f"Bearer {CONSOLE_KEY}", "Content-Length": str(2 << 20)})
        with self.assertRaises(HTTPError) as caught:
            urlopen(request, timeout=20)
        self.assertEqual(caught.exception.code, 413)


if __name__ == "__main__":
    unittest.main()
