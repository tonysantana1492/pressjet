#!/usr/bin/env python3
"""Horizontal scaling run: the same work on 1, 2 and 4 one-CPU workers.

For each worker count the script starts bench/scale/compose.yaml on a fresh database (PostgreSQL,
MinIO, two `api` processes, N `worker` processes), and from 8 client threads submits one batch of
10,000 records of the gallery `invoice` template and 2,000 single HTML jobs, spread over the two api
processes. It records PDFs per second, the time to completion of the single jobs and of the batch's
records, the queue depth and the PostgreSQL connections over time, and then checks that every job and
every record has exactly one PDF: the rows of `pressjet_jobs`, the batch's own report and the objects
in MinIO must agree, with none missing, none twice and none left over. In the run with four workers
one worker is killed with SIGKILL when 30 % of the documents are done; the others must finish its
work after its leases run out.

    python3 bench/scale/run.py --binary /path/to/pressjet --out bench/results/scale-2026-12-06.json

`--binary` is a Linux x86-64 glibc build of `pressjet` (cargo build --release -p pressjet-server);
the containers mount it read-only. Needs Docker with Compose and stays within the standard library.
Everything it starts is removed, volumes included.
"""
import argparse
import hashlib
import json
import os
import secrets
import socket
import subprocess
import sys
import threading
from concurrent.futures import ThreadPoolExecutor
from datetime import date
from pathlib import Path
from tempfile import TemporaryDirectory
from time import monotonic, sleep, time
from urllib.error import HTTPError, URLError
from urllib.request import Request, urlopen

ROOT = Path(__file__).resolve().parents[2]
COMPOSE = Path(__file__).resolve().parent / "compose.yaml"
PROJECT = "pjscale"
TEMPLATE = "invoice"
SINGLE_PROJECTS = 4  # one project may queue 1,000 jobs a day, so 2,000 singles need at least three
BUCKET = "pressjet-artifacts"


def free_port():
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def percentile(values, share):
    values = sorted(values)
    return values[min(len(values) - 1, int(share * len(values)))] if values else None


def host_facts():
    cpu = next((line.split(":", 1)[1].strip() for line in open("/proc/cpuinfo") if line.startswith("model name")), "?")
    memory = next((int(line.split()[1]) for line in open("/proc/meminfo") if line.startswith("MemTotal")), 0)
    return {"cpu": cpu, "logicalCpus": os.cpu_count(), "memoryGiB": round(memory / 1048576, 1),
            "kernel": os.uname().release}


def cpu_times():
    fields = [int(value) for value in open("/proc/stat").readline().split()[1:]]
    return sum(fields), fields[3] + fields[4]  # total, idle + iowait


