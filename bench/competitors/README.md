# Invoice rendering comparison

Gotenberg, Browserless, dompdf, jsPDF, WeasyPrint and react-pdf are named here only to measure them; the names
belong to their owners, and Pressjet is not affiliated with or endorsed by them.

## Compare forced page breaks in generated HTML

`bench/html-pagination.py` generates short documents from a seed and renders each one with
Pressjet, Gotenberg (Chromium), and WeasyPrint. It checks the order and page assignment of text
markers, including blank pages. The cases vary block and inline content, CSS break aliases, and
empty, hidden, or positioned separators. The output directory keeps the HTML, PDFs, and results
for each case. Use `--suite nested` to exercise break propagation through nested block
containers. Each reference has its own match count. `--check` requires agreement with
Pressjet on the cases where both references agree. Use `--check-chromium` to also require
the Chromium page assignment in split cases, including the page of each positioned marker.
Supply an earlier binary with
`--baseline` to measure a change.

Start the Gotenberg and WeasyPrint benchmark services, then provide their reachable HTTP
origins. The Chromium origin uses Gotenberg's port 3000, and the WeasyPrint adapter uses
port 8080.

```bash
python3 bench/html-pagination.py --pressjet target/release/pressjet \
  --chromium "$CHROMIUM_ORIGIN" --weasyprint "$WEASYPRINT_ORIGIN" \
  --seed 48127 --cases 24 --output /tmp/pressjet-page-breaks --check
```

## Results on December 19, 2026

The service comparison was repeated using the PressJet 0.1.1 x86_64 Linux musl release binary
(`180d02e7062869d3829582a53e7fffc5340089c8abd63dc01817290fedd630ac`), the same three invoice sizes,
and the same seven renderer deployments. Each container was pinned to logical CPU 2 on the
Intel Core i7-1265U host with 1 GiB of memory. There was one warm-up and 21 measured requests
per size and rendering path, with cache disabled. All 504 measured PDFs passed the item, amount,
total and page-footer checks.

At 500 items, PressJet JSON measured 25.90 ms median HTTP time, 25.21 ms CPU and 17.26 MiB of
sampled peak RAM. PressJet HTML measured 49.31 ms, 48.68 ms CPU and 17.12 MiB.
All eight paths had lower median latency than in the [December 18 run](../results/competitors-2026-12-18-summary.csv).
Use the [paired release comparison](../results/releases-2026-12-19/README.md) to compare 0.1.0 with 0.1.1.

[Every request](../results/competitors-2026-12-19.csv) ·
[Medians and p95](../results/competitors-2026-12-19-summary.csv) ·
[Driver output](../results/competitors-2026-12-19.jsonl)

```bash
export PRESSJET_BINARY=/absolute/path/to/pressjet-v0.1.1-x86_64-unknown-linux-musl/pressjet
export PRESSJET_API_KEY=pj_sk_local_benchmark_fixture_only BENCH_CPU=2
compose=(docker compose -f bench/competitors/compose.yaml)
"${compose[@]}" up -d --build pressjet gotenberg browserless weasyprint react-pdf dompdf jspdf
for engine in native chrome browserless weasy react dompdf jspdf; do
  docker update --cpuset-cpus "$BENCH_CPU" "pj-bench-$engine"
done
python3 bench/compare.py --both-inputs --rows 1 100 500 --samples 21 \
  --resource-csv samples.csv > latency.jsonl
```

Use the plotting command below to summarize `samples.csv` and reproduce the chart.

### Compare Pressjet builds in the same session

On December 19, the [paired static release comparison](../results/releases-2026-12-19/README.md)
used 0.1.0 and 0.1.1. For 500 items, median JSON HTTP time went from 24.21 to 24.16 ms
and HTML from 46.29 to 46.64 ms. Compare builds within this run.

With `BASELINE` set to the absolute path to the earlier static binary and `PRESSJET_BINARY` set
to the current static binary, start Pressjet with the base Compose file above. Both binaries need
access to the benchmark’s private network and the same test key.

