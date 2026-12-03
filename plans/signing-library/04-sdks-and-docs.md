# Phase 4: SDKs, Guide and Example — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make the stateless signing flow usable from every SDK (TypeScript, Go, PHP, Python over HTTP; Rust in-process), document it for integrators who keep their own database, and ship a runnable example that signs an uploaded PDF with a drawn signature using SQLite.

**Architecture:**
- **HTTP SDKs.** Each gains a `signing` group whose methods are thin wrappers of the ten `/v1/signing/*` routes. They encode bytes as base64, decode PDFs and evidence, and add no rule of their own.
- **The envelope stays untouched.** SDKs hand the envelope, revision and events back exactly as the server returned them. They never rebuild them from typed structs, so a field a later server version adds survives a round trip.
- **One shared wire fixture** (`spec/fixtures/signing/wire.json`) pins the request body of every method. All four SDK test suites read it, so the SDKs cannot drift apart.
- **Rust SDK.** `pressjet::signing` re-exports the engine module, and `Renderer` gets wrappers for the operations that need limits.
- **Recipes are tested, not guessed.** A script runs the flow against real PostgreSQL, MySQL and MongoDB in docker before the guide documents them.

**Tech Stack:** TypeScript (vitest, Node 22+), Go 1.26, PHP 8.3 (phpunit, phpstan), Python 3.11+ (pytest, mypy `--strict`), Rust 1.100, MkDocs for `docs/`, docker for the database recipes.

**Spec:** `plans/signing-library/00-design.md` §5.2, §5.9, §6, §8 (SDKs), §9 phase 4. The contract is `spec/openapi.yaml` (phase 3). The operator side is `docs/self-hosting.md`.

## Global Constraints

- **Branch and pushing.** Branch `feat/signing-library`, worktree `.claude/worktrees/signing-library`. Local commits only: no push, no merge.
- **No Rust toolchain on the host.** Cargo runs in docker:
  `docker run --rm --user "$(id -u):$(id -g)" -e CARGO_HOME=/cache/cargo -e CARGO_TARGET_DIR=/cache/target -v "$HOME/.cache/pressjet-signing-library":/cache -v "$PWD":/app -w /app rust:1.100-slim-trixie cargo …`. For fmt and clippy, use image `pressjet-dev:1.100` with `-e CARGO_TARGET_DIR=/cache/target-dev`.
- **Each SDK's own gates**, as its CI job runs them (`.github/workflows/ci.yml`, jobs "TypeScript SDK", "Go SDK", "PHP SDK", "Python SDK"). Run them in a container of the matching language image when the host lacks the tool. Python must pass `mypy --strict src tests`.
- **`docs/sdk-design.md` rules hold:**
  - no runtime dependencies beyond the standard library;
  - SDKs add no behaviour the server lacks and never hide a refusal;
  - names follow each language's style.
- **Envelope, revision and event values are opaque to the SDK.** A method that takes one sends back the same JSON value it received. Typed access is a view over that value (an interface, a `TypedDict`, an array shape, accessor methods), never a rebuild.
- **Retries stay on.** The routes are stateless, so repeating a request is safe. The existing retry policy applies unchanged.
- **Signing bodies carry no `"version": 1`.** The server refuses it there.
- **Secret keys only.** No SDK offers signing from the browser entry points. The WASM SDK is out of scope.
- **Public repository.** Docs go under `docs/` and in each SDK's README. Nothing internal (plans, review notes) goes there.
- **The guarantee statement** of design §5.9 appears in the guide, verbatim in substance.
- **Commit trailer.** Every commit ends with `Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>`.

## The SDK surface (binding for Tasks 1–5)

Eleven methods over the ten routes: `prepare` splits by input kind, because typed languages read better that way.

