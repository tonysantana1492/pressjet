#!/usr/bin/env python3
"""Exercise PostgreSQL tenancy (PRESSJET_AUTH=postgres) against a disposable local database.

    PRESSJET_TENANCY_DATABASE_URL='host=127.0.0.1 port=5432 user=pressjet dbname=pressjet_jobs' \\
        python3 scripts/check-tenancy.py target/release/pressjet

Starts two Pressjet replicas on the one database and checks that:

* the admin API refuses a missing or wrong token, and an API key is not a token;
* an organization on a plan of 5 monthly operations renders 5 times and is refused the sixth with
  `429 quota_exceeded` and `used: 5`, `limit: 5` and the date the month resets;
* a render that fails is not counted;
* the usage of today reports 5 operations and the page total, and the admin API never shows a key's
  secret after the answer that created it;
* a key revoked through the admin API is refused within 5 seconds by a second replica, and the
  render tickets it issued are refused with it;
* a key of project A cannot render, list or read project B's templates and jobs (404), and project
  B's usage is its own;
* an invalid template revision is refused (422) while the active one still renders; a revision is
  inactive until it is activated;
* the plan's request size and template count are enforced;
* a durable job that succeeds counts as one operation of its project;
* queued work is held against the month: with 3 operations left, a fourth job (or a batch of 4
  records) is refused with `429 quota_exceeded`, and once the jobs settle exactly 3 are counted;
* bearer strings of the wrong shape are refused with `401` and never reach the database.
"""
import argparse
import base64
import json
import os
import re
import secrets
import subprocess
import sys
from collections import deque
from contextlib import ExitStack, contextmanager
from datetime import date, timedelta
from pathlib import Path
from threading import Thread
from tempfile import TemporaryDirectory
from time import monotonic, sleep
from urllib.error import HTTPError
from urllib.request import Request, urlopen

ROOT = Path(__file__).resolve().parents[1]
EXAMPLES = ROOT / "docs/agents/examples"
PAGES_PER_INVOICE = 2


def wait_for(query, message, timeout=20, interval=0.1):
    until = monotonic() + timeout
    while monotonic() < until:
        value = query()
        if value:
            return value
        sleep(interval)
    raise AssertionError(message)


LOG = deque(maxlen=60)


@contextmanager
def replica(binary, environment):
    with subprocess.Popen([binary, "serve"], env=environment, stderr=subprocess.PIPE, text=True) as process:
        try:
            while line := process.stderr.readline():
                LOG.append(line.rstrip())
                if match := re.search(r"listening on (127\.0\.0\.1:\d+)", line):
                    # Keep draining, so the server never blocks on a full pipe, and keep the end for a failure.
                    Thread(target=lambda: [LOG.append(text.rstrip()) for text in process.stderr], daemon=True).start()
                    yield "http://" + match[1]
                    break
            else:
                raise AssertionError("Pressjet exited before it was listening")
        finally:
            process.terminate()
            process.wait(timeout=20)


def call(host, method, path, token=None, value=None, headers=None, raw=None):
    options = dict(headers or {})
    if token:
        options["Authorization"] = f"Bearer {token}"
    data = raw
    if value is not None:
        data = json.dumps(value).encode()
    if data is not None:
        options["Content-Type"] = "application/json"
    try:
        response = urlopen(Request(host + path, data, options, method=method), timeout=60)
    except HTTPError as error:
        response = error
    with response:
        body = response.read()
        kind = response.headers.get_content_type()
        if kind in ("application/json", "application/problem+json"):
            body = json.loads(body)
        return response.status, body, response.headers


