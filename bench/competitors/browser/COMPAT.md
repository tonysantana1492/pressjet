# Browser SDK print comparison

Run after npm ci in this directory with Chrome 159.0.8154.58, Poppler
pdftotext, NumPy 2.3.5 and pypdfium2 5.13.0. Start with an empty output folder.

```sh
PRESSJET_TEST_BROWSER=/usr/bin/google-chrome node compat-scale.mjs ../../../target/browser-build/browser-edit /tmp/print-pairs
python3 compat-score.py /tmp/print-pairs compat-baseline.json
```

The benchmark renders the same HTML with print backgrounds and CSS page
sizes in Chrome and the browser SDK under Node. Ten synthetic families
vary content length, font size, paper, margins and padding over 100 samples
each. The baseline records 1,000/1,000 within 1% word difference and one
page, 1,000 exact page counts, and 0.93903 mean visual similarity. Tall
single rows improved from 0.61836 to 0.94816 and recovered all five
page-count differences. The HTML compiler now preserves block flow when
adjacent cell children have adjoining margins. This keeps vertical
alignment from adding the two margins together for every paragraph.
These are controlled cases, not a sample of production templates.

Text uses NFKC word counts and the larger of missing or extra counts
relative to Chrome. Poppler layout mode separates neighboring cells that
PDFium text extraction sometimes joins. The visual score averages local
8x8 grayscale SSIM at 36 dpi across corresponding pages, with unmatched
pages scored zero, then averages documents equally. White space contributes
to this score. It cannot establish pixel equality. The optional baseline
argument rejects decreases per family. Review individual scores.json entries
and PDFs before updating it. The native Chromium gate remains separate.

To compare an earlier combined browser package with the unified API on
the same machine, run the following commands from this directory. Set
OLD and NEW to the corresponding package directories. The edit benchmark
requires the existing benchmark PDFs in results/edit and results/final.

```sh
node compat-replay.mjs "$OLD" "$NEW" /tmp/print-pairs
UNIFIED=1 PREVIOUS_EDITOR="$OLD" ROUNDS=7 MODES=short,long,fill,layout,varied node edit-memory.mjs "$NEW"
```

Replay alternates the first renderer and rejects any byte change from
the saved PressJet PDFs. For an intentional layout correction, pass a fourth
argument with the earlier render directory after checking both sets against
Chromium. Replay verifies identical HTML inputs and checks each build
against its own saved PDFs. The Linux editor test launches fresh browsers,
records the first edit including imports, then takes the median of 30 warm
operations. It records the sampled change in renderer RSS relative to the
preloaded input. See results/edit/unified.json. For a fair comparison,
avoid other workloads during timing. Warm timings and browser memory
can vary with compilation, process scheduling and garbage collection.

## Local unified SDK trial on 2026-12-21

Node 24.22.1 produced 1,000 byte-identical PDFs across the previous combined
build and the unified API. Median latency was 4.33 vs 4.45 ms and p95 was
16.74 vs 16.90 ms. This measures in-process rendering, excluding HTTP.

Chrome 159.0.8154.58 medians over seven fresh sessions per path and case.
Each pair shows previous direct editPdf followed by the new open/save path.
Memory is incremental sampled peak RSS in MiB, not total application memory.

| Workload | Cold ms | Warm ms | RSS delta MiB | PDF bytes in both |
| --- | --- | --- | --- | --- |
| Small stamp | 69.1 / 63.0 | 0.95 / 0.80 | 13.00 / 13.71 | 2726 |
| Long document | 72.8 / 69.8 | 2.00 / 2.15 | 13.37 / 13.63 | 42535 |
| Fill | 59.8 / 61.6 | 0.60 / 0.60 | 11.91 / 11.86 | 3762 |
| Repeated rich stamp | 180.6 / 202.9 | 1.90 / 1.90 | 55.52 / 56.17 | 7764 |
| Varying rich stamp | 201.7 / 179.4 | 3.60 / 2.50 | 64.42 / 66.18 | 8094 |

The unified path adds a source snapshot and a lazy host import. Use
the direct edit API to avoid that overhead. These single-machine trials
do not establish performance equivalence. The new tarball is 8,826,357
bytes compared with 8,800,020 previously. Installed files total 9,411,955
bytes. The common dictionary download fell from 854,897 to 60,846 bytes.
Both packs together cost 878,869 bytes when both are used.

## Follow-up build

The same one-install package now totals 8,798,396 bytes compressed and
9,381,456 bytes installed. The build before the unified API used 8,800,020
and 9,381,943 bytes respectively. The combined print and edit WASM assets
are 3,908,992 and 1,140,488 bytes compressed. English, Spanish, Portuguese,
French and Italian share a 58,673-byte dictionary.

