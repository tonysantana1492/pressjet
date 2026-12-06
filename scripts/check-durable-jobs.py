#!/usr/bin/env python3
"""Exercise durable render jobs against a disposable local PostgreSQL database."""
import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, contextmanager
import hashlib
import hmac
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import re
import secrets
import subprocess
from tempfile import TemporaryDirectory
from threading import Thread
from time import monotonic, sleep
from urllib.error import HTTPError
from urllib.request import Request, urlopen


def b64(data):
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


def wait_for(query, message, timeout=16):
    until = monotonic() + timeout
    while monotonic() < until:
        value = query()
        if value:
            return value
        sleep(0.1)
    raise AssertionError(message)


@contextmanager
def api(binary, environment):
    with subprocess.Popen([binary, "serve"], env=environment, stderr=subprocess.PIPE, text=True) as process:
        try:
            while line := process.stderr.readline():
                if match := re.search(r"listening on (127\.0\.0\.1:\d+)", line):
                    yield "http://" + match[1]
                    break
            else:
                raise AssertionError("PressJet exited before the jobs API was available")
        finally:
            process.terminate()
            process.wait(timeout=15)


@contextmanager
def cluster(binary, environment, workers):
    """One process doing everything, or with `workers` set one `api` and that many `worker`s."""
    if workers is None:
        with api(binary, environment) as host:
            yield host, []
        return
    with ExitStack() as stack:
        hosts = [stack.enter_context(api(binary, {**environment, "PRESSJET_ROLE": "worker"}))
                 for _ in range(workers)]
        yield stack.enter_context(api(binary, {**environment, "PRESSJET_ROLE": "api"})), hosts


def metrics(host, token):
    options = {"Authorization": f"Bearer {token}"}
    with urlopen(Request(host + "/metrics", headers=options), timeout=5) as response:
        return response.read().decode()


