# Browser rendering research and implementation plan

This is a proposed experiment sequence. Keep a single npm install, full offline
operation after local assets are available, existing public APIs and the same
font embedding restrictions. Keep editor-only users independent of the printer.
No customer-specific routes or benchmark-specific rendering paths.

## What informs the experiments

- [Jangda et al., USENIX ATC 2019](https://www.usenix.org/system/files/atc19-jangda.pdf)
  studied instruction and memory costs of Wasm versus native code. Measure
  PressJet in both runtimes with identical input before attributing a gap to
  Wasm. Historical SPEC results do not predict a PDF workload.
- [Wasm-R3, 2024](https://arxiv.org/abs/2409.00708) motivates replaying real
  host interactions. Capture font requests, input sizes, output copies and
  module loads from the React app. Replay synthetic input locally without
  persisting user content. Compare replay to end-to-end timings.
- [Cabrera Arteaga et al.](https://www.diva-portal.org/smash/get/diva2%3A1463635/ATTACHMENT01.pdf)
  found modest median instruction savings with bytecode superoptimization.
  Rank experiments by measured transferred bytes. Instruction counts cannot
  predict compression. The prior local O3 experiment in [COMPAT](COMPAT.md)
  increased gzip size without a clear speed benefit.
- [V8's caching analysis](https://v8.dev/blog/wasm-code-caching) motivates
  tracing cache hits. The existing loader already streams compilation and
  overlaps JS import. Test whether a real HTTP response benefits repeat
  visits compared with the synthetic Response in browser/web.js.
- [Emscripten's splitting experiments](https://emscripten.org/docs/optimizing/Module-Splitting.html)
  demonstrate profiling and the hazards of asynchronous loading. PressJet
  uses Rust/WASI. Prefer explicit async boundaries before synchronous layout.
- [Kalibera and Jones](https://kar.kent.ac.uk/33611/45/p63-kaliber.pdf)
  motivate independent launches and measuring variation at each level.
  [Wang et al.](https://ece.uwaterloo.ca/~z70wang/publications/msssim.pdf)
  motivate checking multiple visual scales. Keep the original SSIM series
  unchanged so the target remains comparable.

## Experiments in order

1. **Attribute the cost.** Instrument a profiling build with phase timings
   for fetch, inflate, compile, instantiation, React serialization, HTML/CSS,
   font resolution and shaping, table layout, pagination, subsetting, PDF
   writing and output copies. Record overlapping intervals on a timeline.
   Use an uninstrumented build for decisions. Compare identical HTML and
   fonts in Chrome, native in-process and native HTTP separately. Include
   cold navigation, repeat navigation and warm exports. Measure 10/50/200
   Mbit/s and loopback, with controlled RTT, then a real midrange phone,
   Firefox and WebKit. Record main-thread long tasks. No mobile claim from
   desktop emulation.
2. **Reduce the first transfer.** Test raw Wasm served with HTTP Brotli
   and application/wasm against the portable gzip asset. Count cache misses,
   transferred JS, fonts, dictionaries and fallback downloads through first
   valid PDF. Preserve zero-config static hosting. Avoid shipping duplicate
   engines to achieve a smaller first request. Generate a symbolized twin,
   map retained functions and data to dependencies, then measure marginal
   compressed savings with feature ablations. Profile invoice, report,
   multilingual, image and long-table paths. Prototype deferring only the
   largest proven cold dependencies such as uncommon image codecs, with
   explicit asset discovery and exact fallback. Exercise mixed scripts,
   late CSS URLs and corrupted assets. Reject double rendering, silently
   missing glyphs or a larger common path. Report cumulative bytes after
   all cases and installed size.
3. **Reduce peak memory.** Sample renderer RSS relative to the same shell,
   JS heap, linear-memory high-water mark, live allocations by phase and
   retained buffers after 100 alternating large and small jobs. These
   metrics overlap. Do not sum them. Identify which allocations coexist at
   the peak. Test dropping source buffers after parsing, then reusing bounded
   scratch storage, then releasing page data after the last pagination
   dependency. Measure each independently. Include workers in memory
   accounting. Check output ownership after a second render and recovery
   from failures. Avoid forcing GC in timed runs.
4. **Accelerate measured hot paths.** First isolate React overhead by replaying
   its exact markup. Compare fixed-coordinate layouts separately from HTML
   with automatic pagination. If repeated cell shaping dominates, test
   per-document bounded reuse keyed by actual font, features, direction,
   language, text and spacing. Include width and wrapping inputs for line
   layout. Test unique rows, RTL, ligatures and changed fonts. If writing
   dominates, profile copies and streaming compression before changing it.
   Select one change at a time using the speed bound below.
5. **Improve visual fidelity separately.** The [1,000-case baseline](compat-baseline.json)
   gives invoice 0.78985 and ledger 0.84131. Both use the same table generator.
   Their combined maximum gain is 0.036884 in the equal-family mean,
   leaving 0.004086 to reach 0.98 even at perfect scores. Compare first
   differing column widths, row heights, baselines, borders and page breaks
   with Chromium. Reduce each discrepancy to a failing HTML test before
   editing shared layout. Next inspect labels, forms and tall rows. Preserve
   smart pagination and score Chromium mode separately. Add held-out
   templates with different table structures, scripts, signatures and images.

## Measured baseline and engineering budgets

[Summary](browser-study.json) and [25 launches](browser-study.jsonl), December
21, 2026. Follow the [benchmark instructions](README.md) with the local
0.2.3 archive SHA-256
`4a0b9e4f82b63d7f15620625039bd38552f71caf3fa6d78b88880caaf8b04fc3`.
Verified its extracted contents against the benchmark input. Chrome
159.0.8154.58, Linux, Node 24.22.1, Vite production, loopback, 5 launches
per library and 20 warm samples per workload. Cold includes the first
invoice. Memory covers all four workloads. The benchmark uses predefined
page groups. jsPDF and pdf-lib draw at fixed coordinates. No claim about
automatic pagination follows from the timing comparison.

| Library | First bytes | Cold ms | Added RSS MiB | Invoice ms | Report ms | Table ms | 12 pages ms |
|---|---:|---:|---:|---:|---:|---:|---:|
| PressJet | 4121544 | 230.9 | 106.60 | 13.10 | 25.30 | 43.65 | 76.00 |
| React PDF | 546551 | 178.3 | 170.84 | 13.10 | 36.05 | 83.85 | 186.50 |
| pdf-lib | 581790 | 141.0 | 143.66 | 17.75 | 24.50 | 41.35 | 81.30 |
| jsPDF | 279227 | 66.8 | 138.64 | 8.65 | 10.90 | 15.70 | 23.85 |
| pdfmake | 433123 | 141.6 | 181.64 | 25.30 | 31.00 | 46.30 | 92.65 |

All engines retained 3,926 words in the four first-round outputs. PressJet
had the largest blurred grayscale distance from Chrome (8.06%). This metric
is separate from the 1,000-document SSIM evaluation.

- **Bytes.** For a strict 2,000,000-byte first invoice, the measured
  241,310 non-engine bytes leave under 1,758,690 for Wasm. The printer
  transferred 3,880,234 bytes. Inflating engine.wasm.pjz with Node gunzipSync
  and applying brotliCompressSync at default quality 11 produced 2,874,142
  bytes from 10,456,018. With unchanged overhead the estimated total is
  3,115,452. Another 38.8% of that Brotli engine must go. This compression
  test is not a measured browser startup. The raw code and data sections
  are 8,194,229 and 2,245,599 bytes. Profile both before committing to a split.
- **Cold.** Require median first invoice below 100 ms on loopback with
  cleared caches, no prefetch. The transfer floor in seconds is 8B/R for
  bytes B and bits per second R. At 50 Mbit/s even 2 MB requires 320 ms
  before latency and remaining CPU work. Report real first-visit and cached
  times separately. Measure the critical path without adding overlapping
  fetch and compilation durations twice.
- **Memory.** Below 60 MiB median incremental peak requires saving over
  46.6 MiB at the observed peak. Dropping one raw Wasm-sized buffer could
  save at most about 10 MiB if fully resident then. Track total RSS too.
- **Speed.** Amdahl's bound is S = 1 / (1 - f + f/s), with f the share of
  elapsed time affected and s its local speedup. Matching 23.85 ms from
  76 ms requires removing 68.6% of elapsed time. Even a 4x local speedup
  must cover about 91.5% of runtime. Recompute after each stage. Treat
  jsPDF as a reference for fixed layouts and benchmark HTML separately.

## Release decisions

Run paired old/new builds in rotating order on the same host. Start with
20 independent launch pairs and 30 warm samples per case. Bootstrap by
launch pair, preserving within-launch samples. Report p50, p95 and 95%
intervals for ratios per workload. Require an improvement in the target
metric and no observed regression in other medians or p95, with upper
confidence bounds below 1.03 for time and memory ratios. This proposed
precision threshold is not a permitted slowdown. Repeat inconclusive
experiments independently before adoption. Report failures and timeouts.

For packaging and performance changes require byte-identical deterministic
outputs, text and page checks for every case, no extra requests for editor
operations, clean npm installation and offline asset tests. For intentional
layout corrections require reviewed diffs, exact page counts and at most
1% word error per synthetic case, no SSIM decline per family and no new
clipping, misplaced controls or lost signatures. Target mean SSIM at least
0.98 on the existing suite. Inspect worst cases and content crops at higher
resolution. Recheck native performance for shared changes. Keep each
experiment separately reversible and retain the previous implementation
when a gate fails.

## First size experiment

The [instrumentation commands](README.md#printer-instrumentation-and-http-deployment-comparison)
measure the packed printer in isolation and in a Vite app. The [module
report](printer-size.json) shows 7,593 defined functions. The largest body
accounts for 71,606 bytes. No single function can meet the transfer budget.
In the first diagnostic Chrome session the portable compileStreaming interval
was 75.7 ms, instantiation 1.5 ms and the first JSPI call 98 ms including
font loading. This single trace identifies phases for further study only.

Binaryen 120 trials used the existing optimized module as input, with
--all-features. Node 24.22.1 gzipSync level 9 was applied uniformly. These
compressed sizes are for screening, before release compression.

| Additional passes | Raw bytes | gzip bytes |
|---|---:|---:|
| None | 10,456,018 | 4,111,120 |
| --reorder-functions --reorder-locals | 10,414,975 | 4,199,639 |
| --code-folding --merge-similar-functions --vacuum | 10,407,731 | 4,116,447 |
| -Oz --merge-similar-functions --vacuum | 9,969,297 | 4,133,071 |

Rejected all three variants. The optional Vite production plugin changes
transport only. The engine emitted by Vite and the decompressed npm asset
have the same SHA-256. The 1,000-case SDK replay on Node matched saved
PressJet PDFs byte for byte. The functional suite covered a clean offline
npm install, form filling, the editor, React, a worker, retry after a 503
and asset reuse. The HTTP build was checked for relative and nested bases.
The test artifact is the local combined package with SHA-256
`d54857f11f5a81edb8124d0c6f3bab856a5180a3a296e9fe9c716bd946ef4606`.

### Transport measurements

Chrome 159.0.8154.58, local Linux, Vite 8.4.5 and Node 24.22.1. The first
20 pairs used CPUs 4–7 and 30 timed calls per case per launch. Some
verification work ran on a separate CPU during the test. Interpretation
is limited by timing variation. Median warm times and cold first invoices
are in milliseconds. Memory is sampled incremental renderer RSS across
the suite. The baseline and variant both used HTTP Brotli when smaller.

| Measurement | Portable | HTTP |
|---|---:|---:|
| Printer bytes | 3,880,234 | 2,874,142 |
| First invoice bytes including font and JS | 4,121,544 | 3,115,502 |
| Median peak delta MiB | 98.61 | 93.67 |
| Cold p50 | 269.65 | 279.20 |
| Cold p95 | 326.10 | 510.60 |
| Invoice p50 | 12.00 | 12.40 |
| Report p50 | 22.50 | 22.35 |
| Table p50 | 51.25 | 52.35 |
| Twelve pages p50 | 125.00 | 130.00 |

The 95% bootstrap intervals for latency ratios crossed 1.0. The
non-regression gate did not pass. Keep the portable route as the default.
The optional path needs a Brotli-enabled host. On a separate exploratory
run with five pairs at 50 Mbit/s and zero added latency, first-invoice
median fell from 975.9 to 876.6 ms. Each HTTP run beat its paired baseline.
This is a simulated connection. The memory difference did not replicate
there (117.3 vs 119.5 MiB). Package size increased 1,821 bytes to 8,794,666
packed. Installed size grew from 9,353,493 to 9,356,292 bytes. No new
runtime dependency was added. The full 2 MB transfer goal remains open.

A second local run with 10 launch pairs, no CPU pinning and two timed
calls per case again observed higher cold times. The median rose from
233.4 to 263.5 ms and the nearest-rank p95 from 281.4 to 508.2 ms.
With ten launches this p95 is the maximum. The [paired summaries](http-results.json)
include all three runs. The final plugin build emitted byte-identical
production assets to the first paired build. Treat HTTP delivery as
experimental until cold latency is resolved.

## Modular printer experiment

The split is a build-time option. A single archive contains the core,
deferred functions, editor, fonts and dictionaries. The package grew from
8,794,666 to 8,869,471 bytes packed (0.85%) and 9,356,292 to 9,421,707
bytes installed. The test archive used gzip level 9 for the outer tar
and Zopfli for the individual engines. Archive SHA-256 is
`6aa94b933911fa4a1a7eb401b3d9583ccca2c4911633201d8b569037289c5617`.
The core is 4,917,091 bytes decoded versus 10,456,018 before splitting.
The deferred module is 5,603,156 bytes decoded. The extra code includes
the interface between modules. The final build uses one placeholder
import instead of 2,282. The original printer remains the default.

These paired tests used Chrome 159 on Linux. Each row compares the
unsplit portable baseline and a modular candidate under the same server
settings. The host applied HTTP Brotli when smaller, even for .pjz files.
The portable loader consumes a gzip asset independent of server support.
The plugin serves the primary module directly with HTTP Brotli. It requires
a suitably configured host. Compare within each row as CPU load varied.

| Route | Launch pairs | First invoice bytes | Cold median ms | Incremental RSS MiB |
|---|---:|---:|---:|---:|
| Portable, loopback | 20 | 4,121,544 / 2,254,347 | 358.25 / 285.50 | 105.92 / 92.02 |
| Plugin, loopback | 10 | 4,121,544 / 1,779,042 | 240.15 / 224.30 | 107.77 / 89.07 |
| Portable, simulated 50 Mbit/s | 5 | 4,121,544 / 2,254,347 | 975.80 / 602.20 | 118.91 / 102.56 |
| Plugin, simulated 50 Mbit/s | 5 | 4,121,544 / 1,779,042 | 970.70 / 548.90 | 120.96 / 98.71 |

Local cold median intervals for the time ratios crossed 1. Each of the
ten bandwidth-limited pairs favored modular loading. These were desktop
tests with zero additional network latency. The first invoice includes
JS and one font. No additional assets were fetched by the report, table
or 12-page workload. Other inputs can trigger a second module transfer
of 1,935,263 bytes on this host, plus a retry of the first extended job.
The combined printer transfers 3,948,021 bytes with the portable loader
if both parts are required, versus 3,880,234 for the unsplit engine.
This excludes fonts, adapter code and editor assets.

The [full results](modular-results.json) label the baseline portable and
the candidate http. The gzip and limited runs use the modular portable
loader. The br and limitedbr runs use the modular Vite plugin. Each pair
of warm statistics lists the original then the modular portable printer.

The initial independent-session measurements showed mixed warm latency
including a report median increase from 46.1 to 52.1 ms for portable
delivery. The proposed 3% uncertainty gate failed. A separate same-tab
check alternated the two builds with 10 warmups and 50 measured pairs per
case. All PDF bytes matched. Invoice, report, table and long medians in
ms were 5.70/5.50, 12.65/12.40, 30.35/30.35 and 78.15/75.80. Invoice p95
increased from 15.4 to 19.8 ms. An independent invoice-only repeat with
300 pairs yielded 3.5/3.5 ms median and 6.0/5.4 ms p95. These measurements
do not establish a universal warm speedup or rule out a regression.

The shared-instance and fresh-instance replays matched all 1,000 stored
PressJet PDFs. Fresh instances required only the core for 800 inputs.
The other 200 loaded the extension including 100 flex, 67 form, 30
sections and 3 grid documents. These synthetic families are equally
weighted. Production usage may differ. The 21 public fixtures matched the
full engine. Failure tests covered a 503, invalid extension bytes, later
recovery, concurrent calls and disabled JSPI. The modular build stays
opt-in pending stronger warm timing evidence and wider workload coverage.

## Modular coverage and memory follow-up

The [measurements](modular-coverage-results.json) compare the first split
archive with the revised one. Each test uses the same distribution method
for both packages. In the summary fields portable means previous and http
means revised. Chrome 159 on Linux ran ten pairs per local transport and
five pairs for the simulated 50 Mbit/s Vite comparison.

| Metric | Previous | Revised |
|---|---:|---:|
| npm bytes | 8,869,471 | 8,868,873 |
| Installed bytes | 9,421,707 | 9,423,341 |
| Core-only synthetic inputs | 800 | 1,000 |
| First invoice bytes, portable | 2,254,306 | 2,257,126 |
| First invoice bytes, Vite Brotli | 1,779,001 | 1,782,137 |
| Local cold median ms, portable | 175.55 | 176.05 |
| Local cold median ms, Vite Brotli | 191.75 | 195.95 |
| Cold median ms, Vite Brotli at 50 Mbit/s | 572.1 | 532.5 |
| Incremental RSS MiB, portable | 94.58 | 92.57 |
| Incremental RSS MiB, Vite Brotli | 90.79 | 89.89 |

The training pass now covers variable widths, wrapping flex and grid lists,
controls and section breaks at multiple font sizes. All 1,000 fresh-instance
outputs matched saved PDFs. This corpus informed the workload categories
and does not establish production coverage. The separate inline-image test
still exercises the extension. A direct HTML test of two examples per
family at 50 Mbit/s improved 16 of 20 first exports, with a median of
662.7 vs 632.1 ms. The four previously extended jobs dropped from 4,398,484
to 2,458,988 transferred bytes and from 1,038.95 to 766.60 ms median.
The Node shared-instance replay also matched 1,000 saved outputs with
4.88 vs 4.83 ms median. The 21 public cases matched the full engine.

The serial queue no longer holds the previous PDF as its completion
value. The optional releaseMemory method drops a guest between jobs.
A 12-page Chrome test dropped an instance with 16,384,000 bytes of
linear capacity, then reproduced its PDF without a network request.
This does not imply a corresponding RSS reduction. Neither local
startup nor peak memory met the 100 ms and 60 MiB targets. Intervals
remain too wide for the strict non-regression gate. Keep the split
configuration experimental.

Warm comparison pooled two sessions of 50 and 70 pairs with the previous
build in the main frame and one 120-pair session with the frames reversed.
The four medians (previous/revised, ms) were 4.20/4.20 for invoice,
13.35/13.35 for report, 37.00/36.75 for table and 89.20/89.95 for 12 pages.
Corresponding p95 values were 10.4/9.7, 18.9/18.4, 61.5/61.5 and
158.3/150.5. Every timed pair returned matching bytes. Absolute timings
varied across launches. Pooling balances sample counts by frame placement
without removing system load variation.

## Owned Rust requests in the modular printer

The WASM entry point drops its input buffer after JSON parsing and releases
the HTML request after compilation. Normal prints transfer ownership to
the same layout path as the server. This allows in-place table conversion,
earlier reclamation of layout data and segmented JPEG output. Inspection
keeps its source map and borrowed layout. There is no new npm dependency.

Run the following from the repository root with the previous and candidate
modular packages installed in separate directories.

```sh
node bench/competitors/browser/linear-memory.mjs "$previous" "$candidate"
node sdks/wasm/tests/compact-memory.mjs "$candidate"
```

The first test compares complete results including diagnostics with a
fresh guest per input. The second guards the 1.9 MB request against a
14 MiB capacity budget and checks that the ignored comment has no effect
on PDF bytes. The older package needed 16.69 MiB, the candidate 12.50 MiB.
The 180-row and 420-row tables went from 12.94 to 11.75 MiB and from
20.13 to 17.44 MiB respectively.

Linear capacity includes the guest stack, static data and allocator space.
It is a high-water mark for the instance, not a measurement of live Rust
allocations. The Chrome harness samples the renderer RSS every 10 ms and
at render boundaries. It subtracts the loaded app shell from both the
peak through the first invoice and the peak over the complete sequence.
This includes browser allocations such as compiled code. A short peak
between samples can be missed.

The [paired results](rust-memory-results.json) use Chrome 159 on Linux.
Within each deployment, `portable` and `pressjet` identify the previous
package, `http` the candidate. The `isolated` series uses the portable
package after the exploratory jobs finished. The first portable run
overlapped a Binaryen experiment and was repeated. The `pooled` sample
combines the two local Vite runs. The `limitedbr` sample simulates 50 Mbit/s.
Only the two diagnostic pairs use instrumentation. On both, linear
capacity after 12 pages fell from 23.94 MiB to 19.31 MiB. The first WASM
call includes waiting for fonts. Neither diagnostic pair is in the timing
statistics.

The warm comparison alternates render order and verifies every PDF byte
outside the timer. It uses 50 pairs per frame placement. Chrome reported
a target crash during the first reversed-frame attempt with both builds
in the same tab. A complete retry succeeded. The cause is unknown.

Applying Binaryen 120 `-Oz` to the split core reduced the uncompressed
engine from 4,930,524 to 4,744,924 bytes. With plain gzip builds, the
median incremental RSS rose from 90.43 to 185.91 MiB across five launch
pairs. This exploratory test overlapped other work. The candidate keeps
the original split procedure and streaming compiler.

| Median | Previous | Candidate |
|---|---:|---:|
| Portable first PDF, 10 pairs | 220.85 ms | 208.10 ms |
| Vite first PDF, 20 pairs | 216.85 ms | 281.45 ms |
| Vite peak through first PDF | 48.98 MiB | 49.55 MiB |
| Vite peak through 12 pages | 91.17 MiB | 89.83 MiB |
| Portable peak through 12 pages | 93.94 MiB | 90.66 MiB |

The candidate fails the release gate. Both Vite runs had higher median
cold times, and portable cold p95 rose from 334.4 to 475.7 ms. With 100
warm pairs per case the 12-page median rose from 98.35 to 99.65 ms and
table p95 from 63.3 to 65.3 ms. Timing variability prevents a reliable
speedup claim. The package grew by 2,066 bytes. All 1,000 synthetic cases
matched the stored PDFs without loading the extension and all 21 public
fixtures matched the reference printer.

## V8 first-use compilation experiment

The [V8 measurements](v8-results.json) compare two compact printer builds
with the same split procedure, editor, fonts, dictionaries and Vite plugin.
The comparison baseline is the modular build before the owned Rust request
change. In the paired summaries `portable` identifies that baseline and
`http` identifies the tested Vite build. Both sides use HTTP Brotli.
`reference` uses the owned Rust build with standard flags and `candidate`
uses the owned build with the lower inlining threshold. Compare each with
its own paired baseline because system load varied across runs.

To reproduce the compiler experiments, substitute one of the following for
the compact printer build in [the build guide](../../../sdks/wasm/COMPACT.md).
Use separate output directories for each run. Continue with the same
Binaryen 120 passes, dictionary packs, split printer and single-package
installation. These settings are for benchmarking only.

```sh
# s
CARGO_PROFILE_RELEASE_OPT_LEVEL=s cargo build --locked --release \
  --target wasm32-wasip1 -p pressjet-wasm --features compact
# i
CARGO_TARGET_WASM32_WASIP1_RUSTFLAGS="-Cllvm-args=--inline-threshold=12" \
  cargo build --locked --release --target wasm32-wasip1 -p pressjet-wasm --features compact
```

| First invoice | Original | Size profile | Lower inlining |
|---|---:|---:|---:|
| Baseline functions compiled | 1,191 | 2,268 | 2,067 |
| Function body bytes | 1,882,631 | 1,362,173 | 1,616,442 |
| npm archive bytes | 8,868,873 | 8,352,608 | 8,552,830 |

The size profile triggered a 1,621,129-byte extension during the repeated
browser sequence. It also required the extension on one of 1,000 synthetic
cases. A second training run with varying session lengths produced the
same core hash. The lower inlining build completed all 1,000 with just the
core. Both builds preserved all saved PDF bytes and passed 21 public
fixtures, offline installation, React, worker, fallback and editor checks.

Ten paired launches of the lower inlining build reduced median first
invoice RSS from 49.09 to 40.79 MiB and transfer from 1,782,191 to
1,709,139 bytes. Median peak RSS over all jobs increased from 91.82 to
94.59 MiB. First export p50 moved from 245.65 to 261.40 ms and p95 from
340.8 to 444.9 ms. Across 60 warm pairs per case, balanced by frame
placement, invoice, report, table and 12-page medians increased by
13.9%, 9.5%, 10.6% and 11.9%. Both compiler experiments are rejected.
A separate ten-pair recheck with standard flags measured 215.70 versus
227.35 ms cold and 88.19 versus 88.06 MiB overall. This does not establish
recovery of the earlier Vite regression. The 60 MiB and 100 ms targets
remain open. These screening runs are insufficient to certify a release.

## Reusing HTML and table styles

The compiler can now reuse computed values before rebuilding the inherited
property map. A hit requires identical declaration storage and matching
parent values, font size and typography state. The source element for
line height and letter spacing is rebound in the current branch. List
hints, table presentation attributes and variable-dependent declarations
still take the full computation path. Hits consume the same logical style
budget as misses. No cache survives a document.

When translating styled blocks and table cells, the compiler can reuse up
to 64 native style maps from shared computed values. Both parent and child
inputs and the effective root font size must match. Each node receives its
own copy before alignment, spans, breaks, borders or other local changes.
Edge property keys are static strings. Layout, font selection, image
resolution, pagination and PDF serialization keep their existing behavior.

Run these checks from the repository root with the previously installed
and candidate SDK directories. The mixed cases compare complete PDFs and
diagnostics, including a document with more distinct styles than the cache
can hold.

```sh
cargo test --locked -p pressjet-html
node sdks/wasm/tests/style-reuse.mjs "$previous" "$candidate"
node bench/competitors/browser/linear-memory.mjs "$previous" "$candidate"
```

### Results for the owned-request baseline and the style cache

The [paired results](style-reuse-results.json) use the previous modular
printer with owned Rust requests as the baseline. Within each paired
summary, `portable` is the baseline and `http` is the candidate. Both
sides use the same delivery method. The Vite series combines two runs of
ten paired launches. The portable series uses ten paired launches.
Warm timings include 40 pairs in each frame placement and compare all
PDF bytes outside the timed call. The two diagnostic pairs run separately.

| Chrome warm render | Previous p50 | Candidate p50 | Previous p95 | Candidate p95 |
|---|---:|---:|---:|---:|
| Invoice | 9.15 ms | 8.55 ms | 23.9 ms | 20.7 ms |
| Report | 20.10 ms | 18.20 ms | 31.7 ms | 24.7 ms |
| Table | 46.75 ms | 38.45 ms | 76.1 ms | 73.3 ms |
| 12 pages | 97.95 ms | 82.35 ms | 162.5 ms | 136.6 ms |

All 1,000 synthetic cases matched the saved PDFs without loading the
extension. The 21 public fixtures and 15 mixed-style cases matched the
reference bytes and diagnostics. The offline npm install, editor, React,
worker, asset retries and non-JSPI tests passed. The npm archive grew
from 8,870,939 to 8,872,549 bytes. Linear capacity on the 1.9 MB input
fell from 12.50 to 12.25 MiB. The 420-row table used 17.44 MiB in both
builds. These are guest capacities, measured separately from Chrome RSS.

| Median | Previous | Candidate |
|---|---:|---:|
| Portable cold invoice | 211.45 ms | 183.10 ms |
| Vite cold invoice | 227.50 ms | 237.45 ms |
| Portable incremental peak | 92.99 MiB | 90.75 MiB |
| Vite incremental peak | 89.40 MiB | 88.56 MiB |

The Vite cold p95 increased from 341.3 to 393.9 ms. Both Vite batches
showed higher cold medians, with wide confidence intervals. The first
invoice triggered 1,197 baseline compilations versus 1,194 before, and
both guests reached 19.31 MiB after the 12-page document in the diagnostic
pairs. Reusing styles improved repeated work but did not materially
reduce the code needed for first use. The release gate remains open for
cold latency and peak RSS.

## Reducing first-print compilation in V8

The [first-use comparison](first-use-results.json) starts from the style
cache build above. A diagnostic build with function names identified
optional work inside large functions. Only the standard stripped release
builds are used for the paired browser measurements. Both SDKs use the
same Vite integration, font assets and module splitting procedure.

The HTML importer skips unused selectors, generated counters and legacy
table hints. It tokenizes shorthands only where their grammar requires
tokens. The WASM build keeps optional layout and painting routines behind
calls so V8 can leave them uncompiled until needed. These include columns,
page margin boxes, target references, verification stamps and Type 3
font output. The document identity is still cleared on every render.
These changes require no new application options or npm dependencies.

Use two installed SDK directories to exercise simple documents before and
after documents using optional features. Compare all output bytes and
diagnostics, including an unstamped invoice after a stamped one.

```sh
node sdks/wasm/tests/first-use.mjs "$previous" "$candidate"
node sdks/wasm/tests/style-reuse.mjs "$previous" "$candidate"
node --test bench/competitors/browser/v8-trace.test.mjs
```

The V8 trace counts function bodies compiled during the first invoice.
Body bytes are uncompressed WASM instructions and metadata for those
functions. They measure compilation work separately from transfer size,
generated machine code and resident memory. Traced launches are excluded
from the latency sample.

### First-use results

Chrome 159.0.8154.58 compiled 1,193 functions totaling 1,762,506
body bytes in both candidate traces, down from 1,197 functions and
1,892,557 bytes (6.9% fewer bytes). The largest function still exceeds
50 KiB. The uncompressed core shrank from 4,936,470 to 4,838,629 bytes.
The extension grew by 97,202 bytes. The single npm archive increased
by 35 bytes to 8,872,584 bytes. The installed package uses 9,428,783 bytes.

All 1,000 simulated cases matched their saved PDFs using the core alone.
The 21 public fixtures, 15 mixed styles and 11 optional-path comparisons
matched. The six linear memory probes were unchanged. The first HTML
stress test run exceeded its five-second limit under concurrent load.
All 257 HTML tests passed serially with the original limit, and all
925 engine tests passed including the opt-in font test.

| Warm Chrome render, 80 pairs | Previous p50 | Candidate p50 | Previous p95 | Candidate p95 |
|---|---:|---:|---:|---:|
| Invoice | 5.45 ms | 5.20 ms | 17.2 ms | 17.1 ms |
| Report | 10.55 ms | 10.60 ms | 13.4 ms | 13.3 ms |
| Table | 27.35 ms | 27.20 ms | 36.7 ms | 34.9 ms |
| 12 pages | 68.40 ms | 68.10 ms | 85.7 ms | 84.3 ms |

The two batches of ten Vite pairs used fresh Chrome launches on localhost.
The portable comparison used ten pairs. In the linked JSON, `portable`
and `http` within each metrics object identify the previous and candidate
build respectively, using the same transport on both sides. Memory figures
are medians of sampled renderer RSS peaks above the initial shell.

| Metric | Previous | Candidate |
|---|---:|---:|
| Vite first transfer | 1,784,825 B | 1,758,416 B |
| Vite cold p50 | 191.1 ms | 172.2 ms |
| Vite cold p95 | 246.6 ms | 238.3 ms |
| Vite cold invoice peak | 49.61 MiB | 48.33 MiB |
| Vite full session peak | 88.74 MiB | 89.60 MiB |
| Portable cold p50 | 180.1 ms | 180.8 ms |
| Portable cold p95 | 255.3 ms | 221.5 ms |
| Portable full session peak | 92.13 MiB | 93.90 MiB |

Vite cold medians decreased in both batches. The paired bootstrap 95%
interval for the pooled latency ratio spans 0.74–1.20, so this sample
cannot establish a repeatable recovery. The full session RSS ratio spans
0.985–1.034. In an isolated Node replay of 1,000 pairs the median moved
from 3.747 to 3.729 ms and p95 from 14.267 to 14.534 ms. The targets
of 100 ms cold and 60 MiB for the session remain open.
