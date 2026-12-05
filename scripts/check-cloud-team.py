#!/usr/bin/env python3
"""Verify workspace membership, author-only drafts and nontransferable panel sessions."""
import argparse
import base64
from hashlib import sha256
import json
import os
from pathlib import Path
import runpy
import secrets
import shutil
import tempfile

ROOT = Path(__file__).resolve().parents[1]
CLOUD = runpy.run_path(str(ROOT / "scripts/check-cloud-signing.py"))
call, process = (CLOUD[name] for name in ("call", "process"))
TEAM = "/cloud/v1/team"
MEMBERS = TEAM + "/members"
ENVELOPES = "/cloud/v1/envelopes"
DRAFTS = "/cloud/v1/drafts"
SESSION = "/v1/signing/panel-session"


def fixture(out, database):
    (out / "templates").mkdir()
    shutil.copyfile(ROOT / "examples/signing/servicio.template.json", out / "templates/servicio.template.json")
    env, owner, other = CLOUD["environment"](out, database)
    grants = json.loads(env["PRESSJET_SIGNING_PROJECTS"])
    grants["first"]["organizationAdmin"] = True
    grants["second"]["teamAdmin"] = True
    grants["automation"] = {"project": grants["first"]["project"], "templates": grants["first"]["templates"]}
    env["PRESSJET_SIGNING_PROJECTS"] = json.dumps(grants)
    keys = Path(env["PRESSJET_API_KEYS_FILE"])
    entries = json.loads(keys.read_text())
    automation = "pj_sk_" + secrets.token_urlsafe(32)
    entries["keys"].append({"id": "automation", "hash": "sha256:" + sha256(automation.encode()).hexdigest()})
    keys.write_text(json.dumps(entries))
    return env, owner, other, automation, grants


def panel_origin(url):
    return {"Origin": f"http://{url[0]}:{url[1]}"}


def ticket(url, admin, member):
    issued = call(url, admin, "POST", f"{MEMBERS}/{member['id']}/panel-links", expected=201)
    assert issued["expiresIn"] == 300
    return issued["url"].split("#login=", 1)[1]


def redeem(url, code, role, expected=200):
    body, headers = call(url, "", "POST", SESSION, {"ticket": code}, expected, panel_origin(url), with_headers=True)
    if expected != 200:
        assert "Set-Cookie" not in headers
        return None
    assert body["member"]["role"] == role
    assert "HttpOnly" in headers["Set-Cookie"] and "SameSite=Strict" in headers["Set-Cookie"]
    return {"Cookie": headers["Set-Cookie"].split(";", 1)[0], **panel_origin(url)}


def add(url, admin, external_id, display_name, role):
    return call(url, admin, "POST", MEMBERS, {"externalId": external_id, "displayName": display_name,
                                               "role": role}, expected=201)


def change(url, admin, member, **changes):
    values = {key: member[key] for key in ("displayName", "role", "active", "version")} | changes
    return call(url, admin, "PUT", f"{MEMBERS}/{member['id']}", values)


