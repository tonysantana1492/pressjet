#!/usr/bin/env python3
"""Verify durable, organization-scoped usage export with a local Metronome fixture."""
import argparse
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import runpy
import tempfile
import threading
import time

TEAM = runpy.run_path(str(Path(__file__).with_name("check-cloud-team.py")))
CLOUD = TEAM["CLOUD"]
call, process = TEAM["call"], TEAM["process"]
USAGE = "/cloud/v1/organization/usage"
CUSTOMER = "3c1174f9-d358-46df-a1bd-2b85b695c52e"
TOKEN = "local-metering-fixture"


class Ingest(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_POST(self):
        assert self.path == "/v1/ingest"
        assert self.headers["Authorization"] == "Bearer " + TOKEN
        assert self.headers["Content-Type"] == "application/json"
        events = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        assert isinstance(events, list) and 0 < len(events) <= 100
        assert {event["customer_id"] for event in events} == {CUSTOMER}
        with self.server.lock:
            for event in events:
                self.server.requests.append(event)
                if self.server.status in (200, 503):
                    self.server.accepted.setdefault(event["transaction_id"], event)
            status = self.server.status
        self.send_response(status)
        self.end_headers()


@contextmanager
def collector():
    with ThreadingHTTPServer(("127.0.0.1", 0), Ingest) as server:
        server.status = 503
        server.requests, server.accepted = [], {}
        server.lock = threading.Lock()
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield server
        finally:
            server.shutdown()
            thread.join()


def contents(url, key, documents):
    template = call(url, key, "GET", "/cloud/v1/templates")[0]
    prepared = [
        CLOUD["send"](url, key, "/cloud/v1/documents:render", {
            "templateId": template["id"], "templateSha256": template["sha256"],
            "data": {"clausulas": f"Metered agreement {index}."},
        }, f"metered-render-{index}")
        for index in range(documents)
    ]
    return {
        "documents": [CLOUD["reference"](doc) for doc in prepared],
        "recipients": [
            {"role": "cliente", "kind": "signer", "stage": 1, "email": "client@example.test"},
            {"role": "empresa", "kind": "signer", "stage": 2, "email": "company@example.test"},
        ],
    }


def entries(url, key):
    return {record["envelopeId"]: record for record in call(url, key, "GET", USAGE)["entries"]}


def await_delivery(url, key, envelope, status, http_status=None):
    for _ in range(150):
        row = entries(url, key)[envelope]
        delivery = row["metering"]
        if delivery["status"] == status and (http_status is None or delivery["httpStatus"] == http_status):
            return row, delivery
        time.sleep(.1)
    raise AssertionError(f"Usage delivery did not reach {status}: {delivery}")


def run(binary, database, out):
    env, owner, other, automation, grants = TEAM["fixture"](out, database)
    grants["second"]["organizationAdmin"] = True
    env["PRESSJET_SIGNING_PROJECTS"] = json.dumps(grants)
    with process(binary, "serve", env, out) as url:
        assert not call(url, owner, "GET", "/cloud/v1/organization")["meteringEnabled"]
        documents = contents(url, owner, 2)
        historical = CLOUD["send"](url, owner, TEAM["ENVELOPES"], documents, "before-metering")["envelopeId"]
        assert "metering" not in entries(url, owner)[historical]
        call(url, owner, "POST", f"{USAGE}/{historical}/retry", expected=503)

    with collector() as meter:
        config = out / "metronome.json"
        config.write_text(json.dumps({
            "environment": "fixture-tenant", "customers": {grants["first"]["project"]: CUSTOMER},
            "testIngestUrl": f"http://127.0.0.1:{meter.server_port}/v1/ingest",
        }))
        active = env | {"PRESSJET_CLOUD_METRONOME_FILE": str(config),
                        "PRESSJET_CLOUD_METRONOME_TOKEN": TOKEN, "PRESSJET_CLOUD_STRIPE_MODE": "test"}

        with process(binary, "serve", active, out) as url:
            assert call(url, owner, "GET", "/cloud/v1/organization")["meteringEnabled"]
            assert not call(url, other, "GET", "/cloud/v1/organization")["meteringEnabled"]
            sent = CLOUD["send"](url, owner, TEAM["ENVELOPES"], documents, "metered-send")
            repeat = CLOUD["send"](url, owner, TEAM["ENVELOPES"], documents, "metered-send")
            envelope = sent["envelopeId"]
            assert repeat == sent
            row, pending = await_delivery(url, owner, envelope, "pending", 503)
            assert pending["attempts"] == 1 and not pending["retryable"]
            assert row["documentsSent"] == 2 and "metering" not in entries(url, owner)[historical]

        with meter.lock:
            meter.status = 200
        with process(binary, "serve", active, out) as url:
            _, accepted = await_delivery(url, owner, envelope, "accepted", 200)
            assert accepted["attempts"] == 2 and accepted["acceptedAt"]
            assert list(meter.accepted) == [f"pressjet-envelope-{envelope}"]
            assert meter.requests == [meter.requests[0]] * 2
            assert meter.requests[0] == {
                "transaction_id": f"pressjet-envelope-{envelope}", "customer_id": CUSTOMER,
                "timestamp": row["occurredAt"], "event_type": "pressjet_documents_sent",
                "properties": {"document_count": "2"},
            }

            unmetered = CLOUD["send"](url, other, TEAM["ENVELOPES"], contents(url, other, 1), "other-send")
            assert "metering" not in entries(url, other)[unmetered["envelopeId"]]
            assert envelope not in entries(url, other)
            call(url, owner, "POST", f"{USAGE}/{envelope}/retry", expected=409)
            call(url, other, "POST", f"{USAGE}/{envelope}/retry", expected=404)
            call(url, automation, "POST", f"{USAGE}/{envelope}/retry", expected=403)

            with meter.lock:
                meter.status = 400
            rejected = CLOUD["send"](url, owner, TEAM["ENVELOPES"], documents, "rejected-send")["envelopeId"]
            _, failure = await_delivery(url, owner, rejected, "rejected", 400)
            assert failure["attempts"] == 1 and failure["retryable"]
            with meter.lock:
                meter.status = 200
            retry = call(url, owner, "POST", f"{USAGE}/{rejected}/retry", expected=200)
            assert retry["status"] == "pending"
            _, settled = await_delivery(url, owner, rejected, "accepted", 200)
            assert settled["attempts"] == 2 and len(meter.accepted) == 2
            assert meter.requests[-2] == meter.requests[-1]
            assert len(entries(url, owner)) == 3

    print("Verified opt-in document metering, stable retries across restart, and isolated usage delivery.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="pressjet-metering-") as out:
        run(args.binary.resolve(), os.environ["PRESSJET_SIGNING_DATABASE_URL"], Path(out))
