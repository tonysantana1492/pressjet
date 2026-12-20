"""Compares server binaries (built with different global allocators) on the worker's job path.

    python3 bench/perf/allocator.py --out target/alloc/results.json [--passes 5] \
        musl-dlmalloc=target/alloc/musl-dlmalloc glibc-system=target/alloc/glibc-system \
        musl-mimalloc-lazy=target/alloc/musl-mimalloc@MIMALLOC_ARENA_EAGER_COMMIT=0 ...

`run.sh` measures the engine's `speed` example, which never links the server's `#[global_allocator]`,
so it cannot compare allocators. This script feeds the `speed` cases as job frames
(worker_frames.py) to `<binary> worker 512` (the process that renders in production, with the
default PRESSJET_WORKER_HEAP_MB) under `perf stat -e cpu_core/instructions/u,task-clock`, in the dev
image, as root with `--cap-add PERFMON`, pinned to one P-core (PERF_CPU, default 2) like run.sh.
Each case runs twice: with N + 2 jobs and with 2 (the warm-ups); the difference divided by N gives
`instructions` and `cpu_ms` (on-CPU time of the worker, user and system) per job. `peak_kib` is
the worker's VmHWM read after the last job, before its input closes, and `peak_anon_kib` is that
minus RssFile and RssShmem at the same moment, as in `speed`. A pass runs every case for every
binary, one container per binary, and the binaries' order rotates between passes; the table gives
the median over passes. Statically linked (musl) and glibc binaries both run in the dev image.

`@NAME=VALUE,...` after a binary sets environment variables of its worker (only MIMALLOC_* and
GLIBC_TUNABLES are passed); WORKER_HEAP_MB changes the heap limit. A case whose worker refuses a job
or exits early is recorded as failed and left out of the medians.
"""

import argparse
import json
import os
import statistics
import struct
import subprocess
import sys
import tempfile
import threading
from pathlib import Path

CASES = ("invoice-30 invoice-330 invoice-1650 invoice-6600 report-12 report-240 html-invoice-1 "
         "html-invoice-100 html-invoice-500 html-invoice-8000 invoice-logo-png").split()
WARM_UP = 2
ROOT = Path(__file__).resolve().parents[2]


def jobs_for(name):
    """speed's 15 timed runs, fewer for the cases that take longer than 200 ms."""
    baseline = {case["name"]: case for case in json.load(open(ROOT / "bench/perf/baseline-c05ade5.json"))["cases"]}
    return max(3, min(15, round(3000 / baseline[name]["median_ms"])))


def measure(binary, frames, jobs, cpu):
    """Runs `binary worker 512` on `jobs` frames; returns perf's counts and the worker's memory,
    or raises RuntimeError when a job fails or the worker exits early."""
    event = "cpu_core/instructions/u" if Path("/sys/bus/event_source/devices/cpu_core").exists() else "instructions:u"
    with tempfile.NamedTemporaryFile(suffix=".perf") as counts:
        process = subprocess.Popen(
            ["perf", "stat", "-x,", "-e", f"{event},task-clock", "-o", counts.name, "--",
             "taskset", "-c", str(cpu), binary, "worker", os.environ.get("WORKER_HEAP_MB", "512")],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
            env={"PATH": "/usr/bin:/bin", **{k: v for k, v in os.environ.items()
                                             if k.startswith("MIMALLOC_") or k in ("GLIBC_TUNABLES", "PRESSJET_EXPERIMENTAL_REUSE")}})
        data = Path(frames).read_bytes()

        def write():
            try:
                process.stdin.write(data)
                process.stdin.flush()
            except BrokenPipeError:
                pass  # the worker exited; reported below

        writer = threading.Thread(target=write)
        writer.start()
        statuses = []
        for _ in range(jobs):
            status = process.stdout.read(1)
            if not status:
                break
            length = struct.unpack("<I", process.stdout.read(4))[0]
            payload = process.stdout.read(length)
            statuses.append(status[0] if status[0] == 0 else f"{status[0]}: {payload[:120]!r}")
        writer.join()
        # taskset executes the worker in perf's child process.
        child = Path(f"/proc/{process.pid}/task/{process.pid}/children").read_text().split()
        memory = {}
        if child:
            for line in Path(f"/proc/{child[0]}/status").read_text().splitlines():
                key, _, value = line.partition(":")
                if key in ("VmHWM", "RssFile", "RssShmem"):
                    memory[key] = int(value.split()[0])
        process.stdin.close()
        process.wait()
        values = {}
        for line in open(counts.name):
            fields = line.split(",")
            if len(fields) > 2 and fields[0].replace(".", "").isdigit():
                values["instructions" if "instructions" in fields[2] else fields[2]] = float(fields[0])
    failed = [status for status in statuses if status != 0]
    if len(statuses) != jobs or failed:
        raise RuntimeError(f"{len(statuses)} of {jobs} answers, worker exit {process.returncode}, "
                           f"failures {failed[:3]}")
    return values, memory


