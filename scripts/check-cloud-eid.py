#!/usr/bin/env python3
"""Verify hosted recipient identity with a local eID Easy protocol fixture."""
import argparse
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import hashlib
import json
import os
from pathlib import Path
import re
import runpy
import socket
import tempfile
from threading import Thread
from urllib.parse import parse_qs, urlencode, urlsplit

SCRIPTS = Path(__file__).resolve().parent
CLOUD = runpy.run_path(str(SCRIPTS / "check-cloud-signing.py"))
TEAM = runpy.run_path(str(SCRIPTS / "check-cloud-team.py"))
SQL = runpy.run_path(str(SCRIPTS / "check-pilot-scenarios.py"))["make_sql"]
call, process, send = (CLOUD[name] for name in ("call", "process", "send"))
BASE = "/cloud/v1"
INVITE = BASE + "/invitation"
IDENTITY = INVITE + "/eid"
PROVIDER_METHOD = "ee-id-login"


@contextmanager
def provider():
    calls = []

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def reply(self, payload):
            data = json.dumps(payload).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def do_POST(self):
            assert self.path == "/oauth/access_token"
            form = parse_qs(self.rfile.read(int(self.headers["Content-Length"])).decode())
            assert form["grant_type"] == ["authorization_code"]
            assert form["client_id"] == ["fixture-client"] and form["client_secret"] == ["fixture-secret"]
            assert form["redirect_uri"][0].endswith("/cloud/eid/callback")
            code = form["code"][0]
            calls.append(code)
            self.reply({"access_token": code, "token_type": "Bearer"})

        def do_GET(self):
            assert self.path == "/api/v2/user_data"
            code = self.headers["Authorization"].removeprefix("Bearer ")
            self.reply({
                "status": "OK", "firstname": "Ada", "lastname": "Example" if code != "wrong-name" else "Other",
                "current_login_method": PROVIDER_METHOD if code != "wrong-method" else "unapproved-login",
                "idcode": "12345678901", "birth_date": "1990-01-01",
            })

    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}", calls
        finally:
            server.shutdown()
            thread.join()


def verify_flow(url, invitation, origin, calls, code, cookie=None, decision=None):
    body = {} if decision is None else {"decisionSha256": decision}
    headers = {"Origin": origin}
    if cookie:
        headers["Cookie"] = cookie
    flow, response = call(url, invitation, "POST", IDENTITY, body, headers=headers, with_headers=True)
    new_cookie = response["Set-Cookie"].split(";", 1)[0]
    assert "HttpOnly" in response["Set-Cookie"] and "SameSite=Lax" in response["Set-Cookie"]
    assert not cookie or new_cookie == cookie
    query = parse_qs(urlsplit(flow["url"]).query)
    assert query["redirect_uri"] == [origin + "/cloud/eid/callback"]
    assert query["client_id"] == ["fixture-client"] and "fixture-secret" not in flow["url"]
    assert "Ada" not in flow["url"] and invitation not in flow["url"]
    callback = "/cloud/eid/callback?" + urlencode({"state": query["state"][0], "code": code})
    before = len(calls)
    call(url, "", "GET", callback, expected=404)
    assert len(calls) == before
    _, returned = call(url, "", "GET", callback, headers={"Cookie": new_cookie}, expected=303, with_headers=True)
    assert returned["Location"] == "/cloud/eid/return"
    call(url, "", "GET", callback, headers={"Cookie": new_cookie}, expected=404)
    assert len(calls) == before + 1
    status = IDENTITY + "/" + flow["id"]
    call(url, invitation, "GET", status, expected=404)
    result = call(url, invitation, "GET", status, headers={"Cookie": new_cookie})
    return result, new_cookie