class Cluster:
    """One run's containers and the calls into them."""

    def __init__(self, binary, workers, temp, tmpfs=False):
        self.workers = workers
        self.tmpfs = tmpfs
        self.password = secrets.token_hex(16)
        self.token = secrets.token_hex(24)
        self.ports = [free_port(), free_port()]
        self.keys = {name: "pj_sk_" + secrets.token_urlsafe(32)
                     for name in ["batch"] + [f"single{i}" for i in range(SINGLE_PROJECTS)]}
        keys_file = temp / "keys.json"
        keys_file.write_text(json.dumps({"keys": [
            {"id": name, "hash": "sha256:" + hashlib.sha256(key.encode()).hexdigest()}
            for name, key in self.keys.items()]}))
        secret_file = temp / "s3-secret"
        secret_file.write_text(secrets.token_hex(20) + "\n")
        secret_file.chmod(0o644)
        templates = temp / "templates"
        templates.mkdir(mode=0o755)
        template = templates / f"{TEMPLATE}.template.json"
        template.write_bytes((ROOT / f"docs/agents/examples/{TEMPLATE}.template.json").read_bytes())
        template.chmod(0o644)
        self.env = {**os.environ, "PRESSJET_BINARY": str(binary), "PRESSJET_KEYS_FILE": str(keys_file),
                    "PRESSJET_TEMPLATES": str(templates), "PRESSJET_S3_SECRET_FILE": str(secret_file),
                    "PRESSJET_POSTGRES_PASSWORD": self.password, "PRESSJET_METRICS_TOKEN": self.token,
                    "PRESSJET_API1_PORT": str(self.ports[0]), "PRESSJET_API2_PORT": str(self.ports[1])}

    def compose(self, *arguments, timeout=600, check=True):
        files = ["-f", str(COMPOSE)] + (["-f", str(COMPOSE.with_name("compose.tmpfs.yaml"))] if self.tmpfs else [])
        return subprocess.run(["docker", "compose", "-p", PROJECT, *files, *arguments], env=self.env,
                              check=check, timeout=timeout, capture_output=True, text=True).stdout

    def start(self):
        self.compose("down", "-v", "--remove-orphans", check=False)
        self.compose("up", "-d", "--wait", "postgres", "minio")
        for attempt in range(20):  # PostgreSQL restarts once after its first start, as the image's init ends
            try:
                self.sql("CREATE EXTENSION IF NOT EXISTS pg_stat_statements")
                break
            except subprocess.CalledProcessError:
                if attempt == 19:
                    raise
                sleep(0.5)
        self.compose("up", "-d", "--scale", f"worker={self.workers}", "api1", "api2", "worker")
        deadline = monotonic() + 90
        while monotonic() < deadline:
            try:
                if all(self.call("GET", "/health", node=node, timeout=3)[0] == 200 for node in (0, 1)):
                    break
            except (URLError, OSError):
                pass
            sleep(0.5)
        else:
            raise RuntimeError("the api processes did not become healthy:\n" + self.compose("logs", "api1", "worker"))
        sleep(3)  # the workers have no port to ask; they start together with the api processes

    def stop(self):
        self.compose("down", "-v", "--remove-orphans", check=False)

    def sql(self, query):
        done = subprocess.run(["docker", "exec", "-e", f"PGPASSWORD={self.password}", f"{PROJECT}-postgres-1", "psql",
                               "-h", "/var/run/postgresql", "-U", "pressjet", "-d", "pressjet_jobs", "-At",
                               "-F", "|", "-c", query], check=True, capture_output=True, text=True, timeout=120)
        return [line.split("|") for line in done.stdout.splitlines() if line]

    def call(self, method, path, value=None, project="batch", node=0, timeout=120, headers=None, raw=False):
        options = {"Authorization": f"Bearer {self.keys[project]}", **(headers or {})}
        data = None
        if value is not None:
            data = json.dumps(value, separators=(",", ":")).encode()
            options["Content-Type"] = "application/json"
        try:
            response = urlopen(Request(f"http://127.0.0.1:{self.ports[node]}{path}", data, options, method=method),
                               timeout=timeout)
        except HTTPError as error:
            response = error
        with response:
            body = response.read()
            if not raw and response.headers.get_content_type() in ("application/json", "application/problem+json"):
                body = json.loads(body)
            return response.status, body

    def queue(self):
        request = Request(f"http://127.0.0.1:{self.ports[0]}/metrics", headers={"Authorization": f"Bearer {self.token}"})
        depth, oldest = 0, 0.0
        with urlopen(request, timeout=5) as response:
            for line in response.read().decode().splitlines():
                if line.startswith("pressjet_queue_depth{"):
                    depth += int(float(line.rsplit(" ", 1)[1]))
                elif line.startswith("pressjet_queue_oldest_seconds"):
                    oldest = float(line.rsplit(" ", 1)[1])
        return depth, oldest


def invoice(number):
    """A one-page record of the gallery `invoice` template. A batch request may hold at most 4 MiB, so
    10,000 records leave about 400 bytes for each."""
    return {"number": f"INV-{number:06d}", "customer": f"Customer {number}", "total": "$150.00",
            "items": [{"description": f"Item {row}", "amount": "$25.00"} for row in range(1, 7)]}


def single_html(number):
    rows = "".join(f"<tr><td>Line {row}</td><td>{number + row}.00</td></tr>" for row in range(12))
    return (f"<!doctype html><html><body style='font-family:sans-serif'><h1>Receipt {number}</h1>"
            f"<table>{rows}</table></body></html>")


