#!/usr/bin/env python3
"""Exercise the S3 artifact store against MinIO and PostgreSQL from deploy/storage.compose.yml.

Queues 50 durable jobs and checks that each one's object is in the bucket with the size and
SHA-256 its row recorded, downloads one PDF through the API and one through a presigned redirect,
then stops MinIO, queues a job, checks that it stays queued, starts MinIO again and checks that
the job succeeds. The objects are read with a SigV4 signer of this script's own, so the check
does not trust the server's signer. Needs Docker with Compose; everything it starts is removed.
"""
import argparse
import base64
from contextlib import contextmanager
from datetime import datetime, timezone
import hashlib
import hmac
import json
import os
from pathlib import Path
import re
import secrets
import socket
import subprocess
from tempfile import TemporaryDirectory
from threading import Thread
from time import monotonic, sleep
from urllib.error import HTTPError
from urllib.parse import quote
from urllib.request import HTTPRedirectHandler, Request, build_opener, urlopen
from xml.etree import ElementTree

ROOT = Path(__file__).resolve().parents[1]
COMPOSE = ROOT / "deploy/storage.compose.yml"
BUCKET = "pressjet-artifacts"
ACCESS_KEY = "pressjet-check"
JOBS = 50
EMPTY_SHA256 = hashlib.sha256(b"").hexdigest()


def b64(data):
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


def free_port():
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def wait_for(query, message, timeout=30):
    until = monotonic() + timeout
    while monotonic() < until:
        value = query()
        if value:
            return value
        sleep(0.2)
    raise AssertionError(message)


class S3:
    """Signed requests to the MinIO bucket, with hashlib and hmac only."""

    def __init__(self, port, secret):
        self.host = f"127.0.0.1:{port}"
        self.secret = secret

    def request(self, method, path, query=None):
        now = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ")
        scope = f"{now[:8]}/us-east-1/s3/aws4_request"
        encode = lambda text: quote(text, safe="-_.~")
        canonical_query = "&".join(f"{encode(k)}={encode(v)}" for k, v in sorted((query or {}).items()))
        headers = {"host": self.host, "x-amz-content-sha256": EMPTY_SHA256, "x-amz-date": now}
        signed = ";".join(sorted(headers))
        canonical = "\n".join([method, path, canonical_query,
                               *(f"{name}:{headers[name]}" for name in sorted(headers)), "", signed, EMPTY_SHA256])
        to_sign = "\n".join(["AWS4-HMAC-SHA256", now, scope, hashlib.sha256(canonical.encode()).hexdigest()])
        key = ("AWS4" + self.secret).encode()
        for part in scope.split("/"):
            key = hmac.new(key, part.encode(), hashlib.sha256).digest()
        signature = hmac.new(key, to_sign.encode(), hashlib.sha256).hexdigest()
        url = f"http://{self.host}{path}" + (f"?{canonical_query}" if canonical_query else "")
        request = Request(url, method=method, headers={
            "x-amz-content-sha256": EMPTY_SHA256, "x-amz-date": now,
            "Authorization": f"AWS4-HMAC-SHA256 Credential={ACCESS_KEY}/{scope},"
                             f"SignedHeaders={signed},Signature={signature}"})
        with urlopen(request, timeout=10) as response:
            return response.read()

    def keys(self, prefix):
        found, token = [], None
        while True:
            query = {"list-type": "2", "prefix": prefix}
            if token:
                query["continuation-token"] = token
            listing = ElementTree.fromstring(self.request("GET", f"/{BUCKET}", query))
            namespace = {"s3": listing.tag.split("}")[0][1:]}
            found += [element.text for element in listing.findall("s3:Contents/s3:Key", namespace)]
            token = listing.findtext("s3:NextContinuationToken", namespaces=namespace)
            if not token:
                return found

    def object(self, key):
        return self.request("GET", f"/{BUCKET}/" + quote(key, safe="/-_.~"))


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


