#!/usr/bin/env bash
# Each phase runs in a separate process so a failed driver cannot mask later checks.
set -euo pipefail
# Output root is private. Container users need to read mounted fixtures.
umask 022
out=${OUT:?}
bin=${PRESSJET_BINARY:?}
cpu=${BENCH_CPU:?}
got=gotenberg/gotenberg:9.10.3@sha256:a7726e0f52a4344656031393f0f61fdf35cd28aaf697c7ac3aea9519d72d726e
limits=(--cpus 1 --memory 1g --memory-swap 1g --cpuset-cpus "$cpu")
compose=(docker compose -f bench/competitors/compose.yaml)
tools=${VALIDATION_TOOLS:-$PWD/target/validation-tools}
export PRESSJET_DEV_IMAGE=${PRESSJET_DEV_IMAGE:-pressjet-validation:1.100}
if [[ -d $tools/python ]]; then export PYTHONPATH="$tools/python${PYTHONPATH:+:$PYTHONPATH}"; fi
if [[ -x $tools/edge/msedge ]]; then export EDGE=${EDGE:-$tools/edge/msedge}; fi
export CHROME=${CHROME:-google-chrome} EDGE=${EDGE:-microsoft-edge}
export PRESSJET_EXPERIMENTAL_REUSE=true
export NODE_PATH=$PWD/bench/competitors/forme/node_modules

fidelity() {
    python3 scripts/selective/verify.py target/opt/final target/opt/base "$bin" --enable "$bin" >"$out/worker-fidelity.txt"
    PYTHONPATH=bench/fidelity python3 - >"$out/cli-fidelity.txt" <<'PY'
from pathlib import Path
from tempfile import TemporaryDirectory
import build_corpus
import golden

with TemporaryDirectory() as directory:
    root = Path(directory)
    corpus = build_corpus.load(root / "corpus")
    if not corpus:
        raise ValueError("empty fidelity corpus")
    for fixture in corpus:
        hashes = set()
        for build in ("base", "final", "selective"):
            pdf, error = golden.render("target/opt/" + build, fixture, root / "doc.pdf")
            if not pdf:
                raise ValueError((build, fixture["id"], error))
            hashes.add(golden.sha256(pdf))
        if len(hashes) != 1:
            raise ValueError(fixture["id"])
    print("Matching fixtures", len(corpus))
PY
}

preflight() {
    local dep missing=0
    for dep in python3 git node openssl curl taskset pdftotext pdftoppm pdfinfo "$CHROME" "$EDGE" \
        "$tools"/{0.1.0,0.1.1,gnu,forme-html}; do
        command -v "$dep" >/dev/null || { echo "Missing $dep" >&2; missing=1; }
    done
    for dep in PIL pymupdf pypdf pypdfium2 zxingcpp matplotlib; do
        python3 -c "import $dep" 2>/dev/null || { echo "Missing Python module $dep"; missing=1; }
    done
    node -e 'require("./sdks/typescript/dist/cjs/template.js");require.resolve("playwright-core");require.resolve("@formepdf/html")' || missing=1
    test -s sdks/wasm/dist/pressjet.wasm || { echo "Build sdks/wasm/dist first"; missing=1; }
    docker compose version || missing=1
    for dep in pj-gotenberg-archivo:latest "$lease_image"; do
        docker image inspect "$dep" >/dev/null || missing=1
    done
    if docker image inspect "$PRESSJET_DEV_IMAGE" >/dev/null; then
        docker run --rm --cap-add PERFMON --cpuset-cpus "$cpu" "$PRESSJET_DEV_IMAGE" \
            sh -ec 'command -v cargo; command -v python3; perf stat -e instructions:u true' || missing=1
    else
        missing=1
    fi
    test "$missing" = 0 || exit 2
    # Legacy drivers use fixed names and fresh Compose volumes. Never take over an existing stack.
    if docker ps -a --format '{{.Names}}' | grep -E '^(pj-bench-|pjscale-|pj-long$|pj-got$|pj-test-tail$|pj-lease-|pressjet-report-)'; then
        echo "Run on a clean benchmark host" >&2
        exit 2
    fi
    if [[ -n $(docker volume ls -q --filter label=com.docker.compose.project=pjscale) ]]; then
        echo "Existing pjscale volumes" >&2
        exit 2
    fi
}

