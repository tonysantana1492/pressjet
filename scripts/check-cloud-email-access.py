#!/usr/bin/env python3
"""Verify public email signup and login against PostgreSQL and a local SMTP inbox."""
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
NATIVE = runpy.run_path(str(ROOT / "scripts/check-native-signing.py"))
TEAM = runpy.run_path(str(ROOT / "scripts/check-cloud-team.py"))
PILOT = runpy.run_path(str(ROOT / "scripts/check-pilot-scenarios.py"))
ROUTE = "/cloud/v1/email-access"
CONFIRM = ROUTE + "/confirm"
SESSION = TEAM["SESSION"]
call, exchange, process = (NATIVE[name] for name in ("call", "exchange", "process"))


def set_cookie(headers, name):
    return next(value.split(";", 1)[0] for value in headers.get_all("Set-Cookie") or []
                if value.startswith(name + "="))


def begin(url, email, signup=None, previous=None):
    body = {"email": email}
    if signup is not None:
        body["signup"] = signup
    headers = TEAM["panel_origin"](url) | ({"Cookie": previous} if previous else {})
    result, response = call(url, "", "POST", ROUTE, body, expected=202, headers=headers, with_headers=True)
    assert result == {"status": "check_email"}
    assert "; HttpOnly; SameSite=Strict; Max-Age=600" in response["Set-Cookie"]
    return {"Cookie": set_cookie(response, "pressjet-email"), **TEAM["panel_origin"](url)}


def delivered(mailbox, address, origin):
    message = mailbox.messages.get(timeout=15)
    assert message["To"].addresses[0].addr_spec == address
    assert str(message["Subject"]) == "Your PressJet Cloud sign-in link"
    match = re.search(re.escape(origin) + r"/email-access#([\w-]{32}\.[\w-]{43})", message.get_content())
    assert match, message.get_content()
    return match[1]


def run(binary, database, container, out):
    sql = PILOT["make_sql"](database, container)
    env, _, _, _, _ = TEAM["fixture"](out, database)
    env.pop("PRESSJET_SIGNING_OIDC_FILE", None)
    with socket.socket() as reserved:
        reserved.bind(("127.0.0.1", 0))
        port = reserved.getsockname()[1]
    origin = f"http://127.0.0.1:{port}"
    env.update(PRESSJET_PORT=str(port), PRESSJET_SIGNING_PANEL_ORIGIN=origin,
               PRESSJET_SIGNING_ORIGIN=origin, PRESSJET_SIGNING_EMAIL="local",
               PRESSJET_CLOUD_EMAIL_ACCESS="signup")
    address = "owner-" + secrets.token_hex(8) + "@example.test"
    profile_input = {"companyName": "  Andes Legal  ", "displayName": " Ana "}
    with NATIVE["inbox"]() as mailbox:
        env["PRESSJET_SIGNING_SMTP_PORT"] = str(mailbox.server_address[1])
        with process(binary, "serve", env, out) as url:
            assert b"Sign in with email" in call(url, "", "GET", "/")
            assert b"Continue with email" in call(url, "", "GET", "/register")
            call(url, "", "POST", ROUTE, {"email": address}, expected=403)
            begin(url, address)
            signup = begin(url, address, profile_input)
            begin(url, address, profile_input)
            call(url, "", "GET", SESSION, expected=401, headers=signup)
        with process(binary, "serve", env, out) as url, process(binary, "mail", env, out):
            token = delivered(mailbox, address, origin)
            assert len(mailbox.attempts) == 2 and mailbox.attempts[0] == mailbox.attempts[1]
            mailbox.quiet()
            call(url, "", "GET", "/email-access")
            call(url, "", "POST", CONFIRM, {"token": token}, expected=401, headers=TEAM["panel_origin"](url))
            call(url, "", "POST", CONFIRM, {"token": token}, expected=403, headers={"Cookie": signup["Cookie"]})
            invalid = token[:-1] + ("A" if not token.endswith("A") else "B")
            call(url, "", "POST", CONFIRM, {"token": invalid}, expected=401, headers=signup)
            with ThreadPoolExecutor(max_workers=2) as executor:
                results = list(executor.map(
                    lambda _: exchange(url, "", "POST", CONFIRM, {"token": token}, signup), range(2),
                ))
            assert sorted(result[0] for result in results) == [204, 401]
            headers = next(result[1] for result in results if result[0] == 204)
            session = {"Cookie": set_cookie(headers, "pressjet-panel"), **TEAM["panel_origin"](url)}
            profile = call(url, "", "GET", SESSION, headers=session)
            assert profile["organizationName"] == "Andes Legal"
            assert profile["member"]["displayName"] == "Ana" and profile["member"]["role"] == "admin"
            call(url, "", "GET", "/cloud/v1/organization", headers=session)
            members = call(url, "", "GET", "/cloud/v1/team/members", headers=session)["members"]
            assert [m["id"] for m in members if m["workspaceOwner"]] == [profile["member"]["id"]]
            call(url, "", "DELETE", SESSION, expected=204, headers=session)
            call(url, "", "GET", SESSION, expected=401, headers=session)

        sql(f"UPDATE signing_cloud_email_attempts SET created_at = clock_timestamp() - interval '61 seconds' WHERE id = '{token.split('.')[0]}'")
        paused = env | {"PRESSJET_CLOUD_EMAIL_ACCESS": "signin"}
        with process(binary, "serve", paused, out) as url, process(binary, "mail", paused, out):
            call(url, "", "GET", "/register", expected=404)
            call(url, "", "POST", ROUTE, {"email": address, "signup": profile_input},
                 expected=404, headers=TEAM["panel_origin"](url))
            access = begin(url, address.replace("example.test", "EXAMPLE.TEST"))
            token = delivered(mailbox, address, origin)
            _, headers = call(url, "", "POST", CONFIRM, {"token": token}, expected=204,
                              headers=access, with_headers=True)
            cookie = set_cookie(headers, "pressjet-panel")
            assert call(url, "", "GET", SESSION, headers={"Cookie": cookie}) == profile

        sql(f"UPDATE signing_cloud_email_attempts SET created_at = clock_timestamp() - interval '61 seconds' WHERE id = '{token.split('.')[0]}'")
        with process(binary, "serve", env, out) as url, process(binary, "mail", env, out):
            access = begin(url, address)
            expired = delivered(mailbox, address, origin)
            sql(f"UPDATE signing_cloud_email_attempts SET expires_at = clock_timestamp() - interval '1 second' WHERE id = '{expired.split('.')[0]}'")
            call(url, "", "POST", CONFIRM, {"token": expired}, expected=401, headers=access)

        off = env | {"PRESSJET_CLOUD_EMAIL_ACCESS": "off"}
        with process(binary, "serve", off, out) as url:
            call(url, "", "GET", "/email-access", expected=404)
            call(url, "", "GET", SESSION, expected=401, headers={"Cookie": cookie})
    print("Verified email signup, SMTP retry after restart, origin and browser binding, replay protection, expiry, returning access and admissions pause.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--database-container")
    options = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="pressjet-email-access-") as scratch:
        run(options.binary.resolve(), os.environ["PRESSJET_SIGNING_DATABASE_URL"],
            options.database_container, Path(scratch))
