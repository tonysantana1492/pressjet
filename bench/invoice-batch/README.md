# Invoice batch HTTP benchmark

The December 20, 2026 run printed a batch of synthetic North Quay Supply invoices. PressJet 0.2.1,
using the release glibc binary in adaptive mode, received native JSON. Gotenberg 9.10.3
received equivalent HTML, and both used the same monochrome PNG logo. Each page uses the playground invoice layout and has a unique
invoice number, billing data, a purchase order, 6–8 line items and calculated totals. Poppler
checked page numbering, all line items and amounts, matching extracted words and an embedded
image on every page. The 20-page and 200-page PDFs contain 139 and 1,399 line items respectively.

The containers each had a 1 GiB limit and shared one pinned logical CPU on a Linux x86-64 machine
with an Intel Core i7-1265U. One client sent requests serially, alternating the order after one
warm-up per engine. The published results are the medians of seven measured requests. curl's
`time_total` covers the complete HTTP request and PDF download. Pressjet's result cache was disabled.
The Pressjet API used a 25,000-node layout budget for the batch. The CLI and WebAssembly timings measure different execution paths.

| Pages | Pressjet JSON | Gotenberg HTML |
| ---: | ---: | ---: |
| 20 | 18.0 ms | 345.1 ms |
| 200 | 216.6 ms | 1,338.6 ms |

[Measured requests](../../web/assets/invoice-batch-http.json) · [CLI measurements](../../web/assets/invoice-batch-metrics.json)

## Reproduce

Run from the repository root on Linux with Docker, Node.js 22+, pnpm, Python 3, curl and Poppler. Set
`BENCH_CPU` to an available logical CPU (the original run used CPU 2).

```sh
BENCH_CPU=2
work=$(mktemp -d)
(cd sdks/typescript && pnpm install --frozen-lockfile && pnpm build)
image=ghcr.io/tonysantana1492/pressjet@sha256:004e4103bccf5387735975234308059122895becdc97d7dcc1f8d75341ce8cfb
export PRESSJET_COMPARE_KEY="$(openssl rand -hex 32)"
docker run -d --name pressjet-report-native --cpuset-cpus "$BENCH_CPU" --cpus 1 \
  --memory 1g --memory-swap 1g -p 127.0.0.1:18982:8080 \
  -e PRESSJET_API_KEY="$PRESSJET_COMPARE_KEY" -e PRESSJET_CACHE_BYTES=0 -e PRESSJET_WORKERS=1 \
  -e PRESSJET_MAX_NODES=25000 \
  "$image"
docker run -d --name pressjet-report-gotenberg --cpuset-cpus "$BENCH_CPU" --cpus 1 \
  --memory 1g --memory-swap 1g -p 127.0.0.1:18983:3000 \
  gotenberg/gotenberg:9.10.3@sha256:a7726e0f52a4344656031393f0f61fdf35cd28aaf697c7ac3aea9519d72d726e

# Check both /health endpoints before starting the run.
curl --fail http://127.0.0.1:18982/health
curl --fail http://127.0.0.1:18983/health
for pages in 20 200; do
  node bench/invoice-batch/inputs.mjs "$work" "$pages"
  python3 bench/invoice-batch/compare.py "$work" "$pages"
done
docker stop pressjet-report-native pressjet-report-gotenberg
docker rm pressjet-report-native pressjet-report-gotenberg
```

To reproduce the CLI chart and generate the two PDF downloads, run
`taskset -c "$BENCH_CPU" node tools/site/measure-invoice-batch.mjs /path/to/pressjet "$work"` with the
static binary from `scripts/build-binary.sh`. The driver records wall time and peak RSS from GNU time after one warm-up and nine
measured runs per size.
