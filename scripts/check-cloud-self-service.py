#!/usr/bin/env python3
"""Verify public workspace automation, editable settings, and drawn signing."""
import argparse
import base64
import binascii
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import runpy
import secrets
import socket
import subprocess
import struct
import zlib
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
TEAM_SUITE = runpy.run_path(str(ROOT / "scripts/check-cloud-team-invitations.py"))
EMAIL, TEAM, NATIVE = (TEAM_SUITE[name] for name in ("EMAIL", "TEAM", "NATIVE"))
call, process = TEAM_SUITE["call"], TEAM_SUITE["process"]
BASE = "/cloud/v1"
TEMPLATES = BASE + "/envelope-templates"
ENVELOPES = BASE + "/envelopes"
INVITATION = BASE + "/invitation"
SETTINGS = BASE + "/workspace/settings"
ORIGIN = "https://customer-portal.example.test"


def register(url, mailbox, name):
    mail = secrets.token_hex(8) + "@example.test"
    origin = TEAM["panel_origin"](url)
    browser = EMAIL["begin"](url, mail, {"companyName": name, "displayName": name + " Owner"})
    delivered = EMAIL["delivered"](mailbox, mail, origin["Origin"])
    _, headers = call(url, "", "POST", EMAIL["CONFIRM"], {"token": delivered}, 204, browser, with_headers=True)
    return {"Cookie": EMAIL["set_cookie"](headers, "pressjet-panel"), **origin}


def publish(url, owner, outsider):
    assert b'id="template-form"' in call(url, "", "GET", "/workspace/templates", headers=owner)
    assert b'id="workflow-form"' in call(url, "", "GET", "/workspace/workflows", headers=owner)
    route = TEMPLATES + "/services/versions"
    draft = {"document": {"title": "Service contract", "body": "Service for {{client}}."},
             "roles": [{"role": "customer", "kind": "signer", "stage": 1, "auth": "email_otp"},
                       {"role": "company", "kind": "signer", "stage": 2}]}
    published = call(url, "", "POST", route, draft, 201, owner)
    assert published["id"] == "services" and published["version"] == 1
    call(url, "", "POST", route, draft | {"document": {"title": "Invalid", "body": "Open {{binding"}}, 400, owner)
    call(url, "", "GET", route + "/1", headers=outsider, expected=404)
    preview = call(url, "", "POST", route + "/1/preview", {"variables": {"client": "Client Preview"}}, headers=owner)
    assert preview.startswith(b"%PDF-")
    assert not call(url, "", "GET", ENVELOPES, headers=owner)["envelopes"]
    return {"id": "services", "version": 1}


def automation(url, owner, outsider, reference, scratch):
    workflow = BASE + "/workflows"
    published = call(url, "", "POST", workflow + "/onboard/versions", {"entry": "route", "steps": {
        "route": {"type": "condition", "variable": "amount", "compare": "greaterThan", "value": 100,
                  "yes": "send", "no": "stop"},
        "send": {"type": "send", "template": reference}, "stop": {"type": "finish"},
    }}, 201, owner)
    assert call(url, "", "GET", workflow, headers=owner) == [{"id": "onboard", "version": published["version"]}]
    assert not call(url, "", "GET", workflow, headers=outsider)
    recipients = [{"role": "customer", "email": "first@example.test"}, {"role": "company", "email": "second@example.test"}]
    run = call(url, "", "POST", workflow + "/onboard/versions/1/runs", {
        "variables": {"amount": 120, "client": "Workflow Example"}, "recipients": recipients,
    }, 202, owner | {"Idempotency-Key": "workflow"})
    operations = TEAM["CLOUD"]["until_ready"]
    for _ in range(120):
        result = call(url, "", "GET", run["location"], headers=owner)
        if result["status"] == "available":
            break
        assert result["status"] != "failed", result
        time.sleep(.1)
    else:
        raise AssertionError(result)
    assert result["operationId"]
    output = call(url, "", "GET", ENVELOPES + "/" + result["result"]["envelopeId"] + "/documents/1/original", headers=owner)
    pdf = scratch / "workflow.pdf"
    pdf.write_bytes(output)
    assert "Service for Workflow Example." in subprocess.check_output(["pdftotext", pdf, "-"], text=True)

    batch = {"envelopeTemplate": reference, "csv":
             "recipient.customer,recipient.company,data.client\r\nclient@example.test,company@example.test,Batch Client\r\n"}
    assert call(url, "", "POST", BASE + "/batches:preview", batch, headers=owner)["rows"][0]["valid"]
    accepted = call(url, "", "POST", BASE + "/batches", batch, 202, owner | {"Idempotency-Key": "batch"})
    batch_route = BASE + "/batches/" + accepted["batchId"]
    row, = call(url, "", "GET", batch_route, headers=owner)["rows"]
    assert row["operationId"]
    call(url, "", "GET", batch_route, headers=outsider, expected=404)

    form = call(url, "", "POST", BASE + "/forms", {
        "title": "Public intake", "templateId": reference["id"], "templateVersion": reference["version"],
        "fields": [{"key": "email", "label": "Email", "kind": "email", "required": True},
                   {"key": "client", "label": "Client", "kind": "text", "required": True}],
        "visitorRole": "customer", "emailField": "email", "recipients": [recipients[1]],
        "expiresInHours": 1, "maxSubmissions": 2,
    }, 201, owner)
    assert call(url, "", "GET", BASE + "/forms", headers=owner)["forms"][0]["id"] == form["id"]
    submission = call(url, "", "POST", BASE + "/public-forms/" + form["id"],
                      {"values": {"client": "Public Visitor", "email": "visitor@example.test"}}, 202,
                      TEAM["panel_origin"](url) | {"Idempotency-Key": "visitor"})
    operations(url, "", submission["location"])
    # Drain all three invitations before testing the shared mailbox stages.
    return {"first@example.test", "client@example.test", "visitor@example.test"}


