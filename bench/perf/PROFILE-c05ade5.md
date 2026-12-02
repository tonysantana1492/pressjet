# Where time and memory go in release/beta-8 (c05ade5)

Profiled on 2026-12-02 at `1ab9188`, whose engine and HTML crates are the code of `c05ade5`
(see `README.md`, "The baseline"). Intel i7-1265U, one P-core (CPU 2), `pressjet-dev:1.100`,
perf 6.12. Reproduce with `bench/perf/profile.sh` (commands at the end).

## Decision: three stage shares differ from `00-design.md` §5 by more than 10 points

The rule in §7 ("Phase 3 starts only after the Phase 0 baseline confirms the stage shares in §5
within 10 points") is **not met**. The large native invoice matches §5; the text-heavy, HTML and
small-invoice workloads do not:

| workload | stage | §5 | measured | difference |
|---|---|---:|---:|---:|
| text-heavy (`report-240`) | glyph emission | 45 | 72.7 | **+27.7** |
| text-heavy (`report-240`) | shaping | 31 | 1.8 | **−29.2** |
| HTML (`html-invoice-500`) | `pressjet-html` | ~45 | 58.7 (61.1 with serializing its output) | **+13.7** |
| HTML (`invoice-logo-png`) | `pressjet-html` | ~45 | 43.7 | −1.3 |
| invoice, large (`invoice-1650`) | every stage | | | within 6.6 (table below) |
| invoice, small (`invoice-30`) | layout | 44 | 22.6 | **−21.4** (if §5's invoice is meant to cover one-page invoices) |

Proposed re-ranking of plans 02 and 03 (for the controller to decide):

1. **Glyph emission moves up, shaping moves down.** On text, krilla's per-glyph path
   (`Surface::draw_glyphs`: `CIDFont::font`, `fill_stroke_glyph_span`, `check_text_span_prop`,
   `FontContainer::add_glyph`) is 69 % of the render and krilla is 60 % of self time; shaping is
   1.8 %. Removing everything else would save at most 27 %, so the text-heavy target (−40 to −50 %)
   is out of reach without plan 03 Phase 3e. Proposal: run plan 03 Task 12 ("Measure, then decide")
   first in plan 03, and treat Task 13 (own page writer for the untagged profile) as the expected
   outcome rather than a fallback. Plan 02 Task 7 (painting reuses its glyph buffer) moves to the
   front of plan 02. Plan 03 Phase 3d (shaped-segment cache, ASCII fast path) and plan 02 Task 2
   (reuse the shaper) move to the end: shaping is 0–7 % on every case, so they can save at most that.
2. **Deflate needs a task.** Compression is 4–21 % of the render (13.5 % text-heavy, 16.5 % one-page
   invoice, 21.4 % invoice with a PNG logo) and no task in 02 or 03 targets it. On the logo case,
   14.3 points of it are inside `tree::build`: the PNG is decoded and recompressed on every render,
   which plan 02 Task 8 (decoded images cached per process) addresses; the remaining 7 points (and
   all of the text case) are content and font streams. Proposal: add a plan 02 task that measures
   krilla's compression level against output size and keeps the level only if a lower one costs
   less than a set size budget (bytes change, so it is a `visual` task).
3. **The HTML front end and the allocator move up.** `pressjet_html::compile` is 44–59 % of an HTML
   render; malloc/free (with callees) is 24–31 % of it. Plan 03 Phase 3c and plan 02 Tasks 10–12
   rank ahead of Phase 3a for HTML. Plan 02 Task 15 (choose the allocator by measurement) has the
   largest single measured effect: the shipped static musl binary spends 12–56 % more cycles than
   the glibc build of the same server on the same jobs, mostly in dlmalloc's global
   `pthread_mutex` and in musl's `memcpy`/`memset` (table below).
4. **Layout stays where it is for large native documents.** On `invoice-1650` layout is 45.4 %
   (§5: 44) and the per-pass `TaffyTree` is also the largest heap item at peak (25 % on
   `invoice-6600`), so plan 03 Phase 3a keeps its place for that workload; it is worth 23 % on a
   one-page invoice and under 10 % on text and HTML.

## Method

- `speed --only <case>` (glibc build of the example, `CARGO_PROFILE_RELEASE_DEBUG=1`,
  `CARGO_PROFILE_RELEASE_STRIP=false`, otherwise the release profile: thin LTO, one codegen unit)
  under `perf record -e cpu_core/cycles/ -F 1500 --call-graph dwarf,32768`, pinned to CPU 2, for
  about 4 s of renders per case (runs = 4000 ms / baseline median). glibc's internal symbols come from
  Debian's `libc6-dbg` for the image's libc.
- `perf script --inline` resolves inlined frames (most named functions are inlined under thin LTO);
  symbols are demangled with `c++filt` (Rust v0 mangling).
- **Stages** are assigned per sample, over the samples whose stack reaches `Input::render`
  (89–99.7 % of each process's cycles), by the first rule that holds: any shaping frame
  (`Shaped::new`, `shape_segment`, HarfRust) → shaping; deflate (`zlib_rs::deflate`, flate2,
  miniz deflate) → deflate; PNG decode → image decode; `paint_text` → glyph emission; else inside
  `paint::write` → PDF assembly (`Document::finish`) or other painting; inside `run_pass` → line
  breaking (`measure_text`, `TextBlock::lines`), taffy compute, or else `TaffyTree` rebuild; inside
  `lay_out` → windows, pagination and numbering; `tree::build` → tree build; `pressjet_html` →
  HTML compile; serde_json deserialization → request parse; serde_json serialization → serializing
  the compiled HTML request (`compiled.body.to_string()`, as the CLI does).
- **Self time by crate** is the crate of the sample's non-inlined function (drop glue counts for the
  dropped type's crate), over all of the process's cycles; allocator, memory primitives and kernel
  are separate rows.
- perf 6.12 unwinds through glibc in only some processes (it depends on where libc is mapped; the
  container cannot turn address randomisation off), and `-g` before `--call-graph dwarf` stopped
  every stack at the first glibc frame. `profile.sh` therefore drops `-g` and re-records any run in
  which fewer than 80 % of the samples that stop in glibc unwind past it; every recording used here
  unwound 98–100 % of them.
- Shares are of sampled cycles; they are not comparable between machines, and the stage boundaries
  are this script's, not those of the older measurement in §5.

## Stage shares (% of the cycles inside a render)

| stage | invoice-30 | invoice-1650 | report-240 | html-invoice-500 | invoice-logo-png |
|---|---:|---:|---:|---:|---:|
| **layout** | **22.6** | **45.4** | **6.2** | **10.3** | **3.4** |
| — taffy compute | 13.5 | 21.1 | 2.3 | 3.3 | 1.4 |
| — `TaffyTree` rebuild per pass | 4.1 | 9.8 | 2.1 | 4.5 | 1.2 |
| — line breaking and text measure | 2.8 | 8.6 | 0.5 | 0.6 | 0.1 |
| — windows, pagination, numbering | 2.2 | 5.9 | 1.3 | 1.9 | 0.7 |
| **input** | **24.5** | **16.4** | **3.5** | **12.1** | **13.1** |
| — request parse (serde_json) | 12.9 | 6.4 | 1.5 | 4.3 | 5.4 |
| — tree build | 11.6 | 10.0 | 2.0 | 7.8 | 7.7 |
| **glyph emission** (`paint_text`) | **19.7** | **19.3** | **72.7** | **6.2** | **4.3** |
| other painting and PDF assembly | 7.5 | 2.6 | 1.0 | 1.9 | 4.1 |
| **shaping** | **6.7** | **5.8** | **1.8** | 0.0 | 0.0 |
| **deflate** | **16.5** | **5.8** | **13.5** | **4.2** | **21.4** |
| **HTML compile** (+ serializing its output) | — | — | — | **58.7 + 2.4** | **43.7 + 4.4** |
| image decode | — | — | — | — | 2.8 |
| other in render (drops, glue) | 2.4 | 4.6 | 1.1 | 4.1 | 2.7 |

### Against §5

| §5 stage (invoice workload) | §5 | invoice-1650 | Δ | invoice-30 | Δ |
|---|---:|---:|---:|---:|---:|
| layout | 44 | 45.4 | +1.4 | 22.6 | **−21.4** |
| — taffy compute | 24 | 21.1 | −2.9 | 13.5 | **−10.5** |
| — `TaffyTree` rebuild per pass | 11 | 9.8 | −1.2 | 4.1 | −6.9 |
| — windows and line breaking | 9 | 14.5 | +5.5 | 5.0 | −4.0 |
| request parse and tree build | 23 | 16.4 | −6.6 | 24.5 | +1.5 |
| glyph emission | 17 | 19.3 | +2.3 | 19.7 | +2.7 |
| shaping | 11 | 5.8 | −5.2 | 6.7 | −4.3 |
| deflate (not listed for the invoice) | — | 5.8 | | 16.5 | |

| §5 stage (text-heavy) | §5 | report-240 | Δ |
|---|---:|---:|---:|
| glyph emission | 45 | 72.7 | **+27.7** |
| shaping | 31 | 1.8 | **−29.2** |
| deflate | 6 | 13.5 | +7.5 |

§5 also says no stage exceeds 35 %; glyph emission on text (73 %) and the HTML compiler (59 %) do.

## Inclusive time of named functions (% of the cycles inside a render)

| function | invoice-30 | invoice-1650 | report-240 | html-invoice-500 | invoice-logo-png |
|---|---:|---:|---:|---:|---:|
| `tree::build` | 11.6 | 10.0 | 2.0 | 7.8 | 24.8 |
| `lay_out` (layout and pagination) | 27.8 | 48.2 | 7.6 | 9.3 | 3.1 |
| `run_pass` | 27.2 | 45.4 | 6.8 | 8.4 | 2.7 |
| taffy compute | 23.0 | 33.4 | 4.7 | 3.5 | 1.7 |
| `Shaped::new` | 6.7 | 5.8 | 1.8 | 0.0 | 0.0 |
| line breaking (`measure_text`, `TextBlock::lines`) | 9.5 | 14.4 | 2.3 | 0.6 | 0.1 |
| `paint::write` (painting and PDF) | 43.7 | 27.7 | 87.2 | 12.4 | 15.6 |
| `paint_text` | 19.7 | 19.3 | 72.7 | 6.2 | 4.3 |
| `draw_glyphs` (krilla) | 18.0 | 16.7 | 68.8 | 5.6 | 4.0 |
| krilla `Document::finish` | 15.1 | 0.5 | 1.0 | 0.5 | 6.2 |
| `serde_json` (any frame) | 21.5 | 17.1 | 3.5 | 54.0 | 45.5 |
| deflate | 16.5 | 5.8 | 13.5 | 4.2 | 21.4 |
| `pressjet_html::compile` | — | — | — | 58.7 | 43.7 |
| malloc/free/realloc with callees | 16.8 | 14.7 | 4.1 | 31.4 | 23.6 |

`tree::build` on the logo case includes the PNG decode and recompression (14.3 + 2.8 points).
`serde_json` on HTML is mostly the compiler building `serde_json::Value`s. `Document::finish` on a
one-page invoice is font subsetting and writing the font.

## Self time by crate (% of all the process's cycles, glibc)

| crate | invoice-30 | invoice-1650 | report-240 | html-invoice-500 | invoice-logo-png | five-case mix | §5 mix |
|---|---:|---:|---:|---:|---:|---:|---:|
| krilla | 14.4 | 13.4 | 59.8 | 4.2 | 3.9 | 18.8 | 16 |
| taffy | 13.0 | 24.5 | 2.4 | 9.4 | 4.1 | 10.9 | 20 |
| malloc/free/realloc | 11.6 | 10.7 | 3.2 | 19.5 | 14.4 | 11.9 | 20 (with memcpy) |
| memcpy/memmove/memset/memcmp | 3.9 | 2.9 | 1.8 | 2.9 | 2.8 | 2.9 | |
| std (core/alloc/std, monomorphised) | 10.0 | 8.1 | 2.4 | 22.1 | 19.1 | 12.4 | |
| pressjet_engine | 10.6 | 18.0 | 6.8 | 7.5 | 4.6 | 9.6 | 12 |
| zlib_rs | 12.2 | 4.7 | 12.0 | 3.5 | 18.1 | 10.0 | 5 |
| serde_json + indexmap | 7.0 | 5.9 | 1.2 | 16.3 | 13.5 | 8.8 | 6 |
| harfrust | 5.8 | 4.9 | 0.7 | 1.3 | 1.3 | 2.9 | 6 |
| pressjet_html | — | — | — | 7.2 | 6.3 | 2.7 | |
| pdf_writer | 2.6 | 2.0 | 4.4 | 0.7 | 0.8 | 2.1 | 2 |
| kernel | 1.5 | 1.1 | 0.7 | 1.2 | 1.5 | 1.2 | |

The five-case mix weights the five profiles equally by time; §5's mix is not documented, so that
column is context, not part of the decision rule. Hashbrown, read-fonts, skrifa and ryu are each
at most 2.5 % everywhere.

## Allocator: glibc against the static musl binary

`profile.sh --worker <case>` feeds the same job frames (the `speed` documents, built in Python, as
`pressjet worker` reads them from the HTTP process) to two builds of the server: glibc (dev image)
and the static musl binary as `scripts/build-binary.sh` builds it (rust:1.100-alpine), both with
symbols. The musl binary's global allocator is dlmalloc (`main.rs`), which takes one global
`pthread_mutex` around every call. Each run is the case's job count plus two; the ratio of total
cycles is the cost ratio per job.

| case | G cycles glibc | G cycles musl | musl / glibc | malloc glibc | malloc + lock musl | of which lock | memcpy/memset glibc | musl | kernel glibc | musl |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| invoice-30 | 16.74 | 21.08 | 1.26 | 10.4 % | 16.7 % | 11.6 % | 4.1 % | 14.3 % | 1.1 % | 1.5 % |
| invoice-1650 | 17.74 | 22.53 | 1.27 | 9.6 % | 15.2 % | 11.6 % | 2.5 % | 9.6 % | 1.2 % | 4.6 % |
| report-240 | 17.72 | 19.78 | 1.12 | 2.9 % | 4.1 % | 2.7 % | 2.1 % | 13.4 % | 1.0 % | 0.9 % |
| html-invoice-500 | 16.52 | 25.84 | 1.56 | 20.2 % | 33.5 % | 26.6 % | 3.4 % | 10.8 % | 1.0 % | 1.6 % |
| invoice-logo-png | 17.89 | 25.68 | 1.44 | 12.6 % | 28.0 % | 21.1 % | 2.9 % | 11.0 % | 5.6 % | 1.3 % |

In absolute cycles the allocator, memory primitives and kernel account for 84–125 % of the extra
cycles of the musl binary (e.g. html-invoice-500: 9.3 G extra, of which allocator +5.3 G,
memcpy/memset +2.2 G, kernel +0.3 G). Two separate causes: dlmalloc's lock (an uncontended `pthread_mutex_lock`/`unlock` pair on
every allocation, 3–27 % of all cycles) and musl's `memcpy`/`memset` (10–14 % against 2–4 %),
which no allocator choice fixes. The glibc worker's crate shares match the `speed` example's within
1.5 points (`invoice-1650`: taffy 24.3 against 24.5), so the example profiles the server's path. The musl
stacks reach a render less often (55–84 %) because musl's static libc has no unwind tables; this
does not affect self time.

## Memory: heap at peak on invoice-6600 (dhat)

`profile.sh --dhat invoice-6600`: `speed` built with the `dhat-heap` feature (dhat becomes the
example's global allocator), two warm-up renders and one timed render. Heap at peak (t-gmax)
156.9 MiB in 634 095 blocks; over the three renders dhat counted 2 730 MiB in 6.6 million
allocations, about 910 MiB and 2.2 million allocations per render. (Baseline `peak_kib` for this case
is 180 900 KiB RSS, which adds the binary, fonts and allocator overhead.)

| engine call site | allocated by | bytes at peak | share |
|---|---|---:|---:|
| `layout::engine::run_pass` | taffy `SlotMap<NodeData>` (one block: the pass's `TaffyTree`, grown to the whole window) | 39.8 MiB | 25.4 % |
| `job::run` (request parse) | `IndexMap<String, Value>` entries | 26.2 MiB | 16.7 % |
| `tree::Builder::node` | `VecDeque<Node>` (6 601 blocks) | 21.1 MiB | 13.5 % |
| `text::shape_segment` | `Vec<Glyph>` | 13.4 MiB | 8.5 % |
| `tree::Builder::span_child` | `Vec<Span>` | 9.1 MiB | 5.8 % |
| `job::run` (request parse) | `serde_json::Value` arrays | 7.8 MiB | 5.0 % |
| `fonts::built_in` | font data | 5.6 MiB | 3.6 % |
| `tree::TextBlock::new` | | 4.4 MiB | 2.8 % |
| `text::Shaped::lines_with_float` | | 4.2 MiB | 2.7 % |
| `job::run` (request parse) | `IndexMap` inserts | 4.2 MiB | 2.6 % |
| `speed::builtin` (the example's input bytes) | `serde_json::to_vec` | 4.0 MiB | 2.5 % |
| `text::Shaped::new` | | 3.4 MiB | 2.1 % |
| `tree::TextBlock::with_broken` | | 3.0 MiB | 1.9 % |
| `text::Span::to_vec` | | 2.3 MiB | 1.4 % |
| `run_pass` | taffy `FlexItem` vectors | 1.5 MiB | 1.0 % |

The request's `serde_json::Value` is still alive at peak: 38.2 MiB (24.3 %), which confirms plan 02
Task 6 (free the request tree before layout) and plan 03 Phase 3b. The per-pass `TaffyTree` is the
largest single item (25.4 %: one vector of 32 768 slots of about 1.25 KiB for some 26 000 nodes),
which supports plan 03 Phase 3a and the hot/cold split; the layout tree and its text
(`Builder::node`, spans, text blocks, shaped glyphs and lines) is about 39 %.

## Reproduce

```bash
bench/perf/profile.sh invoice-1650 report-240 html-invoice-500 invoice-30 invoice-logo-png
bench/perf/profile.sh --worker invoice-1650 report-240 html-invoice-500 invoice-30 invoice-logo-png
bench/perf/profile.sh --dhat invoice-6600
```

Each `perf.data` is 200–400 MB and each `perf script` output 50–80 MB; both stay in
`target/profile/perf` (git-ignored), as does `<case>.dhat.json` (viewable with dhat's
`dh_view.html`). A stage profile takes 3–5 minutes per case, most of it resolving inlined frames.
