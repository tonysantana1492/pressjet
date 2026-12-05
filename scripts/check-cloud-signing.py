#!/usr/bin/env python3
"""Exercise Cloud envelope isolation, approvals and atomic multi-PDF publication."""

import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timedelta, timezone
from hashlib import sha256
import hmac
from http.client import HTTPConnection
import json
import os
from pathlib import Path
import runpy
import re
import secrets
import shutil
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
FIXTURES = runpy.run_path(str(ROOT / "scripts/check-native-signing.py"))
call = FIXTURES["call"]
environment = FIXTURES["environment"]
identity = FIXTURES["identity"]
process = FIXTURES["process"]
openssl = FIXTURES["openssl"]

BASE = "/cloud/v1"
INVITE = BASE + "/invitation"
ENVELOPES = BASE + "/envelopes"
WEBHOOK_SECRET = "whsec_pressjet_cloud_fixture_only"


def send(url, key, path, payload, intent, status=201):
    return call(url, key, "POST", path, payload, status, {"Idempotency-Key": intent})


def reference(document):
    return {key: document[key] for key in ("revisionId", "pdfSha256")}


def contents(url, key, documents):
    template = call(url, key, "GET", "/cloud/v1/templates")[0]
    prepared = [
        send(url, key, "/cloud/v1/documents:render", {
            "templateId": template["id"], "templateSha256": template["sha256"],
            "data": {"clausulas": f"Test agreement {index}."},
        }, f"fixture-render-{index}")
        for index in range(documents)
    ]
    return {
        "documents": [reference(doc) for doc in prepared],
        "recipients": [
            {"role": "cliente", "kind": "signer", "stage": 1, "email": "client@example.test"},
            {"role": "empresa", "kind": "signer", "stage": 2, "email": "company@example.test"},
        ],
    }


def active(url, key, path, expected):
    tracking = call(url, key, "GET", path)
    assert [p["role"] for p in tracking["participants"] if p["active"]] == expected
    return {invite["role"]: invite["path"].split("#")[1] for invite in tracking["invitations"]}


def decision(url, token, accept=True, reason=None):
    view = call(url, token, "GET", INVITE)
    request = {
        "revisionId": view["revisionId"], "pdfSha256": view["pdfSha256"],
        "action": "accept" if accept else "decline", "consent": accept,
        "priorAcceptanceId": (view["priorAcceptance"] or {}).get("receiptId"),
    }
    if accept:
        request["name"] = {"approver": "Ana Reviewer", "cliente": "Alex Client", "empresa": "Eli Company"}[view["role"]]
        request["consentVersion"] = view["consentVersion"]
    if reason is not None:
        request["reason"] = reason
    return request