def logo_png():
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", binascii.crc32(kind + data))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">2I5B", 1, 1, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(b"\x00\x9f\xdf\xff\xff")) + chunk(b"IEND", b""))



def configure(url, owner, outsider):
    initial = call(url, "", "GET", SETTINGS, headers=owner)
    assert initial["version"] == 0 and not initial["publicVerification"]
    settings = {"version": 0, "brandName": "Service Desk", "accent": "blue",
                "embedOrigins": [ORIGIN], "publicVerification": True, "artifactRetentionDays": 30}
    call(url, "", "PUT", SETTINGS, settings | {"embedOrigins": [ORIGIN + "/path"]}, 400, owner)
    png = logo_png()
    with_logo = settings | {"logoPng": base64.b64encode(png).decode()}
    assert call(url, "", "PUT", SETTINGS, with_logo, headers=owner)["version"] == 1
    current = call(url, "", "GET", SETTINGS, headers=owner)
    assert current["logoUrl"].endswith(sha256(png).hexdigest())
    assert call(url, "", "GET", current["logoUrl"]) == png
    call(url, "", "PUT", SETTINGS, settings, expected=409, headers=owner)
    assert call(url, "", "GET", SETTINGS, headers=outsider)["brandName"] == ""
    return settings | {"version": 1}


def upload_form(binary, url, owner, scratch):
    source = scratch / "form.pdf"
    subprocess.run([binary, "render", ROOT / "examples/forms/intake.html", "-o", source, "--quiet"], check=True)
    body = {"pdf": base64.b64encode(source.read_bytes()).decode(), "fields": [
        {"anchorId": "mark-a", "role": "primary", "page": 1, "x": 50, "y": 600, "width": 220, "height": 28},
        {"anchorId": "mark-b", "role": "secondary", "page": 1, "x": 50, "y": 650, "width": 220, "height": 28},
    ]}
    uploaded = call(url, "", "POST", BASE + "/documents", body, 201, owner | {"Idempotency-Key": "upload-form"})
    assert uploaded["formFlattened"]
    output = call(url, "", "GET", uploaded["pdfUrl"], headers=owner)
    assert uploaded["pdfSha256"] == sha256(output).hexdigest()
    pdf = scratch / "flattened.pdf"
    pdf.write_bytes(output)
    assert "José García" in subprocess.check_output(["pdftotext", pdf, "-"], text=True)
    return {"revisionId": uploaded["revisionId"], "pdfSha256": uploaded["pdfSha256"]}


def publish_pdf(url, owner, outsider, revision):
    settings = {"primaryDocument": revision,
                "roles": [{"role": "primary", "kind": "signer", "stage": 1},
                          {"role": "secondary", "kind": "signer", "stage": 2}]}
    route = TEMPLATES + "/frozen/versions"
    call(url, "", "POST", route, settings, 404, outsider)
    published = call(url, "", "POST", route, settings, 201, owner)
    assert published["definition"]["primaryDocument"]["revisionId"] != revision["revisionId"]
    assert published["definition"]["primaryDocument"]["pdfSha256"] == revision["pdfSha256"]
    pdf = call(url, "", "POST", route + "/1/preview", {"variables": {}}, headers=owner)
    assert sha256(pdf).hexdigest() == revision["pdfSha256"]