```bash
docker run -d --name pj-bench-previous --network pj-invoice-bench \
  --cpuset-cpus "$BENCH_CPU" --cpus 1 --memory 1g --memory-swap 1g \
  --user 65534:65534 -e PRESSJET_API_KEY -e PRESSJET_WORKERS=1 \
  -e PRESSJET_CACHE_BYTES=0 -e PRESSJET_ACCESS_LOG=false \
  -v "$BASELINE:/bench/pressjet:ro" --entrypoint /bench/pressjet \
  python:3.13-slim@sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7
python3 bench/compare.py --both-inputs --pressjet-baseline pj-bench-previous \
  --engines pressjet-baseline-json pressjet-baseline-html pressjet pressjet-html \
  --samples 21 --resource-csv paired-invoices.csv
docker rm -f pj-bench-previous
```

The December 19 mixed-load runs used the same 0.1.1 static binary in both configurations.
The two releases embed different producer versions. Across versions the invoice and lease had
identical extracted text and grayscale pixels at 72 dpi, but different PDF bytes.
[Poppler hashes](../results/performance-2026-12-19/mixed-output.txt)

One FIFO worker delivered 98.1 PDFs/s and two workers with a 115 ms wait delivered 99.7.
The latter missed the target in one round (154.62 ms invoice p95) and raised median lease
p95 from 134.77 to 139.74 ms. The 100 ms wait passed the invoice target in every round
but also raised lease p95. Reproduce with the same binary for both arguments below.

[Paired invoice requests](../../web/assets/pressjet-build-rerun.csv) ·
[Paired mixed-load rounds](../../web/assets/pressjet-mixed-rerun.jsonl)

## Results on November 29, 2026

Eight paths rendered the same invoice at 1, 100 and 500 line items: Pressjet from native JSON
(`/v1/generate`) and from HTML (`/v1/html`, compiled inside the API), Gotenberg 9.10.3,
Browserless Chromium 2.64.4, dompdf 3.1.6, jsPDF 4.2.1 with jspdf-autotable 5.0.9, react-pdf
4.9.2 and WeasyPrint 70.0, all in one batch. Medians of 21 measured requests:

| Renderer | 1 item · 1 page | 100 items · 4 pages | 500 items · 17 pages | CPU at 500 | Peak RAM at 500 | PDF at 500 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Pressjet JSON | 1.87 ms | 7.77 ms | 30.88 ms | 30.29 ms | 27.53 MiB | 63.3 KiB |
| Pressjet HTML | 2.53 ms | 13.19 ms | 53.82 ms | 53.39 ms | 27.34 MiB | 70.7 KiB |
| Gotenberg 9.10.3 | 247.72 ms | 282.96 ms | 344.16 ms | 343.41 ms | 456.28 MiB | 53.1 KiB |
| Browserless Chromium 2.64.4 | 409.19 ms | 473.95 ms | 584.34 ms | 550.95 ms | 810.52 MiB | 375.2 KiB |
| dompdf 3.1.6 | 7.24 ms | 100.13 ms | 694.65 ms | 691.15 ms | 100.38 MiB | 32.9 KiB |
| jsPDF 4.2.1 | 3.09 ms | 23.58 ms | 82.12 ms | 80.69 ms | 48.63 MiB | 357.4 KiB |
| react-pdf 4.9.2 | 12.30 ms | 236.22 ms | 1,739.83 ms | 1,709.27 ms | 129.32 MiB | 48.7 KiB |
| WeasyPrint 70.0 | 220.51 ms | 549.68 ms | 1,730.39 ms | 1,689.33 ms | 107.86 MiB | 50.7 KiB |

Every PDF passed the invoice checks (every item, amount, total and page footer, with Poppler).
All paths used 1, 4 and 17 pages, except dompdf, which laid the 500-item invoice out on 18 pages.