def make_envelope(url, sender, other):
    template = call(url, sender, "GET", BASE + "/templates")[0]
    body = {"templateId": template["id"], "templateSha256": template["sha256"]}
    main = send(url, sender, BASE + "/documents:render",
                body | {"data": {"clausulas": "Primary agreement."}}, "main")
    appendix = send(url, sender, BASE + "/documents:render",
                    body | {"data": {"clausulas": "Independent appendix."}}, "appendix-source")
    sources = [call(url, sender, "GET", doc["pdfUrl"]) for doc in (main, appendix)]
    uploaded = {
        "pdf": base64.b64encode(sources[1]).decode(),
        "fields": [field for field in appendix["fields"] if field["role"] == "empresa"],
    }
    appendix = send(url, sender, BASE + "/documents", uploaded, "appendix")
    assert send(url, sender, BASE + "/documents", uploaded, "appendix") == appendix
    call(url, other, "GET", appendix["pdfUrl"], expected=404)
    page = f"{BASE}/documents/{appendix['revisionId']}/pages/1"
    assert call(url, sender, "GET", page).startswith(b"\x89PNG\r\n\x1a\n")
    call(url, other, "GET", page, expected=404)
    fields = [{"anchorId": "updated-signature"} | {key: value for key, value in field.items()
                                                  if key != "anchorId"} for field in uploaded["fields"]]
    edited = send(url, sender, f"{BASE}/documents/{appendix['revisionId']}/fields", {"fields": fields}, "fields")
    assert edited["revisionId"] != appendix["revisionId"]
    assert edited["pdfSha256"] == appendix["pdfSha256"] and edited["fields"] == fields
    appendix = edited
    request = {
        "documents": [reference(main), reference(appendix)],
        "recipients": [
            {"role": "approver", "email": "reviewer@example.test", "kind": "approver", "stage": 1},
            {"role": "cliente", "email": "client@example.test", "kind": "signer", "stage": 2},
            {"role": "empresa", "email": "company@example.test", "kind": "signer", "stage": 2},
        ],
    }
    send(url, other, ENVELOPES, request, "send", 404)
    opened = send(url, sender, ENVELOPES, request, "send")
    assert send(url, sender, ENVELOPES, request, "send") == opened
    send(url, sender, ENVELOPES, request | {"documents": request["documents"][::-1]}, "send", 409)
    path = f"{ENVELOPES}/{opened['envelopeId']}"
    assert call(url, sender, "GET", ENVELOPES + "?status=open")["envelopes"][0]["envelopeId"] == opened["envelopeId"]
    call(url, other, "GET", path, expected=404)
    call(url, other, "GET", path + "/documents/2/original", expected=404)
    call(url, sender, "GET", path + "/documents/2/pdf", expected=404)
    return path, request, sources


def test_rejection(url, sender, other, original):
    old_token = active(url, sender, original, ["approver"])["approver"]
    route = original + "/recipients/approver/reassign"
    assignment = {"expectedEmail": "reviewer@example.test", "email": "replacement@example.test"}
    assert call(url, sender, "POST", route, assignment)["email"] == assignment["email"]
    assert call(url, sender, "POST", route, assignment)["email"] == assignment["email"]
    call(url, sender, "POST", route, assignment | {"email": "stale@example.test"}, 409)
    call(url, other, "POST", route, assignment, 404)
    call(url, old_token, "GET", INVITE, expected=404)
    new_token = active(url, sender, original, ["approver"])["approver"]
    assert new_token != old_token
    assert call(url, new_token, "GET", INVITE)["role"] == "approver"
    call(url, sender, "POST", original + "/recipients/approver/remind", expected=409)
    draft = call(url, sender, "POST", original + "/duplicate", expected=201)
    path = f"{BASE}/drafts/{draft['draftId']}"
    call(url, other, "GET", path, expected=404)
    edit = {"version": 1, "contents": draft["contents"]}
    assert call(url, sender, "PUT", path, edit)["version"] == 2
    call(url, sender, "PUT", path, edit, 409)
    call(url, sender, "POST", path + "/send", {"version": 1}, 409)
    opened = call(url, sender, "POST", path + "/send", {"version": 2}, 201)
    assert call(url, sender, "POST", path + "/send", {"version": 2}, 201) == opened
    assert call(url, sender, "GET", path)["envelopeId"] == opened["envelopeId"]
    call(url, sender, "PUT", path, edit | {"version": 2}, 409)
    path = f"{ENVELOPES}/{opened['envelopeId']}"
    approver = active(url, sender, path, ["approver"])["approver"]
    call(url, approver, "POST", INVITE, decision(url, approver, False), 422)
    receipt = call(url, approver, "POST", INVITE,
                   decision(url, approver, False, "Please update the terms."))
    assert receipt["reason"] == "Please update the terms."
    assert call(url, sender, "GET", path)["status"] == "declined"
    assert not active(url, sender, path, [])


