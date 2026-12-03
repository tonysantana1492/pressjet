# Phase 5: The Pilot Adopts the Shared Rules — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make `pressjet signing serve` (the PostgreSQL pilot) apply its signing rules through `pressjet_engine::envelope`, so the rules exist once. The pilot's tables, routes, v1 tokens, evidence v1 and HTTP answers stay unchanged.

**Architecture:**
- **Shared checks.** The module gains two storage-neutral entry points: `check_recipients` (the rules of `open`) and `check_decision` (the rules of `decide`). They take only plain values, never an `Envelope`. The module's own `open` and `decide` are refactored to call them.
- **Pilot handlers.** They keep their SQL, their row locking, their lookups, their expiry filter and their receipt building. They replace their inline rule code with these two calls and map `EnvelopeError` to their own `Failure` with the same code, status and details.
- **Safety net.** A scenario run pins the pilot's observable answers before the change and proves them unchanged after it.

**Tech Stack:** Rust 1.100 (engine, server: axum, tokio-postgres), Python 3 scripts, PostgreSQL 18 in docker for the pilot.

**Spec:** `plans/signing-library/00-design.md` §7 ("its handlers … call the same rules, and write the result back with the SQL they have. Tables, routes, tokens and evidence v1 do not change … Phase 5 starts by running the §8 scenario table against the pilot, before touching its handlers"), §8 (Scenarios), §3 anti-goal ("two diverging rule sets … left in place indefinitely").

## Global Constraints

- **Branch and pushing.** Branch `feat/signing-library` in its worktree, with local commits only. Merging into `release/beta-8` and pushing happen only after the final review, as with phases 1–4.
- **Cargo runs in docker**, reusing the existing cache:
  - Tests: `docker run --rm --user "$(id -u):$(id -g)" -e CARGO_HOME=/cache/cargo -e CARGO_TARGET_DIR=/cache/target -v "$HOME/.cache/pressjet-signing-library":/cache -v "$PWD":/app -w /app rust:1.100-slim-trixie cargo …`
  - fmt and clippy: image `pressjet-dev:1.100` with the same `/cache/target`.
  - **Do not create new target directories.** The host disk is nearly full.
- **Gates:**
  - `cargo fmt --all --check`
  - `cargo clippy --workspace --all-targets --locked -- -D warnings`
  - `cargo test --workspace --locked`
- **The pilot's runs.** The pilot needs PostgreSQL. Use `postgres:18`, which is already pulled, with `--rm` on a random localhost port. Point `PRESSJET_SIGNING_DATABASE_URL=host=127.0.0.1 port=<p> user=postgres password=<pw> dbname=postgres` at it. Then run `scripts/check-native-signing.py --binary <debug pressjet>` and `--signers 4 --email --custom-ui --trusted-proxy`, as CI does (`.github/workflows/ci.yml`, "Verify legacy and multi-signer envelopes"). These need `openssl` and `poppler-utils`, which the host has.
- **Nothing observable changes for the pilot.** That covers:
  - HTTP status, the error body shape `{"error": code, …details}` and its codes;
  - the receipt members, with `receiptId` still random, `acceptedAt` still in microseconds from PostgreSQL, and `ipAddressSource` `connection`/`trusted-proxy`;
  - evidence v1, tables, routes and tokens.

  The scenario baseline is the judge.
- **The module's public behaviour is unchanged.** Phase 2's envelope tests, the golden vectors and phase 3's job tests all pass untouched.
- **Commit trailer:** every commit ends with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Decisions this plan makes

1. **Shared checks, not shared storage.**
   - The design allowed "a constructor that skips the seal and the event chain" so the pilot could build an `Envelope` from its rows. That cannot carry the pilot's data unchanged:
     - its receipts hold microsecond instants, which the module's `Instant` refuses;
     - its receipt ids are random;
     - its `ipAddressSource` values differ.
   - Instead the rules move into two pure functions over plain values. The order of checks that depends on storage stays in each caller: the token lookup, the identical-repeat answer, closed and expired.
