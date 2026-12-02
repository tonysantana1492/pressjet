# Performance and Security: design

Status: approved 2026-12-01 · Branch `performance-and-security` · Base and PR target `release/beta-8`
(`c05ade5`) · Plans: `01-fidelity-and-measurement.md`, `02-quick-wins.md`, `03-structural.md`,
`SECURITY.private.md` (not committed, see §8).

## 1. Goal

Halve render time, peak memory and CPU per document against `release/beta-8` @ `c05ade5`, and close
the security findings, without any visible change to today's output. Chromium's print output is the
reference of correctness: documents must look the way Chromium prints them. A change may make output
look closer to Chromium, never visibly further away. Exact pixel identity is not required: differences
a reader cannot see (antialiasing, sub-pixel rounding) are acceptable.

Non-goals: changing the request formats, the HTTP API, or public Rust signatures of published crates.

## 2. Hard constraints

1. **Looks the same as today.** Every fixture in the fidelity corpus is visually equivalent to its
   `c05ade5` render: same page count, same text in the same order, word positions within 0.5 pt, and
   no visible pixel difference at 144 ppi (thresholds in plan 01). Enforced by Gate A. Only the
   Chromium-fidelity phase (§7, Phase F) may change how a document looks, and only to look closer to
   Chromium.
2. **Byte identity as an early warning.** Most performance tasks should leave PDF bytes identical;
   that check is cheap and catches accidental changes. When bytes differ, the task states why and
   Gate A's visual check decides.
3. **Chromium ratchet.** Gate B scores each fixture against pinned Chromium (page count, text, word
   positions, visible difference). No commit may make any fixture look further from Chromium.
4. `unsafe_code = "deny"` stays. No hand-written SIMD intrinsics.
5. `pressjet-engine`, `pressjet-html` and `pressjet` are published to crates.io
   (`scripts/package-rust-sdk.sh:28`): no `[patch.crates-io]`, no path-only forks of dependencies.
6. No new clock, randomness or hash-order dependence on the render path (output is deterministic today;
   `layout/mod.rs:504`).
7. Nothing is merged without its perf check: no task may regress any tracked case by more than 3 %.

## 3. What exists today, and the gap

No pixel comparison against Chromium exists in the repository. `bench/leases/check.py` compares page
count, text and page starts for five lease documents against stored Gotenberg (Chromium 156) PDFs; its
README states that alignment, column widths and spacing are not checked by numbers. `docs/html.md:98-117`
lists known divergences (automatic table column widths, table page breaks, mixed-font baselines,
inline image alignment). A/B scripts between two binaries exist for JSON only and do not run in CI.
Plan 01 builds the two gates before any optimization lands.

## 4. Baseline

Official numbers are re-recorded at `c05ade5` by plan 01 (pinned core, quiet machine). Indicative
values, i7-1265U, one P-core:

| Case | Today | Target |
|---|---:|---:|
| `/v1/generate` 1 row (published, older commit) | 1.87 ms, 12.0 MiB | ≤ 0.95 ms, ≤ 6 MiB |
| `/v1/generate` 500 rows | 30.9 ms, 27.5 MiB | ≤ 15.5 ms, ≤ 14 MiB |
| `/v1/html` 500 rows | 53.8 ms, 27.3 MiB | ≤ 27 ms, ≤ 14 MiB |
| `speed` invoice, 213 pages (tip, noisy) | ~265–305 ms | ≤ 50 % of recorded baseline |
| `speed` report, 51 pages (tip, noisy) | ~37 ms | ≤ 50 % of recorded baseline |

Render is CPU-bound (~98 % of one core), so CPU-ms tracks latency. Peak RSS grows ~30 KB per invoice
row. A worker that ran an 8 000-row job stays at ~234–262 MB.

## 5. Where time goes

`perf` on the tip build, self time by crate, `speed` mix: taffy 20 %, memcpy/malloc internals 20 %,
krilla 16 %, engine 12 %, HarfRust 6 %, serde_json + indexmap 6 %, zlib 5 %, pdf-writer 2 %.
By stage on the invoice workload (older commit, sampled, ±5 points): layout 44 % (taffy compute 24,
`TaffyTree` rebuild per pass 11, windows and line breaking 9), request parse and tree build 23 %,
glyph emission 17 %, shaping 11 %. Text-heavy: glyph emission 45 %, shaping 31 %, deflate 6 %.
On HTML, `pressjet-html` is ~45 % of worker CPU. The HTTP server process is under 8 %.

No stage exceeds 35 %, so no single change reaches 50 % (Amdahl). Three stages are rebuilt: layout,
input, text.