def run(binary, database, out):
    env, owner, other, automation, grants = fixture(out, database)
    identity = CLOUD["identity"](out)
    worker = env | {"PRESSJET_SIGNING_P12_BASE64": identity, "PRESSJET_SIGNING_P12_PASSPHRASE": "local-fixture"}
    with process(binary, "serve", env, out) as url:
        alice = add(url, owner, "directory:alice", "Alice Sender", "sender")
        bob = add(url, owner, "directory:bob", "Bob Sender", "sender")
        reader = add(url, owner, "directory:pat", "Pat Viewer", "viewer")
        manager = add(url, owner, "directory:manager", "Morgan Admin", "admin")
        second_membership = add(url, other, "directory:alice", "Alice at other workspace", "viewer")
        assert call(url, owner, "GET", MEMBERS + "?externalId=directory%3Aalice")["members"] == [alice]
        assert call(url, other, "GET", MEMBERS + "?externalId=directory%3Aalice")["members"] == [second_membership]
        call(url, automation, "GET", MEMBERS, expected=403)
        call(url, other, "POST", f"{MEMBERS}/{alice['id']}/panel-links", expected=404)
        call(url, owner, "POST", MEMBERS, {"externalId": alice["externalId"], "displayName": "Duplicate",
                                            "role": "viewer"}, expected=409)
        alice_code = ticket(url, owner, alice)
        alice_headers = redeem(url, alice_code, "sender")
        redeem(url, alice_code, None, 401)
        bob_headers = redeem(url, ticket(url, owner, bob), "sender")
        reader_headers = redeem(url, ticket(url, owner, reader), "viewer")
        manager_headers = redeem(url, ticket(url, owner, manager), "admin")
        foreign_headers = redeem(url, ticket(url, other, second_membership), "viewer")
        foreign_pending = ticket(url, other, second_membership)
        assert call(url, "", "GET", SESSION, headers=foreign_headers)["project"] == grants["second"]["project"]
        assert call(url, "", "GET", TEAM + "/events", headers=manager_headers)["events"][-1]["memberId"] == manager["id"]
        call(url, "", "POST", f"{MEMBERS}/{alice['id']}/panel-links", expected=401, headers=manager_headers)
        call(url, "", "GET", "/cloud/v1/organization", expected=403, headers=manager_headers)
        call(url, "", "GET", MEMBERS, expected=403, headers=alice_headers)
        call(url, "", "GET", "/cloud/v1/templates", expected=403, headers=reader_headers)

        template = call(url, "", "GET", "/cloud/v1/templates", headers=alice_headers)[0]
        source = {"templateId": template["id"], "templateSha256": template["sha256"],
                  "data": {"clausulas": "Original private to the workspace sender."}}
        route = "/cloud/v1/documents:render"
        first = call(url, "", "POST", route, source, 201, alice_headers | {"Idempotency-Key": "same"})
        repeated = call(url, "", "POST", route, source, 201, alice_headers | {"Idempotency-Key": "same"})
        assert repeated == first
        second = call(url, "", "POST", route, source, 201, bob_headers | {"Idempotency-Key": "same"})
        assert second["revisionId"] != first["revisionId"]
        assert call(url, "", "GET", first["pdfUrl"], headers=alice_headers).startswith(b"%PDF-")
        call(url, automation, "GET", first["pdfUrl"], expected=404)
        call(url, "", "GET", first["pdfUrl"], expected=404, headers=bob_headers)
        fields = f"/cloud/v1/documents/{first['revisionId']}/fields"
        call(url, "", "POST", fields, {"fields": first["fields"]}, expected=404,
             headers=bob_headers | {"Idempotency-Key": "cross-editor"})
        call(url, "", "GET", f"/cloud/v1/documents/{first['revisionId']}/pages/1", expected=404, headers=bob_headers)
        target = "/cloud/v1/documents"
        original = call(url, "", "GET", first["pdfUrl"], headers=alice_headers)
        packet = {"pdf": base64.b64encode(original).decode(), "fields": []}
        private_upload = call(url, "", "POST", target, packet, 201, alice_headers | {"Idempotency-Key": "shared"})
        another_upload = call(url, "", "POST", target, packet, 201, bob_headers | {"Idempotency-Key": "shared"})
        assert private_upload["revisionId"] != another_upload["revisionId"]
        call(url, "", "GET", private_upload["pdfUrl"], expected=404, headers=bob_headers)
        content = {"documents": [CLOUD["reference"](doc) for doc in (first, private_upload)],
                   "recipients": [{"role": "cliente", "email": "client@example.test", "kind": "signer", "stage": 1},
                                  {"role": "empresa", "email": "company@example.test", "kind": "signer", "stage": 2}]}
        draft = call(url, "", "POST", DRAFTS, content, expected=201, headers=alice_headers)
        private_draft = f"{DRAFTS}/{draft['draftId']}"
        call(url, automation, "GET", private_draft, expected=404)
        call(url, "", "GET", private_draft, expected=404, headers=bob_headers)
        call(url, "", "GET", private_draft, expected=403, headers=reader_headers)
        call(url, "", "PUT", private_draft, {"version": 1, "contents": draft["contents"]}, 404, bob_headers)
        call(url, "", "POST", private_draft + "/send", {"version": 1}, 404, bob_headers)
        call(url, "", "POST", ENVELOPES, content, expected=404,
             headers=bob_headers | {"Idempotency-Key": "cross-editor"})
        registered = call(url, owner, "GET", "/cloud/v1/templates")[0]
        call(url, "", "POST", ENVELOPES + ":generate-and-send", {
            "templateId": registered["id"], "templateSha256": registered["sha256"],
            "data": {}, "recipients": content["recipients"],
        }, expected=403, headers=alice_headers | {"Idempotency-Key": "registered-template"})
        opened = call(url, "", "POST", private_draft + "/send", {"version": 1}, 201, alice_headers)
        path = f"{ENVELOPES}/{opened['envelopeId']}"
        assert call(url, "", "GET", first["pdfUrl"], headers=bob_headers) == original
        call(url, "", "GET", private_draft, expected=404, headers=bob_headers)
        assert call(url, "", "GET", ENVELOPES, headers=reader_headers)["envelopes"][0]["envelopeId"] == opened["envelopeId"]
        assert not call(url, "", "GET", ENVELOPES, headers=foreign_headers)["envelopes"]
        call(url, "", "GET", path, expected=404, headers=foreign_headers)
        delegated = call(url, "", "GET", path, headers=reader_headers)
        assert delegated["sentByMemberId"] == alice["id"] and not delegated["invitations"] and delegated["invitation"] is None
        call(url, "", "POST", path + "/revoke", expected=403, headers=reader_headers)
        call(url, "", "POST", ENVELOPES, content, expected=403,
             headers=reader_headers | {"Idempotency-Key": "read-only"})
        copy = call(url, "", "POST", path + "/duplicate", expected=201, headers=bob_headers)
        call(url, "", "GET", f"{DRAFTS}/{copy['draftId']}", expected=404, headers=alice_headers)

        for role in ("cliente", "empresa"):
            view = call(url, "", "GET", path, headers=alice_headers)
            invitation = next(item["path"] for item in view["invitations"] if item["role"] == role)
            recipient = invitation.split("#", 1)[1]
            call(url, recipient, "POST", CLOUD["INVITE"], CLOUD["decision"](url, recipient))
        with process(binary, "worker", worker, out):
            CLOUD["until_ready"](url, owner, path)
            assert call(url, "", "GET", path + "/documents/1/pdf", headers=reader_headers).startswith(b"%PDF-")
            assert call(url, "", "GET", path + "/documents/2/original", headers=reader_headers) == original
            assert call(url, "", "GET", path + "/certificate", headers=reader_headers).startswith(b"%PDF-")
            call(url, "", "GET", path + "/documents/1/pdf", expected=404, headers=foreign_headers)
        pending = ticket(url, owner, alice)
        renamed = change(url, owner, alice, displayName="Alice Updated")
        assert call(url, "", "GET", SESSION, headers=alice_headers)["member"]["displayName"] == "Alice Updated"
        call(url, owner, "PUT", f"{MEMBERS}/{alice['id']}", {
            "version": alice["version"], "role": "viewer", "active": False, "displayName": "Stale",
        }, expected=409)
        disabled = change(url, owner, renamed, role="viewer", active=False)
        assert not disabled["active"]
        call(url, "", "GET", path, expected=401, headers=alice_headers)
        call(url, owner, "POST", f"{MEMBERS}/{alice['id']}/panel-links", expected=404)
        reactivated = change(url, owner, disabled, active=True)
        redeem(url, pending, None, 401)
        call(url, "", "GET", path, expected=401, headers=alice_headers)
        replacement = redeem(url, ticket(url, owner, reactivated), "viewer")

    grants["second"].pop("teamAdmin")
    downgraded = env | {"PRESSJET_SIGNING_PROJECTS": json.dumps(grants)}
    with process(binary, "serve", downgraded, out) as url:
        restored = call(url, "", "GET", SESSION, headers=replacement)
        assert restored["member"]["id"] == alice["id"]
        assert restored["member"]["role"] == "viewer"
        assert call(url, "", "GET", path, headers=replacement)["status"] == "available"
        call(url, "", "GET", SESSION, expected=401, headers=foreign_headers)
        redeem(url, foreign_pending, None, 401)
        assert [event["type"] for event in call(url, owner, "GET", TEAM + "/events")["events"]].count("updated") == 3
    print("Verified team roles, private drafts and revisions, sent artifacts, revocation and restart.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="pressjet-team-") as out:
        run(args.binary.resolve(), os.environ["PRESSJET_SIGNING_DATABASE_URL"], Path(out))
