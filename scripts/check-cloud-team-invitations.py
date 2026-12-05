#!/usr/bin/env python3
"""Exercise invitation delivery, acceptance and scoped team roles for public workspaces."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import re
import runpy
import secrets
import socket
import tempfile

ROOT = Path(__file__).resolve().parents[1]
EMAIL = runpy.run_path(str(ROOT / "scripts/check-cloud-email-access.py"))
TEAM, NATIVE = EMAIL["TEAM"], EMAIL["NATIVE"]
call, exchange, process = (EMAIL[name] for name in ("call", "exchange", "process"))
begin, delivered, set_cookie = (EMAIL[name] for name in ("begin", "delivered", "set_cookie"))
SESSION, CONFIRM = (EMAIL[name] for name in ("SESSION", "CONFIRM"))
INVITES = "/cloud/v1/team/invitations"
MEMBERS = "/cloud/v1/team/members"
WORKSPACES = "/cloud/v1/workspaces"


def address():
    return "team-" + secrets.token_hex(8) + "@example.test"


def received_invite(mailbox, origin, address, workspace=None):
    message = mailbox.messages.get(timeout=15)
    assert message["To"].addresses[0].addr_spec == address
    assert str(message["Subject"]) == "Your PressJet Cloud team invitation"
    content = message.get_content()
    if workspace is not None:
        assert workspace in content
    match = re.search(re.escape(origin) + r"/team-invitation#([\w-]{32}\.[\w-]{43})", content)
    assert match, message.get_content()
    return match[1]


def run(binary, database, container, out):
    sql = EMAIL["PILOT"]["make_sql"](database, container)
    env, _, _, _, _ = TEAM["fixture"](out, database)
    env.pop("PRESSJET_SIGNING_OIDC_FILE", None)
    with socket.socket() as reserved:
        reserved.bind(("127.0.0.1", 0))
        port = reserved.getsockname()[1]
    origin = f"http://127.0.0.1:{port}"
    env.update(PRESSJET_PORT=str(port), PRESSJET_SIGNING_PANEL_ORIGIN=origin,
               PRESSJET_SIGNING_ORIGIN=origin, PRESSJET_SIGNING_EMAIL="local", PRESSJET_CLOUD_EMAIL_ACCESS="signup")

    def session_headers(headers):
        return {"Cookie": set_cookie(headers, "pressjet-panel"), "Origin": origin}

    def redeem(url, token, headers):
        _, response = call(url, "", "POST", CONFIRM, {"token": token}, 204, headers, with_headers=True)
        return session_headers(response)

    def owner(url, label):
        email = address()
        auth = begin(url, email, {"companyName": label, "displayName": label + " Owner"})
        return redeem(url, delivered(mailbox, email, origin), auth)

    def invite(url, administrator, address, role):
        body = {"email": address, "displayName": role.capitalize() + " Test", "role": role}
        response = call(url, "", "POST", INVITES, body, 201, administrator)
        assert response["delivery"] == "queued" and "token" not in response
        return response

    def verify(url, token):
        _, response = call(url, "", "POST", INVITES + "/verify", {"token": token}, 202,
                           TEAM["panel_origin"](url), with_headers=True)
        return {"Cookie": set_cookie(response, "pressjet-email"), "Origin": origin}

    def accelerate_cooldown(token):
        sql(f"UPDATE signing_cloud_email_attempts SET created_at = clock_timestamp() - interval '61 seconds' WHERE id = '{token.split('.')[0]}'")

    with NATIVE["inbox"]() as mailbox:
        env["PRESSJET_SIGNING_SMTP_PORT"] = str(mailbox.server_address[1])
        with process(binary, "serve", env, out) as url:
            # Queue an owner registration before the mail process starts.
            first_email = address()
            first_auth = begin(url, first_email, {"companyName": "Alba Studio", "displayName": "Alba Owner"})
        with process(binary, "serve", env, out) as url, process(binary, "mail", env, out):
            first = redeem(url, delivered(mailbox, first_email, origin), first_auth)
            second = owner(url, "Brisa Studio")
            first_profile = call(url, "", "GET", SESSION, headers=first)
            second_profile = call(url, "", "GET", SESSION, headers=second)
            first_workspace, second_workspace = first_profile["project"], second_profile["project"]
            assert first_workspace != second_workspace
            assert b'id="team-invitation-panel"' in call(url, "", "GET", "/workspace/team", headers=first)
            call(url, "", "POST", MEMBERS, {}, 403, first)

            reader_email = address()
            invitation = invite(url, first, reader_email, "viewer")
            waiting = INVITES + "/" + invitation["id"]
            assert not call(url, "", "GET", INVITES, headers=second)["invitations"]
            call(url, "", "DELETE", waiting, expected=404, headers=second)
            call(url, "", "POST", INVITES,
                 {"email": reader_email, "displayName": "Duplicate", "role": "admin"}, 409, first)
            token = received_invite(mailbox, origin, reader_email, "Alba Studio")
            assert token.startswith(invitation["id"] + ".")
            call(url, "", "GET", "/team-invitation")
            call(url, "", "POST", INVITES + "/verify", {"token": token}, 403)
            pending = verify(url, token)
            confirmation = delivered(mailbox, reader_email, origin)
            call(url, "", "POST", CONFIRM, {"token": confirmation}, 401, TEAM["panel_origin"](url))
            with ThreadPoolExecutor(max_workers=2) as executor:
                results = list(executor.map(
                    lambda _: exchange(url, "", "POST", CONFIRM, {"token": confirmation}, pending), range(2),
                ))
            assert sorted(result[0] for result in results) == [204, 401]
            reader = session_headers(next(result[1] for result in results if result[0] == 204))
            member = call(url, "", "GET", SESSION, headers=reader)["member"]
            assert member["role"] == "viewer" and member["displayName"] == "Viewer Test"
            assert not call(url, "", "GET", INVITES, headers=first)["invitations"]
            call(url, "", "GET", MEMBERS, expected=403, headers=reader)
            call(url, "", "POST", INVITES, {}, 403, reader)
            call(url, "", "POST", "/cloud/v1/documents", {}, 403, reader)
            call(url, "", "GET", "/cloud/v1/envelopes", headers=reader)
            assert call(url, "", "GET", SESSION, headers=reader)["project"] == first_workspace

            # The same verified mailbox may hold a different role in another workspace.
            accelerate_cooldown(confirmation)
            invite(url, second, reader_email, "sender")
            pending = verify(url, received_invite(mailbox, origin, reader_email))
            second_confirmation = delivered(mailbox, reader_email, origin)
            shared = redeem(url, second_confirmation, pending)
            assert call(url, "", "GET", SESSION, headers=shared)["member"]["role"] == "sender"
            workspaces = call(url, "", "GET", WORKSPACES, headers=shared)
            assert workspaces["current"] == second_workspace
            assert {w["id"] for w in workspaces["workspaces"]} == {first_workspace, second_workspace}
            call(url, "", "POST", WORKSPACES + "/switch", {"workspaceId": "foreign"}, 404, shared)
            call(url, "", "POST", WORKSPACES + "/switch", {"workspaceId": first_workspace}, 204, shared)
            assert call(url, "", "GET", SESSION, headers=shared)["member"] == member
            call(url, "", "POST", WORKSPACES + "/switch", {"workspaceId": second_workspace}, 204, shared)
            call(url, "", "POST", "/cloud/v1/documents", {}, 400, shared | {"Idempotency-Key": "team-sender"})

            # Logged-in teammates re-enter through the regular email option.
            accelerate_cooldown(second_confirmation)
            returning = begin(url, reader_email)
            returned = redeem(url, delivered(mailbox, reader_email, origin), returning)
            assert len(call(url, "", "GET", WORKSPACES, headers=returned)["workspaces"]) == 2

            admin_email = address()
            invite(url, first, admin_email, "admin")
            pending = verify(url, received_invite(mailbox, origin, admin_email))
            admin = redeem(url, delivered(mailbox, admin_email, origin), pending)
            call(url, "", "GET", MEMBERS, headers=admin)
            call(url, "", "GET", "/cloud/v1/organization", expected=403, headers=admin)
            owner_id = first_profile["member"]["id"]
            owners = call(url, "", "GET", MEMBERS, headers=first)["members"]
            owner_row = next(row for row in owners if row["id"] == owner_id)
            assert owner_row["workspaceOwner"]
            call(url, "", "PUT", MEMBERS + "/" + owner_id, {"version": owner_row["version"],
                 "displayName": owner_row["displayName"], "role": "viewer", "active": False}, 409, admin)

            revoked_email = address()
            revoked = invite(url, first, revoked_email, "viewer")
            pending = verify(url, received_invite(mailbox, origin, revoked_email))
            revoked_confirmation = delivered(mailbox, revoked_email, origin)
            call(url, "", "DELETE", INVITES + "/" + revoked["id"], expected=204, headers=first)
            call(url, "", "POST", CONFIRM, {"token": revoked_confirmation}, 401, pending)

            expired_email = address()
            expired = invite(url, first, expired_email, "sender")
            expired_token = received_invite(mailbox, origin, expired_email)
            sql(f"UPDATE signing_cloud_team_invites SET expires_at = clock_timestamp() - interval '1 second' WHERE id = '{expired['id']}'")
            call(url, "", "POST", INVITES + "/verify", {"token": expired_token}, 401, TEAM["panel_origin"](url))

            delegated_email = address()
            invite(url, admin, delegated_email, "viewer")
            pending = verify(url, received_invite(mailbox, origin, delegated_email))
            delegated = delivered(mailbox, delegated_email, origin)
            admin_id = call(url, "", "GET", SESSION, headers=admin)["member"]["id"]
            admin_row = next(row for row in call(url, "", "GET", MEMBERS, headers=first)["members"]
                             if row["id"] == admin_id)
            call(url, "", "PUT", MEMBERS + "/" + admin_id, {"version": admin_row["version"],
                 "displayName": admin_row["displayName"], "role": "sender", "active": True}, headers=first)
            call(url, "", "GET", SESSION, expected=401, headers=admin)
            call(url, "", "POST", CONFIRM, {"token": delegated}, 401, pending)
            history = call(url, "", "GET", "/cloud/v1/team/events", headers=first)["events"]
            assert any(event["memberId"] == member["id"] and event["actor"] == "member:" + owner_id
                       for event in history)
    print("Verified public team invitations, two-step email confirmation, scoped roles, workspace switching, replay, revocation, expiry and owner protection.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--database-container")
    options = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="pressjet-team-invitations-") as scratch:
        run(options.binary.resolve(), os.environ["PRESSJET_SIGNING_DATABASE_URL"],
            options.database_container, Path(scratch))