def generate_and_send(url, sender, other, request):
    template = call(url, sender, "GET", BASE + "/templates")[0]
    command = {
        "templateId": template["id"], "templateSha256": template["sha256"],
        "data": {"clausulas": "Generated primary agreement."},
        "additionalDocuments": request["documents"][1:], "recipients": request["recipients"],
    }
    route = ENVELOPES + ":generate-and-send"
    operation = send(url, sender, route, command, "generate", 202)
    assert send(url, sender, route, command, "generate", 202) == operation
    send(url, sender, route, command | {"data": {"clausulas": "Different."}}, "generate", 409)
    call(url, other, "GET", operation["location"], expected=404)
    for _ in range(120):
        progress = call(url, sender, "GET", operation["location"])
        if progress["status"] == "available":
            break
        assert progress["status"] != "failed", progress
        time.sleep(.1)
    else:
        raise AssertionError("Generation command did not finish.")
    path = f"{ENVELOPES}/{progress['result']['envelopeId']}"
    sources = [call(url, sender, "GET", f"{path}/documents/{position}/original") for position in (1, 2)]
    return path, sources


def check_events(url, sender, other, path):
    call(url, other, "GET", path + "/events", expected=404)
    feed = call(url, sender, "GET", path + "/events")
    assert [event["type"] for event in feed["events"]] == ["sent", "viewed", "accepted", "viewed", "viewed", "accepted", "accepted", "published"]
    assert feed["after"] == feed["events"][-1]["cursor"]
    assert not call(url, sender, "GET", f"{path}/events?after={feed['after']}")["events"]
    client = HTTPConnection(*url, timeout=5)
    try:
        client.request("GET", path + "/events/stream", headers={
            "Authorization": f"Bearer {sender}", "Last-Event-ID": str(feed["events"][-2]["cursor"]),
        })
        response = client.getresponse()
        assert response.status == 200 and "text/event-stream" in response.headers["Content-Type"]
        while line := response.readline():
            if line.startswith(b"data:"):
                assert json.loads(line[5:]) == feed["events"][-1]
                break
        else:
            raise AssertionError("SSE did not replay the publication.")
    finally:
        client.close()
    metrics = call(url, sender, "GET", BASE + "/reports/envelopes")["metrics"]
    assert metrics["sent"] == 3 and metrics["completed"] == 1 and metrics["declined"] == 1
    assert metrics["documentsSent"] == 6
    assert b"documentsSent" in call(url, sender, "GET", BASE + "/reports/envelopes?format=csv")
    assert call(url, other, "GET", BASE + "/reports/envelopes")["metrics"]["sent"] == 0


def until_ready(url, sender, path):
    for _ in range(120):
        progress = call(url, sender, "GET", path)
        if progress["status"] == "available":
            return progress
        assert progress["status"] != "failed", progress
        time.sleep(.1)
    raise AssertionError(f"{path} did not finish.")