| Method (TS name) | Route | Input | Returns |
|---|---|---|---|
| `prepareTemplate` | `/v1/signing/prepare` | `templateId`, `data`, `templateSha256?` | `{revision, pdf: bytes}` |
| `preparePdf` | `/v1/signing/prepare` | `pdf: bytes`, `fields[]` | `{revision}` |
| `open` | `/open` | `revision`, `recipients[]`, `expiresAt?` | transition |
| `view` | `/view` | `envelope`, `token` | view |
| `decide` | `/decide` | `envelope`, `token`, `decision`, `client?`, `signatureImage?: bytes`, `initialsImage?: bytes` | `{receipt, transition \| null}` |
| `revoke` | `/revoke` | `envelope` | transition |
| `seal` | `/seal` | `envelope`, `pdf: bytes`, `images?: bytes[]` | `{transition, pdf: bytes, evidence: bytes}` |
| `void` | `/void` | `envelope`, `reason` | transition |
| `voidCopy` | `/void-copy` | `envelope`, `pdf: bytes`, `label?` | `pdf: bytes` |
| `effects` | `/effects` | `envelope` | `effects[]` |
| `verify` | `/verify` | `envelope`, `events?` | nothing; a refusal raises |

Names per language:

| | Group | Methods |
|---|---|---|
| TypeScript | `pressjet.signing` | `prepareTemplate`, `preparePdf`, `open`, `view`, `decide`, `revoke`, `seal`, `void`, `voidCopy`, `effects`, `verify` |
| Go | `client.Signing()` | `PrepareTemplate`, `PreparePDF`, `Open`, `View`, `Decide`, `Revoke`, `Seal`, `Void`, `VoidCopy`, `Effects`, `Verify` |
| PHP | `$client->signing()` | `prepareTemplate`, `preparePdf`, `open`, `view`, `decide`, `revoke`, `seal`, `void`, `voidCopy`, `effects`, `verify` |
| Python | `client.signing` (and on the async client) | `prepare_template`, `prepare_pdf`, `open`, `view`, `decide`, `revoke`, `seal`, `void`, `void_copy`, `effects`, `verify` |

- **A transition** is `{envelope, events, effects}`.
- **Opaque values per language:**
  - TypeScript: `Envelope`, `Revision` and `SigningEvent` are interfaces over the plain parsed objects.
  - Python: the same three are `TypedDict`s.
  - PHP: arrays, with documented shapes.
  - Go: named types over `json.RawMessage`, with accessor methods (`ID()`, `Version()`, `Status()` for the envelope; `Seq()`, `Type()` for an event). A Go struct would drop members it does not know, so structs are not used for these three.
- **Effects, receipts and views** are ordinary typed values. The SDK only reads them.
- **Error codes.** Every SDK's code enumeration gains the signing codes:
  `clock_behind`, `consent_required`, `decision_already_recorded`, `decline_has_signature_values`, `distinct_recipients_required`, `envelope_closed`, `envelope_expired`, `envelope_seal_invalid`, `envelope_version_unsupported`, `event_chain_broken`, `expiry_invalid`, `incompatible_template`, `invitation_invalid`, `layout_invalid`, `prepared_pdf_too_large`, `prior_acceptance_changed`, `recipient_count_mismatch`, `revision_hash_mismatch`, `signature_image_invalid`, `signature_image_missing`, `signature_initials_invalid`, `signature_name_invalid`, `signer_count_invalid`, `signing_failed`, `signing_field_invalid`, `signing_keys_not_configured`, `template_changed`, `void_reason_invalid`, `waiting_for_previous_signer`.
  Add each one only if the SDK does not list it already.
- **Integration tests.** Where the SDK already has an integration test against a real server (for example `sdks/go/integration_test.go`, `sdks/python/tests/test_integration.py`), add one signing test next to it: prepare an own PDF, open, and `view` with the first signer's token. It is skipped when `GET /v1/info` does not list `signing`.
- **Problem extension members.** The API error exposes `max`, `expected`, `maxBytes`, `seq` and `diagnostics`. Use a generic map of the problem document's extra members if the SDK has none yet, and name it the way that SDK names things.

## Review Focus

