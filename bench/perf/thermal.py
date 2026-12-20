"""Record five-second throughput and hardware counters on an already isolated Linux CPU 2.

Run on CPUs 8–11 with PRESSJET_API_KEY set, passing container, origin and seconds.
Needs the Intel hybrid CPU events, host perf and cgroup v2 used by the allocator tests.
"""
import argparse
import itertools
import json
import os
import subprocess
import sys
import threading
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import bench

CPU = Path("/sys/devices/system/cpu/cpu2")
THERMAL = Path("/sys/class/thermal/thermal_zone9")
ROOT = Path("/sys/fs/cgroup")


def number(path):
    return int(Path(path).read_text())


def snapshot(group):
    if (ROOT / "cpuset.cpus.isolated").read_text().strip() != "2-3":
        raise RuntimeError("Lost physical core isolation")
    stat = dict(line.split() for line in (group / "cpu.stat").read_text().splitlines())
    processes = {}
    for pid in (group / "cgroup.procs").read_text().split():
        path = Path("/proc") / pid
        try:
            if b"worker" in (path / "cmdline").read_bytes().split(b"\0"):
                processes[pid] = int((path / "schedstat").read_text().split()[0])
        except FileNotFoundError:
            continue
    ticks = {}
    for path in Path("/proc").glob("[0-9]*/stat"):
        try:
            text = path.read_text()
        except (FileNotFoundError, PermissionError, ProcessLookupError):
            continue
        if "(llama-server)" in text:
            ticks[path.name] = sum(map(int, text.split()[13:15]))
    busy = [sum(fields[:3] + fields[5:8]) for fields in
            (list(map(int, line.split()[1:9])) for line in Path("/proc/stat").read_text().splitlines()[1:13])]
    return dict(cpu_us=int(stat["usage_usec"]), quota_us=int(stat["throttled_usec"]),
                thermal_ms=number(CPU / "thermal_throttle/core_throttle_total_time_ms"),
                thermal_events=number(CPU / "thermal_throttle/core_throttle_count"),
                worker=processes, llama=ticks, busy=busy, client=time.process_time())


def measure(container, origin, seconds):
    if (THERMAL / "type").read_text().strip() != "x86_pkg_temp":
        raise RuntimeError("Check the package temperature sensor")
    ident = subprocess.check_output(["docker", "inspect", "--format", "{{.Id}}", container], text=True).strip()
    group = next(ROOT.glob(f"**/docker-{ident}.scope"))
    if (group / "cpuset.cpus.effective").read_text().strip() != "2":
        raise RuntimeError("Expected server on CPU 2")
    engine = bench.Engine("pressjet", origin, os.environ["PRESSJET_API_KEY"], container)
    rows = bench.rows_for(engine, 1)
    stop = threading.Event()
    counts = [[0, 0] for _ in range(8)]

    def client(pair):
        conn = engine.connect()
        try:
            while not stop.is_set():
                status, _, _ = engine.send(rows, conn)
                pair[status != 200] += 1
        finally:
            conn.close()

    threads = [threading.Thread(target=client, args=(pair,), daemon=True) for pair in counts]
    for thread in threads:
        thread.start()
    cmd = ["docker", "run", "--rm", "--cap-add", "PERFMON", "-v", "/usr/bin/perf:/usr/bin/perf:ro",
           "-v", "/usr/lib/x86_64-linux-gnu:/usr/lib/x86_64-linux-gnu:ro", "python:3.13-slim",
           "perf", "stat", "-a", "-C", "2", "-x,", "-I", "1000", "-e",
           "cpu_core/cycles/,cpu_core/instructions/,cpu_core/ref-cycles/,cpu_core/cycles/u",
           "sleep", str(seconds + 2)]
    prev = None
    windows = 0
    events, temps, watts = [], [], []
    with subprocess.Popen(cmd, stderr=subprocess.PIPE, text=True) as perf:
        for line in perf.stderr:
            fields = line.strip().split(",")
            if len(fields) < 6 or not fields[0].replace(".", "").isdigit():
                print(line, file=sys.stderr, end="")
                continue
            if float(fields[5]) < 99:
                raise RuntimeError("Counter multiplexing")
            events.append(int(fields[1]))
            if fields[3] != "cpu_core/cycles/u":
                continue
            watts.append(number("/sys/class/powercap/intel-rapl-mmio:0/constraint_0_power_limit_uw") / 1e6)
            temps.append(number(THERMAL / "temp") / 1000)
            if prev is not None and len(temps) < 5:
                continue
            now = time.monotonic()
            done, failed = map(sum, zip(*counts))
            current = snapshot(group)
            if prev is not None:
                windows += 1
                elapsed = now - start
                docs = done - baseline
                rate = docs / elapsed
                cycles, instructions, ref, user = [sum(events[i::4]) for i in range(4)]
                delta = {k: current[k] - prev[k] for k in ("cpu_us", "quota_us", "thermal_ms", "thermal_events")}
                busy = [(a-b)/os.sysconf("SC_CLK_TCK")/elapsed for a,b in zip(current["busy"], prev["busy"])]
                worker = sum(t-prev["worker"].get(pid,t) for pid,t in current["worker"].items())
                llama = sum(t-prev["llama"].get(pid,t) for pid,t in current["llama"].items())
                if not all(t.is_alive() for t in threads) or len(events) != 20:
                    raise RuntimeError("Incomplete sample")
                print(json.dumps(dict(end_s=windows*5, timestamp=time.time(), elapsed=round(elapsed,4),
                    completed=docs, refused=failed-errors, pdf_s=round(rate,2), **delta,
                    cycles=cycles, instructions=instructions, reference_cycles=ref, user_cycles=user,
                    worker_ns=worker, worker_pids=list(current["worker"]),
                    temp_c=temps, long_limit_w=watts, memory_bytes=number(group / "memory.current"),
                    sibling=round(busy[3],3), llama=round(llama/os.sysconf("SC_CLK_TCK")/elapsed,3),
                    other=round(sum(busy)-busy[2]-busy[3]-(current["client"]-prev["client"])/elapsed,3),
                    ac=number("/sys/class/power_supply/AC/online"))), flush=True)
            start, baseline, errors, prev = now, done, failed, current
            events, temps, watts = [], [], []
            if windows == seconds // 5:
                stop.set()
                break
        stop.set()
        if perf.wait() or windows != seconds // 5:
            raise RuntimeError("Perf failed")
    for thread in threads:
        thread.join()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("container")
    parser.add_argument("origin")
    parser.add_argument("seconds", type=int)
    parser.add_argument("--vary", action="store_true", help="vary the line item and amount too")
    args = parser.parse_args()
    if args.vary:
        sequence = itertools.count(100000)

        def varying_charge(index):
            number = next(sequence)
            label = (f"Item {number:06}: freight, handling, inspection and delivery "
                     "confirmation for a long-distance shipment")
            return label, f"${100 + number % 800}.{number % 100:02}"

        bench.charge = varying_charge

    if args.seconds <= 0 or args.seconds % 5:
        parser.error("duration must be a positive multiple of five seconds")
    measure(args.container, args.origin, args.seconds)
