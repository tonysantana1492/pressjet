"""Measures envelope call latency and throughput on a local Pressjet server.

    python3 bench/signing/worker_replacement.py <pressjet binary> [--runs 3] [--json out.jsonl]

Starts the binary on loopback with two workers and the result cache off. This script gives it the
envelope key ring in spec/fixtures/envelope/keys.json and the test certificate
spec/fixtures/test-signer.p12 itself; scripts/test-server.sh sets the same certificate but no key
ring. It prepares and opens one envelope, then measures:

  a. p50/p95 of sequential /v1/signing/view calls,
  b. p50/p95 of the same calls from concurrent clients,
  c. throughput of view clients alongside small /v1/generate clients over a fixed time.

Each run starts a fresh server. With --runs above one the summary gives the median of the runs
and their spread. Standard library only.
"""

import argparse
import base64
import http.client
import json
import os
import pathlib
import socket
import statistics
import subprocess
import sys
import threading
import time

ROOT = pathlib.Path(__file__).resolve().parents[2]
FIXTURES = ROOT / "spec" / "fixtures"
API_KEY = "pj_sk_test_0123456789abcdef0123456789abcdef"
FIELDS = [
    {"role": "cliente", "mark": "signature", "page": 1, "x": 50, "y": 20, "width": 200, "height": 20},
    {"role": "empresa", "mark": "signature", "page": 1, "x": 50, "y": 44, "width": 200, "height": 20},
]


def free_port():
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def start_server(binary, port, workers, cpus):
    environment = dict(
        os.environ,
        PRESSJET_HOST="127.0.0.1",
        PRESSJET_PORT=str(port),
        PRESSJET_API_KEY=API_KEY,
        PRESSJET_ACCESS_LOG="false",
        PRESSJET_WORKERS=str(workers),
        PRESSJET_CACHE_BYTES="0",
        PRESSJET_SIGNING_KEYS=(FIXTURES / "envelope" / "keys.json").read_text(),
        PRESSJET_SIGNING_P12_BASE64=base64.b64encode((FIXTURES / "test-signer.p12").read_bytes()).decode(),
        PRESSJET_SIGNING_P12_PASSPHRASE="pressjet-test",
        PRESSJET_SIGNING_LOCATION="Test",
    )
    command = [binary]
    if cpus:
        command = ["taskset", "-c", cpus, binary]
    server = subprocess.Popen(command, env=environment, stdout=subprocess.DEVNULL)
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        try:
            connection = http.client.HTTPConnection("127.0.0.1", port, timeout=2)
            connection.request("GET", "/health")
            connection.getresponse().read()
            connection.close()
            return server
        except OSError:
            if server.poll() is not None:
                raise SystemExit(f"the server exited with {server.returncode}")
            time.sleep(0.05)
    server.kill()
    raise SystemExit("the server did not answer within 30 s")


class Client:
    """One keep-alive connection that posts JSON and times each answer."""

    def __init__(self, port):
        self.connection = http.client.HTTPConnection("127.0.0.1", port, timeout=60)
        self.headers = {"authorization": f"Bearer {API_KEY}", "content-type": "application/json"}

    def post(self, path, body):
        started = time.perf_counter()
        self.connection.request("POST", path, body=body, headers=self.headers)
        reply = self.connection.getresponse()
        payload = reply.read()
        elapsed = time.perf_counter() - started
        if reply.status != 200:
            raise RuntimeError(f"{path} answered {reply.status}: {payload[:300]!r}")
        return payload, elapsed

    def close(self):
        self.connection.close()


def open_envelope(port):
    """Prepares and opens one envelope; returns the body of a view call for its first recipient."""
    client = Client(port)
    pdf = base64.b64encode((FIXTURES / "stamp" / "chrome.pdf").read_bytes()).decode()
    prepared, _ = client.post("/v1/signing/prepare", json.dumps({"pdf": pdf, "fields": FIELDS}).encode())
    revision = json.loads(prepared)["revision"]
    recipients = ["a@example.test", "b@example.test"]
    opened, _ = client.post("/v1/signing/open", json.dumps({"revision": revision, "recipients": recipients}).encode())
    opened = json.loads(opened)
    token = next(
        effect["token"]
        for effect in opened["effects"]
        if effect["kind"] == "invite" and effect["email"] == recipients[0]
    )
    client.close()
    return json.dumps({"envelope": opened["envelope"], "token": token}).encode()


def percentile(values, share):
    ordered = sorted(values)
    return ordered[min(len(ordered) - 1, int(round(share * (len(ordered) - 1))))]


