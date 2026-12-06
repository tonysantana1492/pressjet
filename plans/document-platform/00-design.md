# Document platform: design

Status: in progress since 2026-12-04 · Delivered as a sequence of pull requests (§7) · Base `main` (`bdad1e4`) ·
Plans: `01-typography.md`, `02-paint-and-vector.md`, `03-charts.md`, `04-templates.md`,
`05-runtimes-and-authoring.md`, `06-platform-scale.md`, `07-proof-and-performance.md`.

## 1. Goal

Add the eighteen capabilities teams evaluating a PDF engine expect and Pressjet lacks, going one
step further in each, so Pressjet leads on features, on structure and on how far it scales. Every
claim made at the end is backed by a check that runs in CI.

Non-goals: changing the license, marketing, a public hosted launch (accounts with a payment
provider, a domain, regions). The branch delivers the software a hosted launch needs
(`06-platform-scale.md`); the launch itself is the owner's decision.

## 2. Gaps

Pressjet facts are from `main` @ `bdad1e4`. Target figures in G14 and G18 are absolute numbers
measured on the development host on 2026-11-30.

| # | Gap | Target | Pressjet today | Plan |
|---|---|---|---|---|
| G1 | Line breaking | Knuth-Plass | First fit, `layout/text.rs::choose_break` | 01 |
| G2 | Hyphenation | Automatic, 35+ languages | Soft hyphens only (U+00AD) | 01 |
| G3 | OpenType features | `fontFeatureSettings`, `fontVariantNumeric` | None | 01 |
| G4 | Text overflow | `textOverflow: ellipsis` | None | 01 |
| G5 | Gradients | Linear and radial, native, SVG and HTML | None | 02 |
| G6 | Shadows | Blurred box shadows | `box-shadow` reported as `ignored_css` | 02 |
| G7 | SVG profile | `use`, `clipPath`, gradients, `style`, real `text` | Basic shapes and paths (`layout/vector.rs`) | 02 |
| G8 | Charts | Bar, line, area, pie, donut, scatter | None; free drawing is the `svg` node | 03 |
| G9 | Template logic | Conditions, comparisons, arithmetic, formatting | `each` and `field` only | 04 |
| G10 | HTML templating | Liquid | None | 04 |
| G11 | Template gallery | 36 validated templates | 3 starters | 04 |
| G12 | Tailwind | `tw()` | Recipe planned, not shipped | 05 |
| G13 | In-process Python and Go | wasmtime and wazero | Python example only; Go is HTTP only | 05, phase 2 |
| G14 | Cloudflare Workers | Tested; module at most 3.5 MiB gzipped | Local edge example; module is 11.0 MB uncompressed | 05, phase 2 |
| G15 | Output storage | S3 upload, saved documents, retention | Durable jobs keep the PDF in PostgreSQL | 06 |
| G16 | Control plane | Organizations, keys, usage, quotas | Loopback SQLite console | 06 |
| G17 | Public proof | Conformance page built from CI evidence | Evidence only inside the repository | 07 |
| G18 | Short documents | 1-line invoice CLI ≤ 20 ms; public Anvil template ≤ 31 ms and Sparksuite template ≤ 72 ms in Node/WASM | 26.3 ms; 62.6 ms; 113.9 ms | 07 |

Text highlight (`Span.background`) already exists and is not a gap.

## 3. One step further in each gap

