#!/usr/bin/env python3
"""Run the complete PressJet server validation, or check the installation with --smoke."""
import argparse
from datetime import datetime, timezone
import fcntl
import hashlib
import json
import os
from pathlib import Path
import platform
import secrets
import signal
import subprocess
import sys
import traceback

from gate import BUILDS, COUNTS, PHASES, Gate, require
from load import docker, replay, server, sustained

ROOT = Path(__file__).resolve().parents[2]
BIN = ROOT / "target/opt"
SUITE = ROOT / "bench/production/suite.sh"


def stamp():
    return datetime.now(timezone.utc).isoformat(timespec="seconds")


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def cpus(smoke):
    allowed = os.sched_getaffinity(0)
    seen = set()
    physical = []
    for cpu in sorted(allowed):
        topology = Path(f"/sys/devices/system/cpu/cpu{cpu}/topology/thread_siblings_list")
        core = topology.read_text().strip()
        if core not in seen:
            seen.add(core)
            physical.append(cpu)
    n = 1 if smoke else max(COUNTS)
    require(len(physical) > n, f"need {n} server cores and separate load generation cores")
    return physical[:n], physical[n:]


def preflight(smoke):
    require(platform.machine() == "x86_64" and Path("/sys/fs/cgroup/cgroup.controllers").exists(),
            "Linux x86-64 with cgroup v2 required")
    hashes = {}
    for b in BUILDS:
        path = BIN / b
        require(path.is_file() and os.access(path, os.X_OK), f"missing executable {path}")
        hashes[b] = digest(path)
    require(len(set(hashes.values())) == 3, "expected three distinct binaries")
    docker("image", "inspect", "python:3.13-slim")
    with server(BIN / "selective", [int(os.environ["BENCH_CPU"])]):
        pass
    if not smoke:
        subprocess.run(["bash", SUITE, "preflight"], check=True)
    return hashes


def save(folder, meta):
    temp = folder / ".manifest.tmp"
    temp.write_text(json.dumps(meta, indent=2) + "\n")
    temp.replace(folder / "manifest.json")


def report(folder):
    gate = Gate(folder)
    try:
        meta = json.loads((folder / "manifest.json").read_text())
        require(meta["complete"] is True, "validation did not finish")
        require(set(meta["hashes"]) == set(BUILDS) and len(set(meta["hashes"].values())) == 3, "invalid hashes")
        for name, checksum in meta["artifacts"].items():
            require(Path(name).name == name and digest(folder / name) == checksum, f"changed artifact {name}")
        gate.evaluate(meta)
    except Exception as exc:
        gate.errors.append(str(exc))
    return gate.write()


def run(args, folder):
    smoke = args.smoke
    servers, clients = cpus(smoke)
    # Do not inherit live service credentials, storage locations or rendering overrides.
    for key in list(os.environ):
        if key.startswith("PRESSJET_") and key != "PRESSJET_DEV_IMAGE":
            del os.environ[key]
    os.environ.update(BENCH_CPU=str(servers[0]), SECOND_CPU=str(servers[-1]),
                      CLIENT_CPUS=",".join(map(str, clients)), PERF_CPU=str(servers[0]),
                      PRESSJET_BINARY=str(BIN / "selective"), PRESSJET_API_KEY="pj_sk_" + secrets.token_hex(24),
                      OUT=str(folder), PYTHONUNBUFFERED="1")
    hashes = preflight(smoke)
    if args.preflight:
        print("Preflight OK", hashes, servers, clients)
        return 0
    if args.traffic:
        require(args.traffic.is_file() and args.traffic.stat().st_size, "missing replay corpus")
    folder.mkdir(parents=True, exist_ok=False)
    print("Results", folder, flush=True)
    meta = dict(started=stamp(), mode="smoke" if smoke else "full", complete=False, hashes=hashes,
                commit=subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip(),
                system=platform.platform(), server_cpus=servers, client_cpus=clients,
                traffic=digest(args.traffic) if args.traffic else None, phases={})
    save(folder, meta)

    def phase(name, function):
        print(stamp(), name, flush=True)
        with (folder / (name + ".log")).open("x") as log:
            try:
                function(log)
                meta["phases"][name] = "ok"
            except Exception:
                traceback.print_exc(file=log)
                print("Failed", name, "see", log.name, flush=True)
                meta["phases"][name] = "failed"
        save(folder, meta)

    def trial(name, n, workload):
        for b in BUILDS:
            print(stamp(), name, b, flush=True)
            with server(BIN / b, servers[:n]) as (engine, group):
                sustained(engine, group, n, clients, workload == "variable", 5 if smoke else 1800,
                          folder / f"{name}-{b}.jsonl")

    def corpus(_log):
        results = {}
        for b in BUILDS:
            with server(BIN / b, servers[:1]) as (engine, _):
                results[b] = replay(engine, args.traffic)
        require(digest(args.traffic) == meta["traffic"], "replay inputs changed")
        (folder / "replay.json").write_text(json.dumps(results, indent=2) + "\n")

    for name in (("fidelity",) if smoke else PHASES):
        phase(name, lambda log: subprocess.run(["bash", SUITE, name], stdout=log, stderr=subprocess.STDOUT,
                                               check=True))
    if args.traffic:
        phase("replay", corpus)
    for n in ((1,) if smoke else COUNTS):
        for workload in ("standard", "variable"):
            name = f"{workload}-{n}"
            phase(name, lambda log: trial(name, n, workload))
    require(all(digest(BIN / b) == hashes[b] for b in BUILDS), "binaries changed during validation")
    meta.update(complete=True, finished=stamp(),
                artifacts={p.name: digest(p) for p in folder.iterdir() if p.is_file() and p.name != "manifest.json"})
    save(folder, meta)
    return report(folder)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, help="new directory (default target/validation-<UTC>)")
    parser.add_argument("--traffic", type=Path, help="local anonymized /v1/generate JSONL")
    parser.add_argument("--smoke", action="store_true", help="short diagnostic, never approves production")
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--preflight", action="store_true", help="check prerequisites only")
    group.add_argument("--report", type=Path, help="re-evaluate a finished run without Docker")
    args = parser.parse_args()
    folder = (args.out or ROOT / "target" / ("validation-" + stamp().replace(":", ""))).resolve()
    if args.report:
        if not args.report.is_dir():
            parser.error("report directory does not exist")
        return report(args.report.resolve())
    if not args.preflight and folder.exists():
        raise FileExistsError(f"choose a new output directory, {folder} exists")
    if args.traffic:
        args.traffic = args.traffic.resolve()
    os.chdir(ROOT)
    os.umask(0o077)
    (ROOT / "target").mkdir(exist_ok=True)
    with (ROOT / "target/production-validation.lock").open("a") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise RuntimeError("another validation is using this checkout") from None
        try:
            return run(args, folder)
        except (Exception, KeyboardInterrupt):
            if not args.preflight and (folder / "manifest.json").exists() and not (folder / "report.md").exists():
                report(folder)
            raise


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    try:
        sys.exit(main())
    except (Exception, KeyboardInterrupt) as exc:
        print("INCOMPLETE", exc, file=sys.stderr)
        sys.exit(2)
