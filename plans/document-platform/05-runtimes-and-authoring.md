# Runtimes and Authoring Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A smaller engine for edge runtimes, in-process rendering from Python and Go, Tailwind classes for native documents, and one check that proves every runtime writes the same bytes.

**Architecture:** `pressjet-engine` gains Cargo features so `pressjet-wasm` can build a `core` module without signing, redaction and rasterization. Python and Go load that same WASI module (ABI `pressjet_render`, version 2) through wasmtime and wazero. `tw()` is a pure function in the TypeScript SDK that lowers class names to the closed style object.

**Tech Stack:** Rust 1.100 (`wasm32-wasip1`), wasmtime (Python), wazero (Go), Node 22, workerd through Miniflare.

**Delivery:** Tasks 1 and 6 ship in pull request 4. Tasks 2, 3, 4, 5 and 7 are phase 2 and wait
until the engine has settled (`00-design.md` §7).

**Spec:** `plans/document-platform/00-design.md` (gaps G12–G14).

## Global Constraints

- The default feature set of `pressjet-engine` equals today's crate: `cargo build -p pressjet-server` output and public API do not change.
- Size budget for the `core` module: at most 3.5 MiB gzipped. The full module today is 11.0 MB uncompressed; record its gzipped size in Task 1 before changing anything.
- In-process hosts bound the guest: fuel or deadline, 256 MiB memory, 4 MiB input, as `examples/in-process/wasm_invoice.py` does today.
- The HTTP clients stay dependency-free: wasmtime and wazero are needed only by the in-process packages.
- `$CARGO`, `$BIN` and the gates are defined in `00-design.md` §6–§7.

## Review Focus

- A `core` module asked to sign or rasterize: a typed `operation_unavailable` error naming the missing feature, not a trap.
- Two threads rendering at once from one Python `LocalRenderer` or one Go `Renderer`: both get their own PDF.
- A guest that loops: the host stops it at the deadline and the next render works.
- `tw("p-4 hover:bg-red-500 w-[37px] not-a-class")`: fails listing exactly the classes it cannot lower.
- A Worker on the free plan's 128 MB limit rendering the 50-page invoice: succeeds; the measured peak is recorded.

---

### Task 1: Cargo features in the engine

**Files:**
- Modify: `crates/pressjet-engine/Cargo.toml` (`[features]`, optional dependencies), `crates/pressjet-engine/src/lib.rs:21-90` (`#[cfg(feature = …)]` on modules and re-exports), `crates/pressjet-engine/src/job.rs` and `operation.rs` (operations of a disabled feature return the error below), `crates/pressjet-engine/src/error.rs`
- Create: `bench/results/wasm-size-baseline.json`

**Interfaces:**
- Produces: features `sign` (modules `sign`, `pdf_signature`, `signing_flow`, `envelope`, `stamp`, `verification`; dependencies `pressjet-pades`, `p12-keystore`, `x509-cert`, `ed25519-dalek`, `hmac`), `redact` (`redact`, `regex`), `raster` (`raster`, `hayro*`), `forms` (`acroform`, `form_flatten`, `layout/fields`), `charts`, `hyphenation`; `default = ["sign", "redact", "raster", "forms", "charts", "hyphenation"]`. `ErrorKind::OperationUnavailable` with message `This build does not include <feature>`.

- [ ] **Step 1: Record the baseline.** Build `$CARGO build --release --locked --target wasm32-wasip1 -p pressjet-wasm --lib`, write `{ "commit", "bytes", "gzipBytes" }` for the module to `bench/results/wasm-size-baseline.json`.
- [ ] **Step 2: Write the failing check** `scripts/check-engine-features.sh`: runs `$CARGO check -p pressjet-engine --no-default-features`, then once per single feature, then `--all-features`; and `$CARGO test -p pressjet-engine --no-default-features layout::`. Expected now: FAIL, the features do not exist.
- [ ] **Step 3: Gate the modules.** Where a core module names a gated type (for example `layout/mod.rs:189` `validate_signing_fields`), gate that item too rather than adding a stub.
- [ ] **Step 4: Run** the check, `$CARGO test --workspace`, Gate A. Expected: PASS, default build byte-identical.
- [ ] **Step 5: Commit.** `refactor(engine): optional features for signing, redaction, raster, forms, charts and hyphenation`