gallery() {
    bash bench/perf/gallery.sh "$out"
}

memory() {
    python3 bench/perf/allocator.py --passes 3 --out "$out/workers.json" \
        base=target/opt/base final=target/opt/final@GLIBC_TUNABLES=glibc.malloc.tcache_count=0 \
        selective=target/opt/selective@PRESSJET_EXPERIMENTAL_REUSE=true,GLIBC_TUNABLES=glibc.malloc.tcache_count=0
    for name in selective base; do
        export PRESSJET_EXPERIMENTAL_REUSE=false
        if [[ $name == selective ]]; then export PRESSJET_EXPERIMENTAL_REUSE=true; fi
        python3 bench/image-memory/private_memory.py "$PWD/target/opt/$name" 1,50,100,200,500 >"$out/private-$name.jsonl"
        python3 bench/image-memory/image_memory.py "local:$PWD/target/opt/$name" 1,50,100,200,500 >"$out/photos-$name.jsonl"
    done
}

documents() {
    python3 bench/production/outputs.py "$tools" "$out"
    trap 'docker rm -f pj-long pj-got >/dev/null 2>&1 || true' EXIT
    for build in selective base final gnu previous; do
        local path="$PWD/target/opt/$build" suffix="-$build"
        local opts=(--gotenberg none)
        case "$build" in
            previous) path="$tools/0.1.0" ;;
            gnu) path="$tools/gnu" ;;
            selective) suffix=""; opts=() ;;
        esac
        local reuse=false
        if [[ $build == selective ]]; then reuse=true; fi
        docker run -d -e PRESSJET_EXPERIMENTAL_REUSE="$reuse" --name pj-long "${limits[@]}" -p 127.0.0.1:18100:8080 -e PRESSJET_API_KEY \
            -e PRESSJET_WORKERS=1 -e PRESSJET_CACHE_BYTES=0 -e PRESSJET_MAX_PAGES=2000 \
            -e PRESSJET_MAX_NODES=200000 -e PRESSJET_ACCESS_LOG=false \
            -v "$path:/bench/pressjet:ro" python:3.13-slim /bench/pressjet serve
        curl -fsS --retry 5 --retry-connrefused http://127.0.0.1:18100/health >/dev/null
        if [[ $build == selective ]]; then
            docker run -d --name pj-got "${limits[@]}" -p 127.0.0.1:18101:3000 "$got"
            sleep 10
            python3 bench/independent.py >"$out/independent.jsonl"
        fi
        python3 bench/bench.py throughput --clients 1 8 --seconds 20 --containers pj-long pj-got \
            "${opts[@]}" >"$out/throughput$suffix.jsonl"
        python3 bench/bench.py long --pages 1 6 50 100 200 500 --containers pj-long pj-got \
            "${opts[@]}" >"$out/pages$suffix.jsonl"
        docker rm -f pj-long
    done
}

