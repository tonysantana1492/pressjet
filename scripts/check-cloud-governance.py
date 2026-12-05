#!/usr/bin/env python3
"""Verify authenticator policy, per-recipient codes, verified decisions and privacy retention."""
import argparse
import base64
import hashlib
import hmac
import os
from pathlib import Path
import re
import runpy
import secrets
import socket
import tempfile
import time
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = runpy.run_path(str(ROOT / "scripts/check-cloud-self-service.py"))
call, process = FIXTURE["call"], FIXTURE["process"]
NATIVE, TEAM, EMAIL = (FIXTURE[key] for key in ("NATIVE", "TEAM", "EMAIL"))
BASE = "/cloud/v1"
INVITATION = BASE + "/invitation"
ENVELOPES = BASE + "/envelopes"
SECURITY = BASE + "/security"
AUTH = SECURITY + "/authenticator"
PRIVACY = BASE + "/privacy"


def sign_in(url, mailbox, address):
    browser = EMAIL["begin"](url, address)
    token = EMAIL["delivered"](mailbox, address, TEAM["panel_origin"](url)["Origin"])
    _, headers = call(url, "", "POST", EMAIL["CONFIRM"], {"token": token}, 204, browser, with_headers=True)
    return {"Cookie": EMAIL["set_cookie"](headers, "pressjet-panel"), **TEAM["panel_origin"](url)}


