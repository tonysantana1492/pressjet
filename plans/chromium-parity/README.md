# Chromium parity: line metrics, tables, grid, floats and columns

What is left after #206 to make `pressjet-html` print as Chromium does, in an order that keeps
every existing document stable and leaves the engine easier to extend.

> **For agentic workers:** REQUIRED SUB-SKILL: use superpowers:subagent-driven-development
> (recommended) or superpowers:executing-plans. Implement one phase file at a time, task by
> task. Steps use checkbox (`- [ ]`) syntax.

## Goal

HTML that uses normal line heights, automatic tables, CSS grid, floats and multi-column layout
renders with the same pages, the same text and the same look as Chromium 156, while every
native JSON document renders byte for byte as it does today.

## Where things stand

| Piece | State | Where |
| --- | --- | --- |
| Line metrics rounded to whole pixels | written, held | `held/chromium-metrics` (`pixel_metrics` in `layout/text.rs`) |
| Quirks-mode table font reset | written, held | `held/chromium-metrics` (`QUIRKS` in `pressjet-html/src/css.rs`) |
| Automatic table layout (min/max content) | written, held | `held/chromium-metrics` (`table_columns`, `size_table_cell` in `layout/engine.rs`) |
| Break after a hyphen before a digit | written, held | `held/chromium-metrics` (`find_breaks` in `layout/text.rs`) |
| Native CSS grid and `aspectRatio` | work in progress | `wip/native-grid` (`grid_style`, `native_grid`) |
| Floats that text wraps around | not started | today: three special cases in `pressjet-html/src/build.rs` and one `floatExclusion` rectangle |
| Multi-column layout | not started | — |

Both held branches fork from `b2498c0` and are 20+ commits behind `main`. Their commits are
**not** rebased: each phase ports the named functions onto a fresh branch from `main`, because
most of what those commits hold already landed in #206.

Why they were held: `pixel_metrics` changes the line height of every text in every document,
native ones included, and the table reset without it moved `table-80-rows` away from Chromium
(Gate B: 3.09 % against 2.99 %). Phase 1 lands them together and behind a property.

## Architecture rules (every phase follows them)

1. **A Chromium behaviour is a native property, never a new default.** The engine gains a
   property (`lineMetrics`, `autoTableColumns`, `grid`, `float`, `columns`); the HTML compiler
   sets it. A native document that does not set it renders the same bytes as before. This is
   checked, not promised: Gate A with `--require bytes` passes for every `json` and `template`
   fixture in every PR.
2. **Fixtures before code.** Phase 0 adds the Chromium-referenced fixtures for all four phases
   and records where `main` stands. Each later PR must move its own fixtures closer
   (`chromium.py ratchet`) and no other fixture further (`chromium.py check`).
3. **One formatting context, one module.** New layout code goes in a new file per context, in
   both crates, instead of growing `build.rs` (5 049 lines) and `engine.rs`:

   | Context | Engine (`crates/pressjet-engine/src/layout/`) | Compiler (`crates/pressjet-html/src/`) |
   | --- | --- | --- |
   | Automatic table | `table_auto.rs` | stays in `build.rs` `table()` (small change) |
   | Grid | `grid.rs` | `grid.rs` |
   | Floats | `float.rs` | `float.rs` |
   | Columns | `columns.rs` | `columns.rs` |

   `engine.rs` keeps the taffy pass and calls into them; `paginate.rs` keeps the cut machinery
   (`plan_cut`, `cut_view`, `cut_text`) and each context reuses it to break across pages, so
   `orphans`, `widows`, `keepTogether` and `keepWithNext` behave the same inside every context.
4. **The compiler falls back, the engine never guesses.** When the compiler meets a value the
   native context does not support (say `subgrid`), it keeps today's emulation for that
   element and reports the existing kind of diagnostic. The old emulation is deleted only when
   its fixtures pass through the native path.