- **Inputs.** Gotenberg, Browserless, WeasyPrint and Pressjet HTML received the same HTML and
  print CSS. dompdf implements CSS 2.1 without flexbox, so it received the same invoice as an HTML
  table (`dompdf_html` in [compare.py](../compare.py)), and its [adapter](dompdf_server.php) wrote
  the page footer with dompdf's `page_text`, since dompdf has no `@page` margin boxes. jsPDF draws at
  coordinates, so its [adapter](jspdf_server.mjs) built the same invoice with jspdf-autotable,
  which paginates the table and keeps rows whole, and wrote the page footers itself. Pressjet JSON
  received the equivalent document tree; the react-pdf adapter built React components from the
  same tree.
- **Run.** One client sent requests one at a time. Each size had one warm-up per path and 21
  measured rounds in rotating order. All services were pinned to the same logical CPU of an Intel
  Core i7-1265U, each with 1 GiB and no result cache. Pressjet JSON and HTML used the same
  container, with one worker.
- **Not measured here:** the optional WeasyPrint reference service of Pressjet
  (`engine: "reference"`), concurrent clients, cold starts, image-heavy documents.

![HTTP time, CPU time, CPU use and peak RAM for eight paths at three invoice sizes](../results/competitors-2026-11-29.png)

[Every request](../results/competitors-2026-11-29.csv) ·
[Medians and p95](../results/competitors-2026-11-29-summary.csv) ·
[Driver output](../results/competitors-2026-11-29.jsonl)

### Reproduce

Linux with cgroup v2, Docker Compose 2.24.4 or newer, Python 3.10+ and Poppler, from the
repository root. `BENCH_CPU` is the logical CPU every service is pinned to.

```bash
export PRESSJET_API_KEY=pj_sk_local_benchmark_fixture_only BENCH_CPU=2
compose=(docker compose -f bench/competitors/compose.yaml -f bench/competitors/both-inputs.yaml)
"${compose[@]}" up -d --build pressjet gotenberg browserless weasyprint react-pdf dompdf jspdf
python3 bench/compare.py --both-inputs --rows 1 100 500 --samples 21 --resource-csv samples.csv > latency.jsonl
"${compose[@]}" down
python3 -m venv /tmp/pressjet-bench-plot
/tmp/pressjet-bench-plot/bin/pip install matplotlib==3.10.8
/tmp/pressjet-bench-plot/bin/python bench/plot_resources.py samples.csv --summary summary.csv --chart resources.png
```

## Results on November 27, 2026

An earlier binary and five renderers, kept for reference. Pressjet had the lowest median HTTP latency at all three sizes. Its lead over the nearest alternative was 2.7× for a one-row invoice (react-pdf) and 8.0× for a 500-row invoice (Gotenberg). At 500 rows, react-pdf produced the smallest file.

| Renderer | 1 row · 1 page | 100 rows · 4 pages | 500 rows · 17 pages | PDF at 500 rows |
| --- | ---: | ---: | ---: | ---: |
| Pressjet 0.1.0 | 5.69 ms | 18.96 ms | 80.68 ms | 97.3 KiB |
| Gotenberg 9.10.3 | 417.94 ms | 435.10 ms | 648.08 ms | 53.1 KiB |
| Browserless Chromium 2.64.4 | 781.54 ms | 921.90 ms | 1,238.78 ms | 375.2 KiB |
| WeasyPrint 70.0 | 175.45 ms | 558.01 ms | 2,069.32 ms | 50.7 KiB |
| react-pdf 4.9.2 | 15.20 ms | 356.58 ms | 2,695.56 ms | 48.7 KiB |

All 105 timed PDFs and 15 warm-ups passed the invoice checks. All five renderers produced the same page counts. The four-page previews show different typefaces and row density. Poppler reported embedded font subsets in Pressjet's PDF and unembedded standard fonts in react-pdf's. Browserless produced a tagged PDF by default in this run. These differences matter when comparing output sizes and processing time. [All individual timings and median sizes](../results/invoice-2026-11-27.jsonl) · [First page of each 100-row invoice](../results/invoice-first-pages.png)

This is evidence for choosing Pressjet for structured, text-heavy invoices. The experiment measured warm, sequential latency on a shared development machine. Concurrent throughput, cold start, photo-heavy documents, Office conversion, remote SaaS latency and accessibility conformance require different workloads.