def request(host, path, key, value=None, token=None):
    options = {"Authorization": f"Bearer {key}"} if key else {}
    data = None
    if value is not None:
        data = json.dumps(value).encode()
        options["Content-Type"] = "application/json"
    if token is not None:
        options["Idempotency-Key"] = token
    try:
        response = urlopen(Request(host + path, data, options), timeout=5)
    except HTTPError as error:
        response = error
    with response:
        body = response.read()
        if response.headers.get_content_type() in ("application/json", "application/problem+json"):
            body = json.loads(body)
        return response.status, body


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--store", choices=("postgres", "file"), default="postgres",
                        help="the artifact store the jobs keep their PDFs in (default: postgres)")
    parser.add_argument("--split", action="store_true",
                        help="run one api and two worker processes instead of one doing both")
    args = parser.parse_args()
    metrics_token = secrets.token_urlsafe(32)
    secret = secrets.token_bytes(32)
    calls = []
    invalid_signatures = []

    class Receiver(BaseHTTPRequestHandler):
        def do_POST(self):
            body = self.rfile.read(int(self.headers["Content-Length"]))
            ts = self.headers["pressjet-webhook-timestamp"]
            signature = "v1=" + b64(hmac.digest(secret, ts.encode() + b"." + body, "sha256"))
            if not hmac.compare_digest(signature, self.headers["pressjet-webhook-signature"]):
                invalid_signatures.append(body)
                self.send_error(400)
                return
            calls.append(json.loads(body))
            self.send_response(503 if len(calls) == 1 else 204)
            self.end_headers()

        def log_message(self, *args):
            pass

    project = "qa-" + secrets.token_hex(6)
    alpha, beta = ["pj_sk_" + b64(secrets.token_bytes(32)) for _ in range(2)]
    with TemporaryDirectory(prefix="pressjet-jobs-") as temp, ThreadingHTTPServer(("127.0.0.1", 0), Receiver) as receiver:
        webhook = Thread(target=receiver.serve_forever, daemon=True)
        webhook.start()
        try:
            temp = Path(temp)
            keys = temp / "keys.json"
            keys.write_text(json.dumps({"keys": [
                {"id": name, "hash": "sha256:" + hashlib.sha256(key.encode()).hexdigest()}
                for name, key in ((project, alpha), (project + "-other", beta))
            ]}))
            webhooks = temp / "webhooks.json"
            webhooks.write_text(json.dumps({project: {
                "url": f"http://127.0.0.1:{receiver.server_port}/callback", "secret": b64(secret),
            }}))
            templates = Path(__file__).resolve().parents[1] / "docs/agents/examples"
            ticket_key = base64.b64encode(secrets.token_bytes(32)).decode()
            env = {**os.environ, "PRESSJET_PORT": "0", "PRESSJET_HOST": "127.0.0.1",
                   "PRESSJET_TICKET_KEYS": ticket_key,
                   "PRESSJET_API_KEYS_FILE": str(keys), "PRESSJET_JOBS_WEBHOOKS_FILE": str(webhooks),
                   "PRESSJET_TEMPLATE_DIR": str(templates), "PRESSJET_WORKERS": "1",
                   "PRESSJET_ACCESS_LOG": "false", "PRESSJET_TIMEOUT_MS": "5000",
                   "PRESSJET_METRICS_TOKEN": metrics_token}
            env.pop("PRESSJET_API_KEY", None)
            for name in [name for name in env if name.startswith(("PRESSJET_ARTIFACT_", "PRESSJET_S3_"))]:
                env.pop(name, None)
            artifacts = temp / "artifacts"
            if args.store == "file":
                env.update(PRESSJET_ARTIFACT_STORE="file", PRESSJET_ARTIFACT_DIR=str(artifacts))
            with cluster(args.binary.resolve(), env, 0 if args.split else None) as (host, _):
                payload = {"version": 1, "html": "<h1>Asynchronous invoice</h1>"}
                assert request(host, "/v1/jobs", alpha, payload)[0] == 400
                with ThreadPoolExecutor(max_workers=2) as pool:
                    replies = list(pool.map(lambda _: request(host, "/v1/jobs", alpha, payload, "once"), range(2)))
                assert sorted(code for code, _ in replies) == [200, 202], replies
                job, second = [body for _, body in replies]
                assert job["id"] == second["id"], replies
                assert request(host, "/v1/jobs", alpha, {**payload, "html": "<p>Different</p>"}, "once")[0] == 409
                assert request(host, job["url"], beta)[0] == 404

                invoice = json.loads((templates / "invoice.data.json").read_text())
                code, template_job = request(host, "/v1/templates/invoice/jobs", beta, {"version": 1, "data": invoice}, "template")
                assert code == 202 and template_job["templateDigest"], template_job
                if args.split:
                    # An api never claims: with no worker running, the jobs stay queued.
                    sleep(3)
                    for queued in (job, template_job):
                        _, value = request(host, queued["url"], alpha if queued is job else beta)
                        assert value["status"] == "queued" and value["attempts"] == 0, value
                    # The queue's size is read every five seconds.
                    for _ in range(20):
                        depth = metrics(host, metrics_token)
                        if 'pressjet_queue_depth{operation="html"} 1' in depth:
                            break
                        sleep(1)
                    assert 'pressjet_queue_depth{operation="html"} 1' in depth, depth

            with cluster(args.binary.resolve(), env, 2 if args.split else None) as (host, workers):
                if args.split:
                    for worker in workers:
                        assert request(worker, "/health", None)[0] == 200
                        assert request(worker, "/v1/info", alpha)[0] == 404
                def done(path, key, deliver=False):
                    code, value = request(host, path, key)
                    if code == 200 and value["status"] in ("failed", "succeeded"):
                        assert value["status"] == "succeeded", value
                        if not deliver or value["webhook"] == "delivered":
                            return value
                    return None

                finished = wait_for(lambda: done(job["url"], alpha, deliver=True),
                                    "Webhook was not delivered after the restart", timeout=30)
                code, pdf = request(host, finished["pdf"], alpha)
                assert code == 200 and pdf.startswith(b"%PDF-")
                assert request(host, finished["pdf"], beta)[0] == 404
                if args.store == "file":
                    # The PDF is the file under the job's key, <project>/<yyyy>/<mm>/<job id>.pdf.
                    stored = list((artifacts / project).glob(f"*/*/{job['id']}.pdf"))
                    assert len(stored) == 1 and stored[0].read_bytes() == pdf, stored

                # A job-pdf ticket opens the issuing project's job as a plain link; a single-use
                # one is spent in the database, for every replica.
                code, link = request(host, "/v1/tickets", alpha, {
                    "version": 1, "operation": "job-pdf", "job": job["id"], "singleUse": True,
                    "filename": "invoice.pdf"})
                assert code == 201 and link["method"] == "GET", link
                assert link["url"].startswith(finished["pdf"] + "?ticket=pj_tk_"), link
                code, pdf = request(host, link["url"], None)
                assert code == 200 and pdf.startswith(b"%PDF-"), code
                code, spent = request(host, link["url"], None)
                assert code == 409 and spent["code"] == "ticket_used", spent
                code, reusable = request(host, "/v1/tickets", alpha, {
                    "version": 1, "operation": "job-pdf", "job": job["id"]})
                assert code == 201
                for _ in range(2):
                    assert request(host, reusable["path"], reusable["ticket"])[0] == 200
                # The ticket opens only its own job's PDF, not its status or another job.
                assert request(host, finished["url"] + "?ticket=" + reusable["ticket"], None)[0] == 401
                assert request(host, template_job["url"] + "/pdf?ticket=" + reusable["ticket"], None)[0] == 403
                # Another project's job cannot be ticketed.
                assert request(host, "/v1/tickets", beta, {
                    "version": 1, "operation": "job-pdf", "job": job["id"]})[0] == 404
                # Render tickets share the database's single-use memory.
                code, once = request(host, "/v1/tickets", alpha, {
                    "version": 1, "operation": "html", "singleUse": True,
                    "body": {"version": 1, "html": "<p>Once</p>"}})
                assert code == 201, once
                def send_once():
                    try:
                        return urlopen(Request(host + "/v1/html", once["body"].encode(), {
                            "Authorization": "Bearer " + once["ticket"],
                            "Content-Type": "application/json"}), timeout=10).status
                    except HTTPError as error:
                        return error.code
                assert [send_once(), send_once()] == [200, 409]
                wait_for(lambda: done(template_job["url"], beta), "Stored template render was not completed")
                assert len(calls) >= 2 and all(call == calls[0] for call in calls), calls
                assert not invalid_signatures, invalid_signatures
                code, usage = request(host, "/v1/jobs/usage", alpha)
                assert code == 200 and usage["submitted"] == usage["succeeded"] == 1, usage
                if args.split:
                    claims = sum(float(line.rsplit(" ", 1)[1])
                                 for worker in workers for line in metrics(worker, metrics_token).splitlines()
                                 if line.startswith("pressjet_queue_claims_total{"))
                    assert claims >= 2, claims
                    assert 'pressjet_queue_claims_total{project_class="small"} 0' in metrics(host, metrics_token)

                code, invalid = request(host, "/v1/jobs", beta, {"version": 1, "html": 1}, "bad")
                assert code == 202
                def failed():
                    _, value = request(host, invalid["url"], beta)
                    return value if value["status"] == "failed" else None

                rejection = wait_for(failed, "Invalid HTML did not reach a terminal state")
                assert rejection["attempts"] == 1 and rejection["pdf"] is None, rejection

                if args.store == "file" and os.geteuid() != 0:
                    # A store that cannot write keeps a finished render queued, spending no
                    # attempt, and the job succeeds once the store is back.
                    directories = [artifacts, *(path for path in artifacts.rglob("*") if path.is_dir())]
                    for directory in directories:
                        directory.chmod(0o555)
                    try:
                        code, stalled = request(host, "/v1/jobs", alpha,
                                                {"version": 1, "html": "<p>Stalled</p>"}, "stalled")
                        assert code == 202, stalled
                        until = monotonic() + 4
                        while monotonic() < until:
                            _, value = request(host, stalled["url"], alpha)
                            assert value["status"] in ("queued", "running"), value
                            assert value["attempts"] <= 1, value
                            sleep(0.2)
                    finally:
                        for directory in directories:
                            directory.chmod(0o755)
                    wait_for(lambda: done(stalled["url"], alpha), "The job did not succeed once the store was back",
                             timeout=30)
                    assert request(host, stalled["url"] + "/pdf", alpha)[0] == 200
                elif args.store == "file":
                    print("Skipped the unwritable store case: permissions do not bind root")
            print(f"Role {'api + 2 workers' if args.split else 'all'}: concurrent idempotency, tenant separation, restart, templates, metering, signed webhook retry and job tickets passed with the {args.store} store")
        finally:
            receiver.shutdown()
            webhook.join()


if __name__ == "__main__":
    main()
