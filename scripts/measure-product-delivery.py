#!/usr/bin/env python3
"""Measure paired PressJet HTTP runs on Linux with a fixed CPU allocation."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import http.client
import json
import os
from pathlib import Path
import secrets
import socket
import statistics
import subprocess
import threading
import time

ROOT = Path(__file__).resolve().parents[1]
TICKS = os.sysconf("SC_CLK_TCK")
PAGE_KIB = os.sysconf("SC_PAGE_SIZE") // 1024


def process_tree(pid):
    todo = [pid]
    seen = set()
    cpu = rss = 0
    while todo:
        current = todo.pop()
        if current in seen:
            continue
        seen.add(current)
        path = Path(f"/proc/{current}")
        try:
            fields = (path / "stat").read_text().rsplit(") ", 1)[1].split()
            cpu += int(fields[11]) + int(fields[12])
            rss += int(fields[21]) * PAGE_KIB
            for task in (path / "task").iterdir():
                try:
                    todo.extend(int(child) for child in (task / "children").read_text().split())
                except FileNotFoundError:
                    continue
        except FileNotFoundError:
            continue
    return cpu, rss


def sample_memory(pid, stop, samples):
    while not stop.wait(0.02):
        samples.append(process_tree(pid)[1])


def fixture():
    layout = json.loads((ROOT / "spec/fixtures/invoice.document.json").read_text())
    if layout.get("layout"):
        layout = layout["layout"]
    return layout


def body(layout, revision, many):
    props = dict(layout["properties"], title=f"PressJet sample {revision}")
    pages = layout["children"] * (17 if many else 1)
    return json.dumps({"version": 1, "layout": dict(layout, properties=props, children=pages)}).encode()


def send(port, key, payload):
    started = time.perf_counter()
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
    try:
        conn.request("POST", "/v1/generate", payload, {
            "Authorization": "Bearer " + key, "Content-Type": "application/json",
        })
        response = conn.getresponse()
        content = response.read()
        return {
            "ms": round((time.perf_counter() - started) * 1000, 3),
            "valid": response.status == 200 and content.startswith(b"%PDF-"),
            "bytes": len(content),
        }
    finally:
        conn.close()


def run(binary, cpu, number, clients, mixed, round_number):
    key = secrets.token_hex(24)
    with socket.socket() as reserved:
        reserved.bind(("127.0.0.1", 0))
        port = reserved.getsockname()[1]
    env = dict(os.environ, PRESSJET_HOST="127.0.0.1", PRESSJET_PORT=str(port),
               PRESSJET_API_KEY=key, PRESSJET_WORKERS=str(min(2, clients)),
               PRESSJET_ACCESS_LOG="false", PRESSJET_MAX_CONCURRENT_PER_KEY=str(max(2, clients)))
    layout = fixture()
    records = [body(layout, f"{round_number}.{n}", mixed and n % 5 == 0) for n in range(number)]
    started = time.perf_counter()
    with subprocess.Popen(["taskset", "-c", cpu, str(binary), "serve"], env=env,
                          stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True) as proc:
        stop = threading.Event()
        memory = []
        sampler = threading.Thread(target=sample_memory, args=(proc.pid, stop, memory), daemon=True)
        sampler.start()
        try:
            for line in proc.stderr:
                if " listening on " in line:
                    break
            else:
                raise RuntimeError(f"Server exited before listening: {binary}")
            first = send(port, key, body(layout, "first", False))
            startup = (time.perf_counter() - started) * 1000
            if not first["valid"]:
                raise RuntimeError(f"First render refused: {binary}")
            before, _ = process_tree(proc.pid)
            warm_start = time.perf_counter()
            with ThreadPoolExecutor(max_workers=clients) as pool:
                samples = list(pool.map(lambda item: send(port, key, item), records))
            elapsed = time.perf_counter() - warm_start
            after, last_rss = process_tree(proc.pid)
        finally:
            stop.set()
            sampler.join()
            proc.terminate()
            proc.wait(timeout=30)

    valid = sorted(item["ms"] for item in samples if item["valid"])
    if not valid:
        raise RuntimeError(f"No valid output: {binary}")
    return {
        "startupThroughFirstPdfMs": round(startup, 3),
        "p50Ms": statistics.median(valid),
        "p95Ms": valid[(len(valid) * 95 + 99) // 100 - 1],
        "validPerSecond": round(len(valid) / elapsed, 3),
        "cpuMsPerValidPdf": round((after - before) / TICKS * 1000 / len(valid), 3),
        "peakProcessTreeRssKiB": max(memory + [last_rss]),
        "valid": len(valid),
        "failures": len(samples) - len(valid),
        "samples": samples,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--cpu", default=str(min(os.sched_getaffinity(0))))
    parser.add_argument("--rounds", type=int, default=5)
    parser.add_argument("--requests", type=int, default=100)
    parser.add_argument("--clients", type=int, default=1)
    parser.add_argument("--mixed", action="store_true")
    args = parser.parse_args()
    if min(args.requests, args.rounds, args.clients) < 1 or args.clients > 16:
        parser.error("Use positive rounds/requests and 1 to 16 clients")
    binaries = dict(baseline=args.baseline.resolve(), candidate=args.candidate.resolve())
    runs = {label: [] for label in binaries}
    for index in range(args.rounds):
        for label in (binaries if index % 2 == 0 else reversed(binaries)):
            runs[label].append(run(binaries[label], args.cpu, args.requests, args.clients,
                                   args.mixed, index))
    print(json.dumps({
        "cpu": args.cpu, "clients": args.clients, "mixed": args.mixed,
        "fixture": "invoice.document.json",
        "binaries": {label: {"version": subprocess.check_output([binary, "--version"], text=True).strip(),
                             "sha256": hashlib.file_digest(binary.open("rb"), "sha256").hexdigest()}
                     for label, binary in binaries.items()},
        "runs": runs,
    }, indent=2))


if __name__ == "__main__":
    main()
