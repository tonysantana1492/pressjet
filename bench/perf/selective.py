"""Record one thermal.py run with cgroup memory peaks, or verify the three-build comparison."""
import argparse
import json
import statistics
import subprocess
import sys
import time
from pathlib import Path

from allocator import CASES

METRICS = ("peak_anon_kib", "peak_kib")


def record(container, origin, seconds, output, vary):
    pid = subprocess.check_output(["docker", "inspect", "-f", "{{.State.Pid}}", container], text=True).strip()
    relative = Path(f"/proc/{pid}/cgroup").read_text().strip().split("0::")[1]
    group = Path("/sys/fs/cgroup") / relative.lstrip("/")
    command = ["taskset", "-c", "8-11", sys.executable, Path(__file__).with_name("thermal.py"),
               container, origin, str(seconds)]
    if vary:
        command.append("--vary")
    anon = total = 0
    with output.open("x") as stream, subprocess.Popen(command, stdout=stream) as child:
        while child.poll() is None:
            stats = dict(line.split() for line in (group / "memory.stat").read_text().splitlines())
            anon = max(anon, int(stats["anon"]))
            total = max(total, int((group / "memory.current").read_text()))
            time.sleep(0.01)
        if child.returncode:
            raise SystemExit(child.returncode)
    rows = read_samples(output, seconds)
    print(json.dumps(dict(run=output.stem, anon_bytes=anon, current_bytes=total, seconds=seconds,
                          completed=sum(r["completed"] for r in rows), refused=sum(r["refused"] for r in rows),
                          pdf_s=round(rate(rows), 2), minimum=min(r["pdf_s"] for r in rows),
                          below=sum(r["pdf_s"] < 900 for r in rows),
                          other=round(statistics.mean(r["other"] for r in rows), 3))))


def rate(rows):
    return sum(r["completed"] for r in rows) / sum(r["elapsed"] for r in rows)


def read_samples(path, seconds):
    rows = [json.loads(line) for line in path.read_text().splitlines()]
    if [r["end_s"] for r in rows] != list(range(5, seconds + 1, 5)):
        raise ValueError(f"{path}: incomplete run")
    if any(r["refused"] or not r["ac"] or r["completed"] <= 0 for r in rows):
        raise ValueError(f"{path}: failed requests or missing AC")
    return rows


def check(directory):
    runs = [json.loads(line) for line in (directory / "http.jsonl").read_text().splitlines()]
    passed = True
    for prefix in ("", "varied-"):
        for name in ("base", "final", "selective"):
            key = prefix + name
            row, = [r for r in runs if r["run"] == key]
            samples = read_samples(directory / f"{key}.jsonl", 180)
            if row["seconds"] != 180 or row["completed"] != sum(r["completed"] for r in samples):
                raise ValueError(f"{key}: wrong summary")
            if min(row["anon_bytes"], row["current_bytes"]) <= 0:
                raise ValueError(f"{key}: missing memory data")
            minimum = min(r["completed"] / r["elapsed"] for r in samples)
            print(f"{key}: {rate(samples):.2f} PDFs/s, minimum {minimum:.2f}")
            if name == "base":
                base = row
            if name == "selective":
                passed &= minimum >= 900
                for metric in ("anon_bytes", "current_bytes"):
                    ratio = row[metric] / base[metric]
                    print(f"  {metric} {ratio-1:+.2%}")
                    passed &= ratio <= 1.10

    workers = json.loads((directory / "workers.json").read_text())
    if workers["passes"] < 3 or any(workers["failures"].values()):
        raise ValueError("Missing or failed worker passes")
    for metric in METRICS:
        ratios = {}
        for case in CASES:
            medians = {}
            for name in ("base", "final", "selective"):
                runs = workers["variants"][name][case]["passes"]
                values = [r[metric] for r in runs]
                if len(values) != workers["passes"] or min(values) <= 0:
                    raise ValueError(f"{case}: incomplete {metric} data")
                medians[name] = statistics.median(values)
            ratios[case] = medians["selective"] / medians["base"]
        worst = max(ratios, key=ratios.get)
        print(f"{metric}: worst case {worst} {ratios[worst]-1:+.2%}")
        passed &= ratios[worst] <= 1.10
    return passed


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("check").add_argument("directory", type=Path)
    sample = commands.add_parser("record")
    sample.add_argument("container")
    sample.add_argument("origin")
    sample.add_argument("output", type=Path)
    sample.add_argument("--seconds", type=int, default=180)
    sample.add_argument("--vary", action="store_true")
    args = parser.parse_args()
    if args.command == "check":
        sys.exit(0 if check(args.directory) else 1)
    record(args.container, args.origin, args.seconds, args.output, args.vary)