## 6. Decisions

| Area | Decision | Reason |
|---|---|---|
| `serde_json::Value` on the render path | Replace with an arena document (`input.rs`) lexed by serde_json | IndexMap + SipHash + `String` per key, ~31 lookups per node, largest RSS term; number semantics must stay serde_json's |
| `TaffyTree` | Replace with a persistent arena implementing taffy's low-level traits (`TraversePartialTree`, `LayoutPartialTree`, `CacheTree`, `LayoutFlexboxContainer`, `LayoutBlockContainer`, `LayoutGridContainer`, `RoundTree`) | Rebuilt on every pagination pass (`layout/engine.rs:579-583`); three layouts for one page with a numbered footer |
| taffy's flex/grid/block algorithms | Keep | Not the bottleneck; a rewrite risks visible layout changes. Drop features `calc`, `float_layout`, `detailed_layout_info` only if the corpus looks the same |
| HarfRust | Keep; add a shaped-segment cache and an ASCII fast path with fallback | Required for complex scripts; fast path must be glyph-identical |
| krilla | Keep. krilla 0.8.2 owns the content stream and exposes no operator or font injection; a fork is ruled out by constraint 5 | Engine-side savings first; a decision gate in plan 03 covers an own page writer over `pdf-writer` if targets are missed |
| `markup5ever_rcdom` | Replace with an own `TreeSink` | Two DOM copies today |
| Computed styles `HashMap<String,String>` | Replace with typed, shared styles | Parent map cloned per element |
| Allocator | Measure dlmalloc (musl today), mimalloc and glibc; adopt by rule in plan 02 | `main.rs:15-17` sets dlmalloc on musl only since #86 |
| html5ever, simplecss, resvg, hyper/axum, lopdf, unicode-bidi, image | Keep | Under 1 % each or off the hot path |

CPU-level work, all in safe Rust: hot/cold split so a layout node fits in ≤ 256 B (today ~648 B plus a
~1.2 KB taffy node, 26 000 nodes ≈ 47 MB against a 12 MB L3); closed-set key matching instead of
SipHash; per-document arenas instead of per-node `malloc`; glyph runs as parallel `u16`/`f32` slices
so width sums autovectorize; PGO + fat LTO for code layout; optional `x86-64-v3` image.

## 7. Phases and order

| Phase | Plan | Output contract |
|---|---|---|
| 0. Fidelity gates and measurement | 01 | none (tooling only) |
| 1. Security | `SECURITY.private.md` | looks the same (bytes expected) |
| 2. Quick wins | 02 | looks the same (bytes expected) |
| 3. Structural rewrites | 03 | looks the same (bytes expected except where a task says otherwise) |
| 4. Build (PGO, LTO) and final measurement | 03 | looks the same (bytes expected) |
| F. Chromium fidelity improvements | 03 | may look different, only closer to Chromium |

Phase 0 lands first. Phases 1 and 2 are independent of each other. Phase 3 starts only after the
Phase 0 baseline confirms the stage shares in §5 within 10 points; if it does not, the plan is
re-ranked before any rewrite starts.

Projection (estimate, to be confirmed): invoice −45 to −55 %, HTML ~−57 %, text-heavy −40 to −50 %
(krilla's per-glyph cost is the open risk, see plan 03 decision gate). Small-document peak −50 % from
static lazy fonts alone; large-document peak −55 % from dropping the request tree and windowed layout.

## 8. Security

Seventeen findings were traced by reading code at `c05ade5`; none was exploited. The repository is
public and `docs/` is the published site, so findings and their fix tasks live in
`SECURITY.private.md`, which is listed in `.git/info/exclude` and must not be pushed before the
fixes are released. Fix commits use neutral messages. Categories: resource exhaustion by slow or idle
clients, cross-tenant fairness, verification-code validation, artifact quotas, signing-key hygiene,
input depth limits, redaction review coverage, cache byte caps.

## 9. Approaches considered

1. Tuning only (allocator, fonts, caches, PGO): low risk, ~−20–25 % time; misses the target.
2. Rewriting flexbox, shaper and PDF writer: could exceed the target; months of work and the highest
   risk of visible changes.
3. **Chosen:** rebuild only the three stages the profile names, behind gates that prove identity.

## 10. Open items settled by Phase 0

- malloc share on musl (the profile is glibc).
- Exact RSS attribution per row (dhat on `speed`).
- Cost of a PNG logo per document, and of `face.shaper()` rebuilt per shape call (`fonts.rs:105-108`).
- Warm one-page split.