def request(host, path, key=None, value=None, token=None, follow=True):
    options = {"Authorization": f"Bearer {key}"} if key else {}
    data = None
    if value is not None:
        data = json.dumps(value).encode()
        options["Content-Type"] = "application/json"
    if token is not None:
        options["Idempotency-Key"] = token
    opener = build_opener() if follow else build_opener(NoRedirect)
    try:
        response = opener.open(Request(host + path, data, options), timeout=10)
    except HTTPError as error:
        response = error
    with response:
        body = response.read()
        if response.headers.get_content_type() in ("application/json", "application/problem+json"):
            body = json.loads(body)
        return response.status, response.headers, body


@contextmanager
def api(binary, environment, log):
    """Runs `pressjet serve` and yields its address; everything it writes to stderr goes to `log`."""
    with subprocess.Popen([binary, "serve"], env=environment, stderr=subprocess.PIPE, text=True) as process:
        reader = None
        try:
            while line := process.stderr.readline():
                log.append(line)
                if match := re.search(r"listening on (127\.0\.0\.1:\d+)", line):
                    reader = Thread(target=lambda: log.extend(process.stderr), daemon=True)
                    reader.start()
                    yield "http://" + match[1]
                    break
            else:
                raise AssertionError("Pressjet exited before the jobs API was available:\n" + "".join(log))
        finally:
            process.terminate()
            process.wait(timeout=15)
            if reader:
                reader.join(timeout=5)


