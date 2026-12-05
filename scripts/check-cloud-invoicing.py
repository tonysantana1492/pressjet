#!/usr/bin/env python3
"""Exercise PressJet's rating and draft invoice export against a Stripe HTTP fixture."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import runpy
import secrets
import tempfile
import threading
from urllib.parse import parse_qs

ROOT = Path(__file__).parent
TEAM = runpy.run_path(str(ROOT / "check-cloud-team.py"))
CLOUD = TEAM["CLOUD"]
PILOT = runpy.run_path(str(ROOT / "check-pilot-scenarios.py"))
call, process = TEAM["call"], TEAM["process"]
USAGE = "/cloud/v1/organization/usage"
CUSTOMER = "cus_pressjet_invoice_fixture"
SECRET = "rk_test_pressjet_invoice_fixture"


class Stripe(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_POST(self):
        assert self.headers["Authorization"] == "Bearer " + SECRET
        assert self.headers["Content-Type"] == "application/x-www-form-urlencoded"
        form = {key: value[0] for key, value in parse_qs(
            self.rfile.read(int(self.headers["Content-Length"])).decode()).items()}
        intent = self.headers["Idempotency-Key"]
        operation = form["metadata[pressjet_usage]"]
        assert form["customer"] == self.server.customer and form["currency"] == "usd"
        with self.server.lock:
            if intent in self.server.responses:
                previous, response = self.server.responses[intent]
                assert previous == form
            else:
                count = len(self.server.responses) + 1
                response = {"customer": self.server.customer, "currency": "usd", "livemode": False,
                            "metadata": {"pressjet_usage": operation}}
                if self.path == "/v1/invoices":
                    assert form["auto_advance"] == "false" and form["pending_invoice_items_behavior"] == "exclude"
                    response |= {"id": f"in_fixture{count}", "auto_advance": False, "status": "draft"}
                    self.server.drafts[response["id"]] = form
                elif self.path == "/v1/invoiceitems":
                    assert form["invoice"] in self.server.drafts
                    assert self.server.drafts[form["invoice"]]["metadata[pressjet_usage]"] == operation
                    response |= {"id": f"ii_fixture{count}", "invoice": form["invoice"], "amount": int(form["amount"])}
                else:
                    raise AssertionError(self.path)
                self.server.responses[intent] = (form, response)
                if self.path in self.server.lose_once:
                    self.server.lose_once.remove(self.path)
                    self.close_connection = True
                    return
            self.server.requests.append((self.path, intent))
        data = json.dumps(response).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


@contextmanager
def stripe_fixture(customer=CUSTOMER):
    with ThreadingHTTPServer(("127.0.0.1", 0), Stripe) as server:
        server.customer = customer
        server.lock = threading.Lock()
        server.drafts, server.responses, server.requests = {}, {}, []
        server.lose_once = {"/v1/invoices", "/v1/invoiceitems"}
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield server
        finally:
            server.shutdown()
            thread.join()


def month_path(month):
    return USAGE + "/months/" + month


def closed_month(sql, organization, envelope, distance):
    assert distance in (1, 2) and all(c.isalnum() or c in "_-" for c in organization + envelope)
    month = sql(f"SELECT to_char((clock_timestamp() AT TIME ZONE 'UTC') - interval '{distance} month','YYYY-MM')").strip()
    sql(f"""
      BEGIN;
      INSERT INTO signing_cloud_usage_rates (organization_id, month, currency, unit_amount)
        SELECT r.organization_id, '{month}', r.currency, r.unit_amount
        FROM signing_cloud_rated_usage u JOIN signing_cloud_usage_rates r USING (organization_id, month)
        WHERE u.envelope_id = '{envelope}' AND r.organization_id = '{organization}'
        ON CONFLICT DO NOTHING;
      UPDATE signing_cloud_rated_usage SET month = '{month}'
        WHERE envelope_id = '{envelope}' AND organization_id = '{organization}';
      UPDATE signing_cloud_usage SET occurred_at = '{month}-02 01:00:00+00'
        WHERE envelope_id = '{envelope}' AND organization_id = '{organization}';
      COMMIT;
    """)
    return month


def run(binary, database, container, out):
    sql = PILOT["make_sql"](database, container)
    env, owner, other, automation, grants = TEAM["fixture"](out, database)
    org = grants["first"]["project"]
    customer = CUSTOMER + "_" + secrets.token_hex(8)
    grants["first"]["stripeCustomerId"] = customer
    grants["second"]["organizationAdmin"] = True
    env["PRESSJET_SIGNING_PROJECTS"] = json.dumps(grants)
    rates = out / "usage-rates.json"
    rates.write_text(json.dumps({org: {"currency": "usd", "unitAmount": 25}}))

    with process(binary, "serve", env, out) as url:
        documents = CLOUD["contents"](url, owner, 2)
        before = CLOUD["send"](url, owner, TEAM["ENVELOPES"], documents, "no-backfill")
        assert not call(url, owner, "GET", "/cloud/v1/organization")["usageInvoiceEnabled"]

    with stripe_fixture(customer) as stripe:
        active = env | {"PRESSJET_CLOUD_USAGE_RATES_FILE": str(rates), "PRESSJET_CLOUD_STRIPE_INVOICING_KEY": SECRET,
                        "PRESSJET_CLOUD_STRIPE_INVOICING_TEST_URL": f"http://127.0.0.1:{stripe.server_port}"}
        month = sql("SELECT to_char(clock_timestamp() AT TIME ZONE 'UTC','YYYY-MM')").strip()
        with process(binary, "serve", active, out) as url:
            assert call(url, owner, "GET", month_path(month))["documents"] == 0
            rated = CLOUD["send"](url, owner, TEAM["ENVELOPES"], documents, "rated-usage")
            assert rated == CLOUD["send"](url, owner, TEAM["ENVELOPES"], documents, "rated-usage")
            call(url, owner, "POST", month_path(month), expected=409)
            call(url, owner, "GET", month_path("2027-13"), expected=400)
        rates.write_text(json.dumps({org: {"currency": "usd", "unitAmount": 99}}))
        with process(binary, "serve", active, out) as url:
            one_document = {**documents, "documents": documents["documents"][:1]}
            extra = CLOUD["send"](url, owner, TEAM["ENVELOPES"], one_document, "more-rated-usage")
            current = call(url, owner, "GET", month_path(month))
            assert current["documents"] == 3 and current["unitAmount"] == 25 and current["amount"] == 75
            assert {item["envelopeId"] for item in call(url, owner, "GET", USAGE)["entries"]} == {
                before["envelopeId"], rated["envelopeId"], extra["envelopeId"]}
            prior = closed_month(sql, org, rated["envelopeId"], 1)
            call(url, other, "POST", month_path(prior), expected=409)
            call(url, automation, "GET", month_path(prior), expected=403)
            summary = call(url, owner, "GET", month_path(prior))
            assert summary["closed"] and summary["documents"] == 2 and summary["amount"] == 50
            call(url, owner, "POST", month_path(prior), expected=502)
            assert call(url, owner, "GET", month_path(prior))["invoice"]["stripeInvoiceId"] is None

        with process(binary, "serve", active, out) as url:
            call(url, owner, "POST", month_path(prior), expected=502)
            pending = call(url, owner, "GET", month_path(prior))["invoice"]
            assert pending["state"] == "pending" and pending["stripeInvoiceId"] == "in_fixture1"
            with ThreadPoolExecutor(max_workers=2) as pool:
                draft, concurrent = pool.map(lambda _: call(url, owner, "POST", month_path(prior)), range(2))
            assert draft == concurrent
            assert draft["state"] == "draft" and draft["amount"] == 50 and draft["stripeInvoiceId"] == "in_fixture1"
            assert call(url, owner, "POST", month_path(prior)) == draft
            assert call(url, owner, "GET", month_path(prior))["invoice"] == draft
            assert len(stripe.responses) == 2 and len(stripe.drafts) == 1

            expired = closed_month(sql, org, extra["envelopeId"], 2)
            with stripe.lock:
                stripe.lose_once.add("/v1/invoices")
            call(url, owner, "POST", month_path(expired), expected=502)
            sql(f"UPDATE signing_cloud_usage_invoices SET draft_attempt_at = clock_timestamp() - interval '24 hours' "
                f"WHERE month = '{expired}' AND organization_id = '{org}'")
            call(url, owner, "POST", month_path(expired), expected=409)
            assert call(url, owner, "GET", month_path(expired))["invoice"]["state"] == "reconciliation_required"
            assert len(stripe.drafts) == 2

    print("Verified in-house rates, monthly cutoffs, tenant isolation and idempotent Stripe drafts across restarts.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--database-container")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="pressjet-invoicing-") as out:
        run(args.binary.resolve(), os.environ["PRESSJET_SIGNING_DATABASE_URL"], args.database_container, Path(out))
