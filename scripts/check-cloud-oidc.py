#!/usr/bin/env python3
"""Verify PressJet's workspace OIDC flow with a local authorization server and signed ID tokens."""
import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing, contextmanager
from hashlib import sha256
import http.client
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
import re
from pathlib import Path
import runpy
import secrets
import socket
import subprocess
import tempfile
import threading
import time
from urllib.parse import parse_qs, urlencode, urlsplit

TEAM = runpy.run_path(str(Path(__file__).with_name("check-cloud-team.py")))
ROUTES = "/v1/signing/oidc"
REGISTRATION = "/cloud/v1/registration"
ORGANIZATION = "/cloud/v1/organization"
MEMBERS, SESSION, call, process = (TEAM[name] for name in ("MEMBERS", "SESSION", "call", "process"))
IDP_SECRET = "local-client-fixture"
MICROSOFT_TENANT = "12345678-1234-1234-1234-123456789012"
MICROSOFT_OTHER_TENANT = "abcdef01-1234-1234-1234-123456789012"


def encoded(data):
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


def signed_token(key, claims):
    payload = ".".join(encoded(json.dumps(value).encode()) for value in (
        {"alg": "RS256", "kid": "idp-test-key"}, claims,
    )).encode()
    signature = subprocess.check_output(
        ["openssl", "dgst", "-sha256", "-sign", str(key)], input=payload,
    )
    return payload.decode() + "." + encoded(signature)