2. **The pilot keeps its own order of the outer checks.** It hides an expired envelope behind its token lookup, which answers 404. It answers an identical repeat before the status checks. It keeps idempotent revoke. These are storage and HTTP decisions, not signing rules.
3. **`revoke` is not shared.** It is two status comparisons tied to the pilot's SQL clock (`expires_at > clock_timestamp()`). Moving it would add an entry point and remove no real duplication.
4. **The pilot keeps its raw-body request hash** (`digest(&body)`). The module's typed `request_sha256` stays module-only, because changing the pilot's hash would make a retry after the upgrade answer `decision_already_recorded`.
5. **The consent text and version** come from the module's `CONSENT` and `CONSENT_VERSION`. The pilot's duplicate constants are deleted. The values are byte-identical today; a test pins that.

## Interfaces (binding)

```rust
// crates/pressjet-engine/src/envelope/rules.rs (re-exported from envelope.rs)

/// The recipient rules of `open`: 1–32 valid, distinct (case-insensitive) emails, one per signer.
pub fn check_recipients(recipients: &[String], signers: usize) -> Result<(), EnvelopeError>;

/// What a decision is checked against, read from wherever the caller stores it.
pub struct DecisionContext<'a> {
    /// Every field of the revision; the signer's own are those with `role == role`.
    pub fields: &'a [SigningField],
    pub role: &'a str,
    pub revision_id: &'a str,
    pub pdf_sha256: &'a str,
    /// The signer's position, counting from 0.
    pub position: usize,
    /// The receipt id of the previous signer's acceptance, if that signer accepted.
    pub prior_acceptance_id: Option<&'a str>,
}

/// The decision rules of `decide`, in this order:
/// revision_hash_mismatch → waiting_for_previous_signer → prior_acceptance_changed →
/// (accept) each of the signer's boxes, in the order of the signer's boxes in the revision (name
/// for a signature box, initials for an initials box), then images, then consent, or (decline)
/// decline_has_signature_values.
pub fn check_decision(context: &DecisionContext<'_>, input: &DecisionInput, images: &DecisionImages<'_>)
    -> Result<(), EnvelopeError>;
```

- `check_recipients` returns:
  - `SignerCountInvalid` for a count outside 1–32;
  - `DistinctRecipientsRequired` for an invalid or repeated email;
  - `RecipientCountMismatch { expected: signers }` when the count differs from the number of signers.

  These are the checks of today's module `open`, in the same order.
- `check_decision` must give exactly today's module `decide` results for steps 5–8 of the phase 2 order.
- A signer with no fields of their own is not checked by `check_decision`. That is the caller's internal error, as in the pilot (`Failure::internal()`).

## Review Focus

1. **A pilot answer that changes.** Any difference in status, error code or details for the same request is a regression, even if the new answer "looks better". This covers an out-of-turn signer, a changed prior acceptance, a too-long name, initials without boxes, consent with the wrong version, and a decline that carries a name. Task 1's baseline must catch it.
2. **Evidence v1 drift.** The receipt the pilot stores must keep every member and value form it had: microsecond `acceptedAt`, random `receiptId`, `ipAddressSource`, `consent` text. Task 3's test compares a stored receipt's key set and formats with the baseline.
3. **The module changes behaviour under the refactor.** Phase 2's `rules.rs`, `scenarios.rs` and golden tests must pass without edits. A test that needs editing means behaviour moved.
4. **Partial adoption.** A rule left inline in the pilot next to the shared call means the duplication remains. After Task 3, the pilot must contain no field-fit, consent, email-validity or decline-value logic. Grep for `fits_text`, `CONSENT_VERSION`, `email_valid` and `decline_has_signature_values`.

---

## File Structure

