# Phase 3: Stateless Signing Operations on `pressjet serve` — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Expose the phase 2 `pressjet_engine::envelope` module as ten stateless HTTP operations, `POST /v1/signing/{prepare,open,view,decide,revoke,seal,void,void-copy,effects,verify}`, on the ordinary `pressjet serve`. The integrator keeps every record in their own database and PressJet stores nothing.

**Architecture:**
- **One engine operation.** A single new engine `Operation::Signing` covers the ten routes. The server reads the sub-operation from the path, adds the clock value (and, for template preparation, the template and a random revision id), and sends one job to a worker.
- **The worker.** It runs `envelope::run_job`. That function returns JSON in every case: either `{"ok": result}` or `{"error": {code, status, details}}`.
- **What the server sends back.** It turns the worker's JSON into the response, or into an RFC 9457 problem document with the details as extension members.
- **Keys and certificate.** The key ring reaches workers in the job trailer, the way the signing certificate already does.
- **Permission.** Because it is one `Operation`, the existing key permission model (one name per operation) covers it with the name `signing`.

**Tech Stack:** Rust 1.100 (engine, server: axum 0.8, tokio), Python 3.11 (verifier and end-to-end scripts: stdlib `sqlite3` and `urllib`; pyHanko and openssl for the existing verifier), OpenAPI 3.1.

**Spec:** `plans/signing-library/00-design.md` §5.2, §5.7, §5.9–§5.11, §6, §8 (end to end), §9 phase 3. It builds on phase 2 (`plans/signing-library/02-envelope.md`, code in `crates/pressjet-engine/src/envelope*`).

## Global Constraints

- **Branch and pushing.** Branch `feat/signing-library`, worktree `.claude/worktrees/signing-library`. Local commits only: no push, no merge.
- **Docker for every cargo command.** There is no Rust toolchain on the host.
  - Tests and builds: `docker run --rm --user "$(id -u):$(id -g)" -e CARGO_HOME=/cache/cargo -e CARGO_TARGET_DIR=/cache/target -v "$HOME/.cache/pressjet-signing-library":/cache -v "$PWD":/app -w /app rust:1.100-slim-trixie cargo …`, written `$CARGO …`.
  - fmt and clippy: the same command with image `pressjet-dev:1.100` and `-e CARGO_TARGET_DIR=/cache/target-dev`, written `$DEV …`.
  - `$CARGO` and `$DEV` are placeholders, not shell variables. Capture exit codes with `; echo EXIT=$?`.
- **Gates.**
  - Before every commit: `$DEV fmt --all --check`, `$DEV clippy --workspace --all-targets --locked -- -D warnings`, and `$CARGO test --workspace --locked`.
  - Tasks touching `spec/`: also `python3 scripts/check-spec.py`.
- **No new crate dependencies.** `getrandom` is already a server dependency.
- **The engine stays pure.** The clock value and the random revision id come from the server. `run_job` takes them from the job body.
- **Wire names**, verbatim from the design:
  - Routes are `/v1/signing/prepare`, `/open`, `/view`, `/decide`, `/revoke`, `/seal`, `/void`, `/void-copy`, `/effects` and `/verify`.
  - The key permission is `signing`.
  - The environment variables are `PRESSJET_SIGNING_KEYS` and `PRESSJET_SIGNING_KEYS_FILE`.
- **Errors use the existing problem document** (`type`, `title`, `status`, `code`, `requestId`, `detail`). Details are extension members: `max`, `expected`, `maxBytes`, `seq`, `diagnostics` and `reason`. Codes and statuses come from `EnvelopeError::code()` and `http_status()`. Never invent new ones here.
- **Results are never cached.** Effects carry invitation tokens, and every body carries a fresh clock value.
- **Secret keys only.** A publishable key with `signing` is refused when the key file loads, as `sign` is.
- **No per-operation request limit.** The operator's `PRESSJET_MAX_REQUEST_BYTES` applies.
- **The pilot does not change.** That means `pressjet signing serve` and its routes, tables, tokens and evidence v1.
- **Public repository.** User documentation in `docs/` is limited to what Task 6 names. The full guide is phase 4.
- **Commit trailer.** Every commit ends with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Decisions this plan makes

