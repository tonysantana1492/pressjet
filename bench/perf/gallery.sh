#!/usr/bin/env bash
# Run from the repo root with three Linux binaries in target/opt.
set -euo pipefail
out=${1:?Usage: bash bench/perf/gallery.sh NEW_RESULTS_DIRECTORY}
mkdir -p "$out"
if [[ -e "$out/gallery.jsonl" || -e "$out/gallery-check.json" ]]; then
    echo 'Choose a fresh results directory' >&2
    exit 1
fi
work=$(mktemp -d)
name=pjgallery-$$
cleanup() {
    docker rm -f "$name" >/dev/null 2>&1 || true
    rm -rf "$work"
}
trap cleanup EXIT
export GALLERY_KEYS="pj_sk_$(openssl rand -hex 24),pj_sk_$(openssl rand -hex 24)"
python3 - <<'PY' >"$work/keys.json"
import hashlib
import json
import os

keys = [{"id": f"gallery{i}", "hash": "sha256:" + hashlib.sha256(token.encode()).hexdigest()}
        for i, token in enumerate(os.environ["GALLERY_KEYS"].split(","))]
print(json.dumps({"keys": keys}))
PY
for build in selective base final final selective base base final selective; do
    reuse=false
    if [[ $build == selective ]]; then reuse=true; fi
    docker run -d -e PRESSJET_EXPERIMENTAL_REUSE="$reuse" --name "$name" --cpus 1 --cpuset-cpus "${BENCH_CPU:-2}" \
        --memory 1g --memory-swap 1g -p 127.0.0.1::8080 \
        -e PRESSJET_API_KEYS_FILE=/keys.json -v "$work/keys.json:/keys.json:ro" \
        -e PRESSJET_WORKERS=1 -e PRESSJET_CACHE_BYTES=0 -e PRESSJET_ACCESS_LOG=false \
        -v "$PWD/target/opt/$build:/pressjet:ro" python:3.13-slim /pressjet serve >/dev/null
    port=$(docker port "$name" 8080/tcp)
    curl -fsS --retry 4 --retry-connrefused "http://$port/health" >/dev/null
    taskset -c "${CLIENT_CPUS:-8-11}" python3 -u bench/perf/gallery.py \
        "$name" "http://$port" "$build" "$out/samples" >>"$out/gallery.jsonl"
    docker rm -f "$name" >/dev/null
done
python3 bench/perf/check_gallery.py "$out/gallery.jsonl" "$out/samples" >"$out/gallery-check.json"
