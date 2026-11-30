#!/usr/bin/env python3
"""Measure paired PressJet HTTP runs on Linux with a fixed CPU allocation."""
import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import hashlib
import http.client
import json
import math
import os
from pathlib import Path
import random
import secrets
import socket
import statistics
import subprocess
import sys
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parents[1]
TICKS = os.sysconf("SC_CLK_TCK")
PAGE_KIB = os.sysconf("SC_PAGE_SIZE") // 1024


def process_ids(pid):
    todo = [pid]
    seen = set()
    while todo:
        current = todo.pop()
        if current in seen:
            continue
        seen.add(current)
        path = Path(f"/proc/{current}")
        try:
            for task in (path / "task").iterdir():
                try:
                    todo.extend(int(child) for child in (task / "children").read_text().split())
                except FileNotFoundError:
                    continue
        except FileNotFoundError:
            continue
    return seen


def process_tree(pid):
    cpu = rss = 0
    for current in process_ids(pid):
        try:
            fields = Path(f"/proc/{current}/stat").read_text().rsplit(") ", 1)[1].split()
        except FileNotFoundError:
            continue
        cpu += int(fields[11]) + int(fields[12])
        rss += int(fields[21]) * PAGE_KIB
    return cpu, rss


def process_pss(pid):
    totals = {key: 0 for key in ("Pss", "Pss_Anon", "Pss_File", "Pss_Shmem")}
    for current in process_ids(pid):
        try:
            lines = Path(f"/proc/{current}/smaps_rollup").read_text().splitlines()
        except (FileNotFoundError, ProcessLookupError, PermissionError):
            return None
        for line in lines:
            key, _, value = line.partition(":")
            if key in totals:
                totals[key] += int(value.split()[0])
    return totals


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


def send(port, key, payload, planned=None):
    started = time.perf_counter()
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
    status = served = error = None
    content = b""
    try:
        conn.request("POST", "/v1/generate", payload, {
            "Authorization": "Bearer " + key, "Content-Type": "application/json",
        })
        response = conn.getresponse()
        status = response.status
        served = response.getheader("X-PressJet-Served")
        content = response.read()
    except (OSError, http.client.HTTPException) as exc:
        error = type(exc).__name__
    finally:
        conn.close()
    now = time.perf_counter()
    return {
        "ms": round((now - (started if planned is None else planned)) * 1000, 3),
        "dispatchDelayMs": round((started - planned) * 1000, 3) if planned is not None else 0,
        "valid": status == 200 and content.startswith(b"%PDF-"),
        "bytes": len(content),
        "status": status,
        "served": served,
        "error": error,
    }


def open_load(pool, port, key, records, clients, rate):
    # Bound the generator independently of server admission. The schedule never shifts
    # when responses slow down, and every unsent arrival is accounted for.
    slots = threading.BoundedSemaphore(clients)
    origin = time.perf_counter()
    jobs = []

    def submit(payload, due):
        try:
            return send(port, key, payload, due)
        finally:
            slots.release()

    for index, payload in enumerate(records):
        due = origin + index / rate
        delay = due - time.perf_counter()
        if delay > 0:
            time.sleep(delay)
        if slots.acquire(blocking=False):
            jobs.append(pool.submit(submit, payload, due))
        else:
            jobs.append(None)

    return [
        job.result() if job is not None else {
            "ms": None, "valid": False, "bytes": 0, "status": None, "served": None,
            "dispatchDelayMs": None, "error": "generator_capacity",
        } for job in jobs
    ]


