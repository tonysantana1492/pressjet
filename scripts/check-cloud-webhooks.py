#!/usr/bin/env python3
"""Observe the Cloud webhook outbox with a disposable HTTP receiver."""

import argparse
import base64
from contextlib import contextmanager
from hashlib import sha256
import hmac
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import runpy
import shutil
import tempfile
from threading import Lock, Thread
import time


ROOT = Path(__file__).resolve().parents[1]
CLOUD = runpy.run_path(str(ROOT / "scripts/check-cloud-signing.py"))
call = CLOUD["call"]
process = CLOUD["process"]
RECEIVER_KEY = b"a" * 32
INITIAL_KEY = b"b" * 32
ROTATED_KEY = b"c" * 32


class Receiver(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_POST(self):
        incoming = self.rfile.read(int(self.headers["Content-Length"]))
        signature = self.headers["PressJet-Webhook-Signature"]
        timestamp = self.headers["PressJet-Webhook-Timestamp"]
        payload = json.loads(incoming)
        options = [RECEIVER_KEY] if self.path == "/healthy" else [INITIAL_KEY, ROTATED_KEY]
        matched = []
        for key in options:
            digest = hmac.new(key, f"{timestamp}.".encode() + incoming, sha256).digest()
            expected = "v1=" + base64.urlsafe_b64encode(digest).decode().rstrip("=")
            if hmac.compare_digest(signature, expected):
                matched.append(key)
        with self.server.lock:
            record = (self.path, incoming, payload, matched, int(timestamp))
            existing = [item for item in self.server.received
                        if item[0] == self.path and item[2]["id"] == payload["id"]]
            self.server.received.append(record)
            interrupted = payload["type"] == "envelope.sent" and (
                (self.path == "/retry" and not existing)
                or (self.path == "/manual" and not self.server.manual_ready)
            )
        self.send_response(503 if interrupted else 204)
        self.end_headers()


@contextmanager
def receiver():
    with ThreadingHTTPServer(("127.0.0.1", 0), Receiver) as server:
        server.received = []
        server.lock = Lock()
        server.manual_ready = False
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield server
        finally:
            server.shutdown()
            thread.join()


def wait_for(condition, timeout=15):
    expires = time.monotonic() + timeout
    while time.monotonic() < expires:
        result = condition()
        if result:
            return result
        # Delivery retries span tens of seconds. Keep status polling below the API's request limit.
        time.sleep(.5)
    raise AssertionError("Expected webhook status was not reached.")


def configuration(out, project, port, key):
    path = out / "webhooks.json"
    path.write_text(json.dumps({project: {
        "healthy": {"url": f"http://127.0.0.1:{port}/healthy",
                    "secret": base64.urlsafe_b64encode(RECEIVER_KEY).decode().rstrip("=")},
        "retry": {"url": f"http://127.0.0.1:{port}/retry",
                  "secret": base64.urlsafe_b64encode(key).decode().rstrip("=")},
        "manual": {"url": f"http://127.0.0.1:{port}/manual",
                   "secret": base64.urlsafe_b64encode(key).decode().rstrip("=")},
    }}))
    return path


def run(binary, db, out):
    (out / "templates").mkdir()
    shutil.copyfile(ROOT / "examples/signing/servicio.template.json", out / "templates/servicio.template.json")
    env, sender, other = CLOUD["environment"](out, db)
    grant = json.loads(env["PRESSJET_SIGNING_PROJECTS"])["first"]
    certificate = CLOUD["identity"](out)
    worker = env | {"PRESSJET_SIGNING_P12_BASE64": certificate, "PRESSJET_SIGNING_P12_PASSPHRASE": "local-fixture"}
    with receiver() as target:
        config = configuration(out, grant["project"], target.server_port, INITIAL_KEY)
        env["PRESSJET_SIGNING_WEBHOOKS_FILE"] = str(config)
        with process(binary, "serve", env, out) as url:
            path, _, originals = CLOUD["make_envelope"](url, sender, other)

            def interrupted():
                rows = call(url, sender, "GET", path + "/webhook-deliveries")["deliveries"]
                row = next((row for row in rows if row["targetId"] == "retry" and row["attempts"] == 1), None)
                with target.lock:
                    arrived = any(record[0] == "/retry" for record in target.received)
                return row if arrived else None

            first = wait_for(interrupted)
            call(url, other, "GET", path + "/webhook-deliveries", expected=404)
        configuration(out, grant["project"], target.server_port, ROTATED_KEY)
        with process(binary, "serve", env, out) as url:
            deliver = path + "/webhook-deliveries"

            def retried():
                rows = call(url, sender, "GET", deliver)["deliveries"]
                return next((row for row in rows if row["targetId"] == "retry" and row["status"] == "delivered"), None)

            final = wait_for(retried, timeout=30)
            assert final["eventId"] == first["eventId"] and final["attempts"] == 2
            call(url, sender, "POST", f"{deliver}/{first['eventId']}/retry/retry", expected=409)
            call(url, other, "POST", f"{deliver}/{first['eventId']}/retry/retry", expected=404)
            assert not call(url, sender, "GET", f"{deliver}?after={first['eventId']}:retry")["deliveries"]
            tokens, receipts = CLOUD["accept"](url, sender, path, originals)
            with process(binary, "worker", worker, out):
                CLOUD["check_artifacts"](url, sender, path, tokens, receipts, originals, out)

                def published():
                    rows = call(url, sender, "GET", deliver)["deliveries"]
                    return len([row for row in rows if row["type"] == "envelope.published"
                                and row["status"] == "delivered"]) == 3

                wait_for(published)

            def manual_delivery(expected_status, expected_attempts):
                rows = call(url, sender, "GET", deliver)["deliveries"]
                return next((row for row in rows if row["eventId"] == first["eventId"]
                             and row["targetId"] == "manual" and row["status"] == expected_status
                             and row["attempts"] == expected_attempts), None)

            wait_for(lambda: manual_delivery("failed", 5), timeout=75)
            with target.lock:
                target.manual_ready = True
            requeued = call(url, sender, "POST", f"{deliver}/{first['eventId']}/manual/retry")
            assert requeued["status"] == "pending"
            wait_for(lambda: manual_delivery("delivered", 1))
        with target.lock:
            received = list(target.received)
        retried = [record for record in received if record[0] == "/retry" and record[2]["id"] == first["eventId"]]
        assert len(retried) == 2
        assert retried[0][1] == retried[1][1]
        assert retried[0][3] == [INITIAL_KEY] and retried[1][3] == [ROTATED_KEY]
        assert all(record[3] and abs(int(time.time()) - record[4]) < 120 for record in received)
        assert all(set(record[2]) == {"type", "id", "envelopeId", "occurredAt", "url"} for record in received)
    print("Verified signed Cloud webhooks, stable retries after restart, rotation, isolation, publication and manual retry.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    db = os.environ["PRESSJET_SIGNING_DATABASE_URL"]
    if args.output:
        args.output.mkdir()
        run(args.binary.resolve(), db, args.output.resolve())
    else:
        with tempfile.TemporaryDirectory(prefix="pressjet-webhooks-") as out:
            run(args.binary.resolve(), db, Path(out))


if __name__ == "__main__":
    main()
