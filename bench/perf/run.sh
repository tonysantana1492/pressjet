#!/bin/sh
# Usage: bench/perf/run.sh <out.json>
# Builds `speed` in the dev image, then measures every case in its own container pinned to one
# core. The primary metric is `instructions`: retired user-space instructions per render, from
# `perf stat -e cpu_core/instructions/u` over `--runs N` minus `--runs 0` (same setup and warm-up,
# nothing timed), divided by N. Wall time (`median_ms`) and `cpu_ms` are recorded for information.
# Writes {"commit", "cpu", "cases": [...]} to <out.json>. A busy machine only prints a warning.
set -eu

out=${1:?usage: run.sh <out.json>}
root=$(cd "$(dirname "$0")/../.." && pwd)
image=${PRESSJET_DEV_IMAGE:-pressjet-dev:1.100}
# CPU 2 is a P-core on a different physical core than CPU 0, which the desktop favours.
cpu=${PERF_CPU:-2}
runs=${PERF_RUNS:-15}
event=instructions:u
if [ -d /sys/bus/event_source/devices/cpu_core ]; then event=cpu_core/instructions/u; fi
cases="invoice-30 invoice-330 invoice-1650 invoice-6600 report-12 report-240 html-invoice-1 html-invoice-100 html-invoice-500 html-invoice-8000 invoice-logo-png"

load=$(cut -d' ' -f1 /proc/loadavg)
if [ "$(awk "BEGIN{print ($load > 1.0)}")" = 1 ]; then
    echo "warning: load average $load is above 1.0; wall times are unreliable (instructions are not)" >&2
fi

# The cargo registry cache; CARGO_HOME_DIR points at a shared one. Made here so Docker does not
# create it as root.
cargo_home=${CARGO_HOME_DIR:-$root/target/cargo-home}
mkdir -p "$cargo_home"

docker_run() {
    docker run --rm --user "$(id -u):$(id -g)" --cap-add PERFMON \
        -e CARGO_HOME=/cargo-home -e CARGO_TARGET_DIR=/app/target \
        -v "$cargo_home:/cargo-home" \
        -v "$root:/app" -w /app "$@"
}

docker_run "$image" cargo build --release --locked -p pressjet-engine --example speed

work=$(mktemp -d "$root/target/perf.XXXXXX")
trap 'rm -rf "$work"' EXIT
speed=target/release/examples/speed
rel=${work#"$root"/}
for name in $cases; do
    for n in "$runs" 0; do
        # Root inside the container: CAP_PERFMON only takes effect for uid 0 here.
        docker_run --user 0 --cpuset-cpus "$cpu" "$image" taskset -c "$cpu" \
            perf stat -x, -e "$event" -o "$rel/$name.$n.perf" \
            "$speed" --runs "$n" --only "$name" --json > "$work/$name.$n.json"
    done
done

python3 - "$work" "$out" "$(git -C "$root" rev-parse --short HEAD)" \
    "$(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2 | xargs)" "$cpu" "$load" "$runs" "$cases" <<'PY'
import json, sys
work, out, commit, model, cpu, load, runs, cases = sys.argv[1:]


def instructions(path):
    for line in open(path):
        fields = line.split(",")
        if len(fields) > 2 and "instructions" in fields[2]:
            if not fields[0].strip().isdigit():
                raise SystemExit(f"perf could not count instructions in {path} ({fields[0].strip()}): "
                                 "it needs hardware instruction counters and --cap-add PERFMON as root")
            return int(fields[0])
    raise SystemExit(f"error: no instructions line in {path}; perf stat did not report the event")


result = []
for name in cases.split():
    case = json.loads(open(f"{work}/{name}.{runs}.json").readline())
    full, setup = instructions(f"{work}/{name}.{runs}.perf"), instructions(f"{work}/{name}.0.perf")
    case["instructions"] = round((full - setup) / int(runs))
    result.append(case)
json.dump({"commit": commit, "cpu": model, "pinned_cpu": int(cpu), "load_1min": float(load), "cases": result},
          open(out, "w"), indent=1)
open(out, "a").write("\n")
PY