1. **One `Operation::Signing = 14`, not ten.**
   - Its permission name is `signing`. `operation_name` maps it there because `path()` returns `/v1/signing`.
   - `Operation::from_path` recognises `/v1/signing/<op>` for the ten sub-operation names and nothing else. An unknown name is 404 `not_found`.
   - With one operation there is no key-file format change: the design expected a group permission, and this makes it an ordinary one.
2. **All ten run in a worker.**
   - The design required a worker only for operations that read a PDF or an image. Running the pure ones there too keeps one code path, one error path and one place for the key ring.
   - Cost: a worker slot and about a millisecond per `view`. Admission and queue limits apply to signing like any other operation.
3. **Job body.**
   - The server forwards the client's JSON object unchanged under `input`, and adds `{"operation": "<sub-op>", "now": "<Instant>", "input": {...}}`.
   - For template preparation it also adds `"template": {"id", "sha256", "json": <template JSON>}` and `"revisionId": "<base64url of 24 random bytes>"`.
   - For own-PDF preparation it adds only `revisionId`. The server generates `revisionId` for both kinds.
4. **Worker result.**
   - `run_job` always returns `Ok(bytes)` of JSON: `{"ok": <result>}` or `{"error": {"code", "status", "details"?}}`.
   - A malformed job, which the server should never send, is `{"error": {"code": "invalid_request", "status": 400, "details": "<serde message>"}}`.
   - Client input errors (bad base64, unknown members, missing fields) are the same `invalid_request` 400, with a short message.
5. **Key ring trailer.** The job trailer gains a second optional section: the raw key-ring JSON bytes. It is sent only for `Operation::Signing`, as the signer is sent only for `Sign`/`SealSigning`/`Signing`. The worker parses it per job with `KeyRing::from_json`.
6. **Certificate.** `seal` and `void-copy` answer 501 `signing_not_configured` in the server, before admission, when no certificate is configured. The other eight do not need it. The signer travels with every `Signing` job so the worker code stays simple.
7. **Template access.** Any key with `signing` may prepare any template in the server's registry, as the design's trust domain says. Without a registry, template preparation answers 404 `not_found`.
8. **Duplicate kids in the key ring are refused.** This was a deferred phase 2 minor: `KeyRing::from_json` currently keeps the last duplicate, and the server is where operators write the file.
9. **`verify`.** It answers 200 `{"valid": true}` on success and a problem document (`envelope_seal_invalid` or `event_chain_broken` with `seq`) on failure.

## Request and response shapes (JSON; PDFs and PNGs are standard base64)

| Route | Request `input` | `ok` result |
|---|---|---|
| prepare (template) | `{templateId, templateSha256?, data}` | `{revision, pdf}` |
| prepare (own PDF) | `{pdf, fields: [{role, mark, page, x, y, width, height}]}` | `{revision}` |
| open | `{revision, recipients: [email], expiresAt?}` | transition |
| view | `{envelope, token}` | view |
| decide | `{envelope, token, decision: {action, name?, initials?, revisionId, pdfSha256, priorAcceptanceId?, consentVersion?, consent}, client?: {ipAddress?, userAgent?}, signatureImage?, initialsImage?}` | `{receipt, transition}` (`transition` null on an identical repeat) |
| revoke | `{envelope}` | transition |
| seal | `{envelope, pdf, images?: [png]}` | `{transition, pdf, evidence}` |
| void | `{envelope, reason}` | transition |
| void-copy | `{envelope, pdf, label?}` | `{pdf}` |
| effects | `{envelope}` | `{effects}` |
| verify | `{envelope, events?}` | `{valid: true}` |

