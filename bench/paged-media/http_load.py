#!/usr/bin/env python3
"""Measure mixed native HTML load across one, two, four and eight local HTTP workers."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import socket
import statistics
import subprocess
import time
from urllib.request import Request, urlopen

from scale import fixture

SMALL = "<!doctype html><h1>Invoice</h1><p>Balance due is $240.</p>"
LARGE = "".join(fixture(100, 500, 200))


def percentile(values, quantile):
    return statistics.quantiles(values, n=100, method="inclusive")[quantile - 1]


def memory_sample(server):
    children = {int(pid) for task in Path(f"/proc/{server.pid}/task").iterdir()
                for pid in (task / "children").read_text().split()}
    processes = sorted(children | {server.pid})
    anon_kib = sum(int(line.split()[1]) for pid in processes
                   for line in Path(f"/proc/{pid}/status").read_text().splitlines()
                   if line.startswith("RssAnon:"))
    return {"processes": processes, "anon_kib": anon_kib}


def load(binary, count, requests, log, rounds=1):
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        port = listener.getsockname()[1]
    url = f"http://127.0.0.1:{port}"
    env = {key: value for key, value in os.environ.items() if not key.startswith("PRESSJET_")}
    env.update(PRESSJET_AUTH="disabled", PRESSJET_HOST="127.0.0.1", PRESSJET_PORT=str(port),
               PRESSJET_WORKERS=str(count), PRESSJET_MAX_NODES="50000", PRESSJET_CACHE_BYTES="0")
    with log.open("wb") as output:
        server = subprocess.Popen([binary, "serve"], env=env, stdout=output, stderr=output)

        def request(index):
            large = index % 4 == 0
            # Give every request distinct printable content to prevent in-flight coalescing.
            html = (LARGE.replace("Section-1<", f"Section-1 run {index}<", 1) if large
                    else SMALL.replace("Invoice<", f"Invoice {index}<", 1))
            body = json.dumps({"version": 1, "html": html}).encode()
            start = time.monotonic()
            result = urlopen(Request(url + "/v1/html", body,
                                     headers={"Content-Type": "application/json"}), timeout=60)
            data = result.read()
            assert result.status == 200 and data.startswith(b"%PDF-"), index
            return ("long" if large else "short"), (time.monotonic() - start) * 1000

        try:
            for _ in range(80):
                try:
                    with urlopen(url + "/health", timeout=1):
                        break
                except OSError:
                    if server.poll() is not None:
                        raise RuntimeError(f"Server exited. See {log}")
                    time.sleep(0.1)
            request(-4)
            request(-3)
            start = time.monotonic()
            samples = []
            memory = []
            with ThreadPoolExecutor(max_workers=8) as client:
                for round_number in range(rounds):
                    first = round_number * requests
                    samples.extend(client.map(request, range(first, first + requests)))
                    if rounds > 1:
                        memory.append(memory_sample(server))
            elapsed = time.monotonic() - start
        finally:
            server.terminate()
            try:
                server.wait(timeout=5)
            except subprocess.TimeoutExpired:
                server.kill()
                server.wait()
    stats = {}
    for kind in ("short", "long"):
        latencies = [value for label, value in samples if label == kind]
        stats[kind] = {f"p{p}_ms": round(percentile(latencies, p), 2) for p in (50, 95, 99)}
    return {"workers": count, "pdfs": len(samples), "pdfs_per_second": len(samples) / elapsed,
            "elapsed_seconds": elapsed, **stats, **({"memory": memory} if memory else {})}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=lambda path: Path(path).resolve())
    parser.add_argument("output", type=Path)
    parser.add_argument("--requests", type=int, default=96)
    parser.add_argument("--endurance-rounds", type=int, default=1,
                        help="Repeat a fixed-size load on one worker and sample its memory (Linux)")
    args = parser.parse_args()
    if args.endurance_rounds < 1:
        parser.error("--endurance-rounds must be positive")
    if args.requests < 8:
        parser.error("--requests must be at least 8")
    args.output.mkdir(parents=True, exist_ok=True)
    endurance = args.endurance_rounds > 1
    name = "endurance" if endurance else "http-load"
    with (args.output / f"{name}.jsonl").open("w") as report:
        for count in ((1,) if endurance else (1, 2, 4, 8)):
            result = load(args.binary, count, args.requests, args.output / f"http-{count}.log",
                          args.endurance_rounds)
            line = json.dumps(result)
            print(line, flush=True)
            print(line, file=report, flush=True)


if __name__ == "__main__":
    main()