### Task 2 (phase 2): The `core` WASM module and the size budget

**Files:**
- Modify: `crates/pressjet-wasm/Cargo.toml` (`[features] full = [engine defaults]`, `default = ["full"]`; engine dependency with `default-features = false, features = ["charts", "hyphenation", "forms"]`), `crates/pressjet-wasm/src/lib.rs` (new export), `sdks/wasm/scripts/stage.mjs` (stages `pressjet.wasm` and `pressjet-core.wasm`), `sdks/wasm/package.json` (export `"./core.wasm"`), `sdks/wasm/renderer.js` (option `engine: "full" | "core"`), `.github/workflows/wasm-preview.yml`
- Create: `scripts/check-wasm-size.py`

**Interfaces:**
- Produces: export `pressjet_features() -> u32` (bit 0 sign, 1 redact, 2 raster, 3 forms, 4 charts, 5 hyphenation); `pressjet_abi_version()` stays 2. `scripts/check-wasm-size.py <module> --max-gzip-bytes N`.

- [ ] **Step 1: Write the failing test** in `sdks/wasm/tests/consumer.mjs`: with `engine: "core"`, the invoice fixture renders to the same bytes as with `engine: "full"`; `features()` reports sign, redact and raster absent.
- [ ] **Step 2: Run** `node sdks/wasm/tests/consumer.mjs`. Expected: FAIL, no core module.
- [ ] **Step 3: Build both modules** in `scripts/build-site-runtime.sh` and `stage.mjs`; use `opt-level = "s"` for the core profile only if the perf check on the WASM invoice stays within 3 %.
- [ ] **Step 4: Budget.** `python3 scripts/check-wasm-size.py sdks/wasm/dist/pressjet-core.wasm --max-gzip-bytes 3670016` in `wasm-preview.yml`. If the first measurement is above the budget, list the ten largest crates with `twiggy top` in the task notes and gate the heaviest remaining one; do not raise the budget.
- [ ] **Step 5: Commit.** `feat(wasm): core engine module with a gzipped size budget`

### Task 3 (phase 2): Cloudflare Workers, tested

**Files:**
- Create: `sdks/wasm/examples/cloudflare/wrangler.jsonc`, `sdks/wasm/examples/cloudflare/src/index.mjs`, `sdks/wasm/tests/workerd.mjs`, `docs/guides/cloudflare-workers.md`
- Modify: `sdks/wasm/package.json` (dev dependency `miniflare`, pinned), `.github/workflows/wasm-preview.yml`

- [ ] **Step 1: Write the failing test** `workerd.mjs`: start the example in Miniflare with a 128 MB memory limit, POST a 50-page invoice HTML generated by the test with the invoice generator of `bench/fidelity/build_corpus.py`, assert status 200, `%PDF-` prefix, 50 pages (count `/Type /Page` objects), and that the bytes equal the Node render of the same input. Print wall time and peak memory.
- [ ] **Step 2: Run.** Expected: FAIL, example missing.
- [ ] **Step 3: Write the Worker** using `engine: "core"`, instantiating the module once per isolate.
- [ ] **Step 4: Run** and write the measured numbers into the guide with the date and versions. Expected: PASS.
- [ ] **Step 5: Commit.** `feat(wasm): Cloudflare Workers example checked under workerd`

### Task 4 (phase 2): In-process rendering from Python

**Files:**
- Create: `sdks/python/src/pressjet/local.py`, `sdks/python/tests/test_local.py`
- Modify: `sdks/python/pyproject.toml` (`[project.optional-dependencies] local = ["wasmtime>=30", "pressjet-engine-wasm==<same version>"]`), `scripts/package-python-wheel.py` (builds the data-only wheel `pressjet-engine-wasm` carrying `pressjet.wasm` and its license files), `sdks/python/README.md`, `examples/in-process/README.md` (points to the SDK)

**Interfaces:**
- Produces:

```python
class LocalRenderer:
    def __init__(self, *, module: Path | None = None, memory_bytes: int = 256 * 1024 * 1024,
                 deadline_ms: int = 10_000) -> None: ...
    def generate(self, document: Mapping[str, Any]) -> bytes: ...
    def html(self, html: str, *, css: str | None = None, data: Mapping[str, Any] | None = None,
             templating: Literal["liquid"] | None = None) -> bytes: ...
    def check(self, document: Mapping[str, Any]) -> CheckReport: ...
    def close(self) -> None: ...
```

Errors are the SDK's existing exception types, built from the guest's diagnostics.

- [ ] **Step 1: Write the failing tests:** `test_generate_matches_the_cli_bytes` (the `spec/fixtures/invoice.document.json` render equals `$BIN render` output byte for byte); `test_two_threads_render_independently` (8 renders on 2 threads, all equal); `test_a_looping_guest_is_stopped_and_the_renderer_recovers` (`deadline_ms=1` on the 500-row invoice raises `DeadlineExceeded`; the next call with the default deadline succeeds); `test_missing_extra_names_the_install_command` (without wasmtime importable, constructing raises `ImportError` containing `pip install "pressjet[local]"`).
- [ ] **Step 2: Run** `python -m pytest sdks/python/tests/test_local.py` in the `python:3.13-slim` container with `pip install --target` (the host has no pip). Expected: FAIL.
- [ ] **Step 3: Implement.** Compile the module once per process and cache it (`Engine` + `Module`); one `Store` per call; epoch interruption for the deadline; request and result through in-memory WASI pipes where the installed wasmtime supports them, temporary files otherwise as the example does.
- [ ] **Step 4: Run.** Expected: PASS.
- [ ] **Step 5: Commit.** `feat(python): in-process LocalRenderer on wasmtime`

### Task 5 (phase 2): In-process rendering from Go

**Files:**
- Create: `sdks/go/local/go.mod` (module `github.com/tonysantana1492/pressjet/sdks/go/local`, requires `github.com/tetratelabs/wazero`), `sdks/go/local/renderer.go`, `sdks/go/local/renderer_test.go`, `sdks/go/local/engine/pressjet.wasm` (staged by `scripts/package-sdks.sh`, not committed), `sdks/go/local/README.md`
- Modify: `scripts/package-sdks.sh`, `.github/workflows/ci.yml` (job `go` also tests `./local`)

**Interfaces:**
- Produces:

```go
type Options struct { MemoryBytes uint32; Deadline time.Duration; Module []byte }
func New(ctx context.Context, options Options) (*Renderer, error)
func (r *Renderer) Generate(ctx context.Context, document any) ([]byte, error)
func (r *Renderer) HTML(ctx context.Context, request HTMLRequest) ([]byte, error)
func (r *Renderer) Check(ctx context.Context, document any) (*pressjet.CheckReport, error)
func (r *Renderer) Close(ctx context.Context) error
```

A separate module keeps wazero out of the HTTP client's dependency graph.

- [ ] **Step 1: Write the failing tests** mirroring Task 4's four (bytes equal to the CLI, 8 goroutines, deadline and recovery, cancelled `ctx` returns `context.Canceled`).
- [ ] **Step 2: Run** `go test ./...` in `sdks/go/local` inside the `golang:1.26` container. Expected: FAIL.
- [ ] **Step 3: Implement.** One compiled module per `Renderer`, one instance per call, `WithCloseOnContextDone(true)` for the deadline.
- [ ] **Step 4: Run.** Expected: PASS.
- [ ] **Step 5: Commit.** `feat(go): in-process renderer on wazero`

### Task 6: Tailwind classes for native documents

**Files:**
- Create: `sdks/typescript/src/tailwind.ts`, `sdks/typescript/src/tailwind-theme.ts`, `sdks/typescript/test/tailwind.test.ts`, `docs/guides/tailwind.md`
- Modify: `sdks/typescript/package.json` (export `"./tailwind"`), `sdks/wasm/examples/README.md` (compiled-CSS recipe for the HTML path)