- A transition is `{envelope, events, effects}`.
- `envelope`, `revision` and `events` are the phase 2 JSON values, passed through as-is.
- `prepare` is one route. The input kind is chosen by the presence of `templateId` versus `pdf`. Both or neither gives `invalid_request`.

## Review Focus

1. **A worker error that loses its code.** A failure inside `run_job` must reach the client as the envelope code with its details, never as `invalid_document` or `internal_error`. Task 2, `signing_errors_keep_their_codes_and_details`.
2. **Tokens leaking through the cache or logs.** Repeating an identical `open` must not be served from the cache. The access log must not contain the body. Task 3, `signing_results_are_never_cached`.
3. **A publishable key, or a server without a key ring.** A browser key must never reach envelope state. Without `PRESSJET_SIGNING_KEYS`, every route answers 501 `signing_keys_not_configured`, not 404 or 500. Task 3, `signing_needs_a_secret_key_and_a_key_ring`.
4. **The integrator's database rewrites the JSON between calls.** The end-to-end script stores the envelope in SQLite as text, re-serialised with sorted keys. The flow must still verify. Task 4, `scripts/check-signing-library.py`.
5. **An unknown sub-operation or method.** `/v1/signing/delete` gives 404, and `GET /v1/signing/view` gives 405. Neither should panic or reach a worker. Task 3, `unknown_signing_routes_are_not_found`.

---

## File Structure

| File | Responsibility |
|---|---|
| `crates/pressjet-engine/src/operation.rs` (modify) | `Operation::Signing = 14`, path `/v1/signing`, `from_path` for `/v1/signing/<op>`, `SIGNING_OPERATIONS`. |
| `crates/pressjet-engine/src/envelope/job.rs` (create) | `run_job`: parse the job body, dispatch the ten sub-operations, serialise `ok` or `error`. |
| `crates/pressjet-engine/src/envelope/keys.rs` (modify) | Refuse duplicate kids. |
| `crates/pressjet-engine/src/{lib,job}.rs` (modify) | Export `run_signing`; `run` refuses `Signing` (it needs a key ring). |
| `crates/pressjet-server/src/{config,protocol,pool,worker,server,keys}.rs` (modify) | Key-ring config, trailer, no cache, worker dispatch, routes, problem mapping, permission. |
| `crates/pressjet-server/tests/service.rs` (modify) | HTTP tests. |
| `spec/openapi.yaml`, `docs/errors.md`, `docs/self-hosting.md` (modify) | Contract, codes and configuration. |
| `scripts/check-signing-library.py` (create) | End-to-end flow over HTTP with SQLite storage. |
| `scripts/verify_signing_agreement.py` (modify), `spec/fixtures/envelope/agreement-v2/` (create) | Accept evidence v2, with an optional chain check against exported events; frozen v2 artifacts. |
| `CHANGELOG.md` (modify) | One `Added` entry. |

---

### Task 1: `Operation::Signing` and the key ring guard

**Files:**
- Modify: `crates/pressjet-engine/src/operation.rs`, `crates/pressjet-engine/src/job.rs`, `crates/pressjet-engine/src/envelope/keys.rs`, the engine tests next to them.
- Modify: `crates/pressjet-server/src/keys.rs`, for the publishable refusal and default operations.

**Interfaces:**
- Produces:

```rust
// operation.rs
Operation::Signing = 14            // in Operation::ALL (now 12 entries); path() == "/v1/signing"
pub const SIGNING_OPERATIONS: [&str; 10] =
    ["prepare", "open", "view", "decide", "revoke", "seal", "void", "void-copy", "effects", "verify"];
impl Operation { pub fn signing_operation(path: &str) -> Option<&'static str>; }  // "/v1/signing/seal" -> Some("seal")
// from_path("/v1/signing/seal") == Some(Signing); from_path("/v1/signing") == None; from_path("/v1/signing/x") == None
// content_type(Signing) == "application/json"
```