| File | Responsibility |
|---|---|
| `scripts/check-pilot-scenarios.py` (create) | Drives the pilot through the scenario table and writes or compares a baseline. |
| `spec/fixtures/signing/pilot-scenarios.json` (create) | The frozen baseline: per scenario, the status, the error body, and the stored receipt's shape. |
| `crates/pressjet-engine/src/envelope/rules.rs` (modify), `envelope.rs` (modify) | `check_recipients`, `DecisionContext`, `check_decision`; `open`/`decide` call them. |
| `crates/pressjet-engine/src/envelope/tests/rules.rs` (modify) | Direct tests of the two entry points. |
| `crates/pressjet-server/src/signing/http/envelopes.rs`, `signing.rs` (modify) | The pilot calls the shared checks; duplicated rule code and constants removed. |
| `.github/workflows/ci.yml` (modify) | Runs `check-pilot-scenarios.py --check` next to `check-native-signing.py`. |
| `plans/signing-library/00-design.md`, `CHANGELOG.md` (modify) | Status line; a `Changed` entry. |

---

### Task 1: Pin the pilot's behaviour

**Files:**
- Create: `scripts/check-pilot-scenarios.py`, `spec/fixtures/signing/pilot-scenarios.json`
- Modify: `.github/workflows/ci.yml`

**Behaviour:**
- **Arguments:** `--binary PATH` and `--write` or `--check`.
- **Setup:** reuse `scripts/check-native-signing.py`'s setup by importing its functions (`environment`, `process`, `preparation`, `call`, …) or by factoring a small shared module. Do not copy them. Use the `servicio` template with two signers. Where a scenario needs initials boxes, use the multipage path, which `--signers 4` uses.
- **Scenarios.** Each runs on a fresh envelope and records `{status, body}` for every request, with volatile values replaced by placeholders: ids, receipt ids, instants and hashes become `"<id>"`, `"<instant>"` and `"<sha256>"`. They are:
  1. Two signers accept: the receipts, the envelope status, and the final status after sealing.
  2. The second signer declines.
  3. The sender revokes after the first acceptance, then revokes again (idempotent).
  4. An out-of-turn decision: signer 2 first.
  5. A repeated identical decision, and the same token with a changed body.
  6. A stale `priorAcceptanceId`.
  7. A wrong `revisionId`, and a wrong `pdfSha256`.
  8. A name that does not fit, a name with a character outside Latin-1, and a missing name.
  9. Initials sent when the template has no initials boxes, and missing initials when it has them.
  10. Consent false, and a wrong `consentVersion`.
  11. A decline that carries a name, and a decline that carries consent.
  12. `open` with 0 recipients, 33 recipients, a duplicate email differing only in case, an invalid email, and the wrong count for the roles.
  13. Expiry between signers. Set `expires_at` in the past with `psql` in the database container, then have signer 2 decide.
- **Receipt shape.** For scenario 1, also record the stored receipt's key set and value forms: `acceptedAt` matching `\.\d{6}Z$`, `ipAddressSource` `connection`, and `consent` equal to the text.
- **Output.** `--write` writes the baseline JSON. `--check` compares with it and prints a unified diff on any difference, exiting 1.
- **CI.** Add `python3 scripts/check-pilot-scenarios.py --binary ./pressjet --check` to the same CI step, after the two `check-native-signing.py` lines.

- [x] **Step 1:** Write the script.
- [x] **Step 2:** Build the pilot binary at this commit (the debug `pressjet` from `cargo build -p pressjet-server --locked` in docker). Start PostgreSQL, then run `--write`. Inspect the baseline by eye: every scenario must show the code the pilot's source says it answers.
- [x] **Step 3:** Run `--check` twice against fresh databases. Expected: exit 0 both times, which proves the placeholders remove all nondeterminism.
- [x] **Step 4:** Commit `test(signing): pin the pilot's answers before it adopts the shared rules`.

---

### Task 2: The shared checks in the module

**Files:**
- Modify: `crates/pressjet-engine/src/envelope/rules.rs`, `crates/pressjet-engine/src/envelope.rs`, `crates/pressjet-engine/src/envelope/tests/rules.rs`

**Interfaces:** the binding interfaces above.