| Gap | Beyond the target |
|---|---|
| G1 | Optimal breaking also balances headings and feeds widow/orphan pagination; it stays inside the windowed pagination, so a 500-page document does not pay for it up front. |
| G2 | Hyphenation exceptions per document and a `check` diagnostic when a justified line stays too loose. |
| G5 | Gradients work in the HTML path too, not only in native documents. |
| G6 | Real blurred shadows, drawn as a cached soft mask, valid under PDF/A-2. |
| G8 | Charts are tagged figures with alternative text and an optional accessible data table, so a chart passes PDF/UA; they are lowered to ordinary nodes, so `check` and pagination cover them. |
| G9 | Exact decimal arithmetic for money (`sum`, `mul` on decimal strings), locale formatting without a clock or ICU, and one conformance corpus run by both implementations. |
| G10 | Liquid is in the open self-hosted server, bounded by step and output budgets. |
| G11 | 36 templates gated on PDF/UA-1 **and** PDF/A-2b, each with a data schema. |
| G13 | Byte-identical output across native, Node, browser, Python and Go, gated on the whole corpus. |
| G15 | Batch rendering: one compiled template bound to N records, as N files or one merged PDF. |
| G16 | Tenancy, quotas and usage ledger are in the open server, so self-hosters get them too. |

## 4. Architecture decisions

1. **Opt-in, never a silent change.** Every new behavior hangs from a new property or a new
   value. A document that does not use them renders the same bytes as on `bdad1e4`. Chromium breaks
   lines greedily, so `text-wrap: pretty` and `hyphens: auto` are the only switches for G1 and G2.
2. **Lower, do not special-case.** Charts, HTML gradients, Liquid and Tailwind are lowered to the
   existing closed document tree before layout. The layout engine learns only what cannot be
   lowered: optimal line breaking, shaping features, gradient and shadow paint.
3. **One file per responsibility.** New engine code goes in new modules instead of growing
   `text.rs` (1,013 lines), `paint.rs` (1,477) or `build.rs` (3,401):
   `layout/linebreak/{mod,greedy,optimal}.rs`, `layout/hyphenate.rs`, `layout/gradient.rs`,
   `layout/shadow.rs`, `layout/chart/{mod,scale,bar,line,pie,legend}.rs`,
   `template/{mod,v1,v2,format,decimal}.rs`, `pressjet-html/src/liquid.rs`.
4. **Cargo features for size.** `pressjet-engine` gains features `sign`, `redact`, `raster`,
   `forms`, `charts`, `hyphenation` (all on by default). `pressjet-wasm` builds a `core` profile
   without `sign`, `redact` and `raster` for Workers.
5. **The specification leads** (CONTRIBUTING.md): each property lands in `spec/` first, then the
   engine, then the four SDKs and the WASM adapters, in the same task group.
6. **Storage behind a trait.** Job output moves behind `ArtifactStore` (PostgreSQL today,
   filesystem and S3-compatible added), so render nodes are stateless and scale horizontally.

## 5. Hard constraints

1. `$GATE_A` stays green: existing fixtures byte-identical.
2. `$PERF` shows no tracked case more than 3 % above the baseline.
3. Deterministic output: no clock, randomness, hash order, network or disk on the render path.
4. Every new property is validated against a closed set with bounds; limits are named constants.
5. `unsafe_code = "deny"` stays. New dependencies must pass `cargo deny check` (`deny.toml`).
6. `pressjet-engine`, `pressjet-html` and `pressjet` are published: public signatures only grow.
7. English in code, comments, tests and docs. `CHANGELOG.md` gets one entry per plan.
8. These pull requests name no other PDF product in code, comments, tests, file names, commits or
   documentation it adds.

## 6. Conventions used by the plans

- `$CARGO` is
  `docker run --rm -v "$PWD":/app -w /app -v pdf-tool-cargo-registry:/usr/local/cargo/registry -e CARGO_PROFILE_DEV_DEBUG=0 -e CARGO_INCREMENTAL=0 rust:1.100-slim-trixie cargo`.
  The host has no Rust toolchain, and debug info filled the disk once (23 GB free on 2026-12-04).
- `$BIN` is `target/static/release/pressjet`, built by `scripts/build-binary.sh`.
- `$GATE_A` is `bench/fidelity/run.sh bench/fidelity/golden.py check $BIN --require bytes`
  (existing fixtures render the same bytes). `$GATE_B` is
  `bench/fidelity/run.sh bench/fidelity/chromium.py check $BIN` (no fixture looks further from
  Chromium). Both are described in `bench/fidelity/README.md`.