def check_automation(url, sender, other, request):
    registered = call(url, sender, "GET", BASE + "/templates")[0]
    template = BASE + "/envelope-templates/contract/versions"
    definition = {
        "templateId": registered["id"], "templateSha256": registered["sha256"],
        "roles": [{key: value for key, value in participant.items() if key != "email"}
                  for participant in request["recipients"]],
        "additionalDocuments": request["documents"][1:],
    }
    assert call(url, sender, "POST", template, definition, 201)["version"] == 1
    assert call(url, sender, "POST", template, definition, 201)["version"] == 2
    call(url, other, "GET", template + "/1", expected=404)
    assert call(url, sender, "GET", template + "/1")["definition"] == definition
    assignments = [{"email": item["email"], "role": item["role"]} for item in request["recipients"]]
    published = {"envelopeTemplate": {"id": "contract", "version": 1}, "recipients": assignments,
                 "variables": {"clausulas": "Generated from published version one."}}

    start = datetime.now(timezone.utc) + timedelta(seconds=2)
    scheduled = send(url, sender, ENVELOPES + ":generate-and-send",
                     published | {"sendAt": start.isoformat()}, "scheduled", 202)
    queued = call(url, sender, "GET", scheduled["location"])
    assert queued["status"] == "queued" and queued["sendAt"] == start.isoformat()
    scheduled_result = until_ready(url, sender, scheduled["location"])
    assert scheduled_result["result"]["envelopeId"]
    assert datetime.now(timezone.utc) >= start

    batch_route = BASE + "/batches"
    batch = {"rows": [published, published | {"recipients": []}]}
    preview = call(url, sender, "POST", batch_route + ":preview", batch)
    assert [row["valid"] for row in preview["rows"]] == [True, False]
    opened = send(url, sender, batch_route, batch, "batch", 202)
    assert send(url, sender, batch_route, batch, "batch", 202) == opened
    batch_path = f"{batch_route}/{opened['batchId']}"
    call(url, other, "GET", batch_path, expected=404)
    rows = call(url, sender, "GET", batch_path)["rows"]
    assert rows[1]["status"] == "failed" and not rows[1]["operationId"]
    until_ready(url, sender, f"{BASE}/operations/{rows[0]['operationId']}")
    assert call(url, sender, "POST", batch_path + "/rows/1/retry")["operationId"] == rows[0]["operationId"]
    assert call(url, sender, "GET", batch_path)["rows"][0]["status"] == "available"
    csv = {"envelopeTemplate": published["envelopeTemplate"], "csv":
           "recipient.approver,recipient.cliente,recipient.empresa,data.clausulas\r\n"
           'reviewer@example.test,client@example.test,company@example.test,"A contract, with a quoted comma."\r\n'
           "invalid,client@example.test,company@example.test,Invalid recipient.\r\n"}
    preview = call(url, sender, "POST", batch_route + ":preview", csv)
    assert [row["valid"] for row in preview["rows"]] == [True, False]

    workflow = BASE + "/workflows/route/versions"
    graph = {"entry": "check", "steps": {
        "check": {"type": "condition", "variable": "amount", "compare": "greaterThan",
                  "value": 1000, "yes": "send", "no": "stop"},
        "send": {"type": "send", "template": {"id": "contract", "version": 1}},
        "stop": {"type": "finish"},
    }}
    cyclic = {"entry": "check", "steps": {"check": graph["steps"]["check"] | {"yes": "check"}, "stop": {"type": "finish"}}}
    call(url, sender, "POST", workflow, cyclic, 422)
    assert call(url, sender, "POST", workflow, graph, 201)["version"] == 1
    for amount in (500, 1200):
        body = {"variables": {"amount": amount, "clausulas": "Workflow document."}, "recipients": assignments}
        route = workflow + "/1/runs"
        run = send(url, sender, route, body, str(amount), 202)
        assert send(url, sender, route, body, str(amount), 202) == run
        call(url, other, "GET", run["location"], expected=404)
        result = until_ready(url, sender, run["location"])
        assert result["trace"][0]["matched"] == (amount > 1000)
        assert bool(result["operationId"]) == (amount > 1000)