The updated compiler preserves adjacent paragraph margins in table cells.
All 100 tall-row cases changed and the other 900 cases remained identical.
Run the compatibility checks above before updating either replay directory.

```text
previous { pairs: 1000, median: 4.92584550000015, p95: 18.763490999999703 }
unified { pairs: 1000, median: 4.790298999999322, p95: 18.954319000000396 }
```

### Chrome open and save

Use UNIFIED=1 and ROUNDS=7 in the editor benchmark. Each pair
shows the previous direct editor followed by the new API in the same run.
The two runs have independent controls. Cold includes module imports.
Memory is sampled incremental renderer RSS relative to the preloaded
source. This is process memory and includes garbage collection noise.

| Case | Cold ms | Warm ms | RSS delta MiB | Output bytes |
| --- | --- | --- | --- | --- |
| short | 65.00 / 67.40 | 1.00 / 0.90 | 13.95 / 13.84 | 2726 |
| long | 69.70 / 69.50 | 2.30 / 2.30 | 13.18 / 14.19 | 42535 |
| fill | 60.60 / 71.40 | 0.70 / 0.75 | 11.38 / 12.00 | 3762 |
| layout | 195.80 / 178.10 | 2.25 / 1.80 | 55.69 / 56.29 | 7764 |
| varied | 222.60 / 188.00 | 4.00 / 2.85 | 63.16 / 63.38 | 8094 |

### Chrome one-shot edit

Use UNIFIED=direct and ROUNDS=5 in the editor benchmark. Each pair
shows the previous direct editor followed by the new API in the same run.
The two runs have independent controls. Cold includes module imports.
Memory is sampled incremental renderer RSS relative to the preloaded
source. This is process memory and includes garbage collection noise.

| Case | Cold ms | Warm ms | RSS delta MiB | Output bytes |
| --- | --- | --- | --- | --- |
| short | 70.30 / 62.10 | 0.80 / 0.70 | 13.05 / 14.77 | 2726 |
| long | 73.70 / 73.90 | 2.50 / 2.25 | 12.04 / 12.60 | 42535 |
| fill | 58.00 / 56.80 | 0.55 / 0.60 | 11.25 / 11.67 | 3762 |
| layout | 176.80 / 169.60 | 1.70 / 1.55 | 56.09 / 55.96 | 7764 |
| varied | 197.90 / 188.70 | 2.35 / 3.30 | 67.32 / 64.73 | 8094 |

## Editor startup comparison

For the combined package, compare the same public API on both sides.
OLD points to the package before the parallel loader and NEW to the
new package, both installed from npm tarballs. The test machine used
Chrome 159.0.8154.58 and Node 24.22.1 on Linux, with CPUs 4–7 for
the timed runs. These are local measurements under variable system load.
The input PDF is already in memory. The cold measurement starts before
import, includes download from a loopback server and ends after the first
save. Start measures time until the editor WASM request begins. Warm is
the median of 30 subsequent edits. RSS is the sampled increase in renderer
memory during all 31 edits. It includes compilation and GC. Each column
reports medians across nine fresh sessions per build and case, old / new.

```sh
SAME_API=1 UNIFIED=1 PREVIOUS_EDITOR="$OLD" ROUNDS=9 MODES=short,long,fill,layout,varied \
  taskset -c 4-7 node edit-memory.mjs "$NEW"
node edit-parity.mjs "$OLD" "$NEW"
node --expose-gc edit-snapshots.mjs "$OLD" "$NEW" results/final/chrome-long.pdf
```

| Workload | Start ms | Cold ms | Warm ms | RSS delta MiB |
| --- | --- | --- | --- | --- |
| short | 18.10 / 14.80 | 65.90 / 72.10 | 1.30 / 1.30 | 11.42 / 11.09 |
| long | 17.50 / 12.30 | 68.80 / 66.10 | 2.75 / 2.95 | 12.18 / 12.17 |
| fill | 18.70 / 14.30 | 73.90 / 69.00 | 1.20 / 1.10 | 10.27 / 10.31 |
| layout | 15.80 / 13.50 | 226.40 / 212.30 | 2.20 / 2.00 | 54.14 / 55.05 |
| varied | 16.40 / 11.20 | 247.90 / 222.70 | 4.50 / 4.25 | 62.35 / 62.93 |
| all | 17.80 / 13.60 | 86.60 / 84.80 | 2.20 / 2.00 | 12.27 / 12.26 |