- **`job.rs`:** `run(Operation::Signing, …)` returns `Error::request("Signing jobs need a key ring")`. Signing jobs go through `run_signing` (Task 2).
- **Server `keys.rs`:**
  - `default_operations(Kind::Secret)` includes `Signing`. It is `Operation::ALL`, so this happens automatically; check it.
  - A publishable key listing `"signing"` is refused at load with the same kind of message `sign` gets.
  - `Kind::Publishable` defaults never include it.
- **`KeyRing::from_json`:** a duplicate kid → `signing_keys_not_configured`. Use a map visitor that errors on a repeated key; serde's default map keeps the last value.

- [ ] **Step 1: Write the failing tests.**
  - `operation.rs`: add `signing_paths_map_to_one_operation`. It covers all ten names, `"/v1/signing"`, `"/v1/signing/"`, `"/v1/signing/seal/x"` and `"/v1/signing/SEAL"`, plus `operation_name`-style `path().trim_start_matches("/v1/")` == `"signing"`.
  - Server `keys.rs`: add `publishable_keys_cannot_sign_envelopes`.
  - `envelope/tests/foundations.rs`: add `key_rings_refuse_duplicate_kids`, using `{"current":"a","keys":{"a":"…","a":"…"}}`.
- [ ] **Step 2: Run them.** Expected: FAIL.
- [ ] **Step 3: Implement.** Check every exhaustive `match` on `Operation` in the workspace: the engine, the server (`server.rs`, `pool.rs`, `metrics.rs`, `mcp/`) and the Rust SDK `crates/pressjet`. Give `Signing` a sensible arm. In MCP and the Rust SDK it is not offered, in the same way as `PrepareSigning`.
- [ ] **Step 4: Run the gates.** Expected: PASS.
- [ ] **Step 5: Commit.** Message: `feat(signing): one Signing operation for the ten envelope routes`.

---

### Task 2: `envelope::run_job`, the worker's side

**Files:**
- Create: `crates/pressjet-engine/src/envelope/job.rs`, `crates/pressjet-engine/src/envelope/tests/job.rs`
- Modify: `crates/pressjet-engine/src/envelope.rs`, `crates/pressjet-engine/src/lib.rs`

**Interfaces:**
- Consumes: every phase 2 operation and `EnvelopeError::{code, http_status, details}`.
- Produces:

```rust
// lib.rs
pub use envelope::job::run_job as run_signing;
// envelope/job.rs
pub fn run_job(body: &[u8], limits: &Limits, signer: Option<&Signer>, keys: &KeyRing) -> Vec<u8>;
```

- **Job body** (Decision 3), parsed with `deny_unknown_fields`:

```json
{"operation": "seal", "now": "2026-12-02T10:00:00.000Z", "revisionId": "…", "template": {"id": "…", "sha256": "…", "json": {…}}, "input": {…}}
```

- `revisionId` and `template` appear only for `prepare`.
- Each `input` is a typed struct per the shapes table, with `deny_unknown_fields`.
- PDFs and PNGs are standard base64. Use `crate::images::decode_base64`, as `stamp::run_job` does.
- `seal` and `void-copy` without a signer give `SigningNotConfigured`.
- **Output.** Every successful result is written as `{"ok": …}` and every failure as `{"error": {"code", "status", "details"}}`. The `details` member is omitted when `None`.
- **Base64 in results.** `pdf` and `evidence` go out as standard base64 strings. The prepared template PDF also goes out as base64.
- **Errors.** An input decode error gives `{"code": "invalid_request", "status": 400, "details": "<short message>"}`.

