"""Compare warm Pressjet workers on one Linux CPU with distinct, validated HTML jobs."""
import argparse
import hashlib
import itertools
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import sys
import time

PYTHON_IMAGE = "python:3.13-slim@sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7"
DRIVER = Path(__file__).with_name("mixed_load.py")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, help="Static Linux pressjet binary with Server-Timing")
    parser.add_argument("--candidate", type=Path, help="Alternate this binary with the one-worker baseline")
    parser.add_argument("--split", action="store_true", help="Compare one worker with two dedicated services")
    parser.add_argument("--first-round", type=int, default=1, help="First round number for a replication")
    parser.add_argument("--cpu", type=int, default=2)
    parser.add_argument("--candidate-cpuset", help="Logical CPUs available to the candidate, e.g. 0,2")
    parser.add_argument("--candidate-quota", type=float, default=1, help="Candidate CPU quota in cores")
    parser.add_argument("--candidate-workers", type=int, default=1)
    parser.add_argument("--candidate-short-wait", type=int, default=0, metavar="MS")
    args = parser.parse_args()
    if not args.candidate and (args.candidate_short_wait or args.candidate_cpuset or args.candidate_quota != 1 or args.candidate_workers != 1):
        parser.error("Candidate resource settings require --candidate")
    if args.candidate_quota <= 0 or args.candidate_workers < 1:
        parser.error("Candidate quota and worker count must be positive")
    if args.first_round < 1:
        parser.error("--first-round must be positive")
    if args.candidate and args.split:
        parser.error("Run --candidate and --split as separate experiments")
    if args.candidate:
        cases = [("baseline", args.binary, 1), ("candidate", args.candidate, args.candidate_workers)]
    elif args.split:
        cases = [("baseline", args.binary, 1), ("split", args.binary, 1)]
    else:
        cases = [(f"shared-{w}", args.binary, w) for w in (1, 2, 4)]
    orders = list(itertools.permutations(cases))
    if len(cases) == 2:
        orders *= 3
    else:
        orders = [orders[i] for i in (0, 3, 4, 5, 2, 1)]
    prefix = "pj-bench-" + secrets.token_hex(5)
    environment = dict(os.environ, PRESSJET_API_KEY=secrets.token_hex(32))
    experiment = "engine" if args.candidate else "reservation" if args.split else "workers"
    checksums = {binary: hashlib.sha256(binary.read_bytes()).hexdigest() for _, binary, _ in cases}
    started = []
    try:
        for label, binary, workers in cases:
            name = prefix + "-" + label
            cpuset = args.candidate_cpuset if label == "candidate" and args.candidate_cpuset else str(args.cpu)
            quota = args.candidate_quota if label == "candidate" else 1
            command = ["docker", "run", "-d", "--name", name, "--network", "pj-invoice-bench",
                       "--cpuset-cpus", cpuset, f"--cpus={quota}", "--memory=1g", "--memory-swap=1g",
                       "--user", "65534:65534", "-e", "PRESSJET_API_KEY", "-e", f"PRESSJET_WORKERS={workers}",
                       "-e", "PRESSJET_CACHE_BYTES=0", "-e", "PRESSJET_ACCESS_LOG=false", "-e", "PRESSJET_SERVER_TIMING=1",
                       "-v", f"{binary.resolve(strict=True)}:/bench/pressjet:ro"]
            if environment.get("PRESSJET_BINARY") and binary.resolve() == Path(environment["PRESSJET_BINARY"]).resolve():
                command += ["-e", "PRESSJET_EXPERIMENTAL_REUSE"]
            if label == "candidate" and args.candidate_short_wait:
                command += ["-e", f"PRESSJET_SHORT_JOB_WAIT_MS={args.candidate_short_wait}"]
            if label == "split":
                command += ["--entrypoint", "sh", PYTHON_IMAGE, "-c",
                            "PRESSJET_PORT=8081 /bench/pressjet & exec /bench/pressjet"]
            else:
                command += ["--entrypoint", "/bench/pressjet", PYTHON_IMAGE]
            subprocess.run(command, check=True, stdout=subprocess.DEVNULL, env=environment)
            started.append(name)
            host = subprocess.check_output(["docker", "inspect", "-f",
                '{{(index .NetworkSettings.Networks "pj-invoice-bench").IPAddress}}', name], text=True).strip()
            for port in ([8080, 8081] if label == "split" else [8080]):
                deadline = time.monotonic() + 15
                while True:
                    try:
                        with socket.create_connection((host, port), timeout=1):
                            break
                    except OSError:
                        if time.monotonic() >= deadline:
                            raise
                        time.sleep(0.1)
        reference = None
        for trial, order in enumerate(orders, start=args.first_round):
            for label, binary, _ in order:
                command = [sys.executable, str(DRIVER), "--clients", "8", "--round", str(trial),
                           "--container", prefix + "-" + label]
                if label == "split":
                    command += ["--lease-port", "8081"]
                row = json.loads(subprocess.check_output(command, env=environment))
                if reference is None:
                    reference = row["pdf_sha256"]
                if row["pdf_sha256"] != reference:
                    raise ValueError(f"PDF bytes changed for {label} in round {trial}")
                print(json.dumps(dict(row, experiment=experiment, variant=label, binary_sha256=checksums[binary])), flush=True)
    finally:
        if started:
            subprocess.run(["docker", "rm", "-f", *started], stdout=subprocess.DEVNULL, check=True)


if __name__ == "__main__":
    main()
