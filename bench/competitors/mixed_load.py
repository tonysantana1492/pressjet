"""Measure a warm local /v1/html server with one long lease every eight requests."""
import argparse
import hashlib
import http.client
import json
import math
import os
import pathlib
import re
import secrets
import statistics
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor

BENCH = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(BENCH))
from compare import CSS_FOOTER, gotenberg_html, validate
from cgroup_metrics import Sample, container_group


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--requests", type=int, default=96)
    parser.add_argument("--container", default="pj-bench-native")
    parser.add_argument("--host", help="Override the container address, e.g. 127.0.0.1 for local Compose")
    parser.add_argument("--port", type=int, default=8080)
    parser.add_argument("--lease-port", type=int, help="Optional dedicated lease service in the same container")
    parser.add_argument("--clients", nargs="+", type=int, default=[1, 4, 8])
    parser.add_argument("--round", type=int, default=1)
    args = parser.parse_args()
    if args.requests < 16 or args.requests % 8:
        parser.error("--requests must be at least 16 and divisible by eight")
    if any(n < 1 for n in args.clients) or args.round < 1:
        parser.error("clients and round must be positive")
    container = args.container
    environment = subprocess.check_output(["docker", "inspect", "-f",
        "{{json .Config.Env}}", container], text=True)
    config = dict(entry.split("=", 1) for entry in json.loads(environment))
    workers = int(config["PRESSJET_WORKERS"])
    host = args.host or subprocess.check_output(["docker", "inspect", "-f",
        '{{(index .NetworkSettings.Networks "pj-invoice-bench").IPAddress}}', container], text=True).strip()
    limits = json.loads(subprocess.check_output(["docker", "inspect", "-f",
        "{{json .HostConfig}}", container], text=True))
    group = container_group(container)
    def cpu_wait():
        stat = dict(line.split() for line in (group / "cpu.stat").read_text().splitlines())
        values = {"cpu_throttled_ms": int(stat["throttled_usec"]) / 1000}
        pressure = group / "cpu.pressure"
        if pressure.is_file():
            some = pressure.read_text().splitlines()[0].split()
            values["cpu_pressure_some_ms"] = int(dict(v.split("=") for v in some[1:])["total"]) / 1000
        return values

    with tempfile.TemporaryDirectory() as temp:
        folder = pathlib.Path(temp)
        subprocess.run([sys.executable, str(BENCH / "leases/build.py"), temp], check=True)
        inputs = {"invoice": gotenberg_html(1, title="Mixed load invoice").replace("</head>", CSS_FOOTER + "</head>"),
                  "lease": (folder / "lease50.html").read_text()}
        headers = {"Content-Type": "application/json", "Authorization": "Bearer " + os.environ["PRESSJET_API_KEY"]}

        # Use fresh keys even when repeating the test against a live API with caching enabled.
        run_id = secrets.token_hex(8)

        def request(task):
            kind, index = task
            # A distinct, nonprinting HTML comment changes the job key while preserving the PDF.
            body = json.dumps({"version": 1, "html": inputs[kind] + f"<!--job {run_id}-{index}-->"}).encode()
            conn = http.client.HTTPConnection(host, (args.lease_port or args.port) if kind == "lease" else args.port, timeout=120)
            try:
                start = time.perf_counter_ns()
                conn.request("POST", "/v1/html", body, headers)
                response = conn.getresponse()
                pdf = response.read()
                elapsed = (time.perf_counter_ns() - start) / 1e6
                if response.status != 200 or response.getheader("x-pressjet-served") != "rendered":
                    raise ValueError(f"expected a fresh render, got {response.status} {response.getheader('x-pressjet-served')}")
                timing = dict(re.findall(r"(queue|render);dur=([0-9.]+)", response.getheader("server-timing", "")))
                return pdf, elapsed, float(timing["queue"]), float(timing["render"])
            finally:
                conn.close()

        reference = {}
        for kind in inputs:
            pdf, *_ = request((kind, -1))
            if kind == "invoice" and validate(pdf, 1) != (1, True):
                raise ValueError("incorrect invoice")
            if kind == "lease":
                path = folder / "lease.pdf"
                path.write_bytes(pdf)
                check = subprocess.check_output([sys.executable, str(BENCH / "leases/compare.py"),
                    str(BENCH / "leases/reference/lease50.pdf"), str(path)])
                result = json.loads(check)
                if not (result["same_text"] and result["same_signature_pages"] and
                        result["page_starts"] == [47, 47] and result["footers"] == [47, 47]):
                    raise ValueError("incorrect reference lease")
            reference[kind] = hashlib.sha256(pdf).digest()

        # Keep the same submission order and render mix across worker counts.
        kinds = ["lease" if index % 8 == 0 else "invoice" for index in range(args.requests)]
        for clients in args.clients:
            run_id = secrets.token_hex(8)
            sample = Sample(group)
            with ThreadPoolExecutor(max_workers=clients) as pool, sample:
                before = cpu_wait()
                start = time.perf_counter()
                replies = list(pool.map(request, zip(kinds, range(args.requests))))
                seconds = time.perf_counter() - start
                after = cpu_wait()
            times = {"invoice": [], "lease": []}
            for (pdf, elapsed, queue_ms, render_ms), kind in zip(replies, kinds):
                if hashlib.sha256(pdf).digest() != reference[kind]:
                    raise ValueError(f"{kind} changed during concurrent rendering")
                times[kind].append((elapsed, queue_ms, render_ms))

            def p95(values):
                return sorted(values)[math.ceil(len(values) * 0.95) - 1]

            result = {"clients": clients, "workers": 2 * workers if args.lease_port and args.lease_port != args.port else workers,
                      "pool": "split" if args.lease_port and args.lease_port != args.port else "shared", "round": args.round, "requests": args.requests,
                      "documents_per_second": round(args.requests / seconds, 2), **sample.metrics()}
            result.update({field: round(after[field] - before[field], 3) for field in before})
            result["short_wait_ms"] = int(config.get("PRESSJET_SHORT_JOB_WAIT_MS", 0))
            result["cpuset"] = limits["CpusetCpus"]
            result["cpu_limit"] = limits["NanoCpus"] / 1e9
            result["pdf_sha256"] = {kind: digest.hex() for kind, digest in reference.items()}
            for kind, observations in times.items():
                latency, wait, render = zip(*observations)
                result.update({f"{kind}_median_ms": round(statistics.median(latency), 2),
                               f"{kind}_p95_ms": round(p95(latency), 2),
                               f"{kind}_queue_p95_ms": round(p95(wait), 2),
                               f"{kind}_render_p95_ms": round(p95(render), 2)})
            print(json.dumps(result), flush=True)


if __name__ == "__main__":
    main()