def latency_summary(seconds):
    if not seconds:
        return {"calls": 0}
    milliseconds = [value * 1000 for value in seconds]
    return {
        "calls": len(milliseconds),
        "p50_ms": round(percentile(milliseconds, 0.50), 3),
        "p95_ms": round(percentile(milliseconds, 0.95), 3),
        "mean_ms": round(statistics.fmean(milliseconds), 3),
    }


def run_clients(port, plans, until=None):
    """Runs one thread per (name, path, body, calls) plan; returns each name's latencies.

    With `until` (a monotonic time) the clients repeat their call until then instead of a count.
    """
    latencies = {name: [] for name, *_ in plans}
    errors = []
    lock = threading.Lock()

    def work(name, path, body, calls):
        client = Client(port)
        own = []
        try:
            done = 0
            while (until is None and done < calls) or (until is not None and time.monotonic() < until):
                _, elapsed = client.post(path, body)
                own.append(elapsed)
                done += 1
        except Exception as error:  # noqa: BLE001 - reported with the run
            errors.append(str(error))
        finally:
            client.close()
        with lock:
            latencies[name].extend(own)

    threads = [threading.Thread(target=work, args=plan) for plan in plans]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
    if errors:
        raise RuntimeError(f"{len(errors)} clients failed, first: {errors[0]}")
    return latencies


def one_run(arguments):
    port = free_port()
    server = start_server(arguments.binary, port, arguments.workers, arguments.server_cpus)
    try:
        view = open_envelope(port)
        layout = json.loads((FIXTURES / "invoice.document.json").read_text())
        generate = json.dumps({"version": 1, "layout": layout}).encode()
        run_clients(port, [("warm", "/v1/signing/view", view, arguments.warmup)])

        sequential = run_clients(port, [("view", "/v1/signing/view", view, arguments.calls)])["view"]

        share = -(-arguments.calls // arguments.view_clients)
        concurrent = run_clients(
            port, [("view", "/v1/signing/view", view, share)] * arguments.view_clients
        )["view"]

        until = time.monotonic() + arguments.duration
        started = time.monotonic()
        mixed = run_clients(
            port,
            [("view", "/v1/signing/view", view, 0)] * arguments.view_clients
            + [("generate", "/v1/generate", generate, 0)] * arguments.generate_clients,
            until=until,
        )
        elapsed = time.monotonic() - started
    finally:
        server.terminate()
        server.wait(timeout=30)

    return {
        "sequential": latency_summary(sequential),
        "concurrent": latency_summary(concurrent),
        "mixed": {
            "seconds": round(elapsed, 2),
            "view_per_second": round(len(mixed["view"]) / elapsed, 2),
            "generate_per_second": round(len(mixed["generate"]) / elapsed, 2),
            "total_per_second": round((len(mixed["view"]) + len(mixed["generate"])) / elapsed, 2),
            "view": latency_summary(mixed["view"]),
            "generate": latency_summary(mixed["generate"]),
        },
    }


def flatten(result, prefix=""):
    for key, value in result.items():
        if isinstance(value, dict):
            yield from flatten(value, f"{prefix}{key}.")
        else:
            yield f"{prefix}{key}", value


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("binary")
    parser.add_argument("--label", default="", help="a name recorded with each run")
    parser.add_argument("--runs", type=int, default=1)
    parser.add_argument("--workers", type=int, default=2)
    parser.add_argument("--calls", type=int, default=500, help="view calls in a and in b")
    parser.add_argument("--warmup", type=int, default=20)
    parser.add_argument("--view-clients", type=int, default=8)
    parser.add_argument("--generate-clients", type=int, default=4)
    parser.add_argument("--duration", type=float, default=60.0, help="seconds of c")
    parser.add_argument("--server-cpus", help="pin the server and its workers to these CPUs (taskset list)")
    parser.add_argument("--json", type=pathlib.Path, help="append each run as a JSON line")
    arguments = parser.parse_args()

    runs = []
    for number in range(1, arguments.runs + 1):
        result = one_run(arguments)
        runs.append(result)
        record = {"label": arguments.label, "run": number, **result}
        print(json.dumps(record), flush=True)
        if arguments.json:
            with arguments.json.open("a") as output:
                output.write(json.dumps(record) + "\n")

    if len(runs) > 1:
        columns = {}
        for result in runs:
            for key, value in flatten(result):
                columns.setdefault(key, []).append(value)
        print(f"\n{arguments.label or 'summary'}: median [min, max] of {len(runs)} runs")
        for key, values in columns.items():
            print(f"  {key:32} {statistics.median(values):>10} [{min(values)}, {max(values)}]")
    return 0


if __name__ == "__main__":
    sys.exit(main())
