#!/usr/bin/env python3
"""Exercise durable render jobs against a disposable local PostgreSQL database."""
import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import hashlib
import hmac
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import re
import secrets
import subprocess
from tempfile import TemporaryDirectory
from threading import Thread
from time import monotonic, sleep
from urllib.error import HTTPError
from urllib.request import Request, urlopen


def b64(data):
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


def wait_for(query, message, timeout=16):
    until = monotonic() + timeout
    while monotonic() < until:
        value = query()
        if value:
            return value
        sleep(0.1)
    raise AssertionError(message)


@contextmanager
def api(binary, environment):
    with subprocess.Popen([binary, "serve"], env=environment, stderr=subprocess.PIPE, text=True) as process:
        try:
            while line := process.stderr.readline():
                if match := re.search(r"listening on (127\.0\.0\.1:\d+)", line):
                    yield "http://" + match[1]
                    break
            else:
                raise AssertionError("PressJet exited before the jobs API was available")
        finally:
            process.terminate()
            process.wait(timeout=15)


def request(host, path, key, value=None, token=None):
    options = {"Authorization": f"Bearer {key}"}
    data = None
    if value is not None:
        data = json.dumps(value).encode()
        options["Content-Type"] = "application/json"
    if token is not None:
        options["Idempotency-Key"] = token
    try:
        response = urlopen(Request(host + path, data, options), timeout=5)
    except HTTPError as error:
        response = error
    with response:
        body = response.read()
        if response.headers.get_content_type() in ("application/json", "application/problem+json"):
            body = json.loads(body)
        return response.status, body


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    secret = secrets.token_bytes(32)
    calls = []
    invalid_signatures = []

    class Receiver(BaseHTTPRequestHandler):
        def do_POST(self):
            body = self.rfile.read(int(self.headers["Content-Length"]))
            ts = self.headers["pressjet-webhook-timestamp"]
            signature = "v1=" + b64(hmac.digest(secret, ts.encode() + b"." + body, "sha256"))
            if not hmac.compare_digest(signature, self.headers["pressjet-webhook-signature"]):
                invalid_signatures.append(body)
                self.send_error(400)
                return
            calls.append(json.loads(body))
            self.send_response(503 if len(calls) == 1 else 204)
            self.end_headers()

        def log_message(self, *args):
            pass

    project = "qa-" + secrets.token_hex(6)
    alpha, beta = ["pj_sk_" + b64(secrets.token_bytes(32)) for _ in range(2)]
    with TemporaryDirectory(prefix="pressjet-jobs-") as temp, ThreadingHTTPServer(("127.0.0.1", 0), Receiver) as receiver:
        webhook = Thread(target=receiver.serve_forever, daemon=True)
        webhook.start()
        try:
            temp = Path(temp)
            keys = temp / "keys.json"
            keys.write_text(json.dumps({"keys": [
                {"id": name, "hash": "sha256:" + hashlib.sha256(key.encode()).hexdigest()}
                for name, key in ((project, alpha), (project + "-other", beta))
            ]}))
            webhooks = temp / "webhooks.json"
            webhooks.write_text(json.dumps({project: {
                "url": f"http://127.0.0.1:{receiver.server_port}/callback", "secret": b64(secret),
            }}))
            templates = Path(__file__).resolve().parents[1] / "docs/agents/examples"
            env = {**os.environ, "PRESSJET_PORT": "0", "PRESSJET_HOST": "127.0.0.1",
                   "PRESSJET_API_KEYS_FILE": str(keys), "PRESSJET_JOBS_WEBHOOKS_FILE": str(webhooks),
                   "PRESSJET_TEMPLATE_DIR": str(templates), "PRESSJET_WORKERS": "1",
                   "PRESSJET_ACCESS_LOG": "false", "PRESSJET_TIMEOUT_MS": "5000"}
            env.pop("PRESSJET_API_KEY", None)
            with api(args.binary.resolve(), env) as host:
                payload = {"version": 1, "html": "<h1>Asynchronous invoice</h1>"}
                assert request(host, "/v1/jobs", alpha, payload)[0] == 400
                with ThreadPoolExecutor(max_workers=2) as pool:
                    replies = list(pool.map(lambda _: request(host, "/v1/jobs", alpha, payload, "once"), range(2)))
                assert sorted(code for code, _ in replies) == [200, 202], replies
                job, second = [body for _, body in replies]
                assert job["id"] == second["id"], replies
                assert request(host, "/v1/jobs", alpha, {**payload, "html": "<p>Different</p>"}, "once")[0] == 409
                assert request(host, job["url"], beta)[0] == 404

                invoice = json.loads((templates / "invoice.data.json").read_text())
                code, template_job = request(host, "/v1/templates/invoice/jobs", beta, {"version": 1, "data": invoice}, "template")
                assert code == 202 and template_job["templateDigest"], template_job

            with api(args.binary.resolve(), env) as host:
                def done(path, key, deliver=False):
                    code, value = request(host, path, key)
                    if code == 200 and value["status"] in ("failed", "succeeded"):
                        assert value["status"] == "succeeded", value
                        if not deliver or value["webhook"] == "delivered":
                            return value
                    return None

                finished = wait_for(lambda: done(job["url"], alpha, deliver=True),
                                    "Webhook was not delivered after the restart", timeout=30)
                code, pdf = request(host, finished["pdf"], alpha)
                assert code == 200 and pdf.startswith(b"%PDF-")
                assert request(host, finished["pdf"], beta)[0] == 404
                wait_for(lambda: done(template_job["url"], beta), "Stored template render was not completed")
                assert len(calls) >= 2 and all(call == calls[0] for call in calls), calls
                assert not invalid_signatures, invalid_signatures
                code, usage = request(host, "/v1/jobs/usage", alpha)
                assert code == 200 and usage["submitted"] == usage["succeeded"] == 1, usage

                code, invalid = request(host, "/v1/jobs", beta, {"version": 1, "html": 1}, "bad")
                assert code == 202
                def failed():
                    _, value = request(host, invalid["url"], beta)
                    return value if value["status"] == "failed" else None

                rejection = wait_for(failed, "Invalid HTML did not reach a terminal state")
                assert rejection["attempts"] == 1 and rejection["pdf"] is None, rejection
            print("Concurrent idempotency, tenant separation, restart, templates, metering and signed webhook retry passed")
        finally:
            receiver.shutdown()
            webhook.join()


if __name__ == "__main__":
    main()