def sample_summary(samples):
    valid = sorted(item["ms"] for item in samples if item["valid"])
    result = {"valid": len(valid), "failures": len(samples) - len(valid)}
    result["p50Ms"] = statistics.median(valid) if valid else None
    for percentile in (95, 99):
        result[f"p{percentile}Ms"] = valid[math.ceil(len(valid) * percentile / 100) - 1] if valid else None
    result["generatorCapacityDrops"] = sum(s["error"] == "generator_capacity" for s in samples)
    result["transportErrors"] = sum(s["error"] not in (None, "generator_capacity") for s in samples)
    # Keep successful latency, admission refusals and generator limitations visible together.
    result["httpStatuses"] = dict(sorted(Counter(
        str(s["status"]) for s in samples if s["status"] is not None
    ).items()))
    refused = sorted(s["ms"] for s in samples if s["status"] in (429, 503, 504))
    result["p99RefusalMs"] = refused[math.ceil(len(refused) * 0.99) - 1] if refused else None
    delays = sorted(s["dispatchDelayMs"] for s in samples if s["dispatchDelayMs"] is not None)
    result["p95DispatchDelayMs"] = delays[math.ceil(len(delays) * 0.95) - 1] if delays else None
    return result


@contextmanager
def benchmark_cgroup(parent):
    if parent is None:
        yield None
        return
    group = Path(tempfile.mkdtemp(prefix="pressjet-bench-", dir=parent))
    try:
        if not (group / "memory.peak").is_file():
            raise RuntimeError("Enable the memory controller on the delegated cgroup v2 parent")
        yield group
    finally:
        group.rmdir()


def group_metrics(group):
    if group is None:
        return None
    def counters(name):
        return {key: int(value) for key, value in
                (line.split() for line in (group / name).read_text().splitlines())}
    return {"memoryPeakBytes": int((group / "memory.peak").read_text()),
            "memoryStat": counters("memory.stat"), "memoryEvents": counters("memory.events"),
            "cpuStat": counters("cpu.stat")}


def run(binary, args, round_number):
    with benchmark_cgroup(args.cgroup_parent) as group:
        return run_server(binary, args, round_number, group)