def check_billing(url, sender, other, member, workspaces, suffix):
    path = BASE + "/organization"
    organization = call(url, sender, "GET", path)
    assert set(organization["workspaces"]) == set(workspaces)
    assert call(url, other, "GET", path)["organizationId"] != organization["organizationId"]
    call(url, member, "GET", path, expected=403)
    patch = {"displayName": "PressJet test organization", "version": organization["version"]}
    assert call(url, sender, "PUT", path, patch)["displayName"] == patch["displayName"]
    call(url, sender, "PUT", path, patch, 409)
    usage = call(url, sender, "GET", path + "/usage")["entries"]
    assert usage and len({entry["envelopeId"] for entry in usage}) == len(usage)
    assert all(entry["documentsSent"] == 2 and entry["workspaceId"] in workspaces for entry in usage)
    assert not call(url, other, "GET", path + "/usage")["entries"]
    call(url, sender, "POST", path + "/checkout", expected=503,
         headers={"Idempotency-Key": "checkout-unconfigured"})

    webhook = BASE + "/billing/stripe/webhook"
    now = int(time.time())

    def event(name, event_type, status, created, expected=204, sign_at=now, live=False):
        data = json.dumps({"id": f"evt_{name}_{suffix}", "type": event_type, "created": created, "livemode": live,
                           "data": {"object": {"id": f"sub_{suffix}", "customer": f"cus_{suffix}", "status": status}}}).encode()
        signature = hmac.new(WEBHOOK_SECRET.encode(), f"{sign_at}.".encode() + data, sha256).hexdigest()
        call(url, "", "POST", webhook, data, expected, {"Content-Type": "application/json",
                                                         "Stripe-Signature": f"t={sign_at},v1={signature}"})

    event("live", "customer.subscription.created", "active", now, 400, live=True)
    event("expired", "customer.subscription.created", "active", now, 400, sign_at=now - 301)
    event("created", "customer.subscription.created", "active", now)
    event("created", "customer.subscription.created", "active", now)
    event("canceled", "customer.subscription.deleted", "canceled", now + 2)
    event("older", "customer.subscription.updated", "active", now + 1)
    assert call(url, sender, "GET", path)["subscriptions"] == [
        {"id": f"sub_{suffix}", "status": "canceled", "needsReconciliation": False}]
    assert not call(url, other, "GET", path)["subscriptions"]


def check_email_code(binary, env, sender, out, request):
    env = env | {"PRESSJET_SIGNING_EMAIL": "local"}
    with process(binary, "serve", env, out) as url, FIXTURES["inbox"]() as mailbox:
        with process(binary, "mail", FIXTURES["mail_environment"](env, url, mailbox), out):
            recipients = [
                item | {"auth": "email_otp"} if item["role"] == "approver" else item
                for item in request["recipients"]
            ]
            send(url, sender, ENVELOPES, request | {"recipients": recipients}, "otp", 201)
            approve = mailbox.token("reviewer@example.test", "Agreement ready for your signature",
                                    f"http://{url[0]}:{url[1]}/sign")
            call(url, approve, "GET", INVITE, expected=403)
            call(url, approve, "GET", "/v1/signing/invitation", expected=403)
            call(url, approve, "GET", INVITE + "/documents/1/original", expected=403)
            call(url, approve, "POST", INVITE + "/challenge", expected=202)
            call(url, approve, "POST", INVITE + "/challenge", expected=202)
            message = mailbox.messages.get(timeout=15)
            assert str(message["Subject"]) == "Your PressJet verification code"
            match = re.search(r"\b[0-9]{8}\b", message.get_content())
            assert match, message.get_content()
            code = match.group()
            wrong = "00000000" if code != "00000000" else "11111111"
            route = INVITE + "/challenge/verify"
            call(url, approve, "POST", route, {"code": wrong}, 403)
            proof = call(url, approve, "POST", route, {"code": code})["accessToken"]
            call(url, approve, "POST", route, {"code": code}, 403)
            headers = {"X-PressJet-Access": proof}
            view = call(url, approve, "GET", INVITE, headers=headers)
            assert call(url, approve, "GET", INVITE + "/documents/2/original", headers=headers).startswith(b"%PDF-")
            approval = {"revisionId": view["revisionId"], "pdfSha256": view["pdfSha256"], "action": "accept",
                        "name": "Ana Reviewer", "consent": True, "consentVersion": view["consentVersion"]}
            call(url, approve, "POST", INVITE, approval, 403)
            receipt = call(url, approve, "POST", INVITE, approval, headers=headers)
            assert receipt["accessMethod"] == "invitation-link+email-otp"


