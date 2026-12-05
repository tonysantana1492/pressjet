#!/usr/bin/env python3
"""Verify scoped integration keys, consent snapshots, thumbnails and durable events."""

import argparse
import base64
from hashlib import sha256
import json
import os
from pathlib import Path
import runpy
import socket
import tempfile
import time

GOV = runpy.run_path(str(Path(__file__).with_name("check-cloud-governance.py")))
WEBHOOKS = runpy.run_path(str(Path(__file__).with_name("check-cloud-webhooks.py")))
TEAM = GOV["TEAM"]
CLOUD = TEAM["CLOUD"]
call, process = TEAM["call"], TEAM["process"]
BASE = "/cloud/v1"
KEYS = BASE + "/security/integration-keys"
POLICY = BASE + "/security/agreement-policy"
ENVELOPES = BASE + "/envelopes"
INVITATION = BASE + "/invitation"


def run(binary, database, container, scratch):
    sql = GOV["EMAIL"]["PILOT"]["make_sql"](database, container)
    env, owner, outsider, _, grants = TEAM["fixture"](scratch, database)
    with socket.socket() as reserved:
        reserved.bind(("127.0.0.1", 0))
        port = reserved.getsockname()[1]
    origin = f"http://127.0.0.1:{port}"
    env.update(PRESSJET_PORT=str(port), PRESSJET_SIGNING_PANEL_ORIGIN=origin,
               PRESSJET_SIGNING_ORIGIN=origin, PRESSJET_SIGNING_EMAIL="local")
    with GOV["NATIVE"]["inbox"]() as mailbox, WEBHOOKS["receiver"]() as receiver:
        env["PRESSJET_SIGNING_SMTP_PORT"] = str(mailbox.server_address[1])
        key = base64.urlsafe_b64encode(WEBHOOKS["RECEIVER_KEY"]).decode().rstrip("=")
        config = scratch / "tracking-webhooks.json"
        config.write_text(json.dumps({grants["first"]["project"]: {"tracking": {
            "url": f"http://127.0.0.1:{receiver.server_port}/healthy", "secret": key,
        }}}))
        check_products(binary, env | {"PRESSJET_SIGNING_WEBHOOKS_FILE": str(config)},
                       owner, outsider, sql, scratch, mailbox, receiver)
    manual_env = {key: value for key, value in env.items() if key != "PRESSJET_SIGNING_EMAIL"}
    with process(binary, "serve", manual_env, scratch) as url:
        check_read_key_without_mail(url, owner)


def check_read_key_without_mail(url, owner):
    admin = TEAM["add"](url, owner, "test:manual-integration-owner", "Manual Integration Owner", "admin")
    browser = TEAM["redeem"](url, TEAM["ticket"](url, owner, admin), "admin")
    GOV["enroll"](url, browser)
    reader = call(url, "", "POST", KEYS, {"label": "Export", "scope": "read", "expiresInDays": 1},
                  201, browser)["token"]
    contents = CLOUD["contents"](url, owner, 1)
    envelope = CLOUD["send"](url, owner, ENVELOPES, contents, "manual-access")
    path = ENVELOPES + "/" + envelope["envelopeId"]
    assert call(url, owner, "GET", path)["invitations"]
    restricted = call(url, reader, "GET", path)
    assert not restricted["invitations"] and restricted["invitation"] is None


