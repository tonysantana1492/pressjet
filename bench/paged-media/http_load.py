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


def load(binary, count, requests, log):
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
            with ThreadPoolExecutor(max_workers=8) as client:
                samples = list(client.map(request, range(requests)))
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
            "elapsed_seconds": elapsed, **stats}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=lambda path: Path(path).resolve())
    parser.add_argument("output", type=Path)
    parser.add_argument("--requests", type=int, default=96)
    args = parser.parse_args()
    if args.requests < 8:
        parser.error("--requests must be at least 8")
    args.output.mkdir(parents=True, exist_ok=True)
    with (args.output / "http-load.jsonl").open("w") as report:
        for count in (1, 2, 4, 8):
            result = load(args.binary, count, args.requests, args.output / f"http-{count}.log")
            line = json.dumps(result)
            print(line, flush=True)
            print(line, file=report, flush=True)


if __name__ == "__main__":
    main()