def run(binary, database, container, scratch):
    env, sender, isolated, _, grants = TEAM["fixture"](scratch, database)
    workspace = grants["first"]["project"]
    with socket.socket() as socket_reservation:
        socket_reservation.bind(("127.0.0.1", 0))
        port = socket_reservation.getsockname()[1]
    origin = f"http://127.0.0.1:{port}"
    settings = scratch / "eid.json"
    env.update(PRESSJET_PORT=str(port), PRESSJET_SIGNING_PANEL_ORIGIN=origin,
               PRESSJET_CLOUD_EIDEASY_IDENTITY_FILE=str(settings))
    with provider() as (provider_origin, calls):
        settings.write_text(json.dumps({
            "origin": provider_origin, "clientId": "fixture-client", "clientSecret": "fixture-secret",
            "workspaces": [workspace], "methods": [PROVIDER_METHOD],
        }))
        with process(binary, "serve", env, scratch) as url:
            assert call(url, sender, "GET", BASE + "/security/eid")["available"]
            assert not call(url, isolated, "GET", BASE + "/security/eid")["available"]
            contents = CLOUD["contents"](url, sender, 1)
            recipient = contents["recipients"][0]
            recipient["auth"] = "eid_easy"
            assert send(url, sender, BASE + "/envelopes", contents, "missing-name", 400)["error"][
                "code"] == "eid_identity_name_required"
            recipient["expectedName"] = "Ada Example"
            envelope = send(url, sender, BASE + "/envelopes", contents, "eid-required")["envelopeId"]
            path = BASE + "/envelopes/" + envelope
            token = CLOUD["active"](url, sender, path, ["cliente"])["cliente"]
            assert token.startswith("v4_")
            error = call(url, token, "GET", INVITE, expected=403)
            assert error["error"]["details"]["method"] == "eid_easy"
            call(url, token, "POST", IDENTITY, {}, expected=403, headers={"Origin": "https://other.example"})
            for wrong in ("wrong-name", "wrong-method"):
                denied, _ = verify_flow(url, token, origin, calls, wrong)
                assert denied == {"status": "denied", "accessToken": None}
            verified, cookie = verify_flow(url, token, origin, calls, "approved")
            assert verified["status"] == "verified"
            proof = {"X-PressJet-Access": verified["accessToken"]}
            call(url, token, "GET", INVITE, expected=403, headers=proof)
            headers = proof | {"Cookie": cookie}
            view = call(url, token, "GET", INVITE, headers=headers)
            data = {"revisionId": view["revisionId"], "pdfSha256": view["pdfSha256"], "action": "accept",
                    "name": "Ada Example", "consent": True, "consentVersion": view["consentVersion"]}
            receipt = call(url, token, "POST", INVITE, data, headers=headers)
            assert receipt["accessMethod"] == "invitation-link+eid-easy"
            assert receipt["identityMethod"] == PROVIDER_METHOD
            assert "12345678901" not in json.dumps(receipt)
            assert collect_identity_events(url, sender, path) == 1

            sql = SQL(database, container)
            assert re.fullmatch(r"[A-Za-z0-9_-]+", workspace)
            sql("INSERT INTO signing_cloud_security_policies(project,require_mfa,require_verified_decisions) "
                f"VALUES ('{workspace}',false,true) ON CONFLICT (project) DO UPDATE SET require_verified_decisions=true")
            contents["recipients"][1].update(auth="eid_easy", expectedName="Ada Example")
            envelope = send(url, sender, BASE + "/envelopes", contents, "eid-at-decision")["envelopeId"]
            path = BASE + "/envelopes/" + envelope
            token = CLOUD["active"](url, sender, path, ["cliente"])["cliente"]
            verified, cookie = verify_flow(url, token, origin, calls, "approved")
            headers = {"X-PressJet-Access": verified["accessToken"], "Cookie": cookie}
            view = call(url, token, "GET", INVITE, headers=headers)
            data.update(revisionId=view["revisionId"], pdfSha256=view["pdfSha256"], signatureMeaning="signature")
            decision_bytes = json.dumps(data).encode()
            required = call(url, token, "POST", INVITE, decision_bytes, 403, headers)
            assert required["error"]["code"] == "decision_challenge_required"
            digest = hashlib.sha256(decision_bytes).hexdigest()
            assert required["error"]["details"]["decisionSha256"] == digest
            verified, _ = verify_flow(url, token, origin, calls, "approved", cookie, digest)
            headers["X-PressJet-Access"] = verified["accessToken"]
            changed = call(url, token, "POST", INVITE, data | {"fieldValues": []}, 403, headers)
            assert changed["error"]["code"] == "decision_challenge_required"
            assert call(url, token, "POST", INVITE, decision_bytes, headers=headers)["verifiedDecisionSha256"] == digest


def collect_identity_events(url, sender, path):
    events = call(url, sender, "GET", path + "/events")["events"]
    identities = [event for event in events if event["type"] == "identity_verified"]
    assert all(event["data"]["identityProvider"] == "eid_easy" for event in identities)
    return len(identities)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--database-container")
    options = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="pressjet-eid-") as temp:
        run(options.binary.resolve(), os.environ["PRESSJET_SIGNING_DATABASE_URL"], options.database_container, Path(temp))
    print("Verified eID Easy name and method matching, same-browser proofs, callback replay protection and exact decision binding.")