def check_agreement_search(url, sender, other, request):
    recipients = [participant | {"email": f"finder-{participant['role']}@example.test"}
                  for participant in request["recipients"]]
    ids = []
    for index in range(51):
        envelope = send(url, sender, ENVELOPES, request | {"recipients": recipients}, f"finder-{index}")
        ids.append(envelope["envelopeId"])
    query = ENVELOPES + "?q=FINDER-CLIENTE&status=open"
    first = call(url, sender, "GET", query)
    assert [item["envelopeId"] for item in first["envelopes"]] == list(reversed(ids[1:]))
    assert first["before"] == ids[1]
    second = call(url, sender, "GET", query + f"&before={first['before']}")
    assert [item["envelopeId"] for item in second["envelopes"]] == [ids[0]]
    assert second["before"] is None
    item = second["envelopes"][0]
    assert item["documentCount"] == len(request["documents"])
    assert item["recipients"] == [participant["email"] for participant in recipients]
    assert datetime.fromisoformat(item["createdAt"]).tzinfo is not None
    assert call(url, sender, "GET", ENVELOPES + f"?q={ids[0]}")["envelopes"] == [item]
    assert not call(url, other, "GET", query)["envelopes"]
    assert not call(url, sender, "GET", ENVELOPES + "?q=FINDER-&status=available")["envelopes"]
    assert not call(url, sender, "GET", ENVELOPES + "?q=%25")["envelopes"]
    call(url, sender, "GET", ENVELOPES + "?q=%0Ahi%0Athere", expected=400)


def accept(url, sender, path, sources):
    tokens = active(url, sender, path, ["approver"])
    approver = tokens["approver"]
    for position, pdf in enumerate(sources, 1):
        assert call(url, approver, "GET", f"{INVITE}/documents/{position}/original") == pdf
    approval = decision(url, approver)
    call(url, approver, "POST", INVITE, approval | {"consentVersion": "pressjet-en-v1"}, 422)
    accepted = call(url, approver, "POST", INVITE, approval)
    assert accepted["kind"] == "approver"
    tokens.update(active(url, sender, path, ["cliente", "empresa"]))
    payloads = {role: decision(url, tokens[role]) for role in ("cliente", "empresa")}
    assert all(data["priorAcceptanceId"] == accepted["receiptId"] for data in payloads.values())
    with ThreadPoolExecutor(max_workers=2) as executor:
        pending = [executor.submit(call, url, tokens[role], "POST", INVITE, data)
                   for role, data in payloads.items()]
        signatures = [result.result() for result in pending]
    assert call(url, sender, "GET", path)["status"] == "finalizing"
    return tokens, [accepted, *signatures]


def check_artifacts(url, sender, path, tokens, receipts, sources, out):
    for _ in range(160):
        tracking = call(url, sender, "GET", path)
        if tracking["status"] == "available":
            break
        time.sleep(.1)
    else:
        raise AssertionError((out / "worker.log").read_text())
    evidence = call(url, sender, "GET", path + "/evidence")
    assert sha256(evidence).hexdigest() == tracking["evidenceSha256"]
    (out / "bundle.p7m").write_bytes(evidence)
    manifest = json.loads(openssl(out, "cms", "-verify", "-binary", "-inform", "DER", "-purpose", "any",
                                  "-CAfile", "cert.pem", "-in", "bundle.p7m").stdout)
    assert manifest["format"] == "pressjet-cloud-evidence-v1"
    assert manifest["reviewSha256"] == tracking["reviewSha256"]
    assert manifest["acceptances"] == receipts
    certificate = call(url, sender, "GET", path + "/certificate")
    assert sha256(certificate).hexdigest() == manifest["certificateSha256"]
    assert call(url, tokens["approver"], "GET", INVITE + "/certificate") == certificate
    (out / "certificate.pdf").write_bytes(certificate)
    assert "Certificate of completion" in subprocess.check_output(
        ["pdftotext", out / "certificate.pdf", "-"], text=True)
    for position, original in enumerate(sources, 1):
        route = f"/documents/{position}/pdf"
        signed = call(url, sender, "GET", path + route)
        for token in tokens.values():
            assert call(url, token, "GET", INVITE + route) == signed
        record = manifest["documents"][position - 1]
        assert record["position"] == position
        assert record["originalPdfSha256"] == sha256(original).hexdigest()
        assert record["finalPdfSha256"] == sha256(signed).hexdigest()
        (out / f"original-{position}.pdf").write_bytes(original)
        target = out / f"signed-{position}.pdf"
        target.write_bytes(signed)
        assert "Signature is Valid" in subprocess.check_output(["pdfsig", target], text=True)
        text = subprocess.check_output(["pdftotext", target, "-"], text=True)
        signed_roles = {field["role"] for field in record["fields"] if field.get("mark", "signature") == "signature"}
        assert all(receipt["name"] in text for receipt in receipts if receipt["role"] in signed_roles)
        assert all(receipt["name"] not in text for receipt in receipts if receipt["kind"] == "approver")