def invoice(number):
    data = json.loads((EXAMPLES / "invoice.data.json").read_text())
    data["number"] = f"INV-{number:05d}"
    data["customer"] = f"Customer {number}"
    return {"version": 1, "data": data}


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    database = os.environ.get("PRESSJET_TENANCY_DATABASE_URL") or os.environ.get("PRESSJET_JOBS_DATABASE_URL")
    if not database:
        sys.exit("Set PRESSJET_TENANCY_DATABASE_URL to a disposable local PostgreSQL database")
    template = (EXAMPLES / "invoice.template.json").read_text()
    admin_token = secrets.token_urlsafe(40)
    ticket_key = base64.b64encode(secrets.token_bytes(32)).decode()
    counter = iter(range(1, 10**6))

    with TemporaryDirectory(prefix="pressjet-tenancy-") as temp, ExitStack() as stack:
        token_file = Path(temp) / "admin-token"
        token_file.write_text(admin_token + "\n")
        token_file.chmod(0o600)
        environment = {
            **os.environ,
            "PRESSJET_AUTH": "postgres",
            "PRESSJET_TENANCY_DATABASE_URL": database,
            "PRESSJET_JOBS_DATABASE_URL": database,
            "PRESSJET_ADMIN_TOKEN_FILE": str(token_file),
            "PRESSJET_TICKET_KEYS": ticket_key,
            "PRESSJET_PORT": "0",
            "PRESSJET_HOST": "127.0.0.1",
            "PRESSJET_WORKERS": "1",
            "PRESSJET_ACCESS_LOG": "false",
            "PRESSJET_TIMEOUT_MS": "10000",
        }
        for name in ("PRESSJET_API_KEY", "PRESSJET_API_KEYS_FILE", "PRESSJET_TEMPLATE_DIR"):
            environment.pop(name, None)
        for name in [name for name in environment if name.startswith(("PRESSJET_ARTIFACT_", "PRESSJET_S3_"))]:
            environment.pop(name)
        binary = str(args.binary.resolve())
        first = stack.enter_context(replica(binary, environment))
        # The second replica is closed before the quota-reservation case below, which counts on one.
        second_replica = stack.enter_context(ExitStack())
        second = second_replica.enter_context(replica(binary, environment))

        def admin(method, path, value=None, token=admin_token, raw=None, host=first):
            return call(host, method, "/admin/v1" + path, token, value, raw=raw)

        def created(path, value):
            status, body, _ = admin("POST", path, value)
            assert status == 201, (path, status, body)
            return body

        def render(host, key, number=None, template_id="invoice"):
            return call(host, "POST", f"/v1/templates/{template_id}/render", key,
                        invoice(number or next(counter)))

        def usage(project, **query):
            suffix = "&".join(f"{name}={value}" for name, value in query.items())
            status, body, _ = admin("GET", f"/projects/{project}/usage" + (f"?{suffix}" if suffix else ""))
            assert status == 200, (status, body)
            return body

        # The admin API opens with its token only.
        for token in (None, "wrong-" + admin_token, "pj_sk_" + secrets.token_urlsafe(32)):
            status, body, headers = admin("GET", "/orgs", token=token)
            assert status == 401 and body["code"] == "unauthorized", (token, status, body)
            assert "Bearer" in headers["WWW-Authenticate"]
        assert call(first, "GET", "/v1/info")[0] == 200
        status, body, _ = call(first, "POST", "/v1/templates/invoice/render", admin_token, invoice(1))
        assert status == 401, "the admin token is not an API key"

        # An organization on a plan of five monthly operations.
        status, plan, _ = admin("PUT", "/plans/five", {"monthlyOperations": 5, "maxTemplates": 2})
        assert status == 200 and plan["monthlyOperations"] == 5, (status, plan)
        org = created("/orgs", {"name": "Acme", "plan": "five"})
        assert org["plan"] == "five" and org["id"].startswith("org_"), org
        alpha = created("/projects", {"org": org["id"], "name": "Alpha"})
        beta = created("/projects", {"org": org["id"], "name": "Beta"})
        key = created("/keys", {"project": alpha["id"], "name": "backend"})
        beta_key = created("/keys", {"project": beta["id"], "name": "backend"})
        secret, beta_secret = key.pop("secret"), beta_key.pop("secret")
        assert secret.startswith("pj_sk_") and secret != beta_secret
        listing = json.dumps(admin("GET", f"/keys?project={alpha['id']}")[1])
        assert secret not in listing and "secret\":" not in listing, "a key's secret is shown once"

        # A template exists once a revision is activated; a bad revision is refused.
        status, revision, _ = admin("PUT", f"/projects/{alpha['id']}/templates/invoice", raw=template.encode())
        assert status == 201 and revision["revision"] == 1 and revision["active"] is False, (status, revision)
        status, body, _ = render(first, secret)
        assert status == 404, ("an inactive revision does not render", status, body)
        status, body, _ = admin("POST", f"/projects/{alpha['id']}/templates/invoice/activate", {})
        assert status == 200 and body["revision"] == 1, (status, body)
        digest = revision["digest"]
        status, pdf, headers = render(first, secret)
        assert status == 200 and pdf.startswith(b"%PDF-") and headers["Pressjet-Template-Digest"] == digest

        status, body, _ = admin("PUT", f"/projects/{alpha['id']}/templates/invoice",
                                raw=b'{"v":1,"root":["bogus"]}')
        assert status == 422 and body["code"] == "invalid_template", (status, body)
        status, body, _ = admin("PUT", f"/projects/{alpha['id']}/templates/invoice", raw=b"not json")
        assert status == 422 and body["code"] == "invalid_template", (status, body)
        status, body, _ = admin("POST", f"/projects/{alpha['id']}/templates/invoice/activate", {"revision": 2})
        assert status == 404, (status, body)
        status, pdf, headers = render(first, secret)
        assert status == 200 and headers["Pressjet-Template-Digest"] == digest, "the active revision still renders"
        # Only the first one of the five was spent: the failures above and the 404 count for nothing.

        # A second revision is inactive until activated; the first keeps rendering meanwhile.
        status, second_revision, _ = admin("PUT", f"/projects/{alpha['id']}/templates/invoice",
                                           raw=template.replace('"Invoice"', '"Invoice "').encode())
        assert status == 201 and second_revision["revision"] == 2 and not second_revision["active"]
        assert render(first, secret)[2]["Pressjet-Template-Digest"] == digest
        # (the invoice template has no such text, so the bytes may be equal: the revision still counts)
        status, body, _ = admin("GET", f"/projects/{alpha['id']}/templates/invoice")
        assert [r["revision"] for r in body["revisions"]] == [2, 1], body

        # A draft previews to PNG pages without being stored or metered, and only with the admin token.
        preview_path = f"/projects/{alpha['id']}/templates/preview"
        listed_before = admin("GET", f"/projects/{alpha['id']}/templates")[1]
        usage_before = usage(alpha["id"])
        draft = {"template": json.loads(template), "data": invoice(1)["data"], "options": {"scale": 0.5, "maximumPages": 1}}
        status, shown, _ = admin("POST", preview_path, draft)
        assert status == 200 and len(shown["pages"]) == 1 and shown["totalPages"] == PAGES_PER_INVOICE, (status, shown)
        prefix = "data:image/png;base64,"
        assert shown["pages"][0]["dataUrl"].startswith(prefix), "a page is a PNG"
        assert base64.b64decode(shown["pages"][0]["dataUrl"][len(prefix):]).startswith(b"\x89PNG")
        assert base64.b64decode(shown["pdfBase64"]).startswith(b"%PDF-")
        status, body, _ = admin("POST", preview_path, {**draft, "template": {"v": 1, "root": ["bogus"]}})
        assert status == 422 and body["code"] == "invalid_template" and body["detail"], (status, body)
        assert admin("POST", preview_path, {**draft, "data": []})[0] == 400
        assert admin("POST", preview_path, draft, token="wrong-" + admin_token)[0] == 401
        assert admin("POST", preview_path, draft, token=secret)[0] == 401, "an API key does not preview drafts"
        assert admin("POST", f"/projects/prj_none/templates/preview", draft)[0] == 404
        assert admin("GET", f"/projects/{alpha['id']}/templates")[1] == listed_before, "a preview stores nothing"
        assert usage(alpha["id"]) == usage_before, "a preview is not metered"

        # Failed renders are not counted: one document that cannot be rendered, then the count.
        status, body, _ = call(first, "POST", "/v1/generate", secret, {"version": 1, "layout": {"type": "nope"}})
        assert status in (400, 422), (status, body)
        before = usage(alpha["id"])
        assert before["totals"]["operations"] == 3, before

        for _ in range(2):
            status, body, _ = render(first, secret)
            assert status == 200, (status, body)
        status, body, headers = render(first, secret)
        assert status == 429 and body["code"] == "quota_exceeded", (status, body)
        assert (body["limit"], body["used"]) == (5, 5), body
        today = date.today()
        first_of_next = (today.replace(day=28) + timedelta(days=4)).replace(day=1)
        assert body["resetsAt"] == f"{first_of_next.isoformat()}T00:00:00Z", body
        assert "Retry-After" not in headers, "waiting does not cure a used-up month"

        report = usage(alpha["id"])
        assert report["totals"]["operations"] == 5 and report["totals"]["pages"] == 5 * PAGES_PER_INVOICE, report
        today_row = report["days"][-1]
        assert today_row["operations"] == 5 and today_row["byOperation"]["template-render"]["operations"] == 5, report
        # The organization's plan covers every project of it, whose usage stays its own.
        assert render(first, beta_secret)[0] == 404, "project B has no template"
        assert usage(beta["id"])["totals"]["operations"] == 0
        assert call(first, "POST", "/v1/templates/invoice/render", secret, invoice(next(counter)))[0] == 429

        # A larger plan lets the same project work again, within five seconds on both replicas.
        admin("PUT", "/plans/five", {"monthlyOperations": 20, "maxTemplates": 2})
        wait_for(lambda: render(second, secret)[0] == 200, "The new plan did not reach the second replica", 8)

        # Isolation: project B's template, jobs and usage are unreachable with project A's key.
        status, body, _ = admin("PUT", f"/projects/{beta['id']}/templates/secret-b?activate=true",
                                raw=template.encode())
        assert status == 201 and body["active"] is True, (status, body)
        status, body, _ = admin("PUT", f"/projects/{beta['id']}/templates/one-more?activate=true",
                                raw=template.encode())
        assert status == 201, (status, body)
        status, body, _ = admin("PUT", f"/projects/{beta['id']}/templates/three?activate=true", raw=template.encode())
        assert status == 422 and body["code"] == "limit_exceeded", ("max_templates", status, body)
        assert render(first, beta_secret, template_id="secret-b")[0] == 200
        for host in (first, second):
            status, body, _ = render(host, secret, template_id="secret-b")
            assert status == 404 and body["code"] == "not_found", (status, body)
        status, queued, _ = call(first, "POST", "/v1/templates/secret-b/jobs", beta_secret, invoice(next(counter)),
                                 headers={"Idempotency-Key": secrets.token_hex(8)})
        assert status == 202, (status, queued)
        job = queued["id"]
        assert call(first, "GET", f"/v1/jobs/{job}", secret)[0] == 404, "project A reads project B's job"
        assert call(first, "GET", f"/v1/jobs/{job}", beta_secret)[0] == 200
        assert call(first, "POST", "/v1/templates/secret-b/jobs", secret, invoice(1),
                    headers={"Idempotency-Key": secrets.token_hex(8)})[0] == 404

        # A job that succeeds is one operation of its project, once.
        wait_for(lambda: call(first, "GET", f"/v1/jobs/{job}", beta_secret)[1].get("status") == "succeeded",
                 f"The job did not finish: {call(first, 'GET', f'/v1/jobs/{job}', beta_secret)[1]}")
        wait_for(lambda: usage(beta["id"])["totals"]["operations"] == 2,
                 "The job and the render of project B were not both counted")
        beta_report = usage(beta["id"])
        assert beta_report["totals"]["pages"] == 2 * PAGES_PER_INVOICE, beta_report
        wait_for(lambda: usage(alpha["id"])["totals"]["operations"] == 6,
                 "project A's usage includes only its own, and the second replica writes it")
        # The ranges are bounded and checked.
        for query in ("from=2026-02-30", "from=2026-12-31&to=2026-01-01", "from=2025-01-01&to=2026-12-31"):
            assert admin("GET", f"/projects/{alpha['id']}/usage?{query}")[0] == 400, query
        assert admin("GET", "/projects/nobody/usage")[0] == 404

        # The plan's request size.
        admin("PUT", "/plans/tiny", {"maxRequestBytes": 2048})
        small = created("/orgs", {"name": "Small", "plan": "tiny"})
        project = created("/projects", {"org": small["id"], "name": "Small"})
        small_key = created("/keys", {"project": project["id"]})["secret"]
        admin("PUT", f"/projects/{project['id']}/templates/invoice?activate=true", raw=template.encode())
        status, body, _ = call(first, "POST", "/v1/templates/invoice/render", small_key,
                               {"version": 1, "data": {"number": "x" * 4000}})
        assert status == 413, (status, body)
        assert render(first, small_key)[0] == 200

        # Revoking a key stops it, and the tickets it issued, on the other replica within 5 seconds.
        assert render(second, small_key)[0] == 200, "warm the cache of the second replica"
        status, ticket, _ = call(second, "POST", "/v1/tickets", small_key,
                                 {"version": 1, "operation": "template-render", "template": "invoice",
                                  "expiresIn": 600})
        assert status == 201, (status, ticket)
        ticket = ticket["ticket"]
        status, pdf, _ = call(second, "POST", "/v1/templates/invoice/render", ticket, invoice(next(counter)))
        assert status == 200 and pdf.startswith(b"%PDF-"), "a ticket of a database key renders"
        status, keys, _ = admin("GET", f"/keys?project={project['id']}")
        key_id = keys["keys"][0]["id"]
        assert admin("DELETE", f"/keys/{key_id}")[0] == 204
        revoked = monotonic()
        assert call(first, "POST", "/v1/templates/invoice/render", small_key, invoice(1))[0] == 401
        wait_for(lambda: render(second, small_key)[0] == 401, "The second replica still accepts the revoked key", 5.5)
        wait_for(lambda: call(second, "POST", "/v1/templates/invoice/render", ticket, invoice(2))[0] == 401,
                 "The second replica still accepts a ticket of the revoked key", 5.5)
        print(f"revoked key refused by the second replica after {monotonic() - revoked:.1f} s")
        assert admin("DELETE", "/keys/key_missing")[0] == 404

        # Queued work counts before it finishes: a plan of three operations holds three jobs and
        # refuses the fourth whether the first have finished or not, and a batch that does not fit
        # in what is left is refused whole. Exact on one replica; across replicas a job finished
        # and counted by another one is seen within seconds (docs/guides/tenancy.md), so the
        # second replica stops first.
        second_replica.close()
        admin("PUT", "/plans/three", {"monthlyOperations": 3})
        trio = created("/orgs", {"name": "Trio", "plan": "three"})
        trio_project = created("/projects", {"org": trio["id"], "name": "Trio"})
        trio_secret = created("/keys", {"project": trio_project["id"]})["secret"]
        admin("PUT", f"/projects/{trio_project['id']}/templates/invoice?activate=true", raw=template.encode())
        statuses = []
        for _ in range(4):
            status, body, _ = call(first, "POST", "/v1/templates/invoice/jobs", trio_secret, invoice(next(counter)),
                                   headers={"Idempotency-Key": secrets.token_hex(8)})
            statuses.append((status, body.get("code")))
        assert [status for status, _ in statuses] == [202, 202, 202, 429], statuses
        assert statuses[3][1] == "quota_exceeded", statuses
        records = [invoice(next(counter))["data"] for _ in range(4)]
        status, body, _ = call(first, "POST", "/v1/templates/invoice/batch", trio_secret,
                               {"records": records}, headers={"Idempotency-Key": secrets.token_hex(8)})
        assert status == 429 and body["code"] == "quota_exceeded", ("a batch larger than the room", status, body)
        wait_for(lambda: usage(trio_project["id"])["totals"]["operations"] == 3,
                 "The three jobs were not counted once each")
        sleep(2.5)
        assert usage(trio_project["id"])["totals"]["operations"] == 3, "settled jobs are not counted twice"
        status, body, _ = call(first, "POST", "/v1/templates/invoice/jobs", trio_secret, invoice(next(counter)),
                               headers={"Idempotency-Key": secrets.token_hex(8)})
        assert status == 429 and body["code"] == "quota_exceeded", (status, body)

        # A bearer string that cannot be a key is refused without asking the database.
        for bearer in ("pj_sk_short", "pj_sk_" + "!" * 43, "x" * 300, "pj_sk_" + secrets.token_urlsafe(32)):
            status, body, _ = call(first, "POST", "/v1/templates/invoice/render", bearer, invoice(1))
            assert status == 401, (bearer[:12], status, body)

        # The usage of the first replica is written when it stops: nothing counted is lost.
    print("tenancy checks passed")


if __name__ == "__main__":
    try:
        main()
    except BaseException:
        print("\n".join(LOG), file=sys.stderr)
        raise