Thirty-two simultaneous Node handles on the same unchanged 46,044-byte
input retained 1,473,408 bytes of additional ArrayBuffer storage before
and 46,044 bytes after. This measures just the source data in isolated Node
processes. Distinct buffers, small files and browsers still get individual
copies. The browser trial with a JS equality loop increased the long-file
RSS median from 13.79 to 17.09 MiB, so only Node's native comparison
is used. Both edit paths reproduced all 35 reference files byte for byte.

All 1,000 HTML replay outputs matched the prior build. The two medians
were 6.36 and 6.51 ms, with p95 of 21.78 and 21.64 ms. The combined
archive fell from 8,798,396 to 8,797,862 bytes. Installed size fell from
9,381,456 to 9,380,343 bytes. The JS entry grew from 1,812 to 3,526 bytes
so the editor host and binary can start together. No WASM is requested
by import alone.

### Repeat measurements

An intermediate build showed slower short and varied stamps. To check the
final build with parallel printer initialization, repeating these cases
with MODES=varied,short and ROUNDS=11 gave 20 sessions per build and
case when pooled with the initial nine. Both runs are included below.
Keep the balanced 90-session summary above for the overall comparison.

| Workload | Start ms | Cold ms | Warm ms | RSS delta MiB |
| --- | --- | --- | --- | --- |
| short | 18.15 / 14.45 | 65.70 / 63.55 | 1.17 / 1.10 | 10.97 / 11.34 |
| varied | 17.00 / 12.95 | 248.95 / 207.80 | 4.50 / 3.93 | 62.25 / 62.90 |

## Browser reactor I/O comparison

These measurements compare the smaller reactor host with the previous
parallel loader on the same machine. Both packages used the same WASM
binaries, fonts and test inputs. Run the SAME_API benchmark above on
Chrome 159.0.8154.58 on Linux, pinned to CPUs 4–7. Each pair is previous
/ new, including imports for the first save. Peak memory is sampled
renderer RSS minus the baseline with the input already loaded. Small
differences can be due to scheduling, garbage collection and compilation.

### First round

| Workload | Cold ms | Warm ms | Peak delta MiB |
| --- | --- | --- | --- |
| short | 54.90 / 53.60 | 0.90 / 0.90 | 11.32 / 10.84 |
| long | 63.40 / 59.80 | 2.85 / 2.30 | 12.17 / 11.64 |
| fill | 56.90 / 52.30 | 0.70 / 0.70 | 10.16 / 10.30 |
| layout | 173.10 / 183.90 | 1.60 / 1.70 | 54.67 / 53.94 |
| varied | 189.70 / 199.70 | 3.40 / 3.85 | 63.09 / 64.23 |
| all | 71.00 / 71.30 | 1.60 / 1.70 | 12.22 / 11.74 |

### Long inputs and rich stamps

Because the first run showed different results for repeated and varying
stamps, we repeated these two workloads and long documents with
MODES=varied,layout,long and ROUNDS=11. Pooled with the initial nine
rounds this gives 20 sessions per version and workload.

| Workload | Cold ms | Warm ms | Peak delta MiB |
| --- | --- | --- | --- |
| long | 61.85 / 59.40 | 2.25 / 2.20 | 12.19 / 11.88 |
| layout | 176.55 / 177.20 | 1.60 / 1.60 | 54.61 / 54.63 |
| varied | 180.15 / 175.50 | 3.20 / 3.10 | 62.68 / 62.35 |

The additional warm-only check alternates both versions in one tab.
It compares all output bytes on each call. The first 20 pairs per case
warm up both engines, followed by 100 measured pairs. In that run the
median for long edits went from 1.8 to 1.9 ms with unchanged p95 of
2.1 ms. This result and the fresh-session results above do not establish
a consistent speedup for long edits.

```sh
taskset -c 4-7 node edit-paired.mjs "$OLD" "$NEW"
```

Across three replays every one of the 1,000 synthetic HTML inputs
produced identical PDF bytes in both versions. The median render times
in ms were 5.64 / 5.71, 5.79 / 5.76 and 5.11 / 5.12. This is close
to parity. The tarball shrank from 8,797,862 to 8,792,845 bytes. Installed
files fell from 9,380,343 to 9,353,493 bytes.

Reproduce the paired warm run from this directory with
`taskset -c 4-7 node edit-paired.mjs "$OLD" "$NEW"`. Tests of a separate
Binaryen -O3 printer build gave 6.16 vs 6.12 ms for a 1,000-input replay
while gzip level 9 grew by 29,426 bytes. The measured npm build retains
the original WASM binary.