def run_server(binary, args, round_number, group):
    key = secrets.token_hex(24)
    with socket.socket() as reserved:
        reserved.bind(("127.0.0.1", 0))
        port = reserved.getsockname()[1]
    env = dict(os.environ, PRESSJET_HOST="127.0.0.1", PRESSJET_PORT=str(port),
               PRESSJET_API_KEY=key, PRESSJET_WORKERS=str(args.workers),
               PRESSJET_ACCESS_LOG="false", PRESSJET_MAX_CONCURRENT_PER_KEY=str(max(2, args.clients)))
    if args.cache_bytes is not None:
        env["PRESSJET_CACHE_BYTES"] = str(args.cache_bytes)
    if args.queue is not None:
        env["PRESSJET_MAX_QUEUE"] = str(args.queue)
    layout = fixture()
    records = [body(layout, f"{round_number}.{n}", args.mixed and n % 5 == 0)
               for n in range(args.requests)]
    started = time.perf_counter()
    command = ["taskset", "-c", args.cpu, str(binary), "serve"]
    if group is not None:
        join = ("import os,sys; "
                "open(sys.argv[1], 'w').write(str(os.getpid())); os.execvp(sys.argv[2], sys.argv[2:])")
        command = [sys.executable, "-c", join, str(group / "cgroup.procs"), *command]
    with subprocess.Popen(command, env=env,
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
            for index in range(args.warmup):
                if not send(port, key, body(layout, f"warmup.{index}", args.mixed and index % 5 == 0))["valid"]:
                    raise RuntimeError(f"Warmup render refused: {binary}")
            before, _ = process_tree(proc.pid)
            warm_start = time.perf_counter()
            with ThreadPoolExecutor(max_workers=args.clients) as pool:
                if args.arrival_rate is None:
                    samples = list(pool.map(lambda item: send(port, key, item), records))
                else:
                    samples = open_load(pool, port, key, records, args.clients, args.arrival_rate)
            elapsed = time.perf_counter() - warm_start
            after, last_rss = process_tree(proc.pid)
            resources = group_metrics(group)
            pss = process_pss(proc.pid)
            recovery = send(port, key, body(layout, "recovery", False))
        finally:
            stop.set()
            sampler.join()
            proc.terminate()
            proc.wait(timeout=30)

    for index, sample in enumerate(samples):
        sample["class"] = "long" if args.mixed and index % 5 == 0 else "short"
    result = sample_summary(samples)
    return {
        "startupThroughFirstPdfMs": round(startup, 3),
        **result,
        "validPerSecond": round(result["valid"] / elapsed, 3),
        "cpuMsPerValidPdf": round((after - before) / TICKS * 1000 / result["valid"], 3)
            if result["valid"] else None,
        "peakProcessTreeRssKiB": max(memory + [last_rss]),
        "cgroup": resources,
        "recovery": recovery,
        "processTreePssKiB": pss,
        "byClass": {
            kind: sample_summary([sample for sample in samples if sample["class"] == kind])
            for kind in (("short", "long") if args.mixed else ("short",))
        },
        "samples": samples,
    }


def paired_changes(runs):
    result = {}
    rng = random.Random(119307)
    for key in ("p50Ms", "p95Ms", "p99Ms", "validPerSecond", "cpuMsPerValidPdf",
                "peakProcessTreeRssKiB", "startupThroughFirstPdfMs"):
        changes = [
            100 * (after[key] / before[key] - 1)
            for before, after in zip(runs["baseline"], runs["candidate"])
            if before[key] and after[key] is not None
        ]
        if not changes:
            continue
        entry = {"pairs": len(changes), "medianPercent": round(statistics.median(changes), 3)}
        if len(changes) >= 5:
            medians = sorted(statistics.median(rng.choices(changes, k=len(changes))) for _ in range(5000))
            entry["bootstrap95Percent"] = [round(medians[index], 3) for index in (125, 4874)]
        result[key] = entry
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--cpu", default=str(min(os.sched_getaffinity(0))))
    parser.add_argument("--rounds", type=int, default=5)
    parser.add_argument("--requests", type=int, default=100)
    parser.add_argument("--clients", type=int, default=1)
    parser.add_argument("--workers", type=int, help="Independent server worker count (default: up to two)")
    parser.add_argument("--queue", type=int, help="Override the server admission queue length")
    parser.add_argument("--mixed", action="store_true")
    parser.add_argument("--warmup", type=int, default=0, help="Untimed requests after the first PDF")
    parser.add_argument("--arrival-rate", type=float, help="Open-loop schedule in arrivals per second")
    parser.add_argument("--cache-bytes", type=int, help="Override the server result-cache budget, including zero")
    parser.add_argument("--cgroup-parent", type=Path, help="Writable cgroup v2 subtree with CPU and memory enabled")
    args = parser.parse_args()
    if min(args.requests, args.rounds, args.clients) < 1 or args.clients > 128:
        parser.error("Use positive rounds/requests and 1 to 128 clients")
    if args.workers is None:
        args.workers = min(2, args.clients)
    if not 1 <= args.workers <= 64:
        parser.error("--workers must be between 1 and 64")
    if args.queue is not None and not 1 <= args.queue <= 4096:
        parser.error("--queue is outside the server's supported range")
    if args.warmup < 0:
        parser.error("--warmup cannot be negative")
    if args.arrival_rate is not None and (not math.isfinite(args.arrival_rate) or args.arrival_rate <= 0):
        parser.error("--arrival-rate must be positive and finite")
    if args.cache_bytes is not None and not 0 <= args.cache_bytes <= 4 * 1024**3:
        parser.error("--cache-bytes is outside the server's supported range")
    binaries = dict(baseline=args.baseline.resolve(), candidate=args.candidate.resolve())
    runs = {label: [] for label in binaries}
    for index in range(args.rounds):
        for label in (binaries if index % 2 == 0 else reversed(binaries)):
            runs[label].append(run(binaries[label], args, index))
    print(json.dumps({
        "cpu": args.cpu, "clients": args.clients, "workers": args.workers,
        "queue": args.queue, "mixed": args.mixed,
        "arrivalRate": args.arrival_rate, "cacheBytes": args.cache_bytes,
        "fixture": "invoice.document.json",
        "warmup": args.warmup,
        "pairedChanges": paired_changes(runs),
        "binaries": {label: {"version": subprocess.check_output([binary, "--version"], text=True).strip(),
                             "sha256": hashlib.file_digest(binary.open("rb"), "sha256").hexdigest()}
                     for label, binary in binaries.items()},
        "runs": runs,
    }, indent=2))


if __name__ == "__main__":
    main()