5. **A new property is finished in seven places** (the #206 CI failures were this list, missed):
   `spec/document.schema.json`, `docs/document-format.md`, `docs/html.md`, `CHANGELOG.md`, and
   the four SDKs — Go `sdks/go/style.go` / `builders.go`; PHP `src/Style.php` (`KEYS` in schema
   order), `src/functions.php` docblocks and the node `PROPERTIES`; Python
   `src/pressjet/_types.py`; TypeScript `src/types.ts` and `src/template.ts` (+ a sample in
   `test/template.test.ts` when the value is not a boolean, enum or string).

## Phases and pull requests

One PR per phase, merged in order; each leaves `main` releasable.

| # | Plan | Branch | Depends on |
| --- | --- | --- | --- |
| 0 | [Fixtures and scoreboard](00-fixtures.md) | `test/chromium-parity-fixtures` | — |
| 1 | [Line metrics and tables](01-line-metrics-and-tables.md) | `feat/chromium-line-metrics` | 0 |
| 2 | [Native grid](02-native-grid.md) | `feat/native-grid` | 1 |
| 3 | [Floats](03-floats.md) | `feat/native-floats` | 1 |
| 4 | [Multi-column layout](04-multicol.md) | `feat/multicol` | 1 |

Phase 1 goes first because it moves every line of text: grid, float and column fixtures are
only comparable with Chromium once lines are as tall as Chromium's. Phases 2, 3 and 4 touch
different modules and can run in parallel after 1; if they do, merge 2 first (it is furthest
along) and rebase the others.

## Commands

No Rust toolchain on the host; everything runs in Docker. The target directory lives in a
volume because `rust-lld` fails on the NTFS checkout.

```bash
docker volume create pj-target
T="docker run --rm --user $(id -u):$(id -g) -v $PWD:/app -v pj-target:/target -w /app \
   -e HOME=/tmp -e CARGO_HOME=/target/cargo-home -e CARGO_TARGET_DIR=/target/build pressjet-dev:1.100"
$T cargo test -p pressjet-engine --lib <test_name>      # one test
$T cargo test --workspace --no-fail-fast                 # everything (about 4 minutes)
$T cargo fmt --all --check
$T cargo clippy --workspace --all-targets -- -D warnings
scripts/build-binary.sh                                  # static binary: target/static/release/pressjet
```

(`pressjet-dev:1.100` is `rust:1.100-slim-trixie` with `rustfmt` and `clippy` added.)

## Definition of done for every PR

Run in this order; a PR is not opened until all pass. `BIN=target/static/release/pressjet`.

- [ ] `cargo fmt --all --check`, `cargo clippy … -D warnings`, `cargo test --workspace`.
- [ ] Gate A, native unchanged: `bench/fidelity/run.sh bench/fidelity/golden.py check $BIN --require bytes`
      passes for every `json` and `template` fixture. (Any failure here breaks rule 1: stop.)
- [ ] Gate A, HTML: `… golden.py check $BIN --require visual`; each `html` fixture that moved is
      looked at next to its Chromium reference and accepted with
      `golden.py accept-visual $BIN --fixture <id> --reason "<what moved and why it is closer>"`,
      then `golden.py baseline <commit>` for the accepted commit.
- [ ] Gate B: `… chromium.py check $BIN` passes, then `… chromium.py ratchet $BIN` records the gains.
- [ ] Leases: `bench/leases/check.py` (every page of the five leases equal, print HTML and native JSON).
- [ ] SDKs, when a property was added (rule 5): Go `gofmt -l . && go vet ./... && go test ./...`
      (`golang:1.26`), PHP `vendor/bin/phpstan analyse && vendor/bin/phpunit` (`composer:2`),
      Python `ruff check . && ruff format --check . && mypy --strict src tests && pytest -q`
      (`python:3.12-slim`), TypeScript `tsc -p tsconfig.json && prettier --check . && vitest run`.
      PHP and Python read `../../spec`: mount the repository root, not the SDK alone.
- [ ] Speed: `cargo run --release -p pressjet-engine --example speed` within 3 % of `main` for
      `invoice-6600` and `report-240` (pin with `taskset -c 0`).
- [ ] Docs website: the `Build documentation` step of `.github/workflows/pages.yml` (it fails on a dead link or anchor).
- [ ] No tag, no publish. CJK fonts stay out.

## Adding the next feature after this plan

The same five steps, which is what makes the engine keep improving without regressions:
fixture with a Chromium reference → native property in the schema → one engine module with unit
tests in `layout/mod.rs`'s `chromium_parity` module → compiler mapping with a fallback → the
definition of done above. Candidates, in the order the corpus will show them: `position:
sticky` headers, `break-before: column`, `shape-outside`, `writing-mode`, table `caption-side`.