class Provider(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def response(self, status, payload=None, **headers):
        self.send_response(status)
        for name, value in headers.items():
            self.send_header(name, value)
        if payload is not None:
            self.send_header("Content-Type", "application/json")
        self.end_headers()
        if payload is not None:
            self.wfile.write(json.dumps(payload).encode())

    def do_GET(self):
        url = urlsplit(self.path)
        if url.path == "/keys":
            return self.response(200, {"keys": [self.server.jwk]})
        if url.path == "/microsoft-keys":
            issuer = self.server.scenario.get("key_issuer", self.server.origin + "/{tenantid}/v2.0")
            return self.response(200, {"keys": [self.server.jwk | {"issuer": issuer}]})
        if url.path != "/authorize":
            return self.response(404)
        authorization = {name: value[0] for name, value in parse_qs(url.query).items()}
        assert authorization["scope"] == ("openid email" if authorization["client_id"] == "public-client" else "openid")
        assert authorization["response_type"] == "code"
        assert authorization["code_challenge_method"] == "S256"
        code = secrets.token_urlsafe(32)
        with self.server.lock:
            self.server.codes[code] = authorization.copy() | self.server.scenario.copy()
        issuer = self.server.origin
        if authorization["client_id"] == "microsoft-client":
            issuer += "/" + self.server.scenario.get("tid", MICROSOFT_TENANT) + "/v2.0"
        query = urlencode({"code": code, "state": authorization["state"], "iss": issuer})
        self.response(303, Location=authorization["redirect_uri"] + "?" + query)

    def do_POST(self):
        if self.path != "/token":
            return self.response(404)
        form = parse_qs(self.rfile.read(int(self.headers["Content-Length"])).decode())
        with self.server.lock:
            authorization = self.server.codes.pop(form["code"][0], None)
        if authorization is None:
            return self.response(400)
        client = authorization["client_id"]
        if client == "first-client":
            credentials = base64.b64encode(f"{client}:{IDP_SECRET}".encode()).decode()
            assert self.headers["Authorization"] == "Basic " + credentials
            assert "client_secret" not in form
        else:
            assert form["client_id"] == [client] and form["client_secret"] == [IDP_SECRET]
            assert self.headers.get("Authorization") is None
        assert form["grant_type"] == ["authorization_code"]
        assert form["redirect_uri"] == [authorization["redirect_uri"]]
        verifier = form["code_verifier"][0]
        assert 43 <= len(verifier) <= 128
        assert encoded(sha256(verifier.encode()).digest()) == authorization["code_challenge"]
        access_token = "fixture-access-token"
        now = int(time.time())
        claims = {
            "iss": self.server.origin, "aud": client, "sub": "workspace-user", "iat": now,
            "exp": now + 300, "nonce": authorization["nonce"],
            "at_hash": encoded(sha256(access_token.encode()).digest()[:16]),
        } | {name: authorization[name] for name in ("sub", "iss", "aud", "nonce", "exp") if name in authorization}
        if client == "microsoft-client":
            tenant = authorization.get("tid", MICROSOFT_TENANT)
            claims["tid"] = tenant
            claims["iss"] = authorization.get("iss", self.server.origin + "/" + tenant + "/v2.0")
        if client == "public-client":
            claims["email"] = authorization.get("email", "verified@example.test")
            claims["email_verified"] = authorization.get("email_verified", True)
        key = authorization.get("signing_key", self.server.key)
        self.response(200, {
            "id_token": signed_token(key, claims), "access_token": access_token, "token_type": "Bearer",
        })


@contextmanager
def provider(out):
    key = out / "identity.key"
    unused = out / "untrusted.key"
    for path in (key, unused):
        subprocess.run(
            ["openssl", "genpkey", "-algorithm", "RSA", "-pkeyopt", "rsa_keygen_bits:2048", "-out", str(path)],
            check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
    modulus = subprocess.check_output(["openssl", "rsa", "-in", str(key), "-modulus", "-noout"]).decode()
    jwk = {"kty": "RSA", "use": "sig", "alg": "RS256", "kid": "idp-test-key",
           "n": encoded(bytes.fromhex(modulus.strip().split("=")[1])), "e": "AQAB"}
    with ThreadingHTTPServer(("127.0.0.1", 0), Provider) as server:
        server.origin = f"http://127.0.0.1:{server.server_port}"
        server.scenario, server.codes = {}, {}
        server.lock = threading.Lock()
        server.key, server.unused_key, server.jwk = key, unused, jwk
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield server
        finally:
            server.shutdown()
            thread.join()


def configuration(out, idp, database, host="127.0.0.1"):
    with socket.socket() as port:
        port.bind(("127.0.0.1", 0))
        port_number = port.getsockname()[1]
    env, owner, other, _, grants = TEAM["fixture"](out, database)
    settings = out / "oidc.json"
    definitions = {
        workspace: {
            "label": label, "projectKeyId": workspace, "issuer": idp.origin,
            "authorizationEndpoint": idp.origin + "/authorize",
            "tokenEndpoint": idp.origin + "/token", "jwksUri": idp.origin + "/keys",
            "clientId": workspace + "-client", "clientSecret": IDP_SECRET, "tokenAuth": method,
        }
        for workspace, label, method in (
            ("first", "First Workspace", "client_secret_basic"),
            ("second", "Second Workspace", "client_secret_post"),
        )
    }
    settings.write_text(json.dumps(definitions))
    env.update(PRESSJET_SIGNING_OIDC_FILE=str(settings), PRESSJET_PORT=str(port_number),
               PRESSJET_SIGNING_PANEL_ORIGIN=f"http://{host}:{port_number}")
    return env, owner, other, grants


def get(url, cookie=None):
    target = urlsplit(url)
    with_http = http.client.HTTPConnection(target.hostname, target.port, timeout=8)
    try:
        path = target.path + ("?" + target.query if target.query else "")
        with_http.request("GET", path, headers={"Cookie": cookie} if cookie else {})
        response = with_http.getresponse()
        response.read()
        return response.status, response.getheader("Location"), response.headers.get_all("Set-Cookie") or []
    finally:
        with_http.close()


def begin(url, workspace="first", signup=None):
    base = f"http://{url[0]}:{url[1]}"
    if signup is None:
        status, authorization, cookies = get(f"{base}{ROUTES}/{workspace}/start")
        assert status == 303
    else:
        reply, headers = call(url, "", "POST", REGISTRATION, signup, headers=TEAM["panel_origin"](url), with_headers=True)
        authorization, cookies = reply["authorizationUrl"], [headers["Set-Cookie"]]
    assert "HttpOnly; SameSite=Lax" in cookies[0] and "Max-Age=300" in cookies[0]
    assert "kc_idp_hint" not in parse_qs(urlsplit(authorization).query)
    status, callback, _ = get(authorization)
    assert status == 303
    return callback, cookies[0].split(";", 1)[0]


def finish(callback, browser, error=None):
    status, destination, cookies = get(callback, browser)
    assert status == 303
    if error:
        assert destination == "/?oidc=" + error and not cookies, (destination, cookies)
        return None
    assert destination == "/?next=workspace", destination
    assert "HttpOnly; SameSite=Strict" in cookies[0]
    cookie = cookies[0].split(";", 1)[0]
    assert cookies[1].startswith("pressjet-oidc=;") and "Max-Age=0" in cookies[1]
    return {"Cookie": cookie}


def run(binary, database, out):
    account = {"provider": "first", "subject": "workspace-user"}
    with provider(out) as idp:
        env, owner, other, grants = configuration(out, idp, database)
        with process(binary, "serve", env, out) as url:
            member = TEAM["add"](url, owner, "existing:staff", "Current member", "sender")
            pre_oidc = TEAM["redeem"](url, TEAM["ticket"](url, owner, member), "sender")
            finish(*begin(url), "oidc_membership_required")
            call(url, other, "POST", MEMBERS, {
                "displayName": "Wrong workspace", "role": "viewer", "oidc": account,
            }, expected=400)
            linked = TEAM["change"](url, owner, member, oidc=account)
            assert linked["id"] == member["id"] and linked["externalId"] == member["externalId"] and linked["oidcLinked"]
            call(url, "", "GET", SESSION, expected=401, headers=pre_oidc)
            call(url, owner, "POST", MEMBERS, {
                "displayName": "Duplicate", "role": "viewer", "externalId": "different", "oidc": account,
            }, expected=409)
            event = call(url, owner, "GET", TEAM["TEAM"] + "/events")["events"][-1]
            assert event["oidcChanged"] and event["memberId"] == member["id"]
            second = call(url, other, "POST", MEMBERS, {
                "displayName": "Other workspace", "role": "viewer",
                "oidc": account | {"provider": "second"},
            }, expected=201)
            assert second["oidcLinked"]

            callback, browser = begin(url)
            finish(callback, None, "oidc_sign_in_failed")
            finish(callback.replace("/first/callback", "/second/callback"), browser, "oidc_sign_in_failed")
            headers = finish(callback, browser)
            profile = call(url, "", "GET", SESSION, headers=headers)
            assert profile["member"]["id"] == member["id"] and profile["member"]["role"] == "sender"
            finish(callback, browser, "oidc_sign_in_failed")
            second_headers = finish(*begin(url, "second"))
            second_profile = call(url, "", "GET", SESSION, headers=second_headers)
            assert second_profile["project"] == grants["second"]["project"]
            call(url, "", "GET", "/cloud/v1/templates", expected=403, headers=second_headers)

            for scenario in (
                {"iss": "https://other.example.test"}, {"aud": "another-client"},
                {"aud": ["first-client", "untrusted-audience"]}, {"nonce": "wrong-nonce"},
                {"exp": int(time.time()) - 120}, {"signing_key": idp.unused_key},
            ):
                idp.scenario = scenario
                finish(*begin(url), "oidc_token_rejected")
            idp.scenario = {}
            callback, browser = begin(url)
            with ThreadPoolExecutor(max_workers=2) as executor:
                results = list(executor.map(lambda _: get(callback, browser), range(2)))
            assert sorted(result[1] for result in results) == ["/?next=workspace", "/?oidc=oidc_sign_in_failed"]

            renamed = TEAM["change"](url, owner, linked, displayName="Still linked")
            assert renamed["oidcLinked"]
            assert call(url, "", "GET", SESSION, headers=headers)["member"]["displayName"] == "Still linked"
            cloud = TEAM["CLOUD"]
            template = call(url, owner, "GET", "/cloud/v1/templates")[0]
            revision = cloud["send"](url, owner, "/cloud/v1/documents:render", {
                "templateId": template["id"], "templateSha256": template["sha256"],
                "data": {"clausulas": "Session revocation test agreement."},
            }, "oidc-test-document")
            envelope = cloud["send"](url, owner, TEAM["ENVELOPES"], {
                "documents": [cloud["reference"](revision)],
                "recipients": [
                    {"role": "cliente", "kind": "signer", "stage": 1, "email": "client@example.test"},
                    {"role": "empresa", "kind": "signer", "stage": 2, "email": "company@example.test"},
                ],
            }, "oidc-test-envelope")
            with closing(http.client.HTTPConnection(*url, timeout=8)) as connection:
                connection.request("GET", f"{TEAM['ENVELOPES']}/{envelope['envelopeId']}/events/stream"
                                   "?after=9223372036854775807", headers=headers)
                stream = connection.getresponse()
                assert stream.status == 200 and stream.getheader("Content-Type") == "text/event-stream"
                unlinked = TEAM["change"](url, owner, renamed, oidc=None)
                assert stream.read() == b""
            assert not unlinked["oidcLinked"]
            call(url, "", "GET", SESSION, expected=401, headers=headers)
            finish(*begin(url), "oidc_membership_required")
            pending = begin(url, "second")

        with process(binary, "serve", env, out) as url:
            assert call(url, "", "GET", SESSION, headers=second_headers)["member"]["id"] == second["id"]
            assert finish(*pending)

        without_provider = env.copy()
        without_provider.pop("PRESSJET_SIGNING_OIDC_FILE")
        with process(binary, "serve", without_provider, out) as url:
            call(url, "", "GET", SESSION, expected=401, headers=second_headers)
    print("Verified OIDC code flow with PKCE, ID token validation, workspace roles, linking and session revocation.")


def registration(binary, database, out):
    with provider(out) as idp:
        env, owner, _, grants = configuration(out, idp, database)
        settings = Path(env["PRESSJET_SIGNING_OIDC_FILE"])
        providers = json.loads(settings.read_text())
        definitions = dict(providers["second"])
        definitions.pop("projectKeyId")
        providers["public"] = definitions | {"label": "Verified accounts", "clientId": "public-client", "publicSignup": True}
        settings.write_text(json.dumps(providers))
        signup = {"companyName": "  Río Norte & Co.  ", "displayName": "  María  "}
        # Each fixture run creates new registrations, including when CI reuses a database.
        first_subject = secrets.token_urlsafe()
        second_subject = secrets.token_urlsafe()
        idp.scenario = {"sub": first_subject}
        with process(binary, "serve", env, out) as url:
            assert get(f"http://{url[0]}:{url[1]}/register")[0] == 200
            call(url, "", "POST", REGISTRATION, signup, expected=403)
            call(url, "", "POST", REGISTRATION, signup, expected=403, headers={"Origin": "https://elsewhere.example.test"})
            call(url, "", "POST", REGISTRATION, signup | {"companyName": " "}, expected=400, headers=TEAM["panel_origin"](url))
            finish(*begin(url, "public"), "oidc_registration_required")

            idp.scenario = {"sub": first_subject, "email_verified": False}
            finish(*begin(url, signup=signup), "oidc_email_unverified")
            idp.scenario = {"sub": first_subject}
            finish(*begin(url, "public"), "oidc_registration_required")
            first, second = begin(url, signup=signup), begin(url, signup=signup)
            finish(first[0], second[1], "oidc_sign_in_failed")
            with ThreadPoolExecutor(max_workers=2) as executor:
                sessions = list(executor.map(lambda pair: finish(*pair), (first, second)))
            profiles = [call(url, "", "GET", SESSION, headers=headers) for headers in sessions]
            profile = profiles[0]
            assert profile == profiles[1]
            assert profile["project"] not in [grant["project"] for grant in grants.values()]
            assert profile["organizationName"] == "Río Norte & Co."
            assert profile["member"]["displayName"] == "María" and profile["member"]["role"] == "admin"
            finish(*first, "oidc_sign_in_failed")

            headers = sessions[0] | TEAM["panel_origin"](url)
            org = call(url, "", "GET", ORGANIZATION, headers=headers)
            assert org["workspaces"] == [profile["project"]] and org["organizationId"] == profile["project"]
            assert not org["checkoutEnabled"] and not org["usagePricingEnabled"]
            renamed = call(url, "", "PUT", ORGANIZATION, {
                "displayName": "Río Norte Legal", "version": org["version"],
            }, headers=headers)
            assert renamed["displayName"] == "Río Norte Legal"

            cloud = TEAM["CLOUD"]
            template = call(url, owner, "GET", "/cloud/v1/templates")[0]
            seed = cloud["send"](url, owner, "/cloud/v1/documents:render", {
                "templateId": template["id"], "templateSha256": template["sha256"],
                "data": {"clausulas": "Agreement for a company created through the public registration."},
            }, "signup-fixture-pdf")
            pdf = call(url, owner, "GET", seed["pdfUrl"])
            uploaded = call(url, "", "POST", "/cloud/v1/documents", {
                "pdf": base64.b64encode(pdf).decode(), "fields": seed["fields"],
            }, 201, headers | {"Idempotency-Key": "signup-document"})
            envelope = call(url, "", "POST", TEAM["ENVELOPES"], {
                "documents": [cloud["reference"](uploaded)],
                "recipients": [
                    {"role": "cliente", "kind": "signer", "stage": 1, "email": "client@example.test"},
                    {"role": "empresa", "kind": "signer", "stage": 2, "email": "company@example.test"},
                ],
            }, 201, headers | {"Idempotency-Key": "signup-envelope"})
            assert call(url, "", "GET", ORGANIZATION + "/usage", headers=headers)["entries"][0]["documentsSent"] == 1
            call(url, owner, "GET", f"{TEAM['ENVELOPES']}/{envelope['envelopeId']}", expected=404)
            call(
                url, "", "POST", TEAM["ENVELOPES"] + ":generate-and-send",
                {"templateId": "registered-contract", "templateSha256": "0" * 64, "data": {}, "recipients": []},
                403, headers | {"Idempotency-Key": "service-only"},
            )

            idp.scenario = {"sub": second_subject}
            another = finish(*begin(url, signup=signup))
            assert call(url, "", "GET", SESSION, headers=another)["project"] != profile["project"]
            assert not call(url, "", "GET", ORGANIZATION + "/usage", headers=another)["entries"]
            call(url, "", "GET", f"{TEAM['ENVELOPES']}/{envelope['envelopeId']}", expected=404, headers=another)
            call(url, "", "GET", uploaded["pdfUrl"], expected=404, headers=another)

            idp.scenario = {"sub": first_subject}
            login = finish(*begin(url, "public"))
            assert call(url, "", "GET", SESSION, headers=login)["organizationName"] == "Río Norte Legal"
            idp.scenario = {"sub": secrets.token_urlsafe()}
            before_shutdown = begin(url, signup={"companyName": "Third Company", "displayName": "Third"})
        providers["public"]["publicSignup"] = False
        settings.write_text(json.dumps(providers))
        with process(binary, "serve", env, out) as url:
            assert get(f"http://{url[0]}:{url[1]}/register")[0] == 404
            call(url, "", "POST", REGISTRATION, signup, expected=404)
            assert call(url, "", "GET", SESSION, headers=login)["project"] == profile["project"]
            finish(*before_shutdown, "oidc_registration_required")
            idp.scenario = {"sub": first_subject}
            assert call(url, "", "GET", SESSION, headers=finish(*begin(url, "public")))["project"] == profile["project"]
            idp.scenario = {"sub": secrets.token_urlsafe()}
            finish(*begin(url, "public"), "oidc_registration_required")
    print("Verified public company registration, concurrent enrollment, tenant isolation, agreement sending and sign-in after restart.")



def direct_registration(binary, database, out):
    native = TEAM["CLOUD"]["FIXTURES"]
    with provider(out) as idp, native["inbox"]() as mailbox:
        env, _, _, _ = configuration(out, idp, database)
        settings = Path(env["PRESSJET_SIGNING_OIDC_FILE"])
        definitions = json.loads(settings.read_text())
        for method in ("google", "microsoft"):
            config = dict(definitions["second"])
            config.pop("projectKeyId")
            definitions[method] = config | {
                "label": method.capitalize(), "publicProvider": method, "publicSignup": True,
                "clientId": method + "-client",
            }
        definitions["microsoft"]["issuer"] += "/{tenantid}/v2.0"
        definitions["microsoft"]["jwksUri"] = idp.origin + "/microsoft-keys"
        settings.write_text(json.dumps(definitions))
        origin = env["PRESSJET_SIGNING_PANEL_ORIGIN"]
        env.update(PRESSJET_SIGNING_EMAIL="local", PRESSJET_SIGNING_ORIGIN=origin,
                   PRESSJET_CLOUD_EMAIL_ACCESS="off",
                   PRESSJET_SIGNING_SMTP_PORT=str(mailbox.server_address[1]))
        email = lambda: "direct-" + secrets.token_hex(8) + "@example.test"
        first = {"companyName": "Google Team", "displayName": "Google Owner", "method": "google", "email": email()}
        second = {"companyName": "Microsoft Team", "displayName": "Microsoft Owner", "method": "microsoft", "email": email()}

        def confirm(url, signup):
            callback, cookie = begin(url, signup=signup)
            status, location, cookies = get(callback, cookie)
            assert status == 303 and location == "/email-access?verify=1", (status, location)
            assert cookies[0].startswith("pressjet-email=")
            access = cookies[0].split(";", 1)[0]
            message = mailbox.messages.get(timeout=15)
            assert message["To"].addresses[0].addr_spec == signup["email"]
            match = re.search(re.escape(origin) + r"/email-access#([\w-]{32}\.[\w-]{43})", message.get_content())
            assert match is not None
            token = {"token": match[1]}
            confirm_route = "/cloud/v1/email-access/confirm"
            panel = TEAM["panel_origin"](url)
            call(url, "", "GET", SESSION, expected=401, headers={"Cookie": access})
            call(url, "", "POST", confirm_route, token, 401, panel)
            _, headers = call(url, "", "POST", confirm_route, token, 204, panel | {"Cookie": access}, with_headers=True)
            session = {"Cookie": next(value.split(";", 1)[0] for value in headers.get_all("Set-Cookie")
                                      if value.startswith("pressjet-panel="))}
            call(url, "", "POST", confirm_route, token, 401, panel | {"Cookie": access})
            return call(url, "", "GET", SESSION, headers=session)

        with process(binary, "serve", env, out) as url, process(binary, "mail", env, out):
            index = call(url, "", "GET", "/")
            assert b'Sign in with Google' in index and b'Sign in with Microsoft' in index
            assert b'/oidc/google/start' in index and b'/oidc/microsoft/start' in index
            assert b'Work email' in call(url, "", "GET", "/register")
            assert b'id="email-request" class="form-fields" hidden' in call(url, "", "GET", "/email-access")
            call(url, "", "POST", REGISTRATION, first | {"email": ""}, 400, TEAM["panel_origin"](url))

            finish(*begin(url, "google"), "oidc_registration_required")
            google = confirm(url, first)
            assert google["organizationName"] == "Google Team"
            assert call(url, "", "GET", SESSION, headers=finish(*begin(url, "google"))) == google

            for scenario in (
                {"tid": "no-guid"},
                {"iss": idp.origin + "/" + MICROSOFT_OTHER_TENANT + "/v2.0"},
                {"key_issuer": idp.origin + "/" + MICROSOFT_OTHER_TENANT + "/v2.0"},
            ):
                idp.scenario = scenario
                finish(*begin(url, "microsoft"), "oidc_token_rejected")
            idp.scenario = {}
            finish(*begin(url, "microsoft"), "oidc_registration_required")
            microsoft = confirm(url, second)
            assert microsoft["organizationName"] == "Microsoft Team" and microsoft["project"] != google["project"]
            assert call(url, "", "GET", SESSION, headers=finish(*begin(url, "microsoft"))) == microsoft

            idp.scenario = {"tid": MICROSOFT_OTHER_TENANT,
                            "key_issuer": idp.origin + "/" + MICROSOFT_OTHER_TENANT + "/v2.0"}
            finish(*begin(url, "microsoft"), "oidc_registration_required")
            other = confirm(url, second | {"email": email(), "companyName": "Second Microsoft Tenant"})
            assert other["project"] not in (microsoft["project"], google["project"])
        definitions["google"]["publicSignup"] = False
        definitions["microsoft"]["publicSignup"] = False
        settings.write_text(json.dumps(definitions))
        idp.scenario = {}
        with process(binary, "serve", env, out) as url:
            assert call(url, "", "GET", SESSION, headers=finish(*begin(url, "google"))) == google
            assert call(url, "", "GET", SESSION, headers=finish(*begin(url, "microsoft"))) == microsoft
            call(url, "", "POST", REGISTRATION, second, 404, TEAM["panel_origin"](url))
    print("Verified direct Google and Microsoft enrollment, first-login email verification, returning accounts and Microsoft tenant/key isolation.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="pressjet-oidc-") as scratch:
        run(args.binary.resolve(), os.environ["PRESSJET_SIGNING_DATABASE_URL"], Path(scratch))
    with tempfile.TemporaryDirectory(prefix="pressjet-registration-") as scratch:
        registration(args.binary.resolve(), os.environ["PRESSJET_SIGNING_DATABASE_URL"], Path(scratch))
    with tempfile.TemporaryDirectory(prefix="pressjet-direct-oidc-") as scratch:
        direct_registration(args.binary.resolve(), os.environ["PRESSJET_SIGNING_DATABASE_URL"], Path(scratch))