- [ ] **Step 1: Write the failing tests** in `envelope/tests/job.rs`. Each test calls `run_job` with JSON built by hand:
  - `a_whole_flow_runs_through_jobs`:
    - prepare (own PDF from a stamp fixture), then open, view, decide twice (one with a drawn PNG), seal, void, void-copy, effects and verify;
    - after every step, re-serialise the returned envelope through `serde_json::Value` with sorted keys before the next call;
    - assert `ok` each time and `{"valid":true}` at the end.
  - `a_template_is_prepared_from_the_job`: passes the `servicio` template in `template.json` with its sha256, and checks `pdf` decodes to `%PDF-`.
  - `signing_errors_keep_their_codes_and_details`, covering:
    - 33 recipients gives `signer_count_invalid` with `details.max == 32`;
    - a tampered envelope gives `envelope_seal_invalid` with status 422;
    - an event chain with event 2 removed gives `event_chain_broken` with `seq == 2`;
    - a template revision with a non-matching `templateSha256` gives `template_changed` with status 409;
    - `seal` without a signer gives `signing_not_configured` with status 501.
  - `bad_input_is_an_invalid_request`, covering: an unknown member in `input`, bad base64, `prepare` with both `templateId` and `pdf`, an unknown `operation`, and a malformed `now`. Each gives `invalid_request` with status 400.
- [ ] **Step 2: Run them.** Expected: FAIL.
- [ ] **Step 3: Implement** `job.rs` as a thin adapter: parse, call the phase 2 function, serialise. Do not duplicate any rule.
- [ ] **Step 4: Run the gates.** Expected: PASS.
- [ ] **Step 5: Commit.** Message: `feat(envelope): run the ten signing operations as worker jobs`.

---

### Task 3: Server: key ring, trailer, routes and problem documents

**Files:**
- Modify: `crates/pressjet-server/src/{config,protocol,pool,worker,server}.rs`
- Modify: `crates/pressjet-server/tests/service.rs`

**Interfaces:**
- Consumes: `Operation::Signing`, `Operation::signing_operation`, `pressjet_engine::run_signing`, `envelope::{KeyRing, Instant}`.
- **`config.rs`:**
  - `pub signing_keys: Option<Arc<Vec<u8>>>`. It holds the raw JSON, read from `PRESSJET_SIGNING_KEYS`, or from the file named by `PRESSJET_SIGNING_KEYS_FILE`. Setting both is a boot error.
  - It is validated at boot with `KeyRing::from_json`; an invalid ring fails the boot with a message naming the variable.
- **`protocol.rs`:** `encode_job_trailer(signer, keys: Option<&[u8]>)` and the matching read. A job struct gains `keys: Option<Vec<u8>>`. Existing operations send `None`.
- **`pool.rs`:**
  - For `Operation::Signing`, send the signer and the key ring.
  - Signing results skip the cache and in-flight deduplication. Read and store must both be bypassed.