def run(binary, db, out):
    templates = out / "templates"
    templates.mkdir()
    shutil.copyfile(ROOT / "examples/signing/servicio.template.json", templates / "servicio.template.json")
    env, sender, other = environment(out, db)
    for name in ("PRESSJET_CLOUD_STRIPE_KEY", "PRESSJET_CLOUD_STRIPE_PRICE_ID", "PRESSJET_CLOUD_STRIPE_RETURN_URL"):
        env.pop(name, None)
    env["PRESSJET_CLOUD_STRIPE_MODE"] = "test"
    env["PRESSJET_CLOUD_STRIPE_WEBHOOK_SECRET"] = WEBHOOK_SECRET
    projects = json.loads(env["PRESSJET_SIGNING_PROJECTS"])
    workspace = projects["first"]["project"]
    member_workspace = workspace + "-team"
    stripe_fixture = secrets.token_hex(8)
    projects["first"].update(
        {"organization": workspace, "organizationAdmin": True, "stripeCustomerId": f"cus_{stripe_fixture}"})
    projects["second"]["organizationAdmin"] = True
    projects["member"] = {"project": member_workspace, "organization": workspace, "templates": []}
    env["PRESSJET_SIGNING_PROJECTS"] = json.dumps(projects)
    keys_file = Path(env["PRESSJET_API_KEYS_FILE"])
    credential_file = json.loads(keys_file.read_text())
    member = "pj_sk_" + secrets.token_urlsafe(32)
    credential_file["keys"].append({"id": "member", "hash": "sha256:" + sha256(member.encode()).hexdigest()})
    keys_file.write_text(json.dumps(credential_file))
    certificate = identity(out)
    with process(binary, "serve", env, out) as url:
        original, request, _ = make_envelope(url, sender, other)
        test_rejection(url, sender, other, original)
        path, sources = generate_and_send(url, sender, other, request)
        tokens, receipts = accept(url, sender, path, sources)
    worker_env = env | {"PRESSJET_SIGNING_P12_BASE64": certificate, "PRESSJET_SIGNING_P12_PASSPHRASE": "local-fixture"}
    with process(binary, "serve", env, out) as url:
        with process(binary, "worker", worker_env, out):
            check_artifacts(url, sender, path, tokens, receipts, sources, out)
            check_events(url, sender, other, path)
            check_automation(url, sender, other, request)
            check_billing(url, sender, other, member, (workspace, member_workspace), stripe_fixture)
            check_agreement_search(url, sender, other, request)
    check_email_code(binary, env, sender, out, request)
    print("Verified multi-document signing, approvals, search, recovery, automation, email OTP, organization usage and Stripe webhooks.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--output", type=Path)
    options = parser.parse_args()
    database = os.environ["PRESSJET_SIGNING_DATABASE_URL"]
    if options.output:
        options.output.mkdir()
        run(options.binary.resolve(), database, options.output.resolve())
    else:
        with tempfile.TemporaryDirectory(prefix="pressjet-cloud-") as directory:
            run(options.binary.resolve(), database, Path(directory))


if __name__ == "__main__":
    main()
