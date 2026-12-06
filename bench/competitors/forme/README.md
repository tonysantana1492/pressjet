# PressJet and Forme benchmarks

The corpus includes generated invoices, contracts and operations reports, plus two pinned
[public invoice templates](../../../experiments/html-invoices/references/README.md). The generated
fixtures specify the page breaks and register the same Archivo TrueType font. The public templates
keep their original print styles and use bundled images.
It checks ordered text per page and rasterizes the reports to verify the raster swatch and SVG
logo. The PDF/UA-2 report also gets an independent veraPDF check. A rendering or fidelity failure
is recorded as an observation and excluded from speed ratios.

## Run

Install the pinned Forme HTML package and Playwright driver:

```sh
npm ci --prefix bench/competitors/forme
```

Set `SDK` to the installed directory of the PressJet WASM package from a tagged GitHub release.
Run the same script with a Chromium executable for a browser comparison, or without it for
Node. To retain PDFs, set `PRESSJET_BENCH_PDFS` to an existing directory. Rows use sample 0 for the
first render of each trial. In Node the import can already be cached from an earlier trial.
The browser uses fresh contexts with module bytes served over loopback HTTP and caching disabled.

```sh
PRESSJET_BENCH_ROUNDS=5 PRESSJET_BENCH_SAMPLES=7 \
  node bench/competitors/forme/measure.mjs "$SDK" > node-wasm.jsonl
PRESSJET_BENCH_ROUNDS=5 PRESSJET_BENCH_SAMPLES=7 \
  node bench/competitors/forme/measure.mjs "$SDK" /path/to/chrome > chrome.jsonl
python3 bench/competitors/forme/summarize.py chrome.jsonl
```

Set `PRESSJET_BENCH_FIXTURES` to a comma-separated list to rerun particular cases, such as
`public-sparksuite,public-anvil`. The [baseline runs and measurements](../../results/forme-2026-11-30/README.md)
record the comparison on the published versions.

The runner exits with a nonzero status when a fixture fails while retaining the raw observations.
For PDF/UA, validate both saved outputs independently with
`verapdf --flavour ua2 pressjet-report-ua2.pdf forme-report-ua2.pdf`.

### Native CLI

Use the tagged PressJet binary and build the Forme HTML CLI from the
[matching Forme tag](https://github.com/danmolitor/forme/tree/v0.34.1) with
`cargo build --manifest-path html/Cargo.toml --locked --release --bin forme-html`.

```sh
PRESSJET_BENCH_ROUNDS=3 PRESSJET_BENCH_SAMPLES=7 \
  node bench/competitors/forme/measure.mjs "$SDK" --native /path/to/pressjet /path/to/forme-html > native-cli.jsonl
```

The native score includes process startup and writing the PDF. Use equivalent executable builds
and the same temporary filesystem. PDF/UA-2 is covered in the WASM lanes. The Forme native CLI at
this tag exposes PDF/UA-1.

### Mixed Node load

This comparison runs separate persistent Node HTTP processes with the same local transport.
Every fifth request uses the 500-line invoice. Each adapter renders the complete HTML for every
request. Validation compares each response with independently checked warmups, and raw logs
identify rejected requests, generator delays and process high-water RSS.

```sh
PRESSJET_BENCH_RATES=12 PRESSJET_BENCH_ROUNDS=1 PRESSJET_BENCH_REQUESTS=90 \
  node bench/competitors/forme/load.mjs "$SDK/dist" > mixed-node.jsonl
python3 bench/competitors/forme/summarize.py mixed-node.jsonl
```

Pin the benchmark to a suitable logical CPU with `taskset` on Linux, document the machine and
software versions, and repeat the trial on otherwise idle hardware before using the result as a
capacity estimate. The interval resamples paired round medians. Short runs with fewer than five
validated pairs report only observed ratios. Large arrival delays or generator drops indicate that
the client could not sustain the requested schedule.