competition() {
    trap 'docker rm -f pj-bench-previous >/dev/null 2>&1 || true; "${compose[@]}" --profile wasm rm -s -f' EXIT
    "${compose[@]}" up -d --build pressjet gotenberg browserless weasyprint react-pdf dompdf jspdf
    for engine in native chrome browserless weasy react dompdf jspdf; do
        docker update --cpuset-cpus "$cpu" "pj-bench-$engine"
    done
    sleep 8
    python3 bench/compare.py --both-inputs --rows 1 100 500 --samples 21 \
        --resource-csv "$out/competitors.csv" > "$out/competitors.jsonl"
    python3 bench/plot_resources.py "$out/competitors.csv" --summary "$out/competitors-summary.csv" \
        --chart "$out/competitors.png"
    for version in 0.1.0 0.1.1; do
        docker run -d --name pj-bench-previous --network pj-invoice-bench "${limits[@]}" \
            -e PRESSJET_API_KEY -e PRESSJET_WORKERS=1 -e PRESSJET_CACHE_BYTES=0 -e PRESSJET_ACCESS_LOG=false \
            -v "$tools/$version:/bench/pressjet:ro" python:3.13-slim /bench/pressjet serve
        sleep 1
        python3 bench/compare.py --both-inputs --pressjet-baseline pj-bench-previous \
            --engines pressjet-baseline-json pressjet-baseline-html pressjet pressjet-html \
            --rows 1 100 500 --samples 21 --resource-csv "$out/release-$version.csv" >"$out/release-$version.jsonl"
        docker rm -f pj-bench-previous
    done
    for suite in siblings nested; do
        python3 bench/html-pagination.py --pressjet "$bin" --baseline target/opt/base --check \
            --chromium "http://$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' pj-bench-chrome):3000" \
            --weasyprint "http://$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' pj-bench-weasy):8080" \
            --suite "$suite" --output "$out/$suite" >"$out/$suite.txt"
    done
    "${compose[@]}" up -d --build forme pressjet-wasm
    for mode in http matched; do
        opts=()
        if [[ $mode == matched ]]; then opts=(--matched-pages); fi
        python3 bench/compare.py --both-inputs --engines pressjet-html forme pressjet-wasm --warmups 10 \
            --samples 21 "${opts[@]}" --resource-csv "$out/forme-$mode.csv" > "$out/forme-$mode.jsonl"
    done
}

queues() {
    local driver=bench/competitors/worker_matrix.py
    python3 "$driver" "$bin" --cpu "$cpu" >"$out/workers.jsonl"
    python3 "$driver" "$bin" --cpu "$cpu" --split >"$out/reservation.jsonl"
    for name in paired paired-final mixed wait-100 wait-60; do
        local ref="$bin"
        local opts=(--candidate-workers 1)
        case "$name" in
            paired) ref=target/opt/base ;;
            paired-final) ref=target/opt/final ;;
            mixed) opts=(--candidate-workers 2 --candidate-short-wait 115) ;;
            wait-100) opts=(--candidate-workers 2 --candidate-short-wait 100) ;;
            wait-60) opts=(--candidate-workers 3 --candidate-short-wait 60 --candidate-quota 2
                           --candidate-cpuset "$cpu,$SECOND_CPU") ;;
        esac
        for r in 1 7; do
            python3 "$driver" "$ref" --cpu "$cpu" --candidate "$bin" "${opts[@]}" \
                --first-round "$r" >"$out/$name-$r.jsonl"
        done
        # The report classifies threshold misses separately from harness errors.
        python3 bench/competitors/check_tail.py "$out/$name-1.jsonl" "$out/$name-7.jsonl" \
            >"$out/$name-check.txt" 2>&1 || grep -Eq '^(Lease p95 increased|Throughput decreased|The invoice p95 missed the target)$' "$out/$name-check.txt"
    done
    trap 'docker rm -f pj-test-tail >/dev/null 2>&1 || true' EXIT
    for mode in all pinned; do
        opts=()
        if [[ $mode == pinned ]]; then opts=(--cpuset-cpus "$cpu"); fi
        docker run -d -e PRESSJET_EXPERIMENTAL_REUSE --name pj-test-tail --network pj-invoice-bench "${opts[@]}" --cpus=1 --memory 1g \
            --memory-swap 1g -e PRESSJET_API_KEY -e PRESSJET_CACHE_BYTES=16777216 -e PRESSJET_WORKERS=2 \
            -e PRESSJET_SHORT_JOB_WAIT_MS=115 -e PRESSJET_ACCESS_LOG=false -e PRESSJET_SERVER_TIMING=1 \
            -v "$bin:/bench/pressjet:ro" python:3.13-slim /bench/pressjet serve
        sleep 1
        for r in {1..12}; do
            python3 bench/competitors/mixed_load.py --clients 8 --round "$r" --container pj-test-tail
        done >"$out/local-$mode.jsonl"
        docker rm -f pj-test-tail
    done
}

