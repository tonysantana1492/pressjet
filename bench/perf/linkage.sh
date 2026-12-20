#!/usr/bin/env bash
# Run from the repository root with a directory of x86-64 Linux binaries.
# Optional arguments after the directory select binary names. HTTP_MEMORY=1
# measures the container at eight clients over three rotating rounds.
set -euo pipefail
bins=$(realpath "${1:?directory of binaries}")
export PRESSJET_API_KEY="pj_sk_$(openssl rand -hex 24)"
name="pj-linkage-$$"
cleanup() { docker rm -f "$name" >/dev/null 2>&1 || true; }
trap cleanup EXIT
shift
variants=("$@")
if (( ! ${#variants[@]} )); then variants=(base gnu dl static); fi
rounds=(0 1 2 3)
clients=(1 8)
prefix=()
if [[ ${HTTP_MEMORY:-0} == 1 ]]; then
  rounds=(0 1 2)
  clients=(8)
  prefix=(python3 bench/perf/http_memory.py "$name")
fi
for round in "${rounds[@]}"; do
  for offset in "${!variants[@]}"; do
    label=${variants[(round + offset) % ${#variants[@]}]}
    docker run -d --name "$name" --cpuset-cpus 2 --cpus 1 --memory 1g --memory-swap 1g \
      -p 127.0.0.1::8080 -e PRESSJET_API_KEY -e PRESSJET_WORKERS=1 -e PRESSJET_CACHE_BYTES=0 \
      -e PRESSJET_ACCESS_LOG=false -v "$bins/$label:/pressjet:ro" \
      python:3.13-slim /pressjet serve >/dev/null
    origin="http://$(docker port "$name" 8080/tcp)"
    curl -fsS --retry 5 --retry-connrefused "$origin/health" >/dev/null
    "${prefix[@]}" taskset -c 8-11 python3 bench/bench.py throughput --pressjet "$origin" --gotenberg none \
      --containers "$name" unused --clients "${clients[@]}" --seconds 10 |
      python3 -c 'import json,sys
for line in sys.stdin:
    print(json.dumps(dict(json.loads(line), variant=sys.argv[1], round=int(sys.argv[2])+1)))' "$label" "$round"
    cleanup
  done
done