def check_products(binary, env, owner, outsider, sql, scratch, mailbox, receiver):
    with process(binary, "serve", env, scratch) as url:
        admin = TEAM["add"](url, owner, "test:integration-owner", "Integration Owner", "admin")
        browser = TEAM["redeem"](url, TEAM["ticket"](url, owner, admin), "admin")
        call(url, "", "GET", KEYS, expected=403, headers=browser)
        GOV["enroll"](url, browser)
        policy = call(url, "", "GET", POLICY, headers=browser)
        assert policy == {"version": 0, "consent": None, "requireRegulatedRecords": False}
        text = "I consent to retain this agreement with the project records."
        change = {"version": 0, "consent": text, "requireRegulatedRecords": False}
        assert call(url, "", "PUT", POLICY, change, headers=browser)["version"] == 1
        call(url, "", "PUT", POLICY, change, 409, browser)
        args = {"label": "Sample integration", "scope": "read", "expiresInDays": 14}
        reader = call(url, "", "POST", KEYS, args, 201, browser)
        sender = call(url, "", "POST", KEYS, args | {"scope": "send"}, 201, browser)
        entries = call(url, "", "GET", KEYS, headers=browser)["keys"]
        assert {entry["id"] for entry in entries} == {reader["id"], sender["id"]}
        assert all("token" not in entry and entry["active"] for entry in entries)
        call(url, reader["token"], "GET", KEYS, expected=403)
        call(url, sender["token"], "GET", BASE + "/team/members", expected=403)
        contents = CLOUD["contents"](url, sender["token"], 1)
        CLOUD["send"](url, reader["token"], ENVELOPES, contents, "forbidden", 403)
        envelope = CLOUD["send"](url, sender["token"], ENVELOPES, contents, "product-check")
        path = ENVELOPES + "/" + envelope["envelopeId"]
        thumb = call(url, reader["token"], "GET", path + "/thumbnail")
        assert thumb.startswith(b"\x89PNG\r\n\x1a\n") and len(thumb) < 256_000
        assert call(url, reader["token"], "GET", path + "/thumbnail") == thumb
        call(url, outsider, "GET", path + "/thumbnail", expected=404)

        call(url, "", "PUT", POLICY,
             {"version": 1, "consent": "New text", "requireRegulatedRecords": True}, headers=browser)
        blocked = CLOUD["send"](url, sender["token"], ENVELOPES, contents, "require-regulated", 409)
        assert blocked["error"]["code"] == "regulated_records_required"
        legacy_template = call(url, owner, "GET", "/v1/signing/templates")[0]
        legacy = call(url, owner, "POST", "/v1/signing/revisions", {
            "templateId": legacy_template["id"], "templateSha256": legacy_template["sha256"],
            "data": {"clausulas": "Legacy route policy check."},
        }, 201, {"Idempotency-Key": "legacy-prepare"})
        failed = call(url, owner, "POST", "/v1/signing/envelopes", CLOUD["reference"](legacy) |
                      {"recipients": ["customer@example.test", "business@example.test"]}, 409)
        assert failed["error"]["code"] == "regulated_records_required"
        with process(binary, "mail", env, scratch):
            client = mailbox.token("client@example.test", "Agreement ready for your signature",
                                   TEAM["panel_origin"](url)["Origin"] + "/sign")
        view = call(url, client, "GET", INVITATION)
        assert view["consent"].endswith("\n\n" + text)
        assert view["consentVersion"] == "workspace-sha256:" + sha256(view["consent"].encode()).hexdigest()
        statement = CLOUD["decision"](url, client)
        call(url, client, "POST", INVITATION, statement | {"consentVersion": "invalid"}, 422)
        receipt = call(url, client, "POST", INVITATION, statement)
        assert receipt["consent"] == view["consent"]
        call(url, "", "DELETE", KEYS + "/" + reader["id"], expected=204, headers=browser)
        call(url, reader["token"], "GET", path, expected=401)
        assert call(url, sender["token"], "GET", path)["envelopeId"] == envelope["envelopeId"]
        sql(f"UPDATE signing_envelopes SET expires_at=now()-interval '1 second' WHERE id='{envelope['envelopeId']}'")
        p12 = CLOUD["identity"](scratch)
        worker = env | {"PRESSJET_SIGNING_P12_BASE64": p12, "PRESSJET_SIGNING_P12_PASSPHRASE": "local-fixture"}
        with process(binary, "worker", worker, scratch):
            for _ in range(100):
                feed = call(url, owner, "GET", path + "/events")["events"]
                if feed[-1]["type"] == "expired":
                    break
                time.sleep(.12)
            else:
                raise AssertionError((scratch / "worker.log").read_text())
        assert [event["type"] for event in feed] == ["sent", "viewed", "accepted", "expired"]

        def messages_delivered():
            with receiver.lock:
                tracking = [record for record in receiver.received if record[2]["type"] in
                            {"envelope.viewed", "envelope.expired"}]
            return tracking if len(tracking) >= 2 else None

        delivered = WEBHOOKS["wait_for"](messages_delivered)
        assert {record[2]["type"] for record in delivered} == {"envelope.viewed", "envelope.expired"}
        assert all(record[3] == [WEBHOOKS["RECEIVER_KEY"]] for record in delivered)
        call(url, "", "PUT", POLICY,
             {"version": 2, "consent": None, "requireRegulatedRecords": False}, headers=browser)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--database-container")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="pressjet-cloud-product-") as directory:
        run(args.binary.resolve(), os.environ["PRESSJET_SIGNING_DATABASE_URL"], args.database_container,
            Path(directory))
    print("Verified scoped workspace credentials, immutable consent, workspace policy, thumbnails, and durable events.")