features() {
    python3 bench/acroforms.py "$bin" --cpu "$cpu" >"$out/forms.jsonl"
    python3 bench/acroforms.py "$bin" --cpu "$cpu" --mixed >"$out/forms-mixed.jsonl"
    mkdir -p "$out/home"
    (unset XDG_CONFIG_HOME; HOME="$out/home" python3 bench/redaction/compare.py target/opt/base "$bin") >"$out/redaction.json"
    python3 bench/signing/worker_replacement.py "$bin" --runs 3 --json "$out/signing.jsonl"
    python3 bench/leases/resources.py --binary "$bin" --pressjet-image "$lease_image" --cpu "$cpu" --out "$out/leases"
    python3 bench/leases/check.py "$bin" --table >"$out/lease-check.md"
    python3 bench/barcodes/check.py "$bin" >"$out/barcodes.txt"
    python3 bench/pdf-profiles/check-native.py "$bin" >"$out/ua2.txt"
    export PRESSJET_COMPARE_KEY=$PRESSJET_API_KEY
    local work="$out/batchfiles"
    mkdir -p "$work"
    trap 'docker rm -f pressjet-report-native pressjet-report-gotenberg >/dev/null 2>&1 || true' EXIT
    docker run -d -e PRESSJET_EXPERIMENTAL_REUSE --name pressjet-report-native "${limits[@]}" -p 127.0.0.1:18982:8080 -e PRESSJET_API_KEY \
        -e PRESSJET_CACHE_BYTES=0 -e PRESSJET_WORKERS=1 -e PRESSJET_MAX_NODES=25000 \
        -v "$bin:/bench/pressjet:ro" python:3.13-slim /bench/pressjet serve
    docker run -d --name pressjet-report-gotenberg "${limits[@]}" -p 127.0.0.1:18983:3000 "$got"
    sleep 4
    for pages in 20 200; do
        node bench/invoice-batch/inputs.mjs "$work" "$pages"
        python3 bench/invoice-batch/compare.py "$work" "$pages" >"$out/batch-$pages.txt"
    done
    taskset -c "$cpu" node tools/site/measure-invoice-batch.mjs "$bin" "$work" >"$out/batch.txt"
}

scale() {
    for mode in disk memory; do
        opts=()
        if [[ $mode == memory ]]; then opts=(--objects-tmpfs); fi
        python3 bench/scale/run.py --binary "$bin" --commit "$revision" "${opts[@]}" --out "$out/scale-$mode.json"
    done
}

paged() {
    local r="$out/paged"
    mkdir -p "$r"
    python3 bench/paged-media/check.py "$bin" --out "$r/pdf" --verapdf "$vera" >"$out/paged-check.txt"
    python3 bench/paged-media/check_readers.py "$r/pdf" >"$out/paged-readers.txt"
    python3 bench/paged-media/fuzz.py "$bin" --seed 1066 --count 100 >"$out/paged-fuzz.txt"
    python3 bench/paged-media/http_load.py "$bin" "$r/http" --requests 240 >"$out/paged-http.jsonl"
    python3 bench/paged-media/http_load.py "$bin" "$r/endurance" --requests 240 --endurance-rounds 30 >"$out/paged-endurance.jsonl"
    python3 bench/paged-media/recovery.py "$bin" "$r/recovery" >"$out/paged-recovery.jsonl"
    python3 bench/paged-media/durable.py --binary "$bin" --workers 4,4k --commit "$revision" \
        --records 2500 --singles 600 --out "$out/paged-durable.json"
}

