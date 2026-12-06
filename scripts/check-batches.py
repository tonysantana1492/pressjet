#!/usr/bin/env python3
"""Exercise batch rendering against the stack of deploy/storage.compose.yml.

Starts PostgreSQL, MinIO and Pressjet from the compose file (building the Pressjet image from this
checkout unless --image names one) and checks that:

* a batch of 1,000 records of the gallery `invoice` template returns 1,000 documents;
* a batch with one invalid record ends `partial`, with that record's index in `errors`;
* `output: "merged"` yields one PDF with 1,000 bookmarks and the page total of the parts;
* repeating a request with the same `idempotencyKey` returns the same batch, and another request
  with that key is refused;
* killing the Pressjet container in the middle of a batch and starting it again still ends with
  1,000 succeeded, and no record is rendered into two documents.

Needs Docker with Compose; everything it starts is removed.

With --measure it checks nothing: it compares the processor time per PDF of a batch of 1,000
records with that of 1,000 single template renders, from the cgroup counters of the containers
(bench/cgroup_metrics.py, which needs Linux with cgroup v2 and Docker on this host).
"""
import argparse
import hashlib
import json
import os
import re
import secrets
import socket
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory
from time import monotonic, sleep
from urllib.error import HTTPError, URLError
from urllib.request import Request, urlopen

ROOT = Path(__file__).resolve().parents[1]
COMPOSE = ROOT / "deploy/storage.compose.yml"
TEMPLATE = "invoice"
RECORDS = 1000
PAGES_PER_INVOICE = 2


def free_port():
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def wait_for(query, message, timeout=60, interval=0.25):
    until = monotonic() + timeout
    while monotonic() < until:
        value = query()
        if value:
            return value
        sleep(interval)
    raise AssertionError(message)


def invoice(number):
    data = json.loads((ROOT / "docs/agents/examples/invoice.data.json").read_text())
    data["number"] = f"INV-{number:05d}"
    data["customer"] = f"Customer {number}"
    return data


