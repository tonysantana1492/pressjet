#!/usr/bin/env python3
"""Exercise public agreement forms, embedded signing and report exports."""
import argparse
import csv
from datetime import datetime, timedelta, timezone
import json
import os
from pathlib import Path
import re
import runpy
import tempfile
from urllib.parse import urlencode, urlsplit

TEAM = runpy.run_path(str(Path(__file__).with_name("check-cloud-team.py")))
CLOUD = TEAM["CLOUD"]
FIXTURES = CLOUD["FIXTURES"]
call, process, send = CLOUD["call"], CLOUD["process"], CLOUD["send"]
BASE, ENVELOPES, INVITE = CLOUD["BASE"], CLOUD["ENVELOPES"], CLOUD["INVITE"]
APP_ORIGIN = "https://app.example.test"


def publication(url, sender, other):
    template = call(url, sender, "GET", BASE + "/templates")[0]
    definition = {
        "templateId": template["id"], "templateSha256": template["sha256"], "additionalDocuments": [],
        "roles": [{"role": "cliente", "kind": "signer", "stage": 1, "auth": "email_otp"},
                  {"role": "empresa", "kind": "signer", "stage": 2}],
    }
    versions = BASE + "/envelope-templates/intake/versions"
    assert call(url, sender, "POST", versions, definition, 201)["version"] == 1
    # The later version cannot be used by a public form. The first remains usable.
    definition["roles"][0].pop("auth")
    assert call(url, sender, "POST", versions, definition, 201)["version"] == 2
    settings = {
        "title": "Public example agreement", "templateId": "intake", "templateVersion": 1,
        "fields": [{"key": "email", "label": "Your email", "kind": "email", "required": True},
                   {"key": "clausulas", "label": "Agreement details", "kind": "text", "required": True},
                   {"key": "confirmed", "label": "I confirm", "kind": "checkbox", "required": True}],
        "visitorRole": "cliente", "emailField": "email",
        "recipients": [{"role": "empresa", "email": "company@example.test"}],
        "defaults": {"internal": "private"}, "expiresInHours": 24, "maxSubmissions": 2,
    }
    forms = BASE + "/forms"
    call(url, sender, "POST", forms, settings | {"templateVersion": 2}, 400)
    call(url, other, "POST", forms, settings, 404)
    form = call(url, sender, "POST", forms, settings, 201)
    assert b'id="public-form"' in call(url, "", "GET", urlsplit(form["url"]).path)
    assert not call(url, other, "GET", forms)["forms"]
    call(url, other, "DELETE", f"{forms}/{form['id']}", expected=404)
    return form


def submit(url, form):
    route = BASE + "/public-forms/" + form["id"]
    assert set(call(url, "", "GET", route)) == {"title", "fields"}
    values = {"email": "visitor@example.test", "clausulas": "The submitted terms.", "confirmed": True}
    headers = TEAM["panel_origin"](url)

    def submit_values(data, intent, expected=202, extra=None):
        return call(url, "", "POST", route, {"values": data}, expected,
                    headers=(headers if extra is None else extra) | {"Idempotency-Key": intent})

    submit_values(values, "foreign", 403, {"Origin": APP_ORIGIN})
    submit_values(values | {"recipient": "someone@example.test"}, "unknown", 400)
    submit_values(values | {"confirmed": False}, "invalid", 422)
    receipt = submit_values(values, "visitor-one")
    assert submit_values(values, "visitor-one") == receipt
    submit_values(values | {"clausulas": "Updated"}, "visitor-one", 409)
    submit_values(values | {"email": "visitor-two@example.test"}, "visitor-two")
    submit_values(values, "over-limit", 409)
    call(url, "", "GET", route, expected=404)
    call(url, "", "GET", receipt["location"].replace(form["id"], "foreign"), expected=404)
    assert CLOUD["until_ready"](url, "", receipt["location"]) == {"status": "available"}
    return receipt


