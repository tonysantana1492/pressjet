#!/bin/sh
# Usage: bench/perf/run.sh <out.json> [--force]
# Builds `speed` in the dev image, then runs every case in its own process pinned to one core,
# 15 runs each, and writes {"commit", "cpu", "cases": [...]} to <out.json>.
# Refuses to start when the 1-minute load average is above 1.0 unless --force.
set -eu

out=${1:?usage: run.sh <out.json> [--force]}
force=${2:-}
root=$(cd "$(dirname "$0")/../.." && pwd)
image=${PRESSJET_DEV_IMAGE:-pressjet-dev:1.100}
cpu=${PERF_CPU:-2}
runs=${PERF_RUNS:-15}
cases="invoice-30 invoice-330 invoice-1650 invoice-6600 report-12 report-240 html-invoice-1 html-invoice-100 html-invoice-500 html-invoice-8000 invoice-logo-png"

load=$(cut -d' ' -f1 /proc/loadavg)
if [ "$force" != "--force" ] && [ "$(awk "BEGIN{print ($load > 1.0)}")" = 1 ]; then
    echo "load average $load is above 1.0; stop other work or pass --force" >&2
    exit 1
fi

docker_run() {
    docker run --rm --user "$(id -u):$(id -g)" --cap-add PERFMON \
        -e CARGO_HOME=/cargo-home -e CARGO_TARGET_DIR=/app/target \
        -v "${CARGO_HOME_DIR:-$root/.superpowers/cargo-home}:/cargo-home" \
        -v "$root:/app" -w /app "$@"
}

docker_run "$image" cargo build --release --locked -p pressjet-engine --example speed

lines=$(mktemp)
trap 'rm -f "$lines"' EXIT
for name in $cases; do
    docker_run --cpuset-cpus "$cpu" "$image" \
        taskset -c "$cpu" target/release/examples/speed --runs "$runs" --only "$name" --json >> "$lines"
done

python3 - "$lines" "$out" "$(git -C "$root" rev-parse --short HEAD)" "$(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2 | xargs)" "$cpu" "$load" <<'PY'
import json, sys
lines, out, commit, model, cpu, load = sys.argv[1:]
cases = [json.loads(line) for line in open(lines)]
json.dump({"commit": commit, "cpu": model, "pinned_cpu": int(cpu), "load_1min": float(load), "cases": cases},
          open(out, "w"), indent=1)
open(out, "a").write("\n")
PY