def accept(url, token, name, mailbox, drawing=None):
    call(url, token, "GET", INVITATION, expected=403)
    call(url, token, "POST", INVITATION + "/challenge", expected=202)
    message = mailbox.messages.get(timeout=15)
    assert str(message["Subject"]) == "Your PressJet verification code"
    assert name in message.get_content()
    code = re.search(r"\b[0-9]{8}\b", message.get_content()).group()
    headers = {"X-PressJet-Access": call(url, token, "POST", INVITATION + "/challenge/verify", {"code": code})["accessToken"]}
    view = call(url, token, "GET", INVITATION, headers=headers)
    assert view["expectedName"] == name
    assert view["brand"]["name"] == "Service Desk" and view["brand"]["accent"] == "blue"
    assert call(url, "", "GET", view["brand"]["logoUrl"]) == logo_png()
    body = {"revisionId": view["revisionId"], "pdfSha256": view["pdfSha256"], "action": "accept",
            "name": name, "consent": True, "consentVersion": view["consentVersion"],
            "priorAcceptanceId": (view["priorAcceptance"] or {}).get("receiptId")}
    call(url, token, "POST", INVITATION, body | {"name": "Wrong Person"}, 422, headers)
    if drawing:
        call(url, token, "POST", INVITATION, body | {"signatureDrawing": [[[1, 1], [1200, 1]]]}, 400, headers)
        body["signatureDrawing"] = drawing
    receipt = call(url, token, "POST", INVITATION, body, headers=headers)
    assert (receipt.get("signatureDrawingSha256") is not None) == bool(drawing)
    assert receipt == call(url, token, "POST", INVITATION, body, headers=headers)
    assert "signatureDrawing" not in receipt


def shared_signing(binary, url, owner, mailbox, document, settings, env, scratch, sql):
    address = "shared@example.test"
    recipients = [
        {"role": "primary", "kind": "signer", "stage": 1, "email": address,
         "expectedName": "Alice Example", "auth": "email_otp"},
        {"role": "secondary", "kind": "signer", "stage": 2, "email": address,
         "expectedName": "Bob Example", "auth": "email_otp"},
    ]
    call(url, "", "POST", ENVELOPES, {"documents": [document], "recipients": [recipients[0], recipients[1] | {"stage": 1}]},
         400, owner | {"Idempotency-Key": "unsafe"})
    sent = call(url, "", "POST", ENVELOPES, {"documents": [document], "recipients": recipients}, 201,
                owner | {"Idempotency-Key": "shared-mailbox"})
    envelope = ENVELOPES + "/" + sent["envelopeId"]
    session = call(url, "", "POST", envelope + "/embed-sessions", {"role": "primary", "origin": ORIGIN}, 201, owner)
    page = "/embed/sign/" + session["id"]
    assert b'data-embed-origin=' in call(url, "", "GET", page)
    commit = call(url, "", "PUT", SETTINGS, settings | {"embedOrigins": []}, headers=owner)
    settings["version"] = commit["version"]
    call(url, "", "GET", page, expected=404)
    call(url, "", "POST", envelope + "/embed-sessions", {"role": "primary", "origin": ORIGIN}, 403, owner)
    commit = call(url, "", "PUT", SETTINGS, settings, headers=owner)
    settings["version"] = commit["version"]
    call(url, "", "POST", envelope + "/embed-sessions", {"role": "secondary", "origin": ORIGIN}, 404, owner)
    subject = "Agreement ready for your signature"
    signing_url = TEAM["panel_origin"](url)["Origin"] + "/sign"
    first = mailbox.token(address, subject, signing_url)
    accept(url, first, "Alice Example", mailbox, [[[200, 450], [450, 100], [680, 730], [800, 360]]])
    second = mailbox.token(address, subject, signing_url)
    assert first != second
    accept(url, second, "Bob Example", mailbox)
    worker = env | {"PRESSJET_SIGNING_P12_BASE64": TEAM["CLOUD"]["identity"](scratch),
                    "PRESSJET_SIGNING_P12_PASSPHRASE": "local-fixture"}
    with process(binary, "worker", worker, scratch):
        for _ in range(120):
            status = call(url, "", "GET", envelope, headers=owner)
            if status["status"] == "available":
                break
            time.sleep(.1)
        else:
            raise AssertionError(status)
    pdf = call(url, "", "GET", envelope + "/documents/1/pdf", headers=owner)
    final = scratch / "shared.pdf"
    final.write_bytes(pdf)
    text = subprocess.check_output(["pdftotext", final, "-"], text=True)
    assert "José García" in text and "Bob Example" in text
    headers = TEAM["panel_origin"](url)
    token = {"sha256": sha256(pdf).hexdigest()}
    assert call(url, "", "POST", BASE + "/verify", token, headers=headers) == {"verified": True}
    assert call(url, "", "POST", BASE + "/verify", {"sha256": "0" * 64}, headers=headers) == {"verified": False}
    identifier = sent["envelopeId"]
    assert re.fullmatch(r"[A-Za-z0-9_-]{32}", identifier)
    sql("UPDATE signing_envelopes SET artifact_expires_at = clock_timestamp() - interval '1 second' "
        f"WHERE id = '{identifier}' AND artifact_retention_days = 30")
    with process(binary, "worker", worker, scratch):
        for _ in range(120):
            code, _, _ = NATIVE["exchange"](url, "", "GET", envelope + "/documents/1/pdf", headers=owner)
            if code == 410:
                break
            assert code == 200, code
            time.sleep(.1)
        else:
            raise AssertionError("Signed files were not purged after expiry.")
    assert call(url, "", "POST", BASE + "/verify", token, headers=headers) == {"verified": False}