def enroll(url, browser):
    leaked = call(url, "", "POST", AUTH, headers=browser)
    assert leaked["uri"].startswith("otpauth://totp/") and len(leaked["secret"]) == 32
    secret = base64.b32decode(leaked["secret"])
    mac = hmac.digest(secret, (int(time.time()) // 30).to_bytes(8, "big"), "sha1")
    offset = mac[-1] & 15
    code = str((int.from_bytes(mac[offset:offset + 4], "big") & 0x7fffffff) % 1_000_000).zfill(6)
    verified = call(url, "", "POST", AUTH + "/verify", {"code": code}, headers=browser)
    assert len(set(verified["recoveryCodes"])) == 10
    call(url, "", "POST", AUTH + "/verify", {"code": code}, 403, browser)
    return verified["recoveryCodes"]


def assign_codes(url, cookie, document):
    shared = "shared-governance@example.test"
    names = ["Ada Example", "Lin Example"]
    codes = [secrets.token_urlsafe(24), secrets.token_urlsafe(24)]
    recipients = [
        {"role": role, "kind": "signer", "stage": 1, "email": shared, "expectedName": name,
         "auth": "external_code", "accessCodeSha256": hashlib.sha256(code.encode()).hexdigest()}
        for role, name, code in zip(["primary", "secondary"], names, codes)
    ]
    body = {"documents": [document], "recipients": recipients}
    call(url, "", "POST", ENVELOPES, body | {"recipients": [recipients[0],
         recipients[1] | {"accessCodeSha256": recipients[0]["accessCodeSha256"]}]},
         400, cookie | {"Idempotency-Key": "duplicate-shared-code"})
    sent = call(url, "", "POST", ENVELOPES, body, 201, cookie | {"Idempotency-Key": "shared-codes"})
    return sent["envelopeId"], codes, names, shared


def delivered_signers(mailbox, url, shared, names):
    delivered = {}
    for _ in names:
        message = mailbox.messages.get(timeout=15)
        assert message["To"].addresses[0].addr_spec == shared
        body = message.get_content()
        name = next(name for name in names if name in body)
        delivered[name] = re.search(re.escape(url) + r"/sign#(v2_[A-Za-z0-9_-]{43})", body)[1]
    return delivered


def decide(url, token, code, wrong_code, name):
    rejected = call(url, token, "GET", INVITATION, expected=403)
    assert rejected["error"]["details"]["method"] == "external_code"
    call(url, token, "POST", INVITATION + "/challenge/verify", {"code": wrong_code}, 403)
    proof = call(url, token, "POST", INVITATION + "/challenge/verify", {"code": code})
    headers = {"X-PressJet-Access": proof["accessToken"]}
    # A tab reload can verify the privately shared code again. The older proof is revoked.
    resumed = call(url, token, "POST", INVITATION + "/challenge/verify", {"code": code})
    assert resumed["accessToken"] != proof["accessToken"]
    call(url, token, "GET", INVITATION, expected=403, headers=headers)
    headers = {"X-PressJet-Access": resumed["accessToken"]}
    view = call(url, token, "GET", INVITATION, headers=headers)
    assert view["verifyDecision"] and view["expectedName"] == name
    body = {"revisionId": view["revisionId"], "pdfSha256": view["pdfSha256"], "action": "accept",
            "name": name, "consent": True, "consentVersion": view["consentVersion"],
            "priorAcceptanceId": None, "signatureMeaning": "signature"}
    challenge = call(url, token, "POST", INVITATION, body, 403, headers)
    assert challenge["error"]["code"] == "decision_challenge_required"
    digest = challenge["error"]["details"]["decisionSha256"]
    call(url, token, "POST", INVITATION + "/challenge?decisionSha256=" + digest, expected=202, headers=headers)
    call(url, token, "POST", INVITATION + "/challenge/verify",
         {"code": code, "decisionSha256": "0" * 64}, 403)
    proof = call(url, token, "POST", INVITATION + "/challenge/verify",
                 {"code": code, "decisionSha256": digest})
    new_headers = {"X-PressJet-Access": proof["accessToken"]}
    assert call(url, token, "POST", INVITATION, body | {"name": "Different"}, 403,
                new_headers)["error"]["code"] == "decision_challenge_required"
    receipt = call(url, token, "POST", INVITATION, body, headers=new_headers)
    assert receipt["verifiedDecisionSha256"] == digest
    assert receipt["accessMethod"] == "invitation-link+external-code"
    assert receipt == call(url, token, "POST", INVITATION, body, headers=new_headers)


def check_erasure(binary, url, owner, outsider, env, scratch, sql, envelope, shared):
    path = ENVELOPES + "/" + envelope
    privacy_path = PRIVACY + "/envelopes/" + envelope + "/hold"
    request = {"email": shared}
    records = call(url, "", "POST", PRIVACY + "/subjects:export", request, headers=owner)["entries"]
    assert len(records) == 2 and all(item["decision"]["signatureMeaning"] == "signature" for item in records)
    assert not call(url, "", "POST", PRIVACY + "/subjects:export", request, headers=outsider)["entries"]
    first = records[0]
    erasure = {"participantId": first["participantId"], "expectedEmail": shared}
    call(url, "", "POST", PRIVACY + "/requests", erasure, 409, owner)
    call(url, "", "PUT", privacy_path, {"held": True}, headers=owner)
    assert re.fullmatch(r"[A-Za-z0-9_-]{32}", envelope)
    worker = env | {"PRESSJET_SIGNING_P12_BASE64": TEAM["CLOUD"]["identity"](scratch),
                    "PRESSJET_SIGNING_P12_PASSPHRASE": "local-fixture"}
    with process(binary, "worker", worker, scratch):
        for _ in range(120):
            if call(url, "", "GET", path, headers=owner)["status"] == "available":
                break
            time.sleep(.1)
        else:
            raise AssertionError("Agreement did not finish.")
    sql("UPDATE signing_envelopes SET artifact_expires_at = clock_timestamp() - interval '1 second' "
        f"WHERE id = '{envelope}'")
    with process(binary, "worker", worker, scratch):
        time.sleep(.3)
        assert call(url, "", "GET", path + "/documents/1/pdf", headers=owner).startswith(b"%PDF-")
    call(url, "", "PUT", privacy_path, {"held": False}, headers=owner)
    with process(binary, "worker", worker, scratch):
        for _ in range(120):
            if NATIVE["exchange"](url, "", "GET", path + "/documents/1/pdf", headers=owner)[0] == 410:
                break
            time.sleep(.1)
        else:
            raise AssertionError("Signed files remained after release.")
    scheduled = call(url, "", "POST", PRIVACY + "/requests", erasure, 202, owner)
    assert scheduled == call(url, "", "POST", PRIVACY + "/requests", erasure, 202, owner)
    canceled = PRIVACY + "/requests/" + scheduled["id"]
    call(url, "", "DELETE", canceled, expected=404, headers=outsider)
    call(url, "", "DELETE", canceled, expected=204, headers=owner)
    scheduled = call(url, "", "POST", PRIVACY + "/requests", erasure, 202, owner)
    identifier = scheduled["id"]
    assert re.fullmatch(r"[A-Za-z0-9_-]{32}", identifier)
    sql("UPDATE signing_cloud_privacy_requests SET eligible_at=clock_timestamp()-interval '1 second'"
        f" WHERE id='{identifier}'")
    with process(binary, "worker", worker, scratch):
        for _ in range(120):
            found = call(url, "", "GET", PRIVACY + "/requests", headers=owner)["requests"]
            if any(item["id"] == identifier and item["status"] == "completed" for item in found):
                break
            time.sleep(.1)
        else:
            raise AssertionError(found)
    records = call(url, "", "POST", PRIVACY + "/subjects:export", request, headers=owner)["entries"]
    assert len(records) == 1 and records[0]["participantId"] != erasure["participantId"]
    assert "recipient_erasure_completed" in {event["kind"] for event in
                                              call(url, "", "GET", SECURITY + "/events", headers=owner)["events"]}


def check_private_batch(url, owner, document):
    template = "/cloud/v1/envelope-templates/private-batch/versions"
    call(url, "", "POST", template, {"primaryDocument": document, "roles": [
        {"role": role, "kind": "signer", "stage": 1, "auth": "external_code"}
        for role in ("primary", "secondary")
    ]}, 201, owner)
    codes = [hashlib.sha256(secrets.token_urlsafe(24).encode()).hexdigest() for _ in range(2)]
    columns = ",".join(f"{column}.{role}" for role in ("primary", "secondary")
                       for column in ("recipient", "recipientName", "recipientCodeSha256"))
    shared = "batch-shared@example.test"
    assignment = ",".join((shared, "Ada Batch", codes[0], shared, "Lin Batch", codes[1]))
    payload = {"envelopeTemplate": {"id": "private-batch", "version": 1}, "csv": columns + "\n" + assignment}
    route = "/cloud/v1/batches"
    preview = call(url, "", "POST", route + ":preview", payload, headers=owner)
    assert preview["rows"][0]["valid"] and preview["rows"][0]["recipients"] == 2, preview
    duplicated = payload | {"csv": payload["csv"].replace(codes[1], codes[0])}
    assert not call(url, "", "POST", route + ":preview", duplicated, headers=owner)["rows"][0]["valid"]
    started = call(url, "", "POST", route, payload, 202, owner | {"Idempotency-Key":"private-batch"})
    for _ in range(120):
        row, = call(url, "", "GET", route + "/" + started["batchId"], headers=owner)["rows"]
        assert row["status"] != "failed", row
        if row["status"] == "available":
            assert row["result"]["envelopeId"]
            return
        time.sleep(.1)
    raise AssertionError("Private-code batch did not dispatch.")


def run(binary, database, container, scratch):
    sql = EMAIL["PILOT"]["make_sql"](database, container)
    env, *_ = TEAM["fixture"](scratch, database)
    with socket.socket() as reserved:
        reserved.bind(("127.0.0.1", 0))
        port = reserved.getsockname()[1]
    origin = f"http://127.0.0.1:{port}"
    env.update(PRESSJET_PORT=str(port), PRESSJET_SIGNING_PANEL_ORIGIN=origin,
               PRESSJET_SIGNING_ORIGIN=origin, PRESSJET_SIGNING_EMAIL="local", PRESSJET_CLOUD_EMAIL_ACCESS="signup")
    with NATIVE["inbox"]() as mailbox:
        env["PRESSJET_SIGNING_SMTP_PORT"] = str(mailbox.server_address[1])
        with process(binary, "serve", env, scratch) as url, process(binary, "mail", env, scratch):
            address = secrets.token_hex(8) + "@example.test"
            browser = EMAIL["begin"](url, address, {"companyName": "Governed Cloud", "displayName": "Owner"})
            link = EMAIL["delivered"](mailbox, address, origin)
            _, headers = call(url, "", "POST", EMAIL["CONFIRM"], {"token": link}, 204, browser, with_headers=True)
            owner = {"Cookie": EMAIL["set_cookie"](headers, "pressjet-panel"), **TEAM["panel_origin"](url)}
            outsider = FIXTURE["register"](url, mailbox, "Unrelated Tenant")
            enroll(url, outsider)
            policy = {"requireMfa": True, "requireVerifiedDecisions": True}
            call(url, "", "POST", SECURITY + "/policy", policy, 403, owner)
            recovery = enroll(url, owner)
            call(url, "", "POST", SECURITY + "/policy", policy, headers=owner)
            # Confirm fresh sign-in cannot use normal sender entry points before MFA.
            sql("UPDATE signing_cloud_email_attempts SET created_at=clock_timestamp()-interval '61 seconds'"
                f" WHERE email='{address}'")
            returning = sign_in(url, mailbox, address)
            assert call(url, "", "GET", ENVELOPES, headers=returning, expected=403)["error"]["code"] == "second_factor_required"
            call(url, "", "POST", AUTH + "/verify", {"code": recovery[0]}, headers=returning)
            call(url, "", "POST", AUTH + "/verify", {"code": recovery[0]}, 403, returning)
            document = FIXTURE["upload_form"](binary, url, returning, scratch)
            identifier, codes, names, shared = assign_codes(url, returning, document)
            tokens = delivered_signers(mailbox, origin, shared, names)
            corrected_code = secrets.token_urlsafe(24)
            call(url, "", "POST", ENVELOPES + "/" + identifier + "/recipients/secondary/reassign",
                 {"expectedEmail": shared, "email": shared,
                  "accessCodeSha256": hashlib.sha256(corrected_code.encode()).hexdigest()}, headers=returning)
            corrected = delivered_signers(mailbox, origin, shared, [names[1]])
            call(url, tokens[names[1]], "GET", INVITATION, expected=404)
            tokens.update(corrected)
            codes[1] = corrected_code
            settings_path = BASE + "/workspace/settings"
            settings = call(url, "", "GET", settings_path, headers=returning)
            call(url, "", "PUT", settings_path,
                 {"version": settings["version"], "brandName": "", "accent": "orange",
                  "embedOrigins": [FIXTURE["ORIGIN"]], "publicVerification": False}, headers=returning)
            embedded = call(url, "", "POST", ENVELOPES + "/" + identifier + "/embed-sessions",
                            {"role": "primary", "origin": FIXTURE["ORIGIN"]}, 201, returning)
            iframe = urlsplit(embedded["url"])
            assert b"data-embed-origin" in call(url, "", "GET", iframe.path)
            # One parallel signer uses a restricted iframe session, and the other opens the direct link.
            decide(url, iframe.fragment, codes[0], codes[1], names[0])
            decide(url, tokens[names[1]], codes[1], codes[0], names[1])
            check_erasure(binary, url, returning, outsider, env, scratch, sql, identifier, shared)
            check_private_batch(url, returning, document)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--database-container")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="pressjet-cloud-governance-") as scratch:
        run(args.binary.resolve(), os.environ["PRESSJET_SIGNING_DATABASE_URL"], args.database_container, Path(scratch))
    print("Verified MFA, private codes, bound signing decisions, retention holds and audited erasure.")