**Interfaces:**
- Produces: `tw(classes: string): Style` and `createTw(theme: Partial<Theme>): (classes: string) => Style`. Lengths convert at 1 px = 0.75 pt. Supported families: spacing (`p m gap w h min-w max-w min-h max-h inset top right bottom left`), flex (`flex flex-row flex-col flex-wrap items-* justify-* self-* grow shrink basis-*`), typography (`text-<size> text-<color> font-<weight> italic underline line-through leading-* tracking-* text-left|center|right|justify tabular-nums text-pretty text-balance hyphens-auto truncate line-clamp-N`), color (`bg-<color> border-<color>` with `/opacity`), borders (`border border-N border-t… rounded rounded-N rounded-t…`), effects (`opacity-N shadow shadow-sm|md|lg|xl bg-linear-to-r from-<color> via-<color> to-<color>`), arbitrary values (`w-[37px]`, `text-[#0f172a]`).

- [ ] **Step 1: Write the failing tests:**

```ts
test("lowers utilities to the closed style object in points", () => {
  expect(tw("p-4 text-lg font-bold bg-blue-500 rounded-md")).toEqual({
    padding: 12, fontSize: 13.5, lineHeight: 21, fontWeight: 700,
    backgroundColor: "#3b82f6", borderRadius: 4.5,
  });
  expect(tw("w-[37px] tabular-nums text-pretty")).toEqual({
    width: 27.75, fontVariantNumeric: "tabular-nums", textWrap: "pretty",
  });
  expect(tw("bg-linear-to-r from-sky-500 to-indigo-500").backgroundImage)
    .toBe("linear-gradient(90deg, #0ea5e9 0%, #6366f1 100%)");
});

test("names every class it cannot lower", () => {
  expect(() => tw("p-4 hover:bg-red-500 not-a-class")).toThrow(
    'Pressjet cannot lower these classes: "hover:bg-red-500", "not-a-class"',
  );
});

test("later classes win, as in a stylesheet built in class order", () => {
  expect(tw("p-4 p-2").padding).toBe(6);
});
```

Check the hex values against the Tailwind 4 default palette before fixing them in the test; this SDK stores sRGB hex, so convert Tailwind's `oklch` values once in `tailwind-theme.ts` and keep the table.

- [ ] **Step 2: Run** `pnpm --dir sdks/typescript test tailwind`. Expected: FAIL.
- [ ] **Step 3: Implement** as a table of matchers; no dependency on the `tailwindcss` package.
- [ ] **Step 4: Run** the SDK suite and its type check. Expected: PASS.
- [ ] **Step 5: Commit.** `feat(typescript): tw() lowers Tailwind classes to native styles`

### Task 7 (phase 2): Cross-runtime byte identity

**Files:**
- Create: `scripts/check-runtime-parity.py`, `scripts/tests/test_check_runtime_parity.py`
- Modify: `.github/workflows/ci.yml` (job `runtime-parity`), `docs/capabilities.md` (generated: new rows), `CHANGELOG.md`

**Interfaces:**
- Produces: `scripts/check-runtime-parity.py --binary $BIN --wasm sdks/wasm/dist --python --go --browser <chromium>`: renders every document of `spec/fixtures/*.document.json`, `spec/fixtures/templates/*` (expanded) and the 36 gallery samples through the native CLI, Node/WASM (full and core), headless Chromium, Python `LocalRenderer` and Go `Renderer`; prints one SHA-256 per (fixture, runtime); exits non-zero on any difference, listing the first differing object number.

- [ ] **Step 1: Write the unit test** for the comparison and report logic with two fake runtimes (equal, then one differing byte): exit code 0, then 1 with the fixture and runtime named.
- [ ] **Step 2: Run** `python3 -m pytest scripts/tests/test_check_runtime_parity.py`. Expected: FAIL.
- [ ] **Step 3: Implement** and run it for real. Expected: every fixture identical in every runtime. A difference is a bug in the build configuration (float flags, feature sets) to fix here, not to allow-list.
- [ ] **Step 4: Run the plan gates** (`00-design.md` §7). Expected: green.
- [ ] **Step 5: Commit.** `test: byte identity across native, Node, browser, Python and Go on the whole corpus`