def run_one(binary, workers, kill_one, args, temp):
    cluster = Cluster(binary, workers, temp, args.objects_tmpfs)
    total = args.records + args.singles
    result = {"workers": workers, "killOneWorker": kill_one, "records": args.records, "singles": args.singles, "clients": args.clients,
              "hostLoadAverageBefore": open("/proc/loadavg").read().split()[:3]}
    print(f"\n== {workers} worker(s){' and one killed' if kill_one else ''}; host load average {' '.join(result['hostLoadAverageBefore'])}", flush=True)
    try:
        cluster.start()
    except BaseException:
        cluster.stop()
        raise
    samples, stop = [], threading.Event()
    kill = {"requested": kill_one, "at": None}
    snapshot = {}

    def sampler():
        last_total, last_idle = cpu_times()
        started = monotonic()
        while not stop.wait(1.0):
            try:
                depth, oldest = cluster.queue()
                (connections, active, locked, succeeded, running, queued, failed), = [
                    [int(value) for value in row] for row in cluster.sql(
                        "SELECT (SELECT count(*) FROM pg_stat_activity WHERE datname = 'pressjet_jobs'),"
                        " (SELECT count(*) FROM pg_stat_activity WHERE datname = 'pressjet_jobs' AND state = 'active'),"
                        " (SELECT count(*) FROM pg_stat_activity WHERE datname = 'pressjet_jobs'"
                        " AND wait_event_type = 'Lock'),"
                        " count(*) FILTER (WHERE state = 'succeeded'), count(*) FILTER (WHERE state = 'running'),"
                        " count(*) FILTER (WHERE state = 'queued'), count(*) FILTER (WHERE state = 'failed')"
                        " FROM pressjet_jobs")]
            except Exception as error:  # a sample missed is a gap in the series, not a failed run
                print("sample failed:", error, file=sys.stderr)
                continue
            now_total, now_idle = cpu_times()
            busy = 1 - (now_idle - last_idle) / max(1, now_total - last_total)
            last_total, last_idle = now_total, now_idle
            samples.append({"t": round(monotonic() - started, 1), "queueDepth": depth, "queueOldestSeconds": oldest,
                            "pgConnections": connections, "pgActive": active, "pgWaitingOnLock": locked, "succeeded": succeeded,
                            "running": running, "queued": queued, "failed": failed, "hostCpuBusy": round(busy, 3),
                            "hostLoad1": float(open("/proc/loadavg").read().split()[0])})
            if "mid" not in snapshot and succeeded >= total * 0.5:
                snapshot["mid"] = cluster_stats()
            victim = f"{PROJECT}-worker-1"
            victim_busy = victim_cpu_busy(victim) if kill["requested"] and kill["at"] is None else False
            if kill["requested"] and kill["at"] is None and succeeded >= total * 0.3 and running >= 1 and victim_busy:
                kill["at"] = {"t": samples[-1]["t"], "succeeded": succeeded, "running": running, "container": victim,
                              "progressPercent": round(100 * succeeded / total, 1), "victimWasRendering": True}
                subprocess.run(["docker", "kill", "-s", "KILL", victim], check=True, capture_output=True)
                print(f"   killed {victim} at {succeeded}/{total} documents ({100 * succeeded / total:.1f} %, {running} running)", flush=True)

    cpu_seen = {}

    def victim_cpu_busy(name):
        """True when the container used more than a third of its CPU since the last sample: it is rendering a job."""
        out = subprocess.run(["docker", "exec", name, "cat", "/sys/fs/cgroup/cpu.stat"],
                             capture_output=True, text=True, timeout=30).stdout
        used = next((int(line.split()[1]) for line in out.splitlines() if line.startswith("usage_usec")), None)
        before, cpu_seen[name] = cpu_seen.get(name), (used, monotonic())
        return bool(before and used is not None and (used - before[0]) / 1e6 / max(0.1, monotonic() - before[1]) > 0.33)

    def cluster_stats():
        out = subprocess.run(["docker", "stats", "--no-stream", "--format", "{{.Name}} {{.CPUPerc}} {{.MemUsage}}"],
                             capture_output=True, text=True, timeout=60).stdout
        return {line.split()[0]: " ".join(line.split()[1:]) for line in out.splitlines()
                if line.startswith(PROJECT + "-")}

    try:
        records = [invoice(number) for number in range(args.records)]
        size = len(json.dumps(records, separators=(",", ":")))
        assert size < 4 * 1024 * 1024 - 1024, f"the batch request is {size} bytes; the limit is 4 MiB"
        singles_latency, failures, single_ids = [], [], []
        lock = threading.Lock()

        def submit_batch():
            code, batch = cluster.call("POST", f"/v1/templates/{TEMPLATE}/batch",
                                       {"records": records, "output": "files", "idempotencyKey": f"scale-{workers}"},
                                       node=0, timeout=300)
            assert code == 202, (code, batch)
            return batch

        def single(number):
            node = number % 2
            project = f"single{number % SINGLE_PROJECTS}"
            started = monotonic()
            body = {"version": 1, "html": single_html(number)}
            while True:
                code, job = cluster.call("POST", "/v1/jobs", body, project=project, node=node,
                                         headers={"Idempotency-Key": f"single-{number}"})
                if code == 202 or code == 200:
                    break
                assert code == 429, (code, job)  # the project's 32 active jobs; wait for room
                sleep(0.2)
            while True:
                code, state = cluster.call("GET", job["url"] if "url" in job else f"/v1/jobs/{job['id']}",
                                           project=project, node=1 - node)
                assert code == 200, (code, state)
                if state["status"] in ("succeeded", "failed"):
                    break
                sleep(0.05)
            elapsed = monotonic() - started
            with lock:
                single_ids.append(job["id"])
                singles_latency.append(elapsed)
                if state["status"] != "succeeded":
                    failures.append((job["id"], state))

        thread = threading.Thread(target=sampler, daemon=True)
        started_at = time()
        started = monotonic()
        thread.start()
        with ThreadPoolExecutor(max_workers=args.clients) as clients:
            batch_future = clients.submit(submit_batch)
            single_futures = [clients.submit(single, number) for number in range(args.singles)]
            batch = batch_future.result()
            batch_submitted = monotonic() - started
            batch_done = None
            while batch_done is None:
                code, status = cluster.call("GET", batch["url"], node=1, timeout=60)
                assert code == 200, (code, status)
                if status["state"] != "running":
                    batch_done = monotonic() - started
                elif monotonic() - started > args.timeout:
                    raise RuntimeError(f"the batch did not finish in {args.timeout} s: {status}")
                else:
                    sleep(0.5)
            for future in single_futures:
                future.result()
        wall = monotonic() - started
        sleep(1.5)
        stop.set()
        thread.join()

        # Verification: the batch's report, the job rows and the objects in MinIO must agree.
        documents = status["documents"]
        assert status["state"] == "succeeded", {key: status[key] for key in status if key != "documents"}
        jobs = {row[0]: int(row[1]) for row in cluster.sql("SELECT state, count(*) FROM pressjet_jobs GROUP BY 1")}
        # A batch record's PDF is a saved document (pressjet_documents); a single job's is on its row.
        batch_rows = cluster.sql(
            "SELECT (SELECT count(*) FROM pressjet_jobs WHERE batch_id IS NOT NULL),"
            " (SELECT count(DISTINCT batch_index) FROM pressjet_jobs WHERE batch_id IS NOT NULL),"
            " count(*), count(DISTINCT artifact_key),"
            " (SELECT count(*) FROM pressjet_jobs WHERE batch_id IS NOT NULL AND state = 'succeeded'),"
            " count(DISTINCT metadata->>'index') FROM pressjet_documents WHERE metadata->>'batch' IS NOT NULL")[0]
        single_rows = cluster.sql(
            "SELECT count(*), count(DISTINCT id), count(artifact_key), count(DISTINCT artifact_key),"
            " count(*) FILTER (WHERE state = 'succeeded') FROM pressjet_jobs WHERE batch_id IS NULL")[0]
        db_keys = {row[0] for row in cluster.sql("SELECT artifact_key FROM pressjet_jobs WHERE artifact_key IS NOT NULL"
                                                 " UNION ALL SELECT artifact_key FROM pressjet_documents")}
        listing = subprocess.run(
            ["docker", "exec", f"{PROJECT}-minio-1", "find", f"/bitnami/minio/data/{BUCKET}", "-name", "xl.meta"],
            check=True, capture_output=True, text=True, timeout=300).stdout.split()
        prefix = f"/bitnami/minio/data/{BUCKET}/"
        object_keys = [path[len(prefix):-len("/xl.meta")] for path in listing]
        attempts = cluster.sql("SELECT count(*) FILTER (WHERE attempts > 1), max(attempts) FROM pressjet_jobs")[0]
        sizes = cluster.sql("SELECT min(artifact_bytes), max(artifact_bytes) FROM pressjet_jobs")[0]
        record_seconds = [float(row[0]) for row in cluster.sql(
            "SELECT extract(epoch FROM finished_at - created_at) FROM pressjet_jobs WHERE batch_id IS NOT NULL")]
        statements = cluster.sql(
            "SELECT left(regexp_replace(query, '\\s+', ' ', 'g'), 90), calls, round(total_exec_time::numeric, 0),"
            " round(mean_exec_time::numeric, 3) FROM pg_stat_statements WHERE dbid = (SELECT oid FROM pg_database"
            " WHERE datname = 'pressjet_jobs') ORDER BY total_exec_time DESC LIMIT 6")
        sample_pdf = cluster.call("GET", f"/v1/documents/{documents[len(documents) // 2]}/pdf", raw=True)
        verification = {
            "batchTotal": status["total"], "batchSucceeded": status["succeeded"], "batchFailed": status["failed"],
            "batchDocumentsListed": len(documents), "batchDocumentsDistinct": len(set(documents)),
            "batchRows": int(batch_rows[0]), "batchRowsDistinctIndex": int(batch_rows[1]),
            "batchRowsWithArtifact": int(batch_rows[2]), "batchDistinctArtifacts": int(batch_rows[3]),
            "batchRowsSucceeded": int(batch_rows[4]), "batchDistinctDocumentIndexes": int(batch_rows[5]),
            "singleRows": int(single_rows[0]), "singleDistinctIds": len(set(single_ids)),
            "singleRowsWithArtifact": int(single_rows[2]), "singleDistinctArtifacts": int(single_rows[3]),
            "jobsByState": jobs, "objectsInMinio": len(object_keys), "distinctObjects": len(set(object_keys)),
            "keysWithoutObject": len(db_keys - set(object_keys)), "objectsWithoutKey": len(set(object_keys) - db_keys),
            "jobsRunMoreThanOnce": int(attempts[0]), "maxAttempts": int(attempts[1]),
            "pdfBytesMin": int(sizes[0]), "pdfBytesMax": int(sizes[1]),
            "samplePdfOk": sample_pdf[0] == 200 and sample_pdf[1].startswith(b"%PDF-"),
        }
        lost = (args.records - verification["batchDistinctArtifacts"]) + (args.singles - verification["singleDistinctArtifacts"])
        lost += verification["keysWithoutObject"] + len(failures) + (args.records - verification["batchDocumentsListed"])
        duplicated = (verification["batchRows"] - verification["batchRowsDistinctIndex"]) \
            + (verification["batchRowsWithArtifact"] - verification["batchDistinctArtifacts"]) \
            + (verification["singleRowsWithArtifact"] - verification["singleDistinctArtifacts"]) \
            + (verification["batchDocumentsListed"] - verification["batchDocumentsDistinct"]) \
            + (len(single_ids) - len(set(single_ids))) + (len(object_keys) - len(set(object_keys))) \
            + verification["objectsWithoutKey"] + max(0, verification["objectsInMinio"] - total)
        if verification["objectsInMinio"] != total or verification["batchRows"] != args.records \
                or verification["singleRows"] != args.singles:
            lost += abs(total - verification["objectsInMinio"])  # any other mismatch is reported, not hidden
        result.update({
            "startedAtUnix": started_at, "wallSeconds": round(wall, 2), "documents": total,
            "pdfsPerSecond": round(total / wall, 2), "batchSubmitSeconds": round(batch_submitted, 2),
            "batchSeconds": round(batch_done, 2), "batchPdfsPerSecond": round(args.records / batch_done, 2),
            "singleLatencySeconds": {"p50": round(percentile(singles_latency, 0.5), 3),
                                     "p95": round(percentile(singles_latency, 0.95), 3),
                                     "max": round(max(singles_latency), 3)},
            "batchRecordLatencySeconds": {"p50": round(percentile(record_seconds, 0.5), 2),
                                          "p95": round(percentile(record_seconds, 0.95), 2),
                                          "max": round(max(record_seconds), 2)},
            "peakQueueDepth": max((s["queueDepth"] for s in samples), default=0),
            "peakPgConnections": max((s["pgConnections"] for s in samples), default=0),
            "peakPgActive": max((s["pgActive"] for s in samples), default=0),
            "lost": lost, "duplicated": duplicated, "verification": verification,
            "kill": kill["at"], "containerStatsAtHalf": snapshot.get("mid"),
            "topStatements": [{"query": row[0], "calls": int(row[1]), "totalMs": float(row[2]), "meanMs": float(row[3])}
                              for row in statements],
            "samples": samples,
        })
        print(f"   {total / wall:.1f} PDFs/s in {wall:.1f} s; singles p50 {result['singleLatencySeconds']['p50']} s "
              f"p95 {result['singleLatencySeconds']['p95']} s; lost {lost}, duplicated {duplicated}, "
              f"peak connections {result['peakPgConnections']}", flush=True)
        return result
    finally:
        stop.set()
        cluster.stop()


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--binary", required=True, type=Path, help="a Linux glibc build of pressjet")
    parser.add_argument("--workers", default="1,2,4,4k", help="runs, comma separated: a worker count, followed by k "
                        "to kill one worker at 30 %% progress")
    parser.add_argument("--objects-tmpfs", action="store_true",
                        help="keep MinIO's objects in memory (diagnostic: takes the disk's fsync out of an upload)")
    parser.add_argument("--records", type=int, default=10000)
    parser.add_argument("--singles", type=int, default=2000)
    parser.add_argument("--clients", type=int, default=8)
    parser.add_argument("--timeout", type=int, default=2400, help="seconds one run may take")
    parser.add_argument("--commit", default="", help="the Pressjet commit the binary was built from")
    parser.add_argument("--out", type=Path, default=ROOT / f"bench/results/scale-{date.today()}.json")
    args = parser.parse_args()
    binary = args.binary.resolve()
    assert binary.is_file(), binary
    runs = []
    with TemporaryDirectory(prefix="pressjet-scale-") as directory:
        for token in args.workers.split(","):
            workers, kill_one = int(token.rstrip("k")), token.endswith("k")
            temp = Path(directory) / f"n{token}"
            temp.mkdir()
            runs.append(run_one(binary, workers, kill_one, args, temp))
    base = next((run for run in runs if run["workers"] == 1 and not run["killOneWorker"]), None)
    for run in runs:
        run["speedup"] = round(run["pdfsPerSecond"] / base["pdfsPerSecond"], 2) if base else None
        run["efficiency"] = round(run["speedup"] / run["workers"], 2) if base else None  # of the workers started
    versions = {}
    try:
        versions["postgres"] = subprocess.run(["docker", "run", "--rm", "postgres:17-alpine", "postgres", "--version"],
                                              capture_output=True, text=True, timeout=120).stdout.strip()
    except (OSError, subprocess.SubprocessError):
        pass
    summary = {"date": str(date.today()), "pressjetCommit": args.commit, "binarySha256":
               hashlib.sha256(binary.read_bytes()).hexdigest(), "host": host_facts(), "versions": versions,
               "compose": "bench/scale/compose.yaml", "objectsInMemory": args.objects_tmpfs, "runs": runs}
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(summary, indent=1) + "\n")
    print("\n workers  PDFs/s  speedup  eff   single p50/p95 (s)  lost  dup  peak pg conn")
    for run in runs:
        latency = run["singleLatencySeconds"]
        print(f"{str(run['workers']) + ('k' if run['killOneWorker'] else ''):>8} {run['pdfsPerSecond']:>7} {run['speedup'] or 0:>8} {run['efficiency'] or 0:>5}"
              f"   {latency['p50']:>6}/{latency['p95']:<8}  {run['lost']:>4} {run['duplicated']:>4}  {run['peakPgConnections']:>5}")
    print("wrote", args.out)
    return 1 if any(run["lost"] or run["duplicated"] for run in runs) else 0


if __name__ == "__main__":
    sys.exit(main())