def measure(call, wait_for, finished, stack, template, rounds):
    """Prints the processor time per PDF of 1,000 single renders and of one batch of 1,000 records,
    for the Pressjet container alone and for the whole stack (Pressjet, PostgreSQL and MinIO)."""
    sys.path.insert(0, str(ROOT / "bench"))
    from cgroup_metrics import Sample, container_group

    pressjet = container_group(f"{stack}-pressjet-1")
    everything = [container_group(f"{stack}-{service}-1") for service in ("postgres", "minio")]
    # Every record differs, so no render is answered from the server's result cache.
    counter = iter(range(10**6))

    def singles():
        for _ in range(RECORDS):
            code, pdf = call("POST", f"/v1/templates/{TEMPLATE}/render",
                             {"version": 1, "data": invoice(next(counter))}, raw=True, timeout=120)
            assert code == 200 and pdf.startswith(b"%PDF-"), code

    def stored():
        for _ in range(RECORDS):
            number = next(counter)
            code, document = call("POST", f"/v1/templates/{TEMPLATE}/render",
                                  {"version": 1, "store": True, "data": invoice(number)},
                                  headers={"Idempotency-Key": f"measure-{number}"}, timeout=120)
            assert code == 201 and document["pages"] == PAGES_PER_INVOICE, (code, document)

    def batch():
        code, queued = call("POST", template, {"records": [invoice(next(counter)) for _ in range(RECORDS)],
                                               "idempotencyKey": f"measure-{next(counter)}"})
        assert code == 202, (code, queued)
        done = wait_for(lambda: finished(queued), "The batch did not finish", timeout=900, interval=1)
        assert done["state"] == "succeeded" and done["succeeded"] == RECORDS, done

    for _ in range(20):
        call("POST", f"/v1/templates/{TEMPLATE}/render", {"version": 1, "data": invoice(next(counter))}, raw=True)
    results = {"single": [], "single_stored": [], "batch": []}
    for _ in range(rounds):
        for name, run in (("single", singles), ("single_stored", stored), ("batch", batch)):
            with Sample(pressjet) as alone, Sample(pressjet, *everything) as stack_wide:
                run()
            results[name].append({"pressjet_ms_per_pdf": round(alone.cpu_ms / RECORDS, 3),
                                  "stack_ms_per_pdf": round(stack_wide.cpu_ms / RECORDS, 3),
                                  "seconds": round(alone.elapsed_ms / 1000, 1)})
    print(json.dumps(results, indent=1))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--measure", action="store_true", help="compare processor time per PDF instead of checking")
    parser.add_argument("--rounds", type=int, default=3, help="rounds of --measure (default: 3)")
    parser.add_argument("--image", help="run this Pressjet image instead of building one from this checkout")
    args = parser.parse_args()

    project = "qa-" + secrets.token_hex(6)
    stack = "pressjet-batches-" + secrets.token_hex(4)
    api_key = "pj_sk_" + secrets.token_urlsafe(32)
    database_password = secrets.token_hex(16)
    s3_secret = secrets.token_hex(20)
    port, s3_port = free_port(), free_port()
    host = f"http://127.0.0.1:{port}"

    def call(method, path, value=None, headers=None, timeout=60, raw=False):
        options = {"Authorization": f"Bearer {api_key}", **(headers or {})}
        data = None
        if value is not None:
            data = json.dumps(value).encode()
            options["Content-Type"] = "application/json"
        try:
            response = urlopen(Request(host + path, data, options, method=method), timeout=timeout)
        except HTTPError as error:
            response = error
        with response:
            body = response.read()
            if not raw and response.headers.get_content_type() in ("application/json", "application/problem+json"):
                body = json.loads(body)
            return response.status, body

    with TemporaryDirectory(prefix="pressjet-batches-") as temp:
        temp = Path(temp)
        keys = temp / "keys.json"
        keys.write_text(json.dumps({"keys": [
            {"id": project, "hash": "sha256:" + hashlib.sha256(api_key.encode()).hexdigest()}]}))
        secret_file = temp / "s3-secret"
        secret_file.write_text(s3_secret + "\n")
        secret_file.chmod(0o644)
        # A merged batch is one PDF of every page, so the page and size limits are raised to the most
        # the server allows; they are the server's, and a deployment sets them for its own batches.
        # The server runs as an unprivileged user of its own: the template it renders is copied
        # where it can read it, whatever the permissions of this checkout are.
        templates = temp / "templates"
        templates.mkdir(mode=0o755)
        template_file = templates / f"{TEMPLATE}.template.json"
        template_file.write_bytes((ROOT / f"docs/agents/examples/{TEMPLATE}.template.json").read_bytes())
        template_file.chmod(0o644)
        override = temp / "check.compose.yml"
        override.write_text(json.dumps({"services": {"pressjet": {
            **({"image": args.image} if args.image else {}),
            "environment": {"PRESSJET_MAX_PAGES": "2000", "PRESSJET_MAX_RESPONSE_BYTES": str(512 * 1024 * 1024),
                            "PRESSJET_ACCESS_LOG": "false"},
            "volumes": [f"{templates}:/srv/templates:ro"]}}}))
        compose = ["docker", "compose", "-p", stack, "-f", str(COMPOSE), "-f", str(override)]
        compose_env = {**os.environ, "PRESSJET_JOBS_POSTGRES_PASSWORD": database_password,
                       "PRESSJET_PILOT_KEYS_FILE": str(keys), "PRESSJET_S3_SECRET_FILE": str(secret_file),
                       "PRESSJET_S3_BUCKET": "pressjet-artifacts", "PRESSJET_PILOT_PORT": str(port),
                       "PRESSJET_STORAGE_S3_PORT": str(s3_port)}

        def docker(*arguments, timeout=1800):
            return subprocess.run([*compose, *arguments], env=compose_env, check=True, timeout=timeout,
                                  capture_output=True, text=True).stdout

        def sql(query):
            output = docker("exec", "-T", "-e", f"PGPASSWORD={database_password}", "postgres", "psql",
                            "-h", "/var/run/postgresql", "-U", "pressjet", "-d", "pressjet_jobs",
                            "-At", "-c", query, timeout=60)
            return output.strip()

        def healthy():
            try:
                return call("GET", "/health", timeout=3)[0] == 200
            except (URLError, OSError):
                return False

        def finished(batch):
            code, value = call("GET", batch["url"])
            assert code == 200, (code, value)
            return value if value["state"] != "running" else None

        try:
            docker("up", "-d", "--wait", "postgres", "minio")
            docker("up", "-d", *(["--no-build"] if args.image else ["--build"]), "pressjet")
            try:
                wait_for(healthy, "Pressjet did not become healthy", timeout=60)
            except AssertionError:
                print(docker("logs", "pressjet"), file=sys.stderr)
                raise

            template = f"/v1/templates/{TEMPLATE}/batch"

            if args.measure:
                measure(call, wait_for, finished, stack, template, args.rounds)
                return

            # 1. A batch of 1,000 records returns 1,000 documents, in record order.
            started = monotonic()
            request = {"records": [invoice(number) for number in range(RECORDS)], "output": "files",
                       "idempotencyKey": "files-1"}
            code, batch = call("POST", template, request)
            assert code == 202 and batch["total"] == RECORDS and batch["id"].startswith("bat_"), (code, batch)
            done = wait_for(lambda: finished(batch), "The batch did not finish", timeout=900)
            assert done["state"] == "succeeded" and done["total"] == RECORDS, done
            assert done["succeeded"] == RECORDS and done["failed"] == 0 and done["errors"] == [], done
            documents = done["documents"]
            assert len(documents) == RECORDS == len(set(documents)), len(documents)
            code, document = call("GET", f"/v1/documents/{documents[7]}")
            assert code == 200 and document["pages"] == PAGES_PER_INVOICE, document
            assert document["metadata"] == {"batch": batch["id"], "index": "7"}, document
            code, pdf = call("GET", f"/v1/documents/{documents[999]}/pdf", raw=True)
            assert code == 200 and pdf.startswith(b"%PDF-"), code
            parts_pages = int(sql("SELECT sum(pages) FROM pressjet_documents WHERE metadata->>'batch' = "
                                  f"'{batch['id']}'"))
            assert parts_pages == RECORDS * PAGES_PER_INVOICE, parts_pages
            print(f"{RECORDS} records -> {RECORDS} documents in {monotonic() - started:.1f} s")

            # 2. The same key answers the same batch; another request with that key is refused.
            code, again = call("POST", template, request)
            assert code == 200 and again["id"] == batch["id"] and again["total"] == RECORDS, (code, again)
            code, refused = call("POST", template, {**request, "output": "merged"})
            assert code == 409 and refused["code"] == "idempotency_conflict", (code, refused)
            assert sql(f"SELECT count(*) FROM pressjet_batches WHERE project = '{project}'") == "1"

            # A merged batch of more records than the page limit is refused before it renders.
            code, refused = call("POST", template, {"records": [{"number": n} for n in range(2001)],
                                                    "output": "merged", "idempotencyKey": "too-many"})
            assert code == 422 and refused["code"] == "limit_exceeded", (code, refused)

            # 3. One invalid record ends the batch partial; the others complete.
            records = [invoice(number) for number in range(20)]
            records[7] = {**records[7], "items": "not a list"}
            code, mixed = call("POST", template, {"records": records, "output": "files", "idempotencyKey": "mixed"})
            assert code == 202, (code, mixed)
            done = wait_for(lambda: finished(mixed), "The mixed batch did not finish", timeout=120)
            assert done["state"] == "partial" and done["succeeded"] == 19 and done["failed"] == 1, done
            assert [error["index"] for error in done["errors"]] == [7], done
            assert done["errors"][0]["code"] and done["errors"][0]["detail"], done
            assert len(done["documents"]) == 19, done

            # 4. Requests that are refused whole: a record that is not an object, too many records,
            # an unknown template, no key, a project that does not own the batch.
            for body in ({"records": [1], "idempotencyKey": "bad-record"},
                         {"records": [], "idempotencyKey": "empty"},
                         {"records": [{}] * 10001, "idempotencyKey": "too-many"},
                         {"records": [{}], "output": "zip", "idempotencyKey": "bad-output"},
                         {"records": [{}]}):
                code, refused = call("POST", template, body)
                assert code in (400, 413), (code, refused, body.get("idempotencyKey"))
            code, _ = call("POST", "/v1/templates/unknown/batch", {"records": [{}], "idempotencyKey": "unknown"})
            assert code == 404, code
            code, _ = call("GET", "/v1/batches/bat_" + "0" * 32)
            assert code == 404, code
            code, _ = call("GET", batch["url"], headers={"Authorization": "Bearer pj_sk_not-a-key"})
            assert code == 401, code

            # 5. Merged output: one PDF with a bookmark per record and the pages of the parts.
            started = monotonic()
            code, merged = call("POST", template, {"records": [invoice(number) for number in range(RECORDS)],
                                                    "output": "merged", "idempotencyKey": "merged-1"})
            assert code == 202, (code, merged)
            done = wait_for(lambda: finished(merged), "The merged batch did not finish", timeout=900)
            assert done["state"] == "succeeded" and done["succeeded"] == RECORDS, done
            assert re.fullmatch(r"doc_[0-9a-f]{32}", done["merged"]) and "documents" not in done, done
            code, document = call("GET", f"/v1/documents/{done['merged']}")
            assert code == 200 and document["pages"] == RECORDS * PAGES_PER_INVOICE == parts_pages, document
            code, pdf = call("GET", f"/v1/documents/{done['merged']}/pdf", raw=True, timeout=300)
            assert code == 200 and pdf.startswith(b"%PDF-"), code
            bookmarks = len(re.findall(rb"/Title\s*[(<]", pdf))
            assert bookmarks == RECORDS and pdf.count(b"/Outlines") >= 1, bookmarks
            assert len(re.findall(rb"/Type\s*/Page(?![s\w])", pdf)) == RECORDS * PAGES_PER_INVOICE
            print(f"merged: {len(pdf)} bytes, {bookmarks} bookmarks, {document['pages']} pages "
                  f"in {monotonic() - started:.1f} s")

            # 6. The server is killed in the middle of a batch and started again: every record
            # still ends with one document.
            code, killed = call("POST", template, {"records": [invoice(number) for number in range(RECORDS)],
                                                    "output": "files", "idempotencyKey": "killed"})
            assert code == 202, (code, killed)

            def part_way():
                _, value = call("GET", killed["url"])
                return 50 <= value["succeeded"] < RECORDS - 50

            wait_for(part_way, "The batch was not part way done", timeout=600, interval=0.05)
            docker("kill", "pressjet", timeout=60)
            docker("up", "-d", "pressjet")
            wait_for(healthy, "Pressjet did not come back", timeout=60)
            done = wait_for(lambda: finished(killed), "The batch did not finish after the restart", timeout=900)
            assert done["state"] == "succeeded" and done["succeeded"] == RECORDS and done["failed"] == 0, done
            assert len(set(done["documents"])) == RECORDS, len(done["documents"])
            stored = sql(f"SELECT count(*), count(DISTINCT metadata->>'index') FROM pressjet_documents "
                         f"WHERE metadata->>'batch' = '{killed['id']}'")
            assert stored == f"{RECORDS}|{RECORDS}", stored
        finally:
            subprocess.run([*compose, "down", "-v", "--remove-orphans"], env=compose_env,
                           capture_output=True, timeout=300)
    print("batches of 1,000 records, a partial batch, a merged PDF with 1,000 bookmarks, idempotent "
          "requests and a restart in the middle of a batch passed")


if __name__ == "__main__":
    try:
        main()
    except subprocess.CalledProcessError as error:
        sys.exit(f"{error}\n{error.stdout}\n{error.stderr}")