**Environment.** Linux x86-64 on an Intel Core i7-1265U with Poppler 26.01. Gotenberg used Chromium 156.0.8078.108. The react-pdf adapter used React 19.3.1. The Pressjet binary was the static release build.

## How CPU, RAM and latency are measured

A second pass measured latency and resource use together, with the same binary, container limits, invoice inputs, warm-up and seven measured requests per cell. The [per-request CSV](../results/invoice-resources-2026-11-27.csv) includes 105 samples. The [summary CSV](../results/invoice-resource-summary.csv) includes medians, the highest observed memory sample and PDF size. This pass has its own latency values because it was a separate run.

![Median request latency, CPU time, CPU utilization and sampled peak RAM at three invoice sizes](../results/invoice-resources.png)

- **Latency (ms)** is wall time from the HTTP request through reading the full PDF. It includes waiting. **CPU time (ms)** is the change in the container's cgroup v2 `cpu.stat:usage_usec` across that request, including workers and browser subprocesses. A millisecond of waiting adds latency and may use little CPU.
- **CPU (%)** is CPU time divided by elapsed wall time over the surrounding sampling window, multiplied by 100. A value of 100 corresponds to one busy core. Linux enforces the quota over scheduling periods, so short requests may exceed 100%. This is average utilization during a request, not instantaneous peak utilization.
- **RAM (MiB)** uses cgroup v2 `memory.current`. It includes the warm service, children and charged file cache. For each request, the host reads memory at its start, every 5 ms while active, and at completion. The chart shows the median of these request peaks. The summary also reports the median start value and maximum sampled peak. Shared resident pages can be charged to another cgroup. These observations do not establish a safe production memory limit. Brief spikes between reads can be missed. These are container totals, not additional allocations attributable to one invoice.
- The load generator, PDF text validator and plotting process run outside the measured containers. All engines share one development host, so scheduler noise, background activity and retained caches can affect repeat measurements. This test measures one active client at a time.

## Which products compete with Pressjet?