- **`worker.rs`:** for `Operation::Signing`, parse the key ring from the trailer and call `run_signing`. A missing ring cannot happen, because the server checks first. If it does, return the `signing_keys_not_configured` error JSON.
- **`server.rs`**, for `/v1/signing/<op>`, in this order:
  1. the existing operation, method and authentication checks;
  2. `allows(Signing)`;
  3. key ring configured, otherwise 501 `signing_keys_not_configured`;
  4. for `seal` and `void-copy`, a certificate configured, otherwise 501 `signing_not_configured`;
  5. JSON content type;
  6. read the body within the request limit;
  7. build the job body (Decision 3): `now` comes from `SystemTime::now()` as unix ms through `Instant::from_unix_millis`, and `revisionId` comes from `getrandom`;
  8. for `prepare` with `templateId`, look the template up in the registry (404 if absent) and attach its id, digest and parsed JSON;
  9. submit;
  10. parse the worker JSON:
     - `ok` → 200 `application/json` with the result value;
     - `error` → `problem()` with that status, code and title, with the details as extension members (a string `details` goes to `detail`, an object's members are merged).
- **Problem titles.** Add titles for the new codes next to the existing ones in `server.rs`. Each is one short sentence, for example `envelope_seal_invalid` → "The envelope was changed outside PressJet".
- **`info.operations`.** It lists `signing` only when a key ring is configured.

- [ ] **Step 1: Write the failing tests** in `tests/service.rs`. Start the server with `PRESSJET_SIGNING_KEYS` set to the phase 2 test ring and with the test certificate, as the `sign` tests already do.
  - `signing_operations_run_a_whole_agreement`:
    - over HTTP, run prepare (own PDF `spec/fixtures/stamp/chrome.pdf`, two fields), open, view, decide with a drawn PNG, decide typed, seal, void, void-copy, effects and verify;
    - assert the status codes, that `seal` returns a `%PDF-` and an evidence base64, and that `verify` returns `{"valid":true}`.
  - `signing_errors_keep_their_codes_and_details`: a tampered envelope gives 422 with `code` `envelope_seal_invalid` and a `requestId`; 33 recipients gives 422 with `max: 32` as a top-level member.
  - `signing_needs_a_secret_key_and_a_key_ring`:
    - without `PRESSJET_SIGNING_KEYS`, every one of the ten routes gives 501 `signing_keys_not_configured`, and `info.operations` lacks `signing`;
    - a key file with a secret key lacking `signing` gives 403 `forbidden`;
    - a publishable key listing `signing` is refused at boot.
  - `signing_results_are_never_cached`: two identical `effects` calls give `x-pressjet-served: rendered` both times.
  - `unknown_signing_routes_are_not_found`: `/v1/signing/delete` gives 404 and `GET /v1/signing/view` gives 405.
  - `seal_without_a_certificate_is_not_configured`: with a key ring and no certificate, `seal` gives 501 `signing_not_configured` and `open` still works.
- [ ] **Step 2: Run them.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run the gates.** Expected: PASS.
- [ ] **Step 5: Commit.** Message: `feat(server): stateless signing operations under /v1/signing`.

---

### Task 4: End-to-end script with SQLite storage

**Files:**
- Create: `scripts/check-signing-library.py`

**Behaviour:** This is the design's §8 end-to-end check. It takes `--server http://127.0.0.1:PORT`, `--key <secret>` and `--out DIR`. It runs a real flow against a running `pressjet serve` using only the stdlib, and writes the sealed PDF, the evidence (`.p7m`), the final envelope and the events to `--out`.

**Storage contract (§5.2).** The integrator's database is an SQLite file in a temp directory, with tables the script designs:
- `envelopes(id TEXT PRIMARY KEY, version INTEGER, body TEXT)`;
- `events(envelope_id, seq, body, UNIQUE(envelope_id, seq))`;
- `files(sha256 PRIMARY KEY, bytes BLOB)`.

Saving follows the contract:
- insert-if-absent for `open`, and `UPDATE … WHERE version = ?` for every later transition;
- events are appended in the same transaction;
- the envelope `body` is `json.dumps(envelope, sort_keys=True, indent=1)`, so the stored text differs from what PressJet wrote.

**The flow:**
1. Prepare an own PDF (`spec/fixtures/stamp/reportlab.pdf`).
2. Open with two signers.
3. Signer 1 decides with a drawn PNG built in the script: a small solid-colour PNG written with `zlib` and `struct`.
4. Simulate a lost response: run the same decide again and expect the same receipt.
5. Signer 2 decides with a typed name.
6. Seal, storing the PDF and evidence by hash.
7. Verify with the stored events.
8. Check that a concurrent-save conflict is detected: replay a stale version update and expect 0 rows changed.

It prints a JSON summary and exits non-zero on any failure.

- [ ] **Step 1:** Write the script.
- [ ] **Step 2:** Run it against a local server built in docker. The command to start the server is in `scripts/test-server.sh`, and Task 3's environment variables apply. Expected: exit 0.
- [ ] **Step 3:** Commit `feat(scripts): end-to-end signing check with the integrator's own SQLite`.

---

### Task 5: Evidence v2 in the verifier

**Files:**
- Modify: `scripts/verify_signing_agreement.py`, `scripts/check-signing-library.py` (run the verifier as its last step)
- Create: `spec/fixtures/envelope/agreement-v2/`

**Behaviour:**
- **v1 is unchanged.**
- **v2 differs from v1 in these ways:**
  - `format` is `pressjet-signing-evidence-v2`, and `custody` must be `"integrator"`;
  - `project` is absent;
  - `ipAddressSource` is `"integrator"` or absent;
  - `templateId` and `templateSha256` may be null;
  - acceptances may carry `signatureImageSha256` and `initialsImageSha256`, each 64 hex characters;
  - an acceptance with an initials image needs no `initials` text.
- **New `--events events.json`, optional:** it checks the chain without any key.
  - Event hashes are recomputed from the design's formula: SHA-256 of `pressjet-signing-event-v1\0` followed by the canonical event JSON without `hash`. The canonical JSON has the members in the order `envelopeId, seq, type, at, prevHash, data`, compact, and the floats in their shortest f32 form. Reuse the reviewer's reproduction approach.
  - `prevHash` links start at 64 zeros, and `seq` runs 1..n.
  - The event before `sealed` has `hash == evidence.chainHead`.
  - The `sealed` event's `pdfSha256` equals the final PDF's digest.
- [ ] **Step 1:** Add `scripts/tests/test_verify_signing_agreement.py`, or extend the existing test file if one exists.
  - Run Task 4's script once with `--out spec/fixtures/envelope/agreement-v2/` and freeze its output (sealed PDF, evidence, envelope, events) as fixtures.
  - Assert that the verifier accepts them with `--events`. The trust anchor is the test certificate's root, as `scripts/check-native-signing.py` uses it.
  - Then mutate one event and assert refusal.
- [ ] **Step 2:** Run `python3 -m pytest scripts/tests -q`, or the repository's runner. Expected: FAIL.
- [ ] **Step 3:** Implement. Keep the script's dependencies unchanged.
- [ ] **Step 4:** Run it. Expected: PASS.
- [ ] **Step 5:** Commit `feat(scripts): verify evidence v2 and the event chain`.

---

### Task 6: Contract and documentation

**Files:**
- Modify: `spec/openapi.yaml`, `docs/errors.md`, `docs/self-hosting.md`, `CHANGELOG.md`

**What to write:**
- **`spec/openapi.yaml`:** the ten paths with request and response schemas, following the shapes table. Add a shared `Envelope`, `Revision`, `Event`, `Effect`, `Receipt`, `View` and `Transition` set under `components/schemas`. Mark them `additionalProperties: false` where the module refuses unknown fields. Document every error response by code.
- **`docs/errors.md`:** add every new code with its status and one line on what to do. The new codes are:
  - `envelope_seal_invalid`, `envelope_version_unsupported`, `invitation_invalid`, `signing_keys_not_configured`;
  - `signing_field_invalid`, `signature_image_invalid`, `signature_image_missing`;
  - `expiry_invalid`, `void_reason_invalid`, `event_chain_broken`, `clock_behind`, `signing_failed`, `invalid_request`;
  - the reused pilot codes (§5.10), if they are not listed yet.
- **`docs/self-hosting.md`:** add `PRESSJET_SIGNING_KEYS` and `PRESSJET_SIGNING_KEYS_FILE` with the ring format and how to generate a secret (`openssl rand -base64 32 | tr '+/' '-_' | tr -d '='`). Explain rotation (add a kid, switch `current`, keep the old kid until no envelope uses it) and the request-size note from §6 (34 MiB for the full caps).
- **`CHANGELOG.md`:** under `Unreleased` → `Added`, add "Stateless signing operations under `/v1/signing/*` that keep every record in the integrator's own database."
- [ ] **Step 1:** Write the changes, then run `python3 scripts/check-spec.py`. Expected: valid.
- [ ] **Step 2:** Run the gates.
- [ ] **Step 3:** Commit `docs(signing): contract, codes and configuration for /v1/signing`.

---

## Manual check (after Task 6, reported in the hand-off, not committed)

Run `scripts/check-signing-library.py` against a server started with the test key ring and certificate. Then open the sealed PDF it produced with `pdfsig` and render page 1 with `pdftoppm`. Report the summary JSON and where the marks landed.