def inside(binary, frames, cpu, cases):
    """One pass of one binary: a JSON line per case."""
    for name in cases:
        jobs = jobs_for(name)
        try:
            full, memory = measure(binary, f"{frames}/{name}.{jobs + WARM_UP}.frames", jobs + WARM_UP, cpu)
            setup, _ = measure(binary, f"{frames}/{name}.{WARM_UP}.frames", WARM_UP, cpu)
        except RuntimeError as error:
            print(json.dumps({"name": name, "jobs": jobs, "failed": str(error)}), flush=True)
            continue
        peak = memory.get("VmHWM", 0)
        print(json.dumps({
            "name": name, "jobs": jobs,
            "instructions": round((full["instructions"] - setup["instructions"]) / jobs),
            "cpu_ms": round((full["task-clock"] - setup["task-clock"]) / jobs, 3),
            "peak_kib": peak,
            "peak_anon_kib": max(0, peak - memory.get("RssFile", 0) - memory.get("RssShmem", 0)),
        }), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--inside", nargs=2, metavar=("BINARY", "FRAMES"), help=argparse.SUPPRESS)
    parser.add_argument("--out")
    parser.add_argument("--passes", type=int, default=5)
    parser.add_argument("--cases", nargs="+", default=CASES)
    parser.add_argument("variants", nargs="*", metavar="LABEL=BINARY[@NAME=VALUE,...]")
    args = parser.parse_args()
    cpu = int(os.environ.get("PERF_CPU", "2"))
    if args.inside:
        return inside(*args.inside, cpu, args.cases)
    if not args.out or not args.variants:
        parser.error("--out and at least one LABEL=BINARY are needed")

    variants = []
    for variant in args.variants:
        label, _, rest = variant.partition("=")
        binary, _, settings = rest.partition("@")
        variants.append((label, binary, [item for item in settings.split(",") if item]))
    frames = ROOT / "target/alloc-frames"
    frames.mkdir(parents=True, exist_ok=True)
    for name in args.cases:
        for jobs in (jobs_for(name) + WARM_UP, WARM_UP):
            path = frames / f"{name}.{jobs}.frames"
            if not path.exists():
                subprocess.run([sys.executable, ROOT / "bench/perf/worker_frames.py", name, str(jobs), path], check=True)

    image = os.environ.get("PRESSJET_DEV_IMAGE", "pressjet-dev:1.100")
    results = {label: {name: [] for name in args.cases} for label, _, _ in variants}
    failures = {label: {} for label, _, _ in variants}
    for number in range(args.passes):
        shift = number % len(variants)
        for label, binary, settings in variants[shift:] + variants[:shift]:
            print(f"pass {number + 1}/{args.passes}: {label}", file=sys.stderr, flush=True)
            # Root inside the container: CAP_PERFMON only takes effect for uid 0 there.
            output = subprocess.run(
                ["docker", "run", "--rm", "--user", "0", "--cap-add", "PERFMON", "--cpuset-cpus", str(cpu),
                 "-v", f"{ROOT}:/app", "-w", "/app", "-e", f"PERF_CPU={cpu}",
                 "-e", f"WORKER_HEAP_MB={os.environ.get('WORKER_HEAP_MB', '512')}",
                 *(argument for setting in settings for argument in ("-e", setting)), image,
                 "python3", "bench/perf/allocator.py", "--inside", f"/app/{binary}",
                 f"/app/{frames.relative_to(ROOT)}", "--cases", *args.cases],
                check=True, capture_output=True, text=True).stdout
            for line in output.splitlines():
                case = json.loads(line)
                if "failed" in case:
                    failures[label][case["name"]] = case["failed"]
                else:
                    results[label][case["name"]].append(case)

    summary = {"commit": subprocess.run(["git", "-C", ROOT, "rev-parse", "--short", "HEAD"], capture_output=True,
                                        text=True).stdout.strip(),
               "pinned_cpu": cpu, "passes": args.passes, "variants": {}, "failures": failures}
    for label, cases in results.items():
        summary["variants"][label] = {
            name: {"jobs": runs[0]["jobs"], "passes": runs,
                   **{metric: statistics.median(run[metric] for run in runs)
                      for metric in ("instructions", "cpu_ms", "peak_kib", "peak_anon_kib")}}
            for name, runs in cases.items() if runs}
    json.dump(summary, open(args.out, "w"), indent=1)
    print("| case | " + " | ".join(label for label, _, _ in variants) + " |")
    print("|---|" + "---:|" * len(variants))
    for name in args.cases:
        cells = [summary["variants"][label].get(name) for label, _, _ in variants]
        print(f"| {name} | " + " | ".join("failed" if c is None else
                                         f"{c['cpu_ms']:.2f} ms, {c['instructions'] / 1e6:.1f} M, "
                                         f"{c['peak_anon_kib']} / {c['peak_kib']} KiB" for c in cells) + " |")
    for label, cases in failures.items():
        for name, reason in cases.items():
            print(f"{label} {name}: failed ({reason})")


if __name__ == "__main__":
    main()