| Product | Where it competes | Public project |
| --- | --- | --- |
| Gotenberg | Self-hosted HTTP conversion service. Its Chromium route accepts HTML, and separate routes handle Office documents. | [Documentation](https://gotenberg.dev/docs) · [GitHub](https://github.com/gotenberg/gotenberg) |
| Browserless | Self-hosted or hosted browser service. Its PDF endpoint accepts inline HTML or a URL and exposes browser print options. | [PDF API](https://docs.browserless.io/rest-apis/pdf-api) · [GitHub](https://github.com/browserless/browserless) |
| react-pdf | The closest programming-model comparison. React components describe a PDF in terms of documents, pages, text and flexbox views. | [Documentation](https://react-pdf.org/) · [GitHub](https://github.com/diegomura/react-pdf) |
| WeasyPrint | An open-source HTML and CSS print engine for invoices, reports and books. Applications can embed it in Python. | [Project](https://weasyprint.org/) · [GitHub](https://github.com/Kozea/WeasyPrint) |
| jsPDF | A JavaScript PDF library. Applications draw pages at coordinates, in Node or in the browser. | [Project](https://github.com/parallax/jsPDF) |
| dompdf | A PHP library that converts HTML and CSS 2.1 to PDF inside the application. | [Project](https://github.com/dompdf/dompdf) · [GitHub](https://github.com/dompdf/dompdf) |

Two commercial alternatives are relevant when customers want a managed API. DocRaptor offers Prince-based pagination and accessibility features. PDFShift converts HTML or URLs through a hosted endpoint. Measuring either would require a separate end-to-end cloud comparison that accounts for region, network and service plan. [DocRaptor](https://docraptor.com/) · [PDFShift](https://pdfshift.io/)

## Method of the November 27 run

A single client sent one request at a time on a private Docker bridge. Each persistent container had a quota of **1 CPU and 1 GiB RAM** with swap disabled beyond that limit. Pressjet had one worker and a disabled result cache. Gotenberg and Browserless used their packaged HTTP APIs. WeasyPrint and react-pdf used the small benchmark-only HTTP adapters in this directory; their times include adaptation and rendering. Each invoice had a unique title.

Each renderer received the same charge descriptions, amounts, totals and page-number footer at three fixed row counts. Pressjet and react-pdf used the same JSON tree. The react-pdf adapter mapped nodes to components and filled in dynamic page numbers. The three HTML renderers used the same HTML and print CSS. Built-in font choices and pagination were left to each engine.

For each size, the driver discarded one warm-up per renderer, then rotated the order between rounds. It timed seven requests per renderer from opening a fresh HTTP connection through reading the entire PDF. Fixture construction, container startup and validation were outside the timer. The driver ran Poppler on every response, checked every item number and amount in order, checked the total, counted pages and recorded whether each page carried the correct footer. It stops on a failed render or incorrect invoice data.

## Reproduce the November 27 run

The Dockerfiles in this directory pin today's base images, which are newer than the ones the November 27 run used, so a rebuild reproduces the method but not exactly that environment. Use native Linux Docker Engine with Compose, Python 3.10+ with venv/pip and Poppler's `pdftotext` on the host. The resource collector needs read access to the containers' cgroup v2 `cpu.stat` and `memory.current` under `/sys/fs/cgroup`. The driver connects to the private bridge addresses. No host ports are published. From the repository root:

```bash
scripts/build-binary.sh
export PRESSJET_API_KEY=pj_sk_local_benchmark_fixture_only
docker compose -f bench/competitors/compose.yaml up --build -d pressjet gotenberg browserless weasyprint react-pdf
mkdir -p /tmp/pressjet-invoice-run
python3 bench/compare.py --engines pressjet gotenberg browserless weasyprint react-pdf \
  --rows 1 100 500 --samples 7 \
  --save-examples /tmp/pressjet-invoice-run/pdfs \
  --resource-csv /tmp/pressjet-invoice-run/samples.csv \
  > /tmp/pressjet-invoice-run/latency.jsonl
docker compose -f bench/competitors/compose.yaml down
```

To regenerate the chart and summary from the new run:

```bash
python3 -m venv /tmp/pressjet-plot-env
/tmp/pressjet-plot-env/bin/pip install matplotlib==3.10.8
/tmp/pressjet-plot-env/bin/python bench/plot_resources.py /tmp/pressjet-invoice-run/samples.csv \
  --summary /tmp/pressjet-invoice-run/summary.csv --chart /tmp/pressjet-invoice-run/resources.png
```

To reproduce the published graphic from its exact inputs, replace the first argument to `plot_resources.py` with `bench/results/invoice-resources-2026-11-27.csv`.

Set `PRESSJET_BINARY` to an absolute path to use an existing static release binary. Image digests, npm dependencies and Python package versions are pinned in this directory. Debian system packages are resolved when building the WeasyPrint adapter. The page-count and concurrent-client tests use [bench.py](../bench.py); the [December 19 results](../results/performance-2026-12-19/README.md) include both Linux builds and fixed-count trials.

### Forme

[Run the paired PressJet/Forme suite](forme/README.md) for native CLI, Node/WASM, Chromium and mixed load.

### Paired Forme HTML benchmark

The Forme comparison on the site uses an independent run of the native HTTP server, Pressjet WASM and @formepdf/html 0.34.1. Both WASM engines use the same Node adapter and Docker base. The adapter uses the package defaults. Page counts and output sizes differ. Each response is checked for ordered items, amounts, total and numbered footers. CPU and memory include each complete container.

From the repository root, with a release binary at target/static/release/pressjet and the [WASM SDK staged](../../sdks/wasm/README.md):

```bash
export BENCH_CPU=2 PRESSJET_API_KEY="$(openssl rand -hex 32)"
docker compose -f bench/competitors/compose.yaml up -d --build pressjet forme pressjet-wasm
docker update --cpuset-cpus "$BENCH_CPU" pj-bench-native
python3 bench/compare.py --both-inputs --engines pressjet-html forme pressjet-wasm --warmups 10 --samples 21 --resource-csv web/assets/forme-http.csv
```

The [individual requests](../../web/assets/forme-http.csv) correspond to the paired table on the website. The p95 is the nearest-rank percentile.

For the controlled invoice, the driver supplies the same Archivo TTF through each public font-registration interface. Twenty line items fit on each full page. The HTML inserts explicit breaks and page labels. Poppler verifies exactly which items fall on each page, their printed currency symbols and accents, and the embedded face in every response. Compare timings within each workload.

```bash
python3 bench/compare.py --both-inputs --engines pressjet-html forme pressjet-wasm --matched-pages --warmups 10 --samples 21 --resource-csv web/assets/forme-matched.csv
```

The mixed-load experiments use eight closed-loop clients and 96 requests per round. Every eighth job is a 47-page lease with repeated clauses. The other 84 jobs are one-line invoices. A nonprinting HTML comment gives each concurrent request a distinct job key. The driver requires a fresh render, checks every PDF against the validated warm-up, and measures until the final PDF arrives. The server reports worker wait and render time separately. CPU and sampled peak RAM include both services in the reserved-worker experiment.

On Linux with Docker, cgroup v2 and Poppler, build the static binary with `scripts/build-binary.sh` and create the `pj-invoice-bench` network with the comparison compose file above. The matrix runner starts temporary containers with the result cache disabled, one pinned CPU and a 1 GiB memory limit. Each invocation runs six rounds per configuration and rotates their order. The published engine A/B includes a second independent invocation with fresh containers. Choose an available logical CPU with `--cpu`. The engine A/B uses two static binaries with the timing header, one from before paragraph reuse and one from after. The raw download includes their SHA-256 digests and the runs in execution order.

```bash
python3 bench/competitors/worker_matrix.py "$BASELINE" > workers.jsonl
python3 bench/competitors/worker_matrix.py "$BASELINE" --split > reservation.jsonl
python3 bench/competitors/worker_matrix.py "$BASELINE" --candidate target/static/release/pressjet > engine.jsonl
python3 bench/competitors/worker_matrix.py "$BASELINE" --candidate target/static/release/pressjet --first-round 7 > replication.jsonl
cat workers.jsonl reservation.jsonl engine.jsonl replication.jsonl > web/assets/pressjet-mixed.jsonl
python3 bench/competitors/forme_table.py
```

The December 19 queue trials use 0.1.1 for all worker counts and wait settings. The paragraph-reuse rows remain historical. The invoice title is fixed across binaries, and fresh nonprinting job identifiers prevent cache hits. The driver verifies each completed PDF and compares the warm-up SHA-256 digests across binaries. The raw measurements include actual CPU affinity, quota, worker count, wait threshold, CPU throttling and sampled memory. The 115 ms single-CPU configuration uses two workers, with one available to small requests after 115 ms. The independent two-CPU experiment uses three workers and a 60 ms wait.

```bash
for r in 1 7; do
  python3 bench/competitors/worker_matrix.py "$BASELINE" --candidate target/static/release/pressjet \
    --cpu 2 --candidate-workers 2 --candidate-short-wait 115 --first-round "$r" > "latency-$r.jsonl"
done
python3 bench/competitors/check_tail.py latency-1.jsonl latency-7.jsonl
```

The check requires invoice p95 below 150 ms in every round, median lease p95 at or below the paired baseline, and median throughput at or above the baseline. It also checks PDF identity across the runs. Results apply to this document mix, client count and hardware.

To measure the first PDF in Microsoft Edge, supply the browser executable. The driver opens nine fresh contexts per engine, rotates their order and serves uncompressed modules over loopback HTTP with caching disabled. First-PDF time includes loading the SDK, compiling WASM and rendering. Seven subsequent renders in each context measure warm latency. Browser startup is outside both timers.

```bash
npm install --prefix /tmp/pressjet-browser-bench --ignore-scripts playwright-core@1.65.1 @formepdf/html@0.34.1
NODE_PATH=/tmp/pressjet-browser-bench/node_modules node bench/competitors/browser_latency.mjs /path/to/msedge > web/assets/forme-edge.jsonl
python3 bench/competitors/forme_table.py
```

Set `BASELINE_SDK_DIR` to an earlier staged Pressjet SDK directory to include it in this comparison.