runtimes() {
    local sdk="$PWD/sdks/wasm"
    node bench/competitors/browser_latency.mjs "$(command -v "$CHROME")" >"$out/forme-chrome.jsonl"
    node bench/competitors/browser_latency.mjs "$(command -v "$EDGE")" >"$out/forme-edge.jsonl"
    for mode in node browser native; do
        opts=()
        export PRESSJET_BENCH_ROUNDS=5 PRESSJET_BENCH_SAMPLES=7
        if [[ $mode == browser ]]; then opts=("$(command -v "$CHROME")"); fi
        if [[ $mode == native ]]; then
            opts=(--native "$bin" "$tools/forme-html")
            export PRESSJET_BENCH_ROUNDS=3
        fi
        mkdir -p "$out/$mode-pdfs"
        PRESSJET_BENCH_PDFS="$out/$mode-pdfs" node bench/competitors/forme/measure.mjs "$sdk" "${opts[@]}" >"$out/$mode.jsonl"
        if [[ $mode != native ]]; then
            docker run --rm --network none -v "$out/$mode-pdfs:/pdfs:ro" "$vera" --format text --flavour ua2 \
                /pdfs/pressjet-report-ua2.pdf /pdfs/forme-report-ua2.pdf >"$out/ua2-$mode.txt"
            test "$(grep -c '^PASS ' "$out/ua2-$mode.txt")" = 2
        fi
    done
    PRESSJET_BENCH_RATES=12 PRESSJET_BENCH_ROUNDS=1 PRESSJET_BENCH_REQUESTS=90 \
        node bench/competitors/forme/load.mjs "$sdk/dist" >"$out/mixed-node.jsonl"
    local ws="$out/workspace"
    mkdir -p "$ws"/{tools/site,web/assets/runtime,crates/pressjet-engine/fonts}
    cp tools/site/measure-workspace.mjs "$ws/tools/site/"
    cp crates/pressjet-engine/fonts/Archivo_400Regular.ttf "$ws/crates/pressjet-engine/fonts/"
    cp "$sdk"/dist/{renderer.js,pressjet.wasm} "$ws/web/assets/runtime/"
    node "$ws/tools/site/measure-workspace.mjs" --fixture-dir "$ws/pdf" >"$out/workspace.json"
}

engine() {
    local cache="$PWD/target/cargo-home" examples=target/release/examples
    mkdir -p "$cache"
    docker run --rm --user "$(id -u):$(id -g)" -e CARGO_HOME=/cargo-home -e CARGO_TARGET_DIR=/app/target \
        -v "$cache:/cargo-home" -v "$PWD:/app" -w /app "$PRESSJET_DEV_IMAGE" bash -ec '
            cargo build --release --locked -p pressjet-pades --features testkit --example bench
            cargo build --release --locked -p pressjet --example paged_media_bench
        '
    "$examples/bench" 30 > "$out/pades.txt"
    bash bench/perf/run.sh "$out/perf.json"
    taskset -c "$cpu" "$examples/speed" --runs 15 --json >"$out/speed.jsonl"
    python3 bench/perf/check.py bench/perf/baseline-c05ade5.json "$out/perf.json" >"$out/perf-check.txt"
    python3 bench/paged-media/scale.py "$examples/paged_media_bench" "$out/scale"
    python3 bench/paged-media/scale.py "$examples/paged_media_bench" "$out/editorial" --editorial
    python3 bench/leases/build.py "$out/lease-inputs"
    docker run --rm --cap-add PERFMON --cpuset-cpus "$cpu" -v "$PWD:/app:ro" -v "$out:/results" \
        -w /app "$PRESSJET_DEV_IMAGE" python3 bench/paged-media/performance.py target/opt/base target/opt/selective \
        /results/paged-performance.csv /results/lease-inputs/{lease10,lease50}.html spec/fixtures/invoice.document.json
}

revision="$(git rev-parse --short HEAD)+selective"
lease_image=ghcr.io/tonysantana1492/pressjet@sha256:004e4103bccf5387735975234308059122895becdc97d7dcc1f8d75341ce8cfb
vera=verapdf/cli@sha256:3252b49319482369382ab44bcc661d5f7ac6f14d0d5d84a62df2d89b936c28c0
case "${1-}" in
    preflight|fidelity|gallery|memory|documents|competition|queues|features|scale|paged|runtimes|engine) "$1" ;;
    *) exit 2 ;;
esac
