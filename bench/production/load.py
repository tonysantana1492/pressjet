"""Portable Linux cgroup v2 HTTP measurements. No laptop power sensors required."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import hashlib
import itertools
import json
import multiprocessing as mp
import os
from pathlib import Path
import subprocess
import sys
import time
import urllib.request

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import bench


def docker(*args):
    return subprocess.check_output(["docker", *args], text=True, timeout=120).strip()


@contextmanager
def server(binary, cpus, *, selective=None):
    n = len(cpus)
    if selective is None:
        selective = binary.resolve() == Path("target/opt/selective").resolve()
    reuse = "true" if selective else "false"
    container = docker("run", "-d", "--cpuset-cpus", ",".join(map(str, cpus)),
                       "--cpus", str(n), "--memory", f"{n}g", "--memory-swap", f"{n}g",
                       "-p", "127.0.0.1::8080", "-e", "PRESSJET_API_KEY",
                       "-e", f"PRESSJET_EXPERIMENTAL_REUSE={reuse}",
                       "-e", f"PRESSJET_WORKERS={n}", "-e", "PRESSJET_CACHE_BYTES=0",
                       "-e", "PRESSJET_ACCESS_LOG=false", "-v", f"{binary.resolve()}:/pressjet:ro",
                       "python:3.13-slim", "/pressjet", "serve")
    try:
        url = "http://" + docker("port", container, "8080/tcp")
        for _ in range(100):
            try:
                with urllib.request.urlopen(url + "/health", timeout=1) as r:
                    if r.status == 200:
                        break
            except OSError:
                time.sleep(.1)
        else:
            raise RuntimeError("server did not become healthy")
        if selective:
            logs = subprocess.check_output(["docker", "logs", container], stderr=subprocess.STDOUT, timeout=10)
            if b"experimental stream and font reuse enabled" not in logs:
                raise RuntimeError("candidate did not confirm selective reuse at startup")
        pid = docker("inspect", "-f", "{{.State.Pid}}", container)
        path = Path(f"/proc/{pid}/cgroup").read_text().strip().split("0::/")[1]
        yield bench.Engine("pressjet", url, os.environ["PRESSJET_API_KEY"], container), Path("/sys/fs/cgroup") / path
    finally:
        docker("rm", "-f", container)


def cpu_usage(group):
    stats = dict(line.split() for line in (group / "cpu.stat").read_text().splitlines())
    return int(stats["usage_usec"])


def memory(group, peaks):
    stats = dict(line.split() for line in (group / "memory.stat").read_text().splitlines())
    # These independent peaks can overlap and need not coincide in time.
    # memory.current remains the total used by the release gate.
    for key in ("anon", "file", "kernel", "sock", "slab", "pagetables"):
        if key in stats:
            peaks[key] = max(peaks.get(key, 0), int(stats[key]))
    return int((group / "memory.current").read_text())


def clients(engine, cpu, index, varying, counters, stop):
    os.sched_setaffinity(0, {cpu})
    sequence = itertools.count(100000 + index, 8)
    if varying:
        def charge(_):
            number = next(sequence)
            return (f"Item {number:06}: freight, handling, inspection and delivery "
                    "confirmation for a long-distance shipment", f"${100 + number % 800}.{number % 100:02}")
        bench.charge = charge

    def request(slot):
        connection = engine.connect()
        try:
            while not stop.is_set():
                status, pdf, _ = engine.send(1, connection)
                if status != 200 or not pdf.startswith(b"%PDF-") or not pdf.rstrip().endswith(b"%%EOF"):
                    raise RuntimeError(f"invalid response, HTTP {status}")
                counters[slot] += 1
        except Exception:
            stop.set()
            raise
        finally:
            connection.close()

    with ThreadPoolExecutor(8) as pool:
        list(pool.map(request, range(index * 8, index * 8 + 8)))


def sustained(engine, group, n, client_cpus, varying, seconds, path):
    ctx = mp.get_context("spawn")
    counters = ctx.RawArray("Q", 8 * n)
    stop = ctx.Event()
    processes = []
    try:
        for index in range(n):
            proc = ctx.Process(target=clients, args=(engine, client_cpus[index % len(client_cpus)],
                                                    index, varying, counters, stop))
            proc.start()
            processes.append(proc)
        if stop.wait(5) or not all(counters):
            raise RuntimeError("warm-up failed")
        prior_cpu = cpu_usage(group)
        previous, started = list(counters), time.monotonic()
        with path.open("x") as stream:
            for i in range(seconds // 5):
                peaks = {}
                total = 0
                while True:
                    total = max(total, memory(group, peaks))
                    remaining = started + 5 - time.monotonic()
                    if remaining <= 0:
                        break
                    if stop.wait(min(.01, remaining)):
                        raise RuntimeError("request failed")
                now, current = time.monotonic(), list(counters)
                if any(p.exitcode is not None for p in processes):
                    raise RuntimeError("load generator exited")
                elapsed = now - started
                done = sum(current) - sum(previous)
                cpu = cpu_usage(group)
                print(json.dumps(dict(window=i+1, elapsed=elapsed, completed=done, pdf_s=done/elapsed,
                                      anon_bytes=peaks["anon"], current_bytes=total, load1=os.getloadavg()[0],
                                      cpu_usec=cpu - prior_cpu, memory_peaks=peaks)),
                      file=stream, flush=True)
                previous, started, prior_cpu = current, now, cpu
    finally:
        stop.set()
        for proc in processes:
            proc.join(2)
            if proc.is_alive():
                proc.kill()
                proc.join()
    if any(p.exitcode for p in processes):
        raise RuntimeError("load generator failed")


def replay(engine, path):
    """Only send native layout inputs to the loopback server. Never persist payloads."""
    digest = hashlib.sha256()
    count = 0
    started = time.monotonic()
    conn = engine.connect()
    try:
        with path.open("rb") as stream:
            for count, line in enumerate(stream, 1):
                doc = json.loads(line)
                if set(doc) != {"version", "layout"} or doc["version"] != 1:
                    raise ValueError(f"invalid native request at line {count}")
                conn.request("POST", "/v1/generate", line.strip(), {
                    "Authorization": "Bearer " + engine.key, "Content-Type": "application/json"})
                response = conn.getresponse()
                data = response.read()
                if response.status != 200 or not data.startswith(b"%PDF-"):
                    raise ValueError(f"replay failed at line {count}, HTTP {response.status}")
                digest.update(hashlib.sha256(data).digest())
    finally:
        conn.close()
    if not count:
        raise ValueError("empty replay")
    return dict(count=count, sha256=digest.hexdigest(), pdf_s=count/(time.monotonic()-started))
