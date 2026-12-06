"""Console in admin mode against a stub admin API: python3 -m unittest services/local-console/test_app.py"""
import json
import os
import socket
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

    def empty(self, status):
        self.send_response(status)
        self.send_header("Content-Length", "0")
        self.end_headers()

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
        if path == "/admin/v1/keys/key_1" and self.command == "DELETE":
            return self.empty(204)
        if path == "/admin/v1/keys/key_odd" and self.command == "DELETE":
            return self.empty(200)
        if path == "/admin/v1/projects/prj_1/templates/preview" and self.command == "POST":
            if body.get("template", {}).get("broken"):
                return self.reply(422, {"code": "invalid_template", "status": 422, "detail": "/root/1: unknown node \"bogus\""})
            return self.reply(200, {"totalPages": 1, "pages": [{"pageNumber": 1, "width": 1, "height": 1, "dataUrl": "data:image/png;base64,AAAA"}], "pdfBase64": "JVBERg=="})
        if path == "/admin/v1/projects/prj_odd/usage":
            return self.reply(200, {"days": [{"day": "2026-12-01", "byOperation": 5}]})
        if path == "/admin/v1/projects/prj_list/usage":
            return self.reply(200, ["not", "an", "object"])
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
               "PRESSJET_ADMIN_URL": f"http://127.0.0.1:{cls.stub.server_port}", "PRESSJET_ADMIN_TOKEN_FILE": str(token), "PRESSJET_CONSOLE_CLIENT_TIMEOUT": "1",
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

    def test_revoking_a_key_answers_although_the_server_sends_no_body(self):
        status, body = self.call("DELETE", "/admin/keys/key_1")
        self.assertEqual((status, json.loads(body)), (200, {}))
        status, body = self.call("DELETE", "/admin/keys/key_odd")
        self.assertEqual((status, json.loads(body)), (200, {}))
        self.assertIn(("DELETE", "/admin/v1/keys/key_1", f"Bearer {ADMIN_TOKEN}", None), SEEN)

    def test_a_draft_previews_through_the_admin_route_and_stores_nothing(self):
        draft = {"template": {"root": []}, "data": {"n": 1}, "options": {"scale": 1, "maximumPages": 4}}
        status, body = self.call("POST", "/admin/projects/prj_1/templates/preview", draft)
        self.assertEqual(status, 200)
        self.assertEqual(json.loads(body)["pages"][0]["dataUrl"][:22], "data:image/png;base64,")
        self.assertEqual(SEEN[-1], ("POST", "/admin/v1/projects/prj_1/templates/preview", f"Bearer {ADMIN_TOKEN}", draft))
        self.assertFalse([entry for entry in SEEN if entry[0] == "PUT" and "preview" in entry[1]])
        status, body = self.call("POST", "/admin/projects/prj_1/templates/preview", {**draft, "template": {"broken": True}})
        problem = json.loads(body)
        self.assertEqual((status, problem["code"]), (422, "invalid_template"))
        self.assertIn("unknown node", problem["detail"])

    def test_the_old_scratch_preview_is_gone(self):
        status, _ = self.call("POST", "/key/preview", {"project": "prj_1", "template": {}, "sample": {}}, headers={"X-Project-Key": SECRET})
        self.assertEqual(status, 404)
        self.assertFalse([entry for entry in SEEN if "preview-draft" in entry[1]])

    def test_an_unexpected_server_shape_is_a_502_with_json(self):
        for project in ("prj_odd", "prj_list"):
            status, body = self.call("GET", f"/admin/projects/{project}/usage")
            self.assertEqual(status, 502, project)
            self.assertIn("error", json.loads(body))

    def test_document_listing_refuses_a_bad_limit_or_cursor(self):
        for query in ("limit=1;2", "after=" + "x" * 300, "after=a%20b"):
            status, body = self.call("GET", "/key/documents?" + query, headers={"X-Project-Key": SECRET})
            self.assertEqual(status, 400, query)
            self.assertIn("error", json.loads(body))
        status, _ = self.call("GET", "/key/documents?limit=5&after=doc_1", headers={"X-Project-Key": SECRET})
        self.assertEqual(status, 200)
        self.assertEqual(SEEN[-1][1], "/v1/documents?limit=5&after=doc_1")

    def test_a_client_that_stalls_is_dropped(self):
        host, port = self.origin[len("http://"):].split(":")
        with socket.create_connection((host, int(port)), timeout=10) as client:
            client.sendall((f"POST /admin/keys HTTP/1.1\r\nHost: {host}:{port}\r\nContent-Type: application/json\r\n"
                            f"Authorization: Bearer {CONSOLE_KEY}\r\nContent-Length: 100\r\n\r\n{{\"pro").encode())
            self.assertEqual(client.recv(1024), b"", "the console closes the connection when the body never arrives")

    def test_oversized_bodies_are_refused(self):
        request = Request(self.origin + "/admin/keys", b"{}", method="POST", headers={
            "Content-Type": "application/json", "Authorization": f"Bearer {CONSOLE_KEY}", "Content-Length": str(2 << 20)})
        with self.assertRaises(HTTPError) as caught:
            urlopen(request, timeout=20)
        self.assertEqual(caught.exception.code, 413)


class AdminUrlTest(unittest.TestCase):
    def refused(self, url):
        token = tempfile.NamedTemporaryFile("w", suffix=".token")
        token.write(ADMIN_TOKEN)
        token.flush()
        env = {**os.environ, "PRESSJET_CONSOLE_KEY": CONSOLE_KEY, "PRESSJET_CONSOLE_PORT": "0",
               "PRESSJET_ADMIN_URL": url, "PRESSJET_ADMIN_TOKEN_FILE": token.name}
        try:
            process = subprocess.run([sys.executable, str(APP)], env=env, capture_output=True, text=True, timeout=2)
        except subprocess.TimeoutExpired:
            return None
        finally:
            token.close()
        return process.stderr if process.returncode else None

    def test_the_admin_url_needs_a_host_and_clear_http_stays_on_this_machine(self):
        for url in ("pressjet.example.com", "http://", "https:///x", "ftp://localhost", "http://pressjet.example.com",
                    "http://10.0.0.5:8080", "http://user:pw@127.0.0.1:1", "http://127.0.0.1:99999"):
            self.assertIsNotNone(self.refused(url), url)
        self.assertIn("clear", self.refused("http://pressjet.example.com"))
        for url in ("http://127.0.0.1:1", "http://localhost:1", "http://[::1]:1", "http://host.docker.internal:8080", "https://pressjet.example.com"):
            self.assertIsNone(self.refused(url), url)


if __name__ == "__main__":
    unittest.main()