- `$PERF` is `bench/perf/run.sh out.json && python3 bench/perf/check.py bench/perf/baseline-c05ade5.json out.json`
  (retired instructions and peak memory within 3 % of the baseline; see `bench/perf/README.md`).
- Engine unit tests live beside the code in `#[cfg(test)] mod tests`; `layout/text.rs` has the
  helper `shaped(text: &str) -> Shaped`, `layout/mod.rs` has `document(children: Vec<Value>) -> Value`.
- Commits follow Conventional Commits, one per task.

## 7. Pull requests, order and gates

Each plan lands as its own pull request so it can be reviewed, tested against users' corpora and
reverted on its own. Each pull request starts from `main` once the one before it has merged, except
the platform pull request, which starts from `main` and runs in parallel.

| Pull request | Scope | Branch | Base |
|---|---|---|---|
| 1 | Typography (plan 01), merged | `feat/typography` | `main` |
| 2 | Gradients, shadows, SVG (plan 02) | `feat/document-platform` | `main` |
| 3a | Chart node with scales (plan 03, Tasks 1–2) | `feat/charts` | PR 2 |
| 3b | `<pressjet-chart>` in HTML (plan 03, Task 3) | `feat/charts-html` | PR 3a |
| 3c | Chart builders in the SDKs, template binding, docs (plan 03, Task 4) | `feat/charts-sdks` | PR 3a |
| 4 | Templates and gallery (plan 04) | `feat/templates` | `main` |
| 5 | Engine features (plan 05, Task 1) | `feat/engine-features` | `main` |
| 6 | Platform: storage, batches, tenancy (plan 06) | `feat/platform` | `main`, in parallel |
| 7 | Short documents, capability matrix, conformance page (plan 07) | `feat/proof` | `main` |
| Last | Tailwind `tw()` (plan 05, Task 6) | `feat/tailwind` | after PR 7 |
| Phase 2 | `core` WASM module, Workers, in-process Python and Go, cross-runtime byte identity (plan 05, Tasks 2–5 and 7) | later | |

Pull requests merge with merge commits, never squashed or rebased: the fidelity goldens
(`bench/fidelity/golden.json`) name the commits they were recorded at, and those commits must stay
reachable from `main`.

Performance is measured once per pull request against its base: every `bench/perf` case stays
within +1.0 % retired instructions of the base, and the pull request description also reports the
cumulative delta against `bdad1e4`, the reference before plan 01.

Phase 2 waits until the engine has settled: promising byte-identical output across five runtimes
multiplies the test matrix of every engine change, and the HTTP server, the container and the
existing WASM package already reach those environments. Gaps G13 and G14 stay open until then.

Every pull request is offered to users who run their own document corpus against it before it
merges, and their results are recorded in its description.

Plans 01–03 touch the engine and run in sequence in that order; 04 depends on nothing in 01–03;
06 is independent; 07 runs last.

| After plan | Gate |
|---|---|
| every task | task tests, `$CARGO fmt --all --check`, `$CARGO clippy --workspace --all-targets -- -D warnings` |
| 01, 02, 03 | Gate A, perf check, `python3 scripts/check-spec.py`, the four SDK test suites |
| 04 | gallery build, veraPDF on all 36 templates |
| 05 | engine feature matrix (`scripts/check-engine-features.sh`), `tw()` tests; phase 2 adds cross-runtime byte identity and the Workers size budget |
| 06 | `python3 scripts/check-durable-jobs.py`, new `scripts/check-artifact-store.py`, `scripts/check-tenancy.py` |
| 07 | G18 targets met in paired runs, or the fixture is listed with its measured cause |

## 8. Decisions that need the owner

1. Hosted launch (payment provider, domain, regions, plan prices): outside this branch.
2. License: FSL stays; a permissive license would help adoption and is outside this plan.
3. The 36 gallery templates use Pressjet's bundled fonts only, so they carry no new licenses.
