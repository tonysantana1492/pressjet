# Client-side PDF comparison

Run from this directory on Linux with Node 24, Google Chrome, Python 3.11+,
Pillow 12 and Poppler (pdftotext and pdftoppm). Build the
[optimized browser package](../../../sdks/wasm/COMPACT.md#optimized-browser-package)
first or point npm at a local browser tarball.

```sh
npm ci --ignore-scripts
npm install --no-save --ignore-scripts ../../../target/browser-build/pressjet-wasm-browser-*.tgz
node_modules/.bin/vite build
OUT=results/final node run.mjs
python3 analyze.py results/final
```

Set CHROME to override /usr/bin/google-chrome. Set ROUNDS and REPS to
override the five independent launches per library and four warm samples
per case per launch. The order rotates every round. Use a fresh output
directory for each experiment. The raw runs, PDF samples, reference PDFs,
quality metrics, summary and comparison image stay under the output path.

## Interpretation

All five lazy imports run in one production React app served over loopback.
The shared shell builds the same synthetic Spanish data before timing.
Each engine receives Liberation Sans Regular, Letter paper, a common
design and explicit page groups. The invoice has 9 rows, the report has
3 pages of 16 rows, and the table and ledger have 5 and 12 pages of 28 rows.
This measures rendering once the page boundaries are known. It does not
benchmark automatic pagination, arbitrary HTML compatibility, scripts,
forms, image decoding, server throughput or mobile devices.

PressJet converts React to static markup with CSS. React PDF uses its
own components, pdfmake uses native tables, and jsPDF and pdf-lib draw
text and bands at fixed coordinates. The last two avoid automatic layout.
pdf-lib includes fontkit for the common embedded font. The manual adapters
and the HTML approach involve different amounts of work.

Cold time starts just before dynamic import and ends at in-memory PDF
bytes. Warm times exclude two preliminary calls per case and include the
library's layout, font handling and PDF serialization. The p95 is the
nearest rank of 20 observations, so treat it as indicative. PDF copying
to disk and Chrome printing are outside the measurement. Network totals
sum Resource Timing encoded body sizes for transferred resources on
first use. This includes library chunks, adapters, fonts and WASM, excludes
headers and the common app startup. Brotli quality 11 is used if smaller.
Loopback timings omit real internet latency and bandwidth limits.

The memory metric is the median of per-run maximum sampled RSS of the
largest renderer in an isolated one-tab Chrome instance (Linux /proc,
10 ms timer). Growth subtracts the loaded shell in the same run. It
includes shared pages, JIT and garbage collection, excludes the GPU and
browser process and can miss short spikes. It is not JS heap or a server
memory limit.

Verification uses the first round's PDFs. Poppler extracts text by page
and compares multisets of whitespace-separated tokens with Chrome. The
visual distance rasterizes every page to grayscale at 72 dpi, inverts it
and applies a 2 px Gaussian blur. For all pixels together the distance is
100 × sum(abs(A-B)) / sum(A+B) against the printed HTML. Zero is identical.
This is a layout-sensitive difference, not a subjective quality rating.
It does not check color fidelity, text order, accessibility or PDF standards.

## Local run on 2026-12-21

The local run used Chrome 159.0.8154.58 on Linux, Intel Core i7-1265U,
Node 24.22.1, Poppler 26.01.0 and Pillow 12.1.1. The local browser
tarball was version 0.2.3 with SHA-256
`b5d297ab705a9927ea6c21f4bdf2409946ec77538c133546eda7f91a371178d7`.
The first round supplied the 24 PDF samples, including four Chrome
references. See [the measured summary](2026-12-21.json). Latencies
are milliseconds. Download and file sizes use bytes. Memory uses MiB.
Array order is invoice, report, table, long. The offline Spanish viewer
for this setup can be generated with `python3 report.py results/final`.
It includes the first page of each sample in color.

## Existing PDF editing

Build and stage the full WASM SDK with `npm pack` as described in
[the SDK guide](../../../sdks/wasm/README.md). Run `node edit.mjs` here.
Chrome loads both libraries before timing. Each operation starts from the
same two-page document created by pdf-lib with text and checkbox fields.
There are ten warmups and fifty timed calls per engine, alternating order.
The log shows the median and p95 in milliseconds for PressJet then pdf-lib.
The benchmark saves both outputs, reads them with both libraries, verifies
the selected page and flattened text with Poppler and checks that protected
inputs are refused by PressJet. Files stay under results/edit.

The stamp comparison uses a PressJet layout node and a standard PDF font
in pdf-lib. These differ in typeface, embedding and positioning. Timings
exclude downloads, compilation and initial setup. They do not measure
arbitrary text replacement. For the multi-producer preservation test, run
`node edit-corpus.mjs results/final` after the main browser comparison.

For a pooled result, launch five independent sessions and collect 250
samples per operation per engine. The stamp-only save skips regenerating
form appearances. pdf-lib uses its default appearance update on fill and
updates appearances while flattening. Both engines are warm before timing.

```sh
set -e
for i in 1 2 3 4 5; do
  node edit.mjs
  cp results/edit/measurements.json "results/edit/data-$i.json"
done
python3 edit-summary.py
```

[Editing results from 2026-12-21](edit-2026-12-21.json) used the local
0.2.3 full SDK build with the engine crate compiled in release mode with
12 codegen units and Chrome 159.0.8154.58. On this fixture, the median
edit time was lower in PressJet in all five cases. In contrast, a stamped
PDF took 10,115 bytes with PressJet and 3,450 bytes with pdf-lib. Poppler
reported invalid XRef entries 9 and 13 when extracting the two flattened
pdf-lib outputs. Both still passed the page, text and field checks. These
figures describe this two-page form, not general editing performance.

### Existing PDF objects

After staging the full WASM package and generating the corpus, run
`node edit-corpus.mjs results/final` to check text replacement, incremental
metadata and stamping across six producers. Run `node objects.mjs` for
image pixels, notes, links, embedded files and multiple revisions. It uses
Poppler and Python Pillow. An optional absolute path to the installed
browser package's edit.js tests the standalone editor instead.

[Six-operation rerun](edit-objects-2026-12-21.json) used the same two-page
fixture and full SDK in Chrome 159.0.8154.58. The added title test compares
PressJet incremental save with pdf-lib's regular save. All six medians
were lower for PressJet. Only the flattened output was smaller. The timing
excludes startup, and does not measure peak memory. The separate 24-file
test covered 126 pages, with a first-page number replacement and a title
revision adding 249–634 bytes to each original.

### Stamp quality and editor memory

Use the combined package with the editor and generate results/final and
results/edit/source.pdf first with run.mjs and edit.mjs. Stop other builds
before collecting memory and timing numbers.

```sh
pkg=node_modules/@pressjet/wasm-browser
node stamp-corpus.mjs "$pkg"
node edit-memory.mjs "$pkg"
python3 edit-memory-summary.py
```

The corpus check compares all extracted text and the stamped page raster
at 144 dpi against pdf-lib using standard Helvetica at the same coordinates.
The separate full SDK benchmark includes both layout stamps and drawText.

The memory test starts a new single-tab Chrome for each engine, scenario
and round. It preloads the same PDF, measures the largest renderer RSS
from /proc before import and samples it every 3 ms until 31 edits finish.
Each edit starts from the original. The order alternates over five rounds.
Values are medians of sessions. Base and peak are MiB, delta is each
session's peak minus its baseline. Cold time includes the library import
and first edit over loopback. Warm time is the median of the other 30
edits, in ms. This includes WASM, JS and Chrome overhead and excludes GPU
and browser processes. Sampling can miss brief peaks. This is neither a
heap profile nor a measurement of retained memory after garbage collection.

Short and long use drawText on the second page of a two-page interactive
form and a 12-page Chrome ledger. Fill edits two fields. Layout embeds the same Liberation Sans Regular subset in both engines.
The browser loads the editor and printer for PressJet, and pdf-lib plus
fontkit for the reference. Both fetch the same compressed font file.

[Stamp results and individual sessions](stamp-results-2026-12-21.json)
were measured in Chrome 159 on Linux. The embedded font comparison was
run separately with fontkit so that both engines supply the same font.
The earlier full SDK stamp and both timing rows compare different font
choices. Use the browser layout row for an equal-font comparison.

| Browser case | Extra peak MiB, PressJet / pdf-lib | Warm ms, PressJet / pdf-lib | Bytes, PressJet / pdf-lib |
| --- | ---: | ---: | ---: |
| Standard text, two pages | 12.08 / 11.09 | 1.00 / 5.65 | 2,727 / 3,451 |
| Standard text, 12 pages | 13.31 / 13.34 | 2.30 / 6.30 | 42,535 / 42,975 |
| Embedded text | 60.61 / 98.45 | 2.00 / 14.05 | 8,308 / 7,772 |
| Fill form | 9.90 / 11.52 | 0.65 / 1.40 | 3,762 / 3,477 |

PressJet had higher median cold latency on all four workloads. The standard
stamp produced smaller files in 23 of 24 corpus cases (682,545 vs 693,421
bytes total). All 24 stamped pages and the separate embedded-font form
matched the reference pixels at 144 dpi with Poppler. These measurements
apply to these fixtures and viewer. Standard fonts may vary across readers.

### Optimized editor rerun

[Chrome 159 measurements and samples](editor-optimized-2026-12-21.json)
include five independent sessions per workload and library. Reproduce with
`MODES=short,long,fill,layout,varied node edit-memory.mjs "$pkg"` and
`python3 edit-memory-summary.py`. To check an earlier build against the
current one, run `PREVIOUS_EDITOR=/path/to/old/package node stamp-corpus.mjs "$pkg"`.
The comparison uses extracted text from every page and a 144 dpi raster
of the stamped page, including an additional label with accented characters.

| Case | Cold ms PJ / pdf-lib | Warm ms PJ / pdf-lib | Added peak MiB PJ / pdf-lib |
| --- | ---: | ---: | ---: |
| Standard, 2 pages | 57.4 / 57.8 | 0.8 / 5.95 | 13.04 / 11.67 |
| Standard, 12 pages | 60.3 / 74.2 | 1.8 / 6.1 | 12.73 / 13.02 |
| Fill fields | 62.4 / 69.3 | 0.6 / 1.8 | 11.03 / 12.27 |
| Repeated embedded label | 168.3 / 153.6 | 1.4 / 15.85 | 62.32 / 98.77 |
| Changing embedded label | 204.5 / 154.3 | 3.7 / 15.7 | 63.23 / 99.84 |

The repeated embedded stamp produced 7,764 versus 7,772 bytes. Adding a
different number on each iteration produced 8,095 versus 8,090 bytes for
the final sample. Treat differences of a few bytes or sub-millisecond
cold timings as ties. The browser editor can reuse a rendered stamp while
its weak reference survives. A new stamp still pays for font compression.
The full SDK runs separately without this browser cache. In its stamp test
the median rose from 1.43 to 1.77 ms compared with the previous run.

### Extended editor checks

After creating the source form with edit.mjs and installing the combined
package, run the following from this directory. Use Node 24, Poppler,
Python Pillow and Playwright's matching Firefox and WebKit installations.
Set WEBKIT to an executable path if the local MiniBrowser needs a wrapper.

```sh
pkg=node_modules/@pressjet/wasm-browser
node objects.mjs "$PWD/$pkg/edit.js"
node edit-optimize.mjs "$pkg"
node --expose-gc edit-stress.mjs "$pkg"
node edit-engines.mjs "$pkg"
MODES=short,long,fill,layout,varied,prepared node edit-memory.mjs "$pkg"
python3 edit-memory-summary.py
```

The prepared scenario counts import and explicit preparation in cold
latency. The firstEdit field separately measures the first call after
preparation. Other scenarios still load on demand. The compression check
compares page pixels at 144 dpi and original form values. It also checks
that all six identical images point to one object.

Stress cases use synthetic pages with page-specific text, image streams
up to the 16 MiB input ceiling, 300 separate fields, and a batch of 1,000
different stamps on the same original. Node RSS samples include the input
generator, pdf-lib, previous documents, V8, and WASM. They are collected
after requesting GC every 100 operations. They do not isolate the editor
or establish absence of leaks. Each input size is a single smoke test,
not a latency distribution. WebKit and mobile device profiles run on
Linux. They do not test physical phones or the Safari application.

### Extended build results

The [full run with per-session data](editor-extended-2026-12-21.json)
covers the gzip printer profile with the unmerged editor. The local
tarball weighed 8,800,020 bytes with 9,381,943 bytes of installed files.
For a paired comparison of two local builds set PREVIOUS_EDITOR to the
earlier package directory when running edit-memory.mjs. Use the default
modes unless both versions support prepareEditor. This writes previous.json
separately from the pdf-lib measurements.

| Scenario | Cold ms PJ / pdf-lib | Warm ms PJ / pdf-lib | Extra peak MiB PJ / pdf-lib |
| --- | ---: | ---: | ---: |
| Two pages | 68.2 / 59.0 | 1.05 / 6.20 | 14.91 / 11.99 |
| Twelve pages | 71.4 / 118.7 | 2.95 / 6.55 | 12.89 / 13.00 |
| Fill | 76.8 / 62.9 | 0.85 / 2.00 | 10.66 / 10.62 |
| Embedded, repeated | 182.1 / 192.0 | 1.55 / 23.05 | 55.52 / 99.39 |
| Embedded, varying | 307.5 / 193.7 | 5.05 / 17.80 | 64.95 / 99.88 |

These medians use five launches each and vary with host load. In the
separate alternating comparison with the prior build, repeated embedded
stamps improved from 1.60 to 1.40 ms warm but cold time rose from 200.1
to 223.2 ms. Small PDF peak memory rose from 13.39 to 13.72 MiB. Treat
small differences cautiously. Explicit preparation reduced the wait after
preparation to 16.9 ms for the first small stamp, with 73 ms total.

The 1,000-edit batch finished in 829 ms. Node RSS samples ranged from
370 to 373 MiB after running the large image and form fixtures in the
same process. Optimization reduced a six-image sample from 6,923 to
1,747 bytes, a filled form from 3,762 to 2,632 and a flattened form with
an embedded stamp from 7,012 to 6,947. Raster and field checks passed.

## Printer instrumentation and HTTP deployment comparison

Install the combined gzip tarball from the build with the Vite plugin.
Use the same installation for both production builds. From this directory
run the following on Linux with NumPy 2 and the browser tools listed above.

```sh
node wasm-size.mjs node_modules/@pressjet/wasm-browser/engine.wasm.pjz > results/wasm-size.json
node_modules/.bin/vite build
node_modules/.bin/vite build --config http.config.mjs
HTTP_PAIR=1 PROFILE=1 ROUNDS=1 REPS=1 OUT=results/trace node run.mjs
HTTP_PAIR=1 ROUNDS=20 REPS=30 OUT=results/pair node run.mjs
python3 http-summary.py results/pair 20 30
HTTP_PAIR=1 MBPS=50 ROUNDS=5 REPS=1 OUT=results/network node run.mjs
python3 http-summary.py results/network 5 1
```

The size report includes section payloads, largest function bodies by index
and offset, raw size and independent compression trials. Gzip level 9 is
a reference encoder. The published asset may use Zopfli. Compare the SHA-256
of the decoded module across transports. Function size does not measure
execution time or marginal compressed savings.

The paired benchmark alternates which deployment goes first in each round.
Both receive HTTP Brotli when smaller. The portable route additionally uses
the SDK's gzip stream. The second route serves the original Wasm bytes with
HTTP content negotiation simulated for a Brotli-capable browser. Inspect
runs.jsonl for encoded body sizes and process samples. The optional MBPS
setting applies a Chrome network limit after loading the shared shell,
with no added latency. The 5-pair run is exploratory. Avoid comparing its
warm percentiles with the 20-pair runs. The summary verifies that the four
first-round PDF samples match byte for byte and checks every warm sample
group's output length. It computes 95% percentile bootstrap intervals using
2,000 resamples of whole pairs, retaining calls within each browser launch.

PROFILE=1 instruments only the test page. Inspect profile.events and
profile.assets in runs.jsonl. Resource Timing records network milestones
and encoded and decoded sizes. Streaming compilation can overlap transfer
and decompression. Initial linear memory at instantiation excludes later
growth and is distinct from process RSS. JSPI calls include suspended font
loads. Do not add overlapping durations or use instrumented timings in
the paired summary. This trace does not separate Rust layout and PDF writing.

### Comparing the modular printer

Use the same Vite app and the same versions of React for all builds. Keep
dist from the unsplit gzip installation. Install the split archive and run
the following from this directory. The second build uses the optional Vite
plugin on a host with HTTP Brotli. Both builds mount under /http/ during
the test. The label http in the JSON refers to the candidate route, even
when the portable SDK loader is in use.

```sh
node_modules/.bin/vite build --base=/http/ --outDir dist-split
node_modules/.bin/vite build --config http.config.mjs --outDir dist-br
HTTP_PAIR=1 PAIR_DIR=dist-split ROUNDS=20 REPS=5 OUT=results/modular node run.mjs
python3 http-summary.py results/modular 20 5
HTTP_PAIR=1 PAIR_DIR=dist-br ROUNDS=10 REPS=2 OUT=results/modular-br node run.mjs
python3 http-summary.py results/modular-br 10 2
```

Repeat each with MBPS=50 ROUNDS=5 REPS=1 and distinct output directories
for the network trial. Check the individual runs.jsonl files for additional
downloads. The summary requires no further network transfers after the
invoice in these four workloads. Use split-coverage.mjs with the installed
SDK directory and a directory of 1,000 paired inputs to measure how often
the extension is needed. It uses a fresh instance per input, shares compiled
code across instances and verifies the saved PDF bytes. This coverage
check measures code usage, not real download latency.

For the same-tab cross-check use the following after building both sites.
The comparison uses a same-origin iframe, ten warmup pairs per workload
and alternating calls. Each pair verifies every output byte outside the
timed interval. Results are in warm.json in the requested output directory.

```sh
HTTP_PAIR=1 PAIR_DIR=dist-split WARM_PAIR=1 REPS=50 OUT=results/warm node run.mjs
```

### Comparing two split builds

Set BASE_DIR to the production build of the installed previous SDK, built
with Vite's default base. Set PAIR_DIR to the production build of the
candidate under /http/. Install both from local tarballs in separate
directories. Keep the same transport on both sides of the comparison.
The summaries label these two routes portable and http, even when both
use Brotli. PROFILE=1 now records stages after the shell, the first invoice
and each group. They include RSS growth in MiB, the latest printer's
linear capacity in bytes and CDP heap statistics. These measures overlap.
Diagnostic instrumentation holds a reference to the most recent Wasm
memory and must stay off during timed and memory release tests.

For an independent cold HTML check, use the same installed packages and
the 1,000-case directory. The harness serves the unpacked files directly
over loopback with no additional HTTP compression. Each case gets a
fresh browser, a 50 Mbit/s download limit and zero added latency. The
script takes inputs 7 and 38 in each of ten families, alternates the
first build, and checks all output bytes against the saved PDFs.

```sh
node first-export.mjs "$BASE" "$PKG" "$CASES" > results/first-export.jsonl
```

To check guest retirement run sdks/wasm/tests/compact-memory.mjs from
the repository root with the installed modular SDK directory. Copy
sdks/wasm/tests/browser-memory.mjs into a fresh Vite consumer subdirectory
and run with PRESSJET_TEST_BROWSER pointing to Chrome. The release test
checks that the second batch produces the same output with no extra
requests. The returned capacity is independent of the OS RSS counters.

Set SWAP_FRAMES=1 with WARM_PAIR=1 to repeat the same-tab test with the
candidate in the top-level page and the previous build in the iframe.
Both runs keep the output order [previous, candidate]. Use equal sample
counts in each placement to avoid favoring one frame.

### First-use compilation in Chrome

Run a diagnostic pair separately from uninstrumented timing measurements.
Use the same transport on both sides, with the candidate built for the
`/http/` base as in the paired benchmark.

```sh
node --test v8-trace.test.mjs
PROFILE=1 TRACE_WASM=1 HTTP_PAIR=1 BASE_DIR=dist-oldbr PAIR_DIR=dist-br \
  ROUNDS=2 REPS=1 OUT=results/compilation node run.mjs
```

In each line of `runs.jsonl`, `profile.compilation` reports V8 lazy and
baseline compilation counts, total and largest baseline function bodies
in bytes, elapsed milliseconds and baseline thread time in milliseconds.
The baseline intervals nest inside lazy compilation. Adding them double
counts time. The thread metric excludes time spent off CPU. This trace
uses Chrome 159 on Linux with detailed V8 events and thread durations.
Other versions or platforms may omit those fields. Missing data fails the
diagnostic. The timer includes the first invoice and ends before warm
renders. Tracing adds overhead and is disabled by default.
The top-tier counters include only completed optimization events in the
trace window. These can run on multiple threads concurrently. Their sum
is a CPU cost and can exceed the first PDF's elapsed time.