1. **An SDK that rebuilds the envelope.** A typed round trip that drops or reformats a member breaks the seal on the next call. Each SDK test sends an envelope carrying an unknown member `"futureField": {"a": 1.50}` and asserts the request body contains it byte-for-value. Tasks 2–5, test `the_envelope_goes_back_untouched` (named in each language's style).
2. **Bytes in and out.** PDFs, PNGs and the evidence are bytes in the SDK and base64 on the wire, in both directions. A drawn signature passed as bytes must arrive as standard base64. Tasks 2–5, through the shared wire fixture.
3. **A refusal with details.** `signer_count_invalid` must surface with its code and `max: 32`, not as a generic error. Tasks 2–5, test `refusals_keep_their_code_and_details`.
4. **A real database rewrites the JSON.** PostgreSQL `jsonb`, MySQL `JSON` and MongoDB documents each change key order or number spelling. The flow must still verify on each. Task 7, `scripts/check-signing-recipes.py`.
5. **A person follows the example cold.** From a fresh clone with only a running server, the README's commands must produce a sealed PDF. Task 9, `--self-test` plus the README walk-through.

---

## File Structure

| File | Responsibility |
|---|---|
| `spec/fixtures/signing/wire.json` (create) | For each of the eleven methods: the path, the expected request body, a canned response and the expected decoded result. |
| `sdks/typescript/src/signing.ts` (create), `src/{client,types,errors,index}.ts`, tests, README (modify) | TypeScript group. |
| `sdks/go/signing.go`, `signing_test.go` (create), `client.go`, `errors.go`, README (modify) | Go group. |
| `sdks/php/src/Signing.php` (create), `src/Client.php`, `src/ErrorCode.php`, tests, README (modify) | PHP group. |
| `sdks/python/src/pressjet/_signing.py` (create), `_client.py`, `_types.py`, `_errors.py`, `__init__.py`, tests, README (modify) | Python group, sync and async. |
| `crates/pressjet/src/lib.rs`, `tests/pipeline.rs`, `docs/guides/rust.md` (modify) | Rust in-process surface. |
| `scripts/check-signing-recipes.py` (create) | The flow against PostgreSQL, MySQL and MongoDB in docker. |
| `docs/signing-library.md` (create), `mkdocs.yml`, `docs/signing.md`, `docs/sdk-design.md`, `docs/sdks.md`, `docs/api/operations.md` (modify) | The integrator guide and its links. |
| `examples/signing/own-database/` (create) | `app.py`, `signer.html`, `README.md`, `sample.pdf`. |
| `CHANGELOG.md` (modify) | One `Added` entry. |

---

### Task 1: The shared wire fixture

**Files:**
- Create: `spec/fixtures/signing/wire.json`
- Modify: `scripts/check-spec.py` (validate the fixture against `spec/openapi.yaml`)

**Interfaces:**
- Produces a JSON document of this shape:

```json
{
  "binaries": {"pdf": "<base64>", "png": "<base64>", "evidence": "<base64>"},
  "envelope": { "...a real sealed envelope...": 0, "futureField": {"a": 1.50} },
  "cases": [
    {"method": "open", "path": "/v1/signing/open",
     "request": {"revision": {"$ref": "revision"}, "recipients": ["ana@example.test", "luis@example.test"]},
     "response": {"envelope": {"$ref": "envelope"}, "events": [], "effects": []}}
  ]
}
```

- **What it holds.**
  - One case per method, eleven in all, each with the exact request body the SDK must send and a canned 200 response.
  - Two refusal cases: `signer_count_invalid` (422, `max: 32`) and `envelope_seal_invalid` (422).
- **Where the values come from.** The real values are the frozen fixtures in `spec/fixtures/envelope/agreement-v2/` (envelope, events) and a small PNG. The `envelope` carries the extra member `futureField` so SDK tests can prove it survives.
- **`"$ref"`** is a fixture-local shorthand that each test harness expands; document it at the top of the file in a `"_readme"` member.
- **`scripts/check-spec.py`** checks every case's `request` against the matching OpenAPI request schema, after `$ref` expansion and with `futureField` removed.

- [ ] **Step 1:** Extend `scripts/check-spec.py` with the fixture check. Run it: FAIL (file missing).
- [ ] **Step 2:** Write the fixture.
- [ ] **Step 3:** Run `python3 scripts/check-spec.py`. Expected: PASS.
- [ ] **Step 4:** Commit `test(spec): shared wire fixture for the signing SDK methods`.

---

### Task 2: TypeScript SDK

**Files:**
- Create: `sdks/typescript/src/signing.ts`, a test file next to the existing client tests
- Modify: `sdks/typescript/src/{client,types,errors,index}.ts`, `sdks/typescript/README.md`

**Interfaces:**
- Consumes: `spec/fixtures/signing/wire.json` (Task 1); the client's private JSON transport.
- Produces: `pressjet.signing`, an object with the eleven methods of the surface table. Exported types:
  - `Envelope`, `Revision`, `SigningEvent`, `Effect`, `Receipt`, `SignerView`, `Transition`;
  - `SigningField`, `Decision`, `ClientFacts`;
  - `PreparedTemplate`, `Decided`, `Sealed`.
- Binary inputs take the SDK's existing `BinaryInput`; binary outputs are `Uint8Array`.

- [ ] **Step 1: Write the failing tests.**
  - One table-driven test over `wire.json`'s cases asserts the path, the request body (deep equal) and the decoded result.
  - `the envelope goes back untouched`.
  - `refusals keep their code and details`.
  - A type-level check that `signing.verify` returns `Promise<void>`.
- [ ] **Step 2:** Run the SDK's test command. Expected: FAIL.
- [ ] **Step 3:** Implement. Add the codes and the extension members to `errors.ts`.
- [ ] **Step 4:** Run the SDK's full CI commands (lint, typecheck, test, build). Expected: PASS.
- [ ] **Step 5:** Add a README section "Signing with your own database": a 25-line example covering prepare, open, decide and seal, with a link to `docs/signing-library.md`. Commit `feat(sdk-typescript): signing group for the stateless envelope routes`.

---

### Task 3: Go SDK

**Files:**
- Create: `sdks/go/signing.go`, `sdks/go/signing_test.go`
- Modify: `sdks/go/client.go`, `sdks/go/errors.go`, `sdks/go/README.md`, `sdks/go/example_test.go`

**Interfaces:**
- Produces: `func (c *Client) Signing() *Signing`, with the eleven methods. Each takes `ctx context.Context` first.
- `Envelope`, `Revision` and `Event` are named types over `json.RawMessage`:
  - they implement `json.Marshaler`/`Unmarshaler` by passing the bytes through;
  - their accessors parse lazily;
  - `Envelope.JSON() []byte` returns the exact bytes to store.
- `Transition{Envelope Envelope; Events []Event; Effects []Effect}`.

- [ ] **Step 1: Write the failing tests** over `wire.json` with `httptest.Server`, plus `TestTheEnvelopeGoesBackUntouched` and `TestRefusalsKeepTheirCodeAndDetails`. The first compares the request's `envelope` bytes with the fixture's after compacting both.
- [ ] **Step 2:** `go test ./...`. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** `go vet ./... && go test ./...`, plus the CI job's other commands. Expected: PASS.
- [ ] **Step 5:** Add the README section and an `ExampleSigning_Open`. Commit `feat(sdk-go): signing group for the stateless envelope routes`.

---

### Task 4: PHP SDK

**Files:**
- Create: `sdks/php/src/Signing.php`, a test class in the existing tests directory
- Modify: `sdks/php/src/Client.php`, `sdks/php/src/ErrorCode.php`, `sdks/php/README.md`

**Interfaces:**
- Produces: `Client::signing(): Signing`, with the eleven methods.
- Envelope, revision and events are `array<string, mixed>`, decoded with `JSON_BIGINT_AS_STRING` off and re-encoded with `JSON_PRESERVE_ZERO_FRACTION | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE`.
- **Empty objects.** PHP decodes `{}` as `[]`, so decode envelopes with objects as `stdClass` where a member is an object that may be empty (event `data` of a `revoked` event is `{}`). The round-trip test must include such an event.
- phpstan array shapes document the types.

- [ ] **Step 1: Write the failing tests** over `wire.json`, plus `testTheEnvelopeGoesBackUntouched` (with a `revoked` event's empty `data` in the events list) and `testRefusalsKeepTheirCodeAndDetails`.
- [ ] **Step 2:** `composer test`, or the CI job's command. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run phpunit and phpstan. Expected: PASS.
- [ ] **Step 5:** Add the README section. Commit `feat(sdk-php): signing group for the stateless envelope routes`.

---

### Task 5: Python SDK

**Files:**
- Create: `sdks/python/src/pressjet/_signing.py`, `sdks/python/tests/test_signing.py`
- Modify: `sdks/python/src/pressjet/{_client,_types,_errors,__init__}.py`, `sdks/python/README.md`

**Interfaces:**
- Produces: `Client.signing` and `AsyncClient.signing` (use the async client's actual name), with the eleven methods. Follow the existing `_Operations` + `_Call` pattern so sync and async share the request builders.
- `Envelope`, `Revision` and `SigningEvent` are `TypedDict`s with `total=False` where members are optional.
- Return types are frozen dataclasses or `TypedDict`s consistent with the module's existing results: `PreparedTemplate`, `Decided`, `Sealed`, `Transition`.

- [ ] **Step 1: Write the failing tests** over `wire.json` for both clients, plus `test_the_envelope_goes_back_untouched` and `test_refusals_keep_their_code_and_details`.
- [ ] **Step 2:** `pytest`. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** `pytest`, `mypy --strict src tests` and the CI job's lint. Expected: PASS.
- [ ] **Step 5:** Add the README section. Commit `feat(sdk-python): signing group for the stateless envelope routes`.

---

### Task 6: Rust SDK, in-process

**Files:**
- Modify: `crates/pressjet/src/lib.rs`, `crates/pressjet/tests/pipeline.rs`, `crates/pressjet/README.md`, `docs/guides/rust.md`

**Interfaces:**
- Produces:

```rust
/// The signing flow over an envelope you store yourself.
pub mod signing { pub use pressjet_engine::envelope::*; }

impl Renderer {
    pub fn prepare_signing_template(&self, input: &signing::TemplateInput<'_>, keys: &signing::KeyRing)
        -> Result<signing::Prepared, signing::EnvelopeError>;
    pub fn prepare_signing_pdf(&self, pdf: &[u8], fields: &[signing::FieldInput], revision_id: [u8; 24],
        keys: &signing::KeyRing) -> Result<signing::Revision, signing::EnvelopeError>;
    pub fn seal_envelope(&self, envelope: &signing::Envelope, pdf: &[u8], images: &[&[u8]], signer: &Signer,
        now: signing::Instant, keys: &signing::KeyRing) -> Result<signing::Sealed, signing::EnvelopeError>;
    pub fn void_copy(&self, envelope: &signing::Envelope, pdf: &[u8], label: Option<&str>, signer: &Signer,
        now: signing::Instant, keys: &signing::KeyRing) -> Result<Vec<u8>, signing::EnvelopeError>;
}
```

- The four wrappers pass `self.limits()` and apply the renderer's input-size check (`check_bytes`) to the PDF and images first.
- The pure operations (`open`, `view`, `decide`, `revoke`, `void`, `effects`, `verify`) are called straight from `pressjet::signing`.

- [ ] **Step 1: Write the failing test** `a_whole_agreement_runs_in_process` in `tests/pipeline.rs`:
  - run prepare (own PDF from `spec/fixtures/stamp/chrome.pdf`), open, two decisions, seal and verify, using only the `pressjet` crate's exports;
  - the caller supplies the clock (`signing::Instant::from_unix_millis`) and the revision id.
- [ ] **Step 2:** `$CARGO test -p pressjet --locked`. Expected: FAIL to compile.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run fmt, workspace clippy `-D warnings` and `cargo test --workspace --locked`. Then run `scripts/package-rust-sdk.sh 0.1.0-beta.9 <tmp>` in the dev image, as CI does. Expected: PASS.
- [ ] **Step 5:** Add a "Signing with your own database" section to `docs/guides/rust.md` and the crate README. It says who supplies the clock and randomness, and where the key ring comes from. Commit `feat(sdk-rust): in-process signing surface`.

---

### Task 7: Recipes proven on real databases

**Files:**
- Create: `scripts/check-signing-recipes.py`

**Behaviour:** `--server URL --key KEY --engine postgres|mysql|mongodb|all`.

- **Setup.** For each engine, start the database in docker (`postgres:18`, `mysql:9`, `mongo:8`, each with `--rm` on a random port), create the schema the guide will show, and run the flow through plain HTTP as `scripts/check-signing-library.py` does.
- **Storage.** The envelope is stored the way that engine would idiomatically hold it:
  - PostgreSQL: a `jsonb` column, a `version integer`, and `UPDATE … WHERE id = $1 AND version = $2`. Events go in a table with `UNIQUE (envelope_id, seq)` and a `jsonb` body.
  - MySQL: a `JSON` column, a version column, the same conditional update, and the same events table with a unique key.
  - MongoDB: one document per envelope with the envelope as a sub-document. The compare-and-swap is `update_one({"_id": id, "envelope.version": v}, …)`. Events go in a collection with a unique index on `(envelopeId, seq)`.
- **Checks.** After every transition the script reads the envelope back *from the database's own JSON output* and sends that to the next call. It finishes with `verify` and prints, per engine, whether the stored text differed from what PressJet returned (key order, number spelling).
- **Drivers.** The Python drivers (`psycopg`, `pymysql`, `pymongo`) are installed inside a `python:3.12-slim` container that the script's README comment shows how to run. The script itself imports them lazily per engine. Nothing is added to the repository's dependency files.
- **If an engine breaks the seal,** stop and report the exact value that changed. That is a finding for the controller, not something to work around in the script.

- [ ] **Step 1:** Write the script.
- [ ] **Step 2:** Start a server (commands in `scripts/check-signing-library.py`'s header) and run `--engine all`. Expected: exit 0 for all three, with the per-engine summary.
- [ ] **Step 3:** Commit `feat(scripts): prove the signing storage recipes on PostgreSQL, MySQL and MongoDB`.

---

### Task 8: The integrator guide

**Files:**
- Create: `docs/signing-library.md`
- Modify: `mkdocs.yml` (nav, under "Signing": `Signing with your own database: signing-library.md`), `docs/signing.md` (a short "two ways to run signing" pointer at the top), `docs/sdk-design.md` (the signing group in the client table), `docs/sdks.md`, `docs/api/operations.md` (a pointer), `CHANGELOG.md`

**Contents of `docs/signing-library.md`, in this order:**
1. **What it is and when to choose it** over `pressjet signing serve` (the pilot with its own PostgreSQL). Two short paragraphs and a comparison table.
2. **The flow in one picture:** prepare → open → (view, decide)×N → seal → optionally void. Under each step, say what you store and what you send.
3. **The storage contract,** the four rules of design §5.2, each with what goes wrong if skipped.
4. **What you may and may not do with the stored envelope.**
   - Allowed: store it whole or split across columns.
   - Not allowed: changing a value, dropping a member, storing instants with less than millisecond precision, padded `CHAR`, trimming, case-folding collations.
5. **Recipes** for PostgreSQL, MySQL and MongoDB. Use the exact schema and statements Task 7 ran, and nothing that script did not run.
6. **Effects:** what `invite`, `seal` and `notifyCompletion` mean, how to deduplicate by `effectId`, and that the invitation token is a bearer secret.
7. **The signer's page:** what `view` returns, how to place boxes with `rasterize`, drawn signatures (PNG limits, keep the PNG by hash, send it again to `seal`), and `examples/signing/custom-ui`.
8. **Own PDFs:** the refusals (signed, encrypted, form fields), coordinates, and field rules.
9. **Voiding and voided copies.**
10. **Errors you will meet and what to do.** One table, linking `docs/errors.md`: `envelope_seal_invalid`, `clock_behind`, `envelope_expired`, `decision_already_recorded`, `signature_image_missing`, and a version conflict in your own database.
11. **What is guaranteed.** The §5.9 statement, then what the sealed PDF and evidence prove, and how to check them with `scripts/verify_signing_agreement.py --events`.
12. **Operating it:** a link to `self-hosting.md` for the key ring, rotation, clock and load.

A code sample appears once per step, in Python, with a tab or a link to the same step in the other SDK READMEs. Do not repeat every sample in five languages.

- [ ] **Step 1:** Write the page and the link changes.
- [ ] **Step 2:** Build the docs site the way CI does (see the "Website" workflow) and confirm the page renders and the nav entry exists. Run the repository's link checker if it has one (`tools/docs/repository_links.py`).
- [ ] **Step 3:** Commit `docs(signing): guide to signing with your own database`.

---

### Task 9: Runnable example with SQLite and a drawn signature

**Files:**
- Create: `examples/signing/own-database/{app.py,signer.html,README.md,sample.pdf}`

**Behaviour:**
- **`app.py`** uses only the Python SDK and the standard library (`http.server`, `sqlite3`). It needs `PRESSJET_URL` and `PRESSJET_API_KEY` for a server with a key ring and a certificate.
- **Owner side:**
  - `python app.py serve` opens a page listing agreements.
  - `POST /agreements` takes an uploaded PDF, or falls back to `sample.pdf`, plus two emails.
  - It calls `prepare_pdf` with two signature boxes at fixed coordinates near the bottom of page 1, then `open`.
  - It prints each signer's link (the token goes in the URL fragment) to the console instead of sending email.
- **Signer side:** `signer.html` loads the view from the app, shows the page image (through the server's `rasterize`), and offers a canvas to draw a signature (600×200, exported as PNG) or a typed name. It posts the decision to the app, which calls `decide` with the client's IP and user agent.
- **Storage:** the tables are `envelopes`, `events` and `files`, as in `scripts/check-signing-library.py`. Saves follow the contract (insert-if-absent, version-checked update, events in the same transaction). Drawn PNGs are kept by hash.
- **Effects:** the app runs them after each save: `invite` prints the link, `seal` seals and stores the PDF and evidence, `notifyCompletion` prints a line.
- **`python app.py --self-test`** runs the whole flow without a browser, with a generated PNG as the drawn signature, and exits 0 when the sealed PDF verifies with the server's `verify`.
- **`README.md`:** five commands from a fresh clone to a sealed PDF, what each file does, and what to change for a real application (authentication, email, your own database).

- [ ] **Step 1:** Write the example.
- [ ] **Step 2:** Start a server and run `python app.py --self-test`. Expected: exit 0. Then run `serve`, open the two signer links in the browser pane, draw a signature, type the second name, and download the sealed PDF. Save a screenshot of the signer page and the first page of the sealed PDF to the scratchpad for the hand-off.
- [ ] **Step 3:** Commit `feat(examples): sign an uploaded PDF with your own SQLite database`.

---

## Whole-phase verification (after Task 9, reported in the hand-off)

- Every SDK's CI commands pass.
- `cargo test --workspace --locked` and the Rust SDK packaging check pass.
- `scripts/check-spec.py` passes.
- `scripts/check-signing-recipes.py --engine all` and `examples/signing/own-database/app.py --self-test` pass against one freshly started server.
- The docs site builds.