def load_batch(url, owner, reference, rows):
    csv = ["recipient.customer,recipient.company,data.client"]
    csv.extend(f"load-{index}@example.test,company@example.test,Request {index + 1}" for index in range(rows))
    payload = {"envelopeTemplate": reference, "csv": "\r\n".join(csv)}
    route = BASE + "/batches"
    start = time.monotonic()
    headers = owner | {"Idempotency-Key": "parallel-csv"}
    with ThreadPoolExecutor(max_workers=2) as workers:
        first, second = workers.map(lambda _: call(url, "", "POST", route, payload, 202, headers), range(2))
    assert first == second
    while time.monotonic() - start < 75:
        status = call(url, "", "GET", route + "/" + first["batchId"], headers=owner)
        assert all(record["status"] != "failed" for record in status["rows"]), status
        if all(record["status"] == "available" for record in status["rows"]):
            assert len({record["operationId"] for record in status["rows"]}) == rows
            assert len({record["result"]["envelopeId"] for record in status["rows"]}) == rows
            print(f"Generated {rows} distinct agreements in {time.monotonic() - start:.2f}s with two command slots and duplicate concurrent submissions.")
            return
        time.sleep(.15)
    raise AssertionError("Parallel batch did not finish.")



def run(binary, database, scratch, database_container, load_rows):
    sql = EMAIL["PILOT"]["make_sql"](database, database_container)
    env, *_ = TEAM["fixture"](scratch, database)
    with socket.socket() as reserved:
        reserved.bind(("127.0.0.1", 0))
        port = reserved.getsockname()[1]
    origin = f"http://127.0.0.1:{port}"
    env.update(PRESSJET_PORT=str(port), PRESSJET_SIGNING_PANEL_ORIGIN=origin,
               PRESSJET_SIGNING_ORIGIN=origin, PRESSJET_SIGNING_EMAIL="local", PRESSJET_CLOUD_EMAIL_ACCESS="signup")
    if load_rows:
        env.update(PRESSJET_WORKERS="2", PRESSJET_CLOUD_COMMAND_SLOTS="2")
    with NATIVE["inbox"]() as mailbox:
        env["PRESSJET_SIGNING_SMTP_PORT"] = str(mailbox.server_address[1])
        with process(binary, "serve", env, scratch) as url, process(binary, "mail", env, scratch):
            owner = register(url, mailbox, "Service Workspace")
            outsider = register(url, mailbox, "Other Workspace")
            reference = publish(url, owner, outsider)
            recipients = automation(url, owner, outsider, reference, scratch)
            mailbox.tokens(recipients, "Agreement ready for your signature", origin + "/sign")
            settings = configure(url, owner, outsider)
            document = upload_form(binary, url, owner, scratch)
            publish_pdf(url, owner, outsider, document)
            shared_signing(binary, url, owner, mailbox, document, settings, env, scratch, sql)
            if load_rows:
                load_batch(url, owner, reference, load_rows)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--database-container")
    parser.add_argument("--load-rows", type=int, default=0, choices=range(201))
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="pressjet-cloud-self-service-") as out:
        run(args.binary.resolve(), os.environ["PRESSJET_SIGNING_DATABASE_URL"], Path(out), args.database_container, args.load_rows)
    print("Verified self-service automation, filled form preservation, shared inbox signers, drawing and private verification.")