def embedded(url, sender, other, envelope, mailbox):
    path = f"{ENVELOPES}/{envelope}"
    route = path + "/embed-sessions"
    embed_request = {"role": "cliente", "origin": APP_ORIGIN}
    call(url, sender, "POST", route, embed_request | {"origin": "https://other.example.test"}, 403)
    call(url, other, "POST", route, embed_request, 404)
    call(url, sender, "POST", route, embed_request | {"role": "empresa"}, 404)
    issued = call(url, sender, "POST", route, embed_request, 201)
    assert 590 <= issued["expiresIn"] <= 600
    iframe = urlsplit(issued["url"])
    html, headers = call(url, "", "GET", iframe.path, with_headers=True)
    assert b'data-embed-origin="https://app.example.test"' in html
    assert f"frame-ancestors {APP_ORIGIN};" in headers["Content-Security-Policy"]
    _, ordinary = call(url, "", "GET", "/sign", with_headers=True)
    assert "frame-ancestors 'none';" in ordinary["Content-Security-Policy"]
    call(url, iframe.fragment, "GET", INVITE, expected=403)
    call(url, iframe.fragment, "GET", INVITE, expected=404, headers={"Origin": APP_ORIGIN})
    call(url, iframe.fragment, "POST", INVITE + "/challenge", expected=202)
    message = mailbox.messages.get(timeout=15)
    assert str(message["Subject"]) == "Your PressJet verification code"
    code = re.search(r"\b[0-9]{8}\b", message.get_content()).group()
    proof = call(url, iframe.fragment, "POST", INVITE + "/challenge/verify", {"code": code})["accessToken"]
    access = {"X-PressJet-Access": proof}
    view = call(url, iframe.fragment, "GET", INVITE, headers=access)
    assert view["role"] == "cliente"
    assert call(url, iframe.fragment, "GET", INVITE + "/documents/1/original", headers=access).startswith(b"%PDF-")
    decision = {"revisionId": view["revisionId"], "pdfSha256": view["pdfSha256"], "action": "accept",
                "name": "Visitor Example", "consent": True, "consentVersion": view["consentVersion"]}
    assert call(url, iframe.fragment, "POST", INVITE, decision, headers=access)["accessMethod"].endswith("email-otp")
    call(url, sender, "POST", route, embed_request, 404)
    revoke = BASE + "/embed-sessions/" + issued["id"]
    call(url, other, "DELETE", revoke, expected=404)
    call(url, sender, "DELETE", revoke, expected=204)
    call(url, "", "GET", iframe.path, expected=404)
    call(url, iframe.fragment, "GET", INVITE, expected=404, headers=access)
    active = call(url, sender, "GET", path)["participants"]
    assert [participant["role"] for participant in active if participant["active"]] == ["empresa"]
    token = mailbox.token("company@example.test", "Agreement ready for your signature",
                          TEAM["panel_origin"](url)["Origin"] + "/sign")
    call(url, token, "POST", INVITE, CLOUD["decision"](url, token))
    return path


def report(url, sender, other, workspace):
    route = BASE + "/reports/envelopes"
    now = datetime.now(timezone.utc)
    params = urlencode({"from": (now - timedelta(days=1)).isoformat(),
                        "to": (now + timedelta(days=1)).isoformat(),
                        "template": "servicio", "scope": "organization", "workspace": workspace})
    metrics = call(url, sender, "GET", route + "?" + params)["metrics"]
    assert metrics["sent"] == 2 and metrics["documentsSent"] == 2, metrics
    assert metrics["completed"] == 1 and metrics["documentsCompleted"] == 1, metrics
    assert metrics["pendingSignatures"] == 2 and metrics["completionRate"] == 0.5, metrics
    exported = call(url, sender, "GET", route + "?" + params + "&format=csv")
    row, = csv.DictReader(exported.decode().splitlines())
    assert {name: float(value) for name, value in row.items()} == metrics
    assert call(url, other, "GET", route)["metrics"]["sent"] == 0
    call(url, other, "GET", route + "?scope=organization", expected=403)
    call(url, sender, "GET", route + "?scope=organization&workspace=foreign", expected=404)
    call(url, sender, "GET", route + "?from=2030-01-01T00:00:00Z&to=2029-01-01T00:00:00Z", expected=400)
    viewer = TEAM["add"](url, sender, "report-viewer", "Report Viewer", "viewer")
    member = TEAM["redeem"](url, TEAM["ticket"](url, sender, viewer), "viewer")
    assert b'id="report-csv"' in call(url, "", "GET", "/workspace/reports", headers=member)
    assert call(url, "", "GET", route, headers=member)["metrics"] == metrics
    call(url, "", "GET", route + "?scope=organization", headers=member, expected=403)


def run(binary, database, out):
    env, sender, other, _, grants = TEAM["fixture"](out, database)
    grants["first"]["embedOrigins"] = [APP_ORIGIN]
    grants["second"]["embedOrigins"] = [APP_ORIGIN]
    env |= {"PRESSJET_SIGNING_EMAIL": "local", "PRESSJET_SIGNING_PROJECTS": json.dumps(grants)}
    worker = env | {"PRESSJET_SIGNING_P12_BASE64": CLOUD["identity"](out),
                    "PRESSJET_SIGNING_P12_PASSPHRASE": "local-fixture"}
    with process(binary, "serve", env, out) as url, FIXTURES["inbox"]() as mailbox:
        with process(binary, "mail", FIXTURES["mail_environment"](env, url, mailbox), out):
            form = publication(url, sender, other)
            receipt = submit(url, form)
            delivered = mailbox.tokens({"visitor@example.test", "visitor-two@example.test"},
                                       "Agreement ready for your signature", TEAM["panel_origin"](url)["Origin"] + "/sign")
            call(url, delivered["visitor@example.test"], "GET", INVITE, expected=403)
            forms = BASE + "/forms"
            listed, = call(url, sender, "GET", forms)["forms"]
            assert listed["submissions"] == 2 and not listed["active"]
            call(url, sender, "DELETE", f"{forms}/{form['id']}", expected=204)
            assert call(url, "", "GET", receipt["location"]) == {"status": "available"}
            items = call(url, sender, "GET", ENVELOPES)["envelopes"]
            envelope, = [item["envelopeId"] for item in items if "visitor@example.test" in item["recipients"]]
            path = embedded(url, sender, other, envelope, mailbox)
            with process(binary, "worker", worker, out):
                CLOUD["until_ready"](url, sender, path)
            report(url, sender, other, grants["first"]["project"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="pressjet-agreement-tools-") as out:
        run(args.binary.resolve(), os.environ["PRESSJET_SIGNING_DATABASE_URL"], Path(out))
    print("Verified versioned public form delivery, OTP in embedded signing, and isolated CSV/JSON reports.")