- [x] **Step 1: Write the failing tests** in `tests/rules.rs`:
  - `check_recipients_names_each_refusal`: covers 0, 33, a duplicate differing in case, `no-at-sign`, a 255-byte email, and a count mismatch with `expected`.
  - `check_decision_follows_the_decide_order`: one case per code, plus a combined case proving the order (a wrong revision and an out-of-turn signer together answer `revision_hash_mismatch`).
  - `check_decision_accepts_what_decide_accepts`: a typed acceptance, a drawn acceptance and a plain decline all answer `Ok`.
- [x] **Step 2:** Run them. Expected: compile failure.
- [x] **Step 3: Implement.**
  - Move the existing logic into the two functions without changing it, with `check_acceptance` called inside `check_decision`.
  - Make `open` and `decide` call them, building `DecisionContext` from the envelope.
- [x] **Step 4:** Run the gates. Expected: PASS, with **no edits to any pre-existing test**.
- [x] **Step 5:** Commit `refactor(envelope): expose the open and decide rules as storage-neutral checks`.

---

### Task 3: The pilot calls the shared checks

**Files:**
- Modify: `crates/pressjet-server/src/signing/http/envelopes.rs`, `crates/pressjet-server/src/signing.rs`

**Behaviour:**
- **`open`.** Replace the count, email and role-count checks with `check_recipients(&input.recipients, roles.len())`. Keep the revision lookup, the `revision_hash_mismatch` check against `input.pdf_sha256`, and the "already sent" logic.
  - The pilot checks the recipient count before the database lookup and the role count after it. Keep that order by calling `check_recipients` after the lookup only if the baseline shows no difference.
  - Otherwise, call it in two places, before the lookup with `signers = recipients.len()` and after it with the real count. Choose whichever keeps the baseline identical, and say which.
- **`decide`.**
  - Parse the body into `pressjet_engine::envelope::DecisionInput`. Its members equal the pilot's `Decision`, with `deny_unknown_fields`. Delete the pilot's `Decision` and `Action`.
  - Keep the token lookup, the expiry filter, the identical-repeat answer, `decision_already_recorded`, `envelope_closed` and the in-transaction expiry check.
  - Replace the revision, waiting, prior, field, consent and decline checks with `check_decision`, building `DecisionContext` from the rows. `position` comes from `p.position`, and `prior_acceptance_id` from `prior.decision` when it is an acceptance.
  - Keep building the receipt exactly as today.
- **Errors.** Add one function mapping `EnvelopeError` to `Failure` with the same code, status and details object. The pilot uses `Failure::invalid(code, details)`, `Failure::bad(code)` and `Failure::conflict(code)`; map by `http_status()`. The body shape must stay `{"error": code, …}`.
- **Constants.** Delete the pilot's `CONSENT`, `CONSENT_VERSION` and `email_valid`, and use the module's.
- **Review Focus 4.** After this task, `envelopes.rs` must contain no `fits_text`, `SigningMark` matching, consent comparison, email validation or decline-value logic.

- [x] **Step 1:** Make the changes.
- [x] **Step 2:** Run the gates, then rebuild the debug binary.
- [x] **Step 3:** Run `scripts/check-pilot-scenarios.py --check`, `check-native-signing.py` and `check-native-signing.py --signers 4 --email --custom-ui --trusted-proxy` against fresh PostgreSQL databases. Expected: all exit 0, and the baseline is unchanged.
- [x] **Step 4:** Commit `refactor(signing): the pilot applies the shared envelope rules`.

---

### Task 4: Close the design

**Files:**
- Modify: `plans/signing-library/00-design.md` (status line: all five phases implemented; a short note under §7 recording Decision 1 of this plan), `CHANGELOG.md` (under Unreleased → Changed: "The signing pilot applies the same rules as the envelope library; its answers and evidence are unchanged.")

- [x] **Step 1:** Edit both files.
- [x] **Step 2:** Commit `docs(signing): the pilot shares the envelope rules`.