def refused_start(binary, environment, expected, secret):
    """The server stops at start with a message holding `expected` and never the secret."""
    result = subprocess.run([binary, "serve"], env=environment, capture_output=True, text=True, timeout=30)
    assert result.returncode != 0, result
    assert expected in result.stderr, result.stderr
    assert secret not in result.stderr + result.stdout


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    binary = args.binary.resolve()

    project = "qa-" + secrets.token_hex(6)
    api_key = "pj_sk_" + b64(secrets.token_bytes(32))
    s3_secret = secrets.token_hex(20)
    database_password = secrets.token_hex(16)
    s3_port, database_port = free_port(), free_port()

    with TemporaryDirectory(prefix="pressjet-storage-") as temp:
        temp = Path(temp)
        keys = temp / "keys.json"
        keys.write_text(json.dumps({"keys": [
            {"id": project, "hash": "sha256:" + hashlib.sha256(api_key.encode()).hexdigest()}]}))
        # MinIO runs as another user; the directory around the file is the host user's alone.
        secret_file = temp / "s3-secret"
        secret_file.write_text(s3_secret + "\n")
        secret_file.chmod(0o644)
        # The check runs Pressjet itself, so PostgreSQL also listens on a loopback port. It is
        # ready once TCP answers: the image's first-start server listens on its socket only.
        override = temp / "check.compose.yml"
        override.write_text(json.dumps({"services": {"postgres": {
            "command": ["postgres"], "ports": [f"127.0.0.1:{database_port}:5432"],
            "healthcheck": {"test": ["CMD-SHELL", "pg_isready -h 127.0.0.1 -U pressjet -d pressjet_jobs"]}}}}))
        compose = ["docker", "compose", "-p", "pressjet-storage-" + secrets.token_hex(4),
                   "-f", str(COMPOSE), "-f", str(override)]
        compose_env = {**os.environ, "PRESSJET_JOBS_POSTGRES_PASSWORD": database_password,
                       "PRESSJET_PILOT_KEYS_FILE": str(keys), "PRESSJET_S3_SECRET_FILE": str(secret_file),
                       "PRESSJET_S3_ACCESS_KEY_ID": ACCESS_KEY, "PRESSJET_S3_BUCKET": BUCKET,
                       "PRESSJET_STORAGE_S3_PORT": str(s3_port)}

        def docker(*arguments, timeout=300):
            return subprocess.run([*compose, *arguments], env=compose_env, check=True, timeout=timeout,
                                  capture_output=True, text=True).stdout

        def rows():
            query = ("SELECT id, state, artifact_key, artifact_bytes, encode(artifact_sha256, 'hex') "
                     f"FROM pressjet_jobs WHERE project = '{project}' ORDER BY id")
            output = docker("exec", "-T", "-e", f"PGPASSWORD={database_password}", "postgres", "psql",
                            "-h", "/var/run/postgresql", "-U", "pressjet", "-d", "pressjet_jobs",
                            "-At", "-F", " ", "-c", query, timeout=30)
            return [line.split(" ") for line in output.splitlines()]

        try:
            docker("up", "-d", "--wait", "postgres", "minio")
            s3 = S3(s3_port, s3_secret)
            env = {**os.environ, "PRESSJET_PORT": "0", "PRESSJET_HOST": "127.0.0.1",
                   "PRESSJET_API_KEYS_FILE": str(keys), "PRESSJET_WORKERS": "2",
                   "PRESSJET_ACCESS_LOG": "false", "PRESSJET_TIMEOUT_MS": "5000",
                   "PRESSJET_TICKET_KEYS": base64.b64encode(secrets.token_bytes(32)).decode(),
                   "PRESSJET_JOBS_DATABASE_URL": f"host=127.0.0.1 port={database_port} user=pressjet "
                                                 f"dbname=pressjet_jobs password={database_password}",
                   "PRESSJET_ARTIFACT_STORE": "s3", "PRESSJET_S3_ENDPOINT": f"http://127.0.0.1:{s3_port}",
                   "PRESSJET_S3_BUCKET": BUCKET, "PRESSJET_S3_ACCESS_KEY_ID": ACCESS_KEY,
                   "PRESSJET_S3_SECRET_ACCESS_KEY_FILE": str(secret_file)}
            for name in ("PRESSJET_API_KEY", "PRESSJET_ARTIFACT_DIR", "PRESSJET_ARTIFACT_REDIRECT",
                         "PRESSJET_S3_REGION", "PRESSJET_S3_PATH_STYLE", "PRESSJET_S3_SECRET_ACCESS_KEY"):
                env.pop(name, None)

            # The secret is taken from a file only, and a redirect needs a store with direct links.
            refused_start(binary, {**env, "PRESSJET_S3_SECRET_ACCESS_KEY": s3_secret},
                          "PRESSJET_S3_SECRET_ACCESS_KEY_FILE", s3_secret)
            oversized = temp / "oversized-secret"
            oversized.write_text(s3_secret * 100_000)
            refused_start(binary, {**env, "PRESSJET_S3_SECRET_ACCESS_KEY_FILE": str(oversized)},
                          "up to 1024 visible ASCII characters", s3_secret)
            refused_start(binary, {**env, "PRESSJET_ARTIFACT_STORE": "postgres"},
                          "PRESSJET_S3_ENDPOINT needs PRESSJET_ARTIFACT_STORE=s3", s3_secret)
            refused_start(binary, {**{name: value for name, value in env.items()
                                      if not name.startswith("PRESSJET_S3_")},
                                   "PRESSJET_ARTIFACT_STORE": "postgres", "PRESSJET_ARTIFACT_REDIRECT": "true"},
                          "PRESSJET_ARTIFACT_REDIRECT needs PRESSJET_ARTIFACT_STORE=s3", s3_secret)

            def done(job):
                code, _, value = request(host, job["url"], api_key)
                if code == 200 and value["status"] in ("failed", "succeeded"):
                    assert value["status"] == "succeeded", value
                    return value
                return None

            log = []
            with api(binary, env, log) as host:
                jobs = []
                for number in range(JOBS):
                    payload = {"version": 1, "html": f"<h1>Stored invoice {number}</h1>"}
                    # At most 32 jobs of a project are active; the rest wait their turn here.
                    def submit():
                        code, _, job = request(host, "/v1/jobs", api_key, payload, f"job-{number}")
                        assert code in (202, 429), job
                        return job if code == 202 else None
                    jobs.append(wait_for(submit, f"Job {number} was not accepted"))
                for job in jobs:
                    wait_for(lambda: done(job), f"Job {job['id']} did not succeed")

                recorded = rows()
                assert len(recorded) == JOBS and all(row[1] == "succeeded" for row in recorded), recorded
                stored = s3.keys(project + "/")
                assert sorted(stored) == sorted(row[2] for row in recorded), (stored, recorded)
                month = datetime.now(timezone.utc).strftime("%Y/%m")
                for job_id, _, key, size, digest in recorded:
                    assert key == f"{project}/{month}/{job_id}.pdf", key
                    pdf = s3.object(key)
                    assert pdf.startswith(b"%PDF-") and len(pdf) == int(size), key
                    assert hashlib.sha256(pdf).hexdigest() == digest, key

                # Through the API, the bytes are the object's.
                first = recorded[0]
                code, headers, pdf = request(host, f"/v1/jobs/{first[0]}/pdf", api_key)
                assert code == 200 and headers["Content-Type"] == "application/pdf", code
                assert hashlib.sha256(pdf).hexdigest() == first[4]

            with api(binary, {**env, "PRESSJET_ARTIFACT_REDIRECT": "true"}, log) as host:
                # With an API key, the answer is a redirect to a presigned URL valid for an hour.
                second = recorded[1]
                code, headers, _ = request(host, f"/v1/jobs/{second[0]}/pdf", api_key, follow=False)
                location = headers["Location"] or ""
                assert code == 302 and headers["Cache-Control"] == "no-store", (code, dict(headers))
                assert location.startswith(f"http://127.0.0.1:{s3_port}/{BUCKET}/{second[2]}?"), code
                assert "&X-Amz-Expires=3600&" in location and s3_secret not in location
                with urlopen(location, timeout=10) as response:
                    assert hashlib.sha256(response.read()).hexdigest() == second[4]
                # A ticket is answered by the API itself, so a single-use one stays single-use.
                code, _, ticket = request(host, "/v1/tickets", api_key, {
                    "version": 1, "operation": "job-pdf", "job": second[0], "singleUse": True})
                assert code == 201, ticket
                code, _, pdf = request(host, ticket["url"], follow=False)
                assert code == 200 and hashlib.sha256(pdf).hexdigest() == second[4], code
                assert request(host, ticket["url"], follow=False)[0] == 409

                # MinIO stops: a finished render goes back to the queue without spending an
                # attempt, and the job succeeds once MinIO is back.
                docker("stop", "minio", timeout=60)
                code, _, stalled = request(host, "/v1/jobs", api_key,
                                           {"version": 1, "html": "<p>Stored after the outage</p>"}, "stalled")
                assert code == 202, stalled
                until = monotonic() + 6
                while monotonic() < until:
                    _, _, value = request(host, stalled["url"], api_key)
                    assert value["status"] in ("queued", "running") and value["attempts"] <= 1, value
                    sleep(0.2)
                wait_for(lambda: request(host, stalled["url"], api_key)[2]["status"] == "queued",
                         "The job did not wait in the queue while MinIO was down", timeout=5)
                docker("up", "-d", "--wait", "minio")
                wait_for(lambda: done(stalled), "The job did not succeed once MinIO was back", timeout=90)
                code, headers, _ = request(host, stalled["url"] + "/pdf", api_key, follow=False)
                assert code == 302, code
                with urlopen(headers["Location"], timeout=10) as response:
                    assert response.read().startswith(b"%PDF-")
                assert len(s3.keys(project + "/")) == JOBS + 1
            # The outage was logged by the store, with no credential, signature or link.
            text = "".join(log)
            assert "PressJet artifact store: unavailable: PUT" in text, text
            for hidden in (s3_secret, "Signature", "X-Amz-", f"/{BUCKET}/"):
                assert hidden not in text, hidden
        finally:
            subprocess.run([*compose, "down", "-v", "--remove-orphans"], env=compose_env,
                           capture_output=True, timeout=120)
    print(f"{JOBS} jobs stored in MinIO with their recorded SHA-256, API and redirect downloads, "
          "single-use tickets and the MinIO outage passed")


if __name__ == "__main__":
    main()
