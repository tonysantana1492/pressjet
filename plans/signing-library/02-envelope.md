# Phase 2: Envelope Module Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A pure `pressjet_engine::envelope` module that runs the whole multi-signer flow (prepare a template or an own PDF, open, view, decide with typed or drawn signatures, revoke, seal, void, voided copies, effects, verify) over a sealed, readable JSON envelope the integrator stores in their own database.

**Architecture:** Every operation takes the stored envelope, a command, the clock value and a key ring, and returns `{envelope, events, effects}`. The module never reads the clock, an RNG, files or the network. The envelope is plain serde structs. It is protected by an HMAC over canonical bytes that only the module produces. Events are hash-chained and the chain head is inside the seal. Painting at `seal` and `voidCopy` reuses the phase 1 `stamp` code, and certification reuses `sign.rs`. The pilot's `Operation::SealSigning` also switches to the stamp painter. Server routes, SDKs and documentation are phases 3–4.

**Tech Stack:** Rust 1.100, serde/serde_json, sha2 0.11, hmac 0.13 (new engine dependency, same version the server uses), base64 0.23, time 0.3, lopdf 0.47, hayro 0.9.

**Spec:** `plans/signing-library/00-design.md` §5.1–§5.11, §5.13–§5.15, §8, §9 phase 2. The phase 1 code it builds on is `crates/pressjet-engine/src/stamp*`.

## Global Constraints

- Branch `feat/signing-library`, worktree `.claude/worktrees/signing-library`. Local commits only: no push, no merge.
- No Rust toolchain on the host. Tests and builds:
  `docker run --rm --user "$(id -u):$(id -g)" -e CARGO_HOME=/cache/cargo -e CARGO_TARGET_DIR=/cache/target -v "$HOME/.cache/pressjet-signing-library":/cache -v "$PWD":/app -w /app rust:1.100-slim-trixie cargo …` (written `$CARGO …`).
  fmt and clippy: the same command with image `pressjet-dev:1.100` and `-e CARGO_TARGET_DIR=/cache/target-dev` (written `$DEV …`).
- Gates before every commit: `$DEV fmt --all --check`, `$DEV clippy --workspace --all-targets --locked -- -D warnings`, `$CARGO test -p pressjet-engine --locked`. Before the last commit, run `$CARGO test --workspace --locked`.
- **Purity.** No file under `crates/pressjet-engine/src/envelope/` may use `std::time::SystemTime`, `Instant::now`, `getrandom`, `std::fs`, `std::net` sockets, threads or environment variables. `std::net::IpAddr` as a type is allowed. Task 1 adds a test that greps for these.
- **One new dependency:** `hmac = "0.13"` in `crates/pressjet-engine/Cargo.toml`. Nothing else.
- **Identifiers and encodings.** Hashes are lowercase hex SHA-256 (64 characters). MACs and random ids are base64url without padding. Domain strings (byte-exact, each ends in a NUL byte):
  - `pressjet-signing-envelope-v1\0` (envelope seal)
  - `pressjet-signing-revision-v1\0` (revision seal)
  - `pressjet-signing-invitation-v2\0` (tokens)
  - `pressjet-signing-event-v1\0` (event hash)
  - `pressjet-signing-effect-v1\0` (effect id)
  - `pressjet-signing-decision-v1\0` (request hash)
  - `pressjet-signing-envelope-id-v1\0` and `pressjet-signing-participant-id-v1\0` and `pressjet-signing-receipt-id-v1\0` (derived ids)
  - `pressjet-signing-state-key-v1\0` and `pressjet-signing-invitation-key-v1\0` (subkeys)
- **Limits, verbatim from the spec:** 1–32 signers, at most 256 fields, PDFs at most 16 MiB, drawn images PNG at most 128 KiB and 1,000,000 pixels, void reason at most 256 characters, voided-copy label at most 24 Latin-1 characters (default `VOIDED`), expiry default 7 days.
- **Instants** have millisecond precision and are written `YYYY-MM-DDTHH:MM:SS.mmmZ`. Any RFC 3339 spelling of the same instant is read.
- **Consent** text and version are the pilot's, moved into the module: `CONSENT_VERSION = "pressjet-en-v1"`, `CONSENT = "I have reviewed this version of the agreement and agree to sign it electronically."`.
- **The pilot is unchanged** except for the painting inside `signing_flow::seal` (Task 9). Its routes, tables, v1 tokens and evidence v1 stay byte-compatible. The `#[doc(hidden)]` re-exports in `lib.rs` keep their paths.
- **Public repository.** Nothing goes under `docs/` in this phase. `CHANGELOG.md` gets one `Added` entry (Task 9).
- Commit messages end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Decisions this plan makes (the design left them to the builder)

1. **Derived ids.**
   - `envelopeId` = base64url(first 24 bytes of SHA-256(`…envelope-id-v1\0` ‖ revision.id)).
   - `participantId` = the same construction over envelopeId ‖ `\0` ‖ decimal position.
   - `receiptId` = the same construction over participantId.
   - Every id is 32 characters long.
2. **Subkeys.** `state = HMAC(secret, "pressjet-signing-state-key-v1\0")` and `invitation = HMAC(secret, "pressjet-signing-invitation-key-v1\0")`.
3. **Canonical bytes.** `serde_json::to_vec` of the typed value with `seal` (or `hash`) removed. Members follow declaration order. An optional member that is absent is omitted, and reading accepts it either missing or `null`. Golden vectors pin the result.
4. **Tokens.** A token is checked by `sha256(token) == participant.tokenSha256`, which needs no key. Keys are needed only to issue tokens. The envelope stores `tokenKid`. If that kid is no longer in the ring, issuing fails with `signing_keys_not_configured`.
5. **Order of checks in `decide`.** An identical repeated decision returns the stored receipt in any status, even expired, before the status check. The pilot checks expiry first. The new order makes retries safe for the integrator's backend.
6. **`requestSha256`.** It is SHA-256 of `…decision-v1\0` ‖ canonical(decision) ‖ `\0` ‖ signature image hash or empty ‖ `\0` ‖ initials image hash or empty. Client facts (IP, user agent) are excluded, so a retry from another address is still the same request.
7. **Text with a drawn image.**
   - With a signature image, `name` must be 1–64 characters, already trimmed, with no control characters. It is not painted and need not fit.
   - With an initials image, `initials` is optional. If given, it must pass `valid_signing_name` and be at most 12 characters, but need not fit.
8. **New codes beyond §5.10:** `expiry_invalid` (422; expiry not after `now`, or more than 365 days ahead), `void_reason_invalid` (422), `event_chain_broken` (422, from `verify`). A wrong-status `seal`, `void` or `voidCopy` answers `envelope_closed`. A PDF that is not the envelope's answers `revision_hash_mismatch`.
9. **`seal` may embed up to 64 images** (32 signers × signature and initials). A crate-internal stamp entry takes the image cap as a parameter. The public `stamp` keeps 32.
10. **Revision pages** are `{width, height}` in points, taken from the PDF the way `rasterize` draws it (`stamp::source`). This holds for both template and own-PDF revisions, so the signer's page and the marks always agree.
11. **Own-PDF anchor ids** are `sig:<slot>:<mark>:f<n>`. Here `<slot>` is `cliente`, `empresa` or the signer number, and `n` is the 1-based index in the request. These ids pass the existing `signing_anchor` parser.
12. **Stripping a PressJet certification** (voided copy of a sealed agreement) accepts exactly the shape `sign.rs` writes. That shape is:
    - one `/Sig` with `Filter Adobe.PPKLite`, `Name (PressJet)` and a DocMDP reference;
    - catalog `/Perms << /DocMDP that-sig >>`;
    - one widget `/T (Signature1)` whose `/V` is that sig, listed in the first page's `/Annots` and in `/AcroForm /Fields`.

    Anything else is `pdf_already_signed`.
13. **Text marks stay Helvetica**, as the pilot paints them today. Ruling 6 of phase 1 still applies: a sealed own PDF loses PDF/A and PDF/UA claims (§3 non-goal).

## Review Focus

Each line has its test in the task named.

1. **The integrator's database rewrites the JSON.** Keys reordered, `180` written as `180.0`, an `f32` widened to a double and back, `…00.000000+00:00` instead of `…00.000Z`. The seal must still verify. Truncating an instant to seconds must fail. Task 2, `seal_survives_storage_round_trips`.
2. **A tampered record.** `pending` → `accepted`, a participant's email changed, `version` decremented, an event removed from the middle. Each must be rejected, never applied. Task 2, `any_single_change_breaks_the_seal`. Task 3, `verify_reports_the_first_broken_event`.
3. **The integrator retries after a crash.** The same `decide` is sent twice, or `seal` is called again on a still-`finalizing` envelope. The result must be the same receipt with no second transition, or a fresh seal with no error. Task 6, `a_repeated_decision_returns_the_same_receipt`. Task 7, `seal_can_be_repeated_until_saved`.
4. **An own PDF with an odd page box** (rotated, shifted MediaBox, CropBox). The fields must be validated against the page as `rasterize` draws it, and the hash in the evidence must be of the uploaded bytes. Task 4, `own_pdf_fields_follow_the_displayed_page`. Task 7, `an_own_pdf_goes_through_the_whole_flow`.
5. **Key rotation mid-flow.** An envelope opened under key `a` and decided after `current` became `b` must verify, re-seal under `b`, and keep issuing its tokens with `a`. Task 3, `rotation_keeps_old_envelopes_and_their_tokens`.

---

## File Structure

| File | Responsibility |
|---|---|
| `crates/pressjet-engine/src/envelope.rs` (create) | Public surface: re-exports, `Transition`, constants, the operations as free functions. |
| `envelope/fields.rs` (create) | `SigningField`, `SigningMark`, `MAX_SIGNING_PARTICIPANTS`, `MAX_SIGNING_MARKS`, `valid_signing_name`, `fits_text`, moved from `signing_flow.rs`. |
| `envelope/instant.rs` (create) | `Instant`: ms precision, RFC 3339 in and out. |
| `envelope/keys.rs` (create) | `KeyRing`: parsing, subkeys, MAC and verify. |
| `envelope/error.rs` (create) | `EnvelopeError`: code, HTTP status, details. |
| `envelope/model.rs` (create) | `Envelope`, `Revision`, `Participant`, `Receipt`, `Final`, `Voided`, `Seal`, `Status`, `PageSize`. Parsing with version check. |
| `envelope/canonical.rs` (create) | Canonical bytes, envelope and revision seals. |
| `envelope/chain.rs` (create) | `Event`, event hashes, `Effect`, effect ids, tokens, derived ids, `verify`. |
| `envelope/prepare.rs` (create) | `prepare_template`, `prepare_pdf`, field validation shared with templates. |
| `envelope/rules.rs` (create) | `open`, `view`, `decide`, `revoke`, `void`, `effects`. |
| `envelope/documents.rs` (create) | `seal`, `void_copy`, evidence v2, stripping a PressJet certification. |
| `envelope/tests/*.rs` (create) | One test file per task, plus `support.rs` for fixtures. |
| `spec/fixtures/envelope/` (create) | `keys.json`, `sealed-envelope.json`, `events.json`, `vectors.json` (golden). |
| `crates/pressjet-engine/src/{lib,signing_flow,stamp}.rs`, `stamp/source.rs`, `layout/mod.rs` (modify) | Exports, moved types, internal stamp entry, shared field validation. |
| `crates/pressjet-engine/Cargo.toml` (modify) | `hmac`. |

---

### Task 1: Foundations: field types, instants, key ring, errors

**Files:**
- Create: `crates/pressjet-engine/src/envelope.rs`, `envelope/{fields,instant,keys,error}.rs`, `envelope/tests/foundations.rs`, `envelope/tests/support.rs`
- Modify: `crates/pressjet-engine/Cargo.toml` (`hmac = "0.13"`), `src/lib.rs`, `src/signing_flow.rs`, `src/layout/mod.rs`, `src/stamp.rs` (imports of the moved items)

**Interfaces:**
- Produces:

```rust
// envelope/fields.rs (moved verbatim from signing_flow.rs; signing_flow and layout import from here)
pub const MAX_SIGNING_PARTICIPANTS: usize = 32;
pub const MAX_SIGNING_MARKS: usize = 256;
pub fn valid_signing_name(name: &str) -> bool;
pub enum SigningMark { Signature, Initials }          // + minimum_width() stays pub(crate)
pub struct SigningField { anchor_id, role, mark, page, x, y, width, height }  // + fits_text()

// envelope/instant.rs
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Instant(i64);                              // unix milliseconds, 1970-01-01..=9999-12-31
impl Instant {
    pub fn from_unix_millis(ms: i64) -> Option<Instant>;
    pub fn unix_millis(self) -> i64;
    pub fn parse(text: &str) -> Option<Instant>;       // any RFC 3339; None if sub-ms remainder ≠ 0
    pub fn plus_days(self, days: i64) -> Option<Instant>;
}
impl fmt::Display for Instant  // "2026-12-02T10:00:00.000Z"
impl Serialize/Deserialize for Instant  // as the Display string / via parse

// envelope/keys.rs
pub struct KeyRing { /* private */ }                  // Debug prints kids only, never secrets
impl KeyRing {
    pub fn from_json(bytes: &[u8]) -> Result<KeyRing, EnvelopeError>;  // {"current","keys":{kid: b64url32}}
    pub fn current(&self) -> &str;
    pub(crate) fn mac(&self, kid: &str, purpose: Purpose, parts: &[&[u8]]) -> Option<[u8; 32]>;
    pub(crate) fn verify(&self, kid: &str, purpose: Purpose, parts: &[&[u8]], mac: &[u8]) -> bool;  // constant time
}
pub(crate) enum Purpose { State, Invitation }

// envelope/error.rs
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum EnvelopeError { /* one variant per code of §5.10 plus Decision 8; Document(StampError) */ }
impl EnvelopeError {
    pub fn code(&self) -> &'static str;
    pub fn http_status(&self) -> u16;
    pub fn details(&self) -> Option<serde_json::Value>;   // e.g. {"max":32}, {"expected":2}, {"maxBytes":16777216}
}
impl Display, std::error::Error
```

`Document(StampError)` maps to the code `pdf_already_signed`, `pdf_has_form_fields` or `invalid_document`, as `From<StampError> for Error` does. `LimitExceeded` maps to `limit_exceeded`. The HTTP statuses follow the pilot (`Failure::invalid` 422, `bad` 400, `conflict` 409, `missing` 404), plus 501 for the two `*_not_configured` codes.

Key ring rules: `current` must be one of `keys`; 1–32 keys. A kid is 1–32 characters from `[A-Za-z0-9._-]`. Each secret decodes to exactly 32 bytes. Any failure → `signing_keys_not_configured`.

- [ ] **Step 1: Write the failing tests** in `envelope/tests/foundations.rs`:

```rust
#[test] fn instants_read_any_spelling_and_write_one() {
    let a = Instant::parse("2026-12-02T10:00:00.000Z").unwrap();
    for same in ["2026-12-02T10:00:00Z", "2026-12-02T10:00:00.000000Z",
                 "2026-12-02T11:00:00.000+01:00"] {
        assert_eq!(Instant::parse(same), Some(a), "{same}");
    }
    assert_eq!(a.to_string(), "2026-12-02T10:00:00.000Z");
    assert_eq!(Instant::parse("2026-12-02T10:00:00.0005Z"), None);
    assert_eq!(Instant::parse("2026-12-02 10:00:00"), None);
    assert_eq!(a.plus_days(7).unwrap().to_string(), "2026-12-09T10:00:00.000Z");
}
#[test] fn key_rings_refuse_bad_files_and_hide_secrets() {
    // valid ring from support::keys(); then each of: current missing from keys, 31-byte secret,
    // kid "a/b", zero keys, 33 keys, unknown member → code() == "signing_keys_not_configured"
    // format!("{ring:?}") contains the kid and not the base64 secret
}
#[test] fn subkeys_differ_by_purpose_and_kid() { /* mac(kid,State,..) != mac(kid,Invitation,..); unknown kid → None */ }
#[test] fn codes_and_statuses_match_the_pilot() {
    // table: (variant, code, status) for every variant, e.g. SignerCountInvalid → ("signer_count_invalid", 422) with details {"max":32}
}
#[test] fn the_module_reads_no_clock_rng_or_files() {
    // include_str! every envelope/*.rs file (not tests/) and assert none contains
    // "SystemTime", "Instant::now", "getrandom", "std::fs", "std::env", "TcpStream", "thread::spawn"
}
```

`support.rs` provides `keys()`, a ring with kids `a` and `b`, current `a`, secrets of 32 bytes of `0x01` and `0x02`. It also provides `keys_rotated()` (same keys, current `b`) and `t(s: &str) -> Instant`.

- [ ] **Step 2: Run** `$CARGO test -p pressjet-engine --locked envelope::tests::foundations`. Expected: compile failure (module missing).
- [ ] **Step 3: Implement.** Move the field items unchanged into `envelope/fields.rs` and replace the originals with `use crate::envelope::…`. Keep `pub use signing_flow::valid_signing_name;` and the `#[doc(hidden)]` re-exports in `lib.rs`, pointing at the new location, and add `pub mod envelope;`. Use `hmac::{Hmac, Mac}` with `Sha256`.
- [ ] **Step 4: Run the tests again, then the gates.** Expected: PASS, and the existing stamp and layout tests still pass.
- [ ] **Step 5: Commit** `feat(envelope): field types, instants, key ring and error codes`.

---

### Task 2: The envelope, its canonical form and the seal

**Files:**
- Create: `envelope/{model,canonical}.rs`, `envelope/tests/seal.rs`, `spec/fixtures/envelope/{keys,sealed-envelope,vectors}.json`
- Modify: `envelope.rs`

**Interfaces:**
- Consumes: `Instant`, `KeyRing`, `EnvelopeError`, `SigningField` (Task 1).
- Produces (all `#[serde(rename_all = "camelCase", deny_unknown_fields)]`, pub fields, `Clone, Debug, PartialEq`):

```rust
pub const SCHEMA_VERSION: u32 = 1;
pub enum Status { Open, Declined, Revoked, Finalizing, Available, Voided }   // lowercase in JSON
pub enum RevisionSource { Template, Pdf }
pub struct PageSize { pub width: f32, pub height: f32 }
pub struct Seal { pub kid: String, pub mac: String }
pub struct Revision { pub id: String, pub source: RevisionSource, pub template_id: Option<String>,
    pub template_sha256: Option<String>, pub pdf_sha256: String, pub pages: Vec<PageSize>,
    pub fields: Vec<SigningField>, pub seal: Seal }
pub enum Action { Accept, Decline }
pub struct Receipt { receipt_id, role, action, envelope_id, revision_id, pdf_sha256, name: Option<String>,
    email, participant_id, access_method /* "invitation-link" */, consent_version: Option<String>,
    consent: Option<String>, prior_acceptance_id: Option<String>, accepted_at: Instant,
    initials: Option<String>, ip_address: Option<IpAddr>, ip_address_source: Option<String> /* "integrator" */,
    user_agent: Option<String>, signature_image_sha256: Option<String>, initials_image_sha256: Option<String> }
pub struct Participant { pub id: String, pub position: u32, pub role: String, pub email: String,
    pub token_sha256: String, pub request_sha256: Option<String>, pub decision: Option<Receipt> }
pub struct Final { pub pdf_sha256: String, pub evidence_sha256: String, pub sealed_at: Instant }
pub struct Voided { pub at: Instant, pub reason: String }
pub struct Envelope { pub schema_version: u32, pub envelope_id: String, pub version: u64, pub status: Status,
    pub created_at: Instant, pub expires_at: Instant, pub token_kid: String, pub revision: Revision,
    pub participants: Vec<Participant>, #[serde(rename = "final")] pub final_: Option<Final>,
    pub voided: Option<Voided>, pub head_hash: String, pub seal: Seal }

impl Envelope { pub fn parse(json: &[u8]) -> Result<Envelope, EnvelopeError>; pub fn to_json(&self) -> Vec<u8>; }
impl Revision { pub fn parse(json: &[u8]) -> Result<Revision, EnvelopeError>; pub fn to_json(&self) -> Vec<u8>; }

// canonical.rs (crate-internal)
pub(crate) fn seal_envelope(envelope: &mut Envelope, keys: &KeyRing) -> Result<(), EnvelopeError>;   // kid = current
pub(crate) fn check_envelope(envelope: &Envelope, keys: &KeyRing) -> Result<(), EnvelopeError>;      // envelope_seal_invalid
pub(crate) fn seal_revision(revision: &mut Revision, keys: &KeyRing) -> Result<(), EnvelopeError>;
pub(crate) fn check_revision(revision: &Revision, keys: &KeyRing) -> Result<(), EnvelopeError>;
pub(crate) fn sha256_hex(bytes: &[u8]) -> String;
```

`Envelope::parse` behaviour:
- It reads `schemaVersion` from a `serde_json::Value` first. A missing or non-integer version → `envelope_seal_invalid`. Any version other than 1 → `envelope_version_unsupported`.
- Any other shape error → `envelope_seal_invalid`.
- Every operation verifies the seal itself, so `parse` does not.

- [ ] **Step 1: Write the failing tests** in `envelope/tests/seal.rs`. `support::sample_envelope()` builds a two-signer envelope by hand: one accepted, one pending, fields at `x: 72.1, y: 0.3`. It seals it with `seal_envelope`.

```rust
#[test] fn seal_survives_storage_round_trips() {
    let sealed = support::sample_envelope();
    let json: serde_json::Value = serde_json::from_slice(&sealed.to_json()).unwrap();
    for stored in [
        support::reorder_keys(&json),                 // reversed member order at every level
        support::widen_numbers(&json),                // every f32 written as f64::from(f32) ("72.0999984741211")
        support::with_trailing_zeros(&json),          // 180 → 180.0, 0.3 → 0.30
        support::respell_instants(&json, "+00:00"),   // "…00.000Z" → "…00.000000+00:00"
    ] {
        let back = Envelope::parse(stored.to_string().as_bytes()).unwrap();
        assert!(check_envelope(&back, &support::keys()).is_ok());
        assert_eq!(back, sealed);
    }
    let truncated = support::truncate_instants_to_seconds(&json);   // createdAt "…10:00:00.123Z" → "…10:00:00Z"
    assert_eq!(check_envelope(&Envelope::parse(truncated.to_string().as_bytes()).unwrap(), &support::keys())
        .unwrap_err().code(), "envelope_seal_invalid");
}
#[test] fn any_single_change_breaks_the_seal() {
    // for every leaf path in the JSON (support::leaf_paths), change that one value (string+"x",
    // number+1, bool flipped, null→"x") → parse error or check_envelope error, both code "envelope_seal_invalid"
}
#[test] fn unknown_fields_and_versions_are_refused() {
    // extra member "tenant" at top level and inside a participant → "envelope_seal_invalid"
    // schemaVersion 2 → "envelope_version_unsupported"
}
#[test] fn golden_vectors_pin_the_canonical_form() {
    // spec/fixtures/envelope/vectors.json: [{ "envelope": {...}, "canonicalSha256": "...", "mac": "..." }]
    // recompute both from sealed-envelope.json with keys.json; equal
}
#[test] fn revisions_carry_their_own_seal() { /* seal_revision then check ok; change pdfSha256 → envelope_seal_invalid */ }
```

- [ ] **Step 2: Run** the `seal` tests. Expected: FAIL (types missing).
- [ ] **Step 3: Implement** the model and `canonical.rs`. The MAC is `HMAC(state key of kid, "pressjet-signing-envelope-v1\0" ‖ canonical)`. Canonical is the envelope serialised without `seal`, for example through a borrowed mirror struct, or as a `Value` with `seal` removed and `serde_json` built without `preserve_order`. The golden vectors decide which. Write `vectors.json` from the first passing run, then treat it as frozen.
- [ ] **Step 4: Run the tests and the gates.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(envelope): sealed, readable envelope and revision`.

---

### Task 3: Events, effects, tokens and `verify`

**Files:**
- Create: `envelope/chain.rs`, `envelope/tests/chain.rs`, `spec/fixtures/envelope/events.json`
- Modify: `envelope.rs`

**Interfaces:**
- Consumes: Task 2 model and `canonical`.
- Produces:

```rust
pub struct Event { pub envelope_id: String, pub seq: u64, pub kind: EventKind, pub at: Instant,
    pub prev_hash: String, pub hash: String }
// JSON: {"envelopeId","seq","type","at","prevHash","data","hash"}, i.e. EventKind is adjacently tagged
// (tag "type", content "data"). Write Serialize/Deserialize by hand if serde cannot combine that with deny_unknown_fields.
pub enum EventKind {
    Opened { revision_id: String, participant_ids: Vec<String> },
    Accepted { participant_id: String, receipt_id: String },
    Declined { participant_id: String, receipt_id: String },
    Revoked {},
    Sealed { pdf_sha256: String, evidence_sha256: String },
    Voided { reason: String },
}
impl Event { pub fn parse(json: &[u8]) -> Result<Event, EnvelopeError>; pub fn to_json(&self) -> Vec<u8>; }

pub struct Effect { pub effect_id: String, pub kind: EffectKind }
// JSON: {"effectId","kind":"invite"|"seal"|"notifyCompletion", ...members of the kind}
pub enum EffectKind {
    Invite { participant_id: String, role: String, email: String, token: String },
    Seal {},
    NotifyCompletion { participant_id: String, role: String, email: String },
}
pub struct Transition { pub envelope: Envelope, pub events: Vec<Event>, pub effects: Vec<Effect> }

pub fn effects(envelope: &Envelope, now: Instant, keys: &KeyRing) -> Result<Vec<Effect>, EnvelopeError>;
pub fn verify(envelope: &Envelope, events: Option<&[Event]>, keys: &KeyRing) -> Result<(), EnvelopeError>;

// crate-internal
pub(crate) const GENESIS: &str = "000…0";  // 64 zeros
pub(crate) fn envelope_id(revision_id: &str) -> String;
pub(crate) fn participant_id(envelope_id: &str, position: u32) -> String;
pub(crate) fn receipt_id(participant_id: &str) -> String;
pub(crate) fn token(envelope: &Envelope, participant: &Participant, keys: &KeyRing) -> Result<String, EnvelopeError>;
pub(crate) fn participant_for_token<'e>(envelope: &'e Envelope, token: &str) -> Option<&'e Participant>;
/// Appends one event, bumps version, sets headHash, re-seals with `current`, and returns the event.
pub(crate) fn advance(envelope: &mut Envelope, kind: EventKind, at: Instant, keys: &KeyRing) -> Result<Event, EnvelopeError>;
```

The rules for these values are in Decisions 1, 4 and 6 and in §5.4 and §5.8:
- **Event hash** = `sha256_hex("…event-v1\0" ‖ canonical event without "hash")`.
- **effectId** = `sha256_hex("…effect-v1\0" ‖ envelopeId ‖ "\0" ‖ kind ‖ "\0" ‖ participantId or "")`.
- **Token** = `envelopeId + "." + base64url(HMAC(invitation key of tokenKid, "…invitation-v2\0" ‖ envelopeId ‖ participantId))`.
- **`effects()`** checks the seal first. It returns `Invite` for the first participant without a decision while the status is `open` and `now < expiresAt`. It returns `Seal` while `finalizing`. It returns `NotifyCompletion` for every participant in position order while `available`. Otherwise it returns nothing.
- **`verify()`** checks:
  1. the seal;
  2. then, given events: their count equals `version`, `seq` runs 1..=n, every `envelopeId` matches, `prevHash` links from `GENESIS`, each hash recomputes, and the last hash equals `headHash`.

  The first failure is `EventChainBroken { seq }`.

- [ ] **Step 1: Write the failing tests** in `envelope/tests/chain.rs`:

```rust
#[test] fn ids_are_derived_and_stable() { /* envelope_id("Jm3c…") twice equal, 32 chars, base64url; participant ids differ by position */ }
#[test] fn events_link_and_hash() { /* advance three times from a fresh envelope: seq 1,2,3; prevHash chain; version 3; headHash = last hash */ }
#[test] fn verify_reports_the_first_broken_event() {
    // a 4-event chain (support::four_events): ok; drop event 2 → EventChainBroken{seq:2};
    // edit event 3's data → seq 3; reorder 3 and 4 → seq 3; events.len() != version → seq = min(len,version)+1
}
#[test] fn effects_follow_the_status() {
    // open, nobody decided → [Invite p1]; p1 accepted → [Invite p2]; open but expired → [];
    // finalizing → [Seal]; available → [NotifyCompletion p1, p2]; voided/declined/revoked → []
    // effect ids stable across two calls; token in Invite satisfies participant_for_token
}
#[test] fn rotation_keeps_old_envelopes_and_their_tokens() {
    // envelope sealed and tokenKid under ring keys() (current a); with keys_rotated() (current b):
    // verify ok; advance() re-seals with kid "b"; Invite token still derived with "a" and equal to before;
    // ring without "a" → effects() fails "signing_keys_not_configured", verify fails "envelope_seal_invalid"
}
#[test] fn a_token_names_exactly_one_participant() { /* wrong prefix, wrong mac, other envelope's token → None */ }
```

- [ ] **Step 2: Run** the `chain` tests. Expected: FAIL.
- [ ] **Step 3: Implement** `chain.rs`. Write `events.json` (the four-event chain of the two-signer happy path) from the first passing run and freeze it. Add a test that `verify` accepts it with `sealed-envelope.json`.
- [ ] **Step 4: Run the tests and the gates.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(envelope): hash-chained events, effects, tokens and verify`.

---

### Task 4: `prepare` for templates and own PDFs

**Files:**
- Create: `envelope/prepare.rs`, `envelope/tests/prepare.rs`
- Modify: `src/layout/mod.rs` (split `signing_boxes`), `src/layout/check.rs` if needed, `src/stamp/source.rs` (crate-visible page sizes), `envelope.rs`

**Interfaces:**
- Consumes: `seal_revision` (Task 2); `stamp::source::load` (phase 1); `crate::expand_template`; `layout::checked_signing_pdf`.
- Produces:

```rust
pub struct TemplateInput<'a> { pub template_id: &'a str, pub template: &'a [u8],
    pub expected_sha256: Option<&'a str>, pub data: &'a serde_json::Value, pub revision_id: [u8; 24] }
pub struct Prepared { pub revision: Revision, pub pdf: Vec<u8> }
pub struct FieldInput { pub role: String, pub mark: SigningMark, pub page: usize,
    pub x: f32, pub y: f32, pub width: f32, pub height: f32 }   // serde camelCase, deny_unknown_fields
pub fn prepare_template(input: &TemplateInput<'_>, keys: &KeyRing, limits: &Limits) -> Result<Prepared, EnvelopeError>;
pub fn prepare_pdf(pdf: &[u8], fields: &[FieldInput], revision_id: [u8; 24], keys: &KeyRing, limits: &Limits)
    -> Result<Revision, EnvelopeError>;

// layout/mod.rs: the checks after collection move into a function both paths call
pub(crate) fn validate_signing_fields(fields: Vec<(usize, SigningField)>, pages: &[(f32, f32)])
    -> Result<Vec<SigningField>, String>;
// stamp/source.rs
pub(crate) fn page_sizes(pdf: &[u8], limits: &Limits) -> Result<Vec<(f32, f32)>, StampError>;  // load() + displayed sizes
```

What `validate_signing_fields` takes over from `signing_boxes`, without rewriting it:
- the box size and inside-the-page check, using the given page sizes, that `visit` does today;
- the duplicate-anchor check;
- the overlap check;
- the slot ordering, roles and full-signature rules.

`signing_boxes` keeps the anchor, fixed-position, transform and opacity checks while it collects, then calls the shared function. Its error texts do not change.

`prepare_template` steps:
1. The template sha is `sha256_hex(template)`. A malformed `expected_sha256` (not 64 lowercase hex) → `invalid_template_sha256`; a different hash → `template_changed`.
2. Parse the template JSON and render with `checked_signing_pdf`, as `signing_flow::prepare` does. An expansion or rule failure → `incompatible_template` with the reason in details. A report without a PDF → `layout_invalid` with the diagnostics. A PDF over 16 MiB → `prepared_pdf_too_large`.
3. Read the pages from `page_sizes`.
4. Build the revision with `source: Template` and `id = base64url(revision_id)`, then seal it.

`prepare_pdf` steps:
1. Run the stamp input checks (`Document(StampError)` on refusal) and read the page sizes.
2. Map roles to slots: `cliente` → 1, `empresa` → 2, `signer-N` → N (1..=32, canonical decimal). Any other role → `signing_field_invalid`. Anchors follow Decision 11.
3. Run `validate_signing_fields`. Any error → `signing_field_invalid` with the message in details.
4. Return the revision with `source: Pdf`, both template members `None`, and `pdfSha256` = SHA-256 of the input bytes.

The PDF is never rewritten or returned.

- [ ] **Step 1: Write the failing tests** in `envelope/tests/prepare.rs`:

```rust
#[test] fn a_template_revision_matches_the_pilot_fields() {
    // examples/signing/servicio.template.json, data {"clausulas": "…"}; fields roles ["cliente","empresa"],
    // revision.pdf_sha256 == sha256(prepared.pdf); pages.len() == 1, width ≈ 595.28 (±0.01); revision seal checks
}
#[test] fn template_hash_mismatch_and_bad_hash_are_named() { /* "template_changed"; "ABC" → "invalid_template_sha256" */ }
#[test] fn an_own_pdf_is_hashed_as_received() {
    // spec/fixtures/stamp/chrome.pdf with fields cliente signature on page 1 and empresa signature:
    // revision.pdf_sha256 == sha256(file bytes); source Pdf; template members None; anchors "sig:cliente:signature:f1", "sig:empresa:signature:f2"
}
#[test] fn own_pdf_fields_follow_the_displayed_page() {
    // stamp test builder with /Rotate 90 on a 612×792 page: the displayed page is 792×612;
    // a box at x=600,y=100 (inside displayed, outside unrotated) is accepted; x=700,width=150 refused "signing_field_invalid"
}
#[test] fn own_pdf_fields_get_the_template_rules() {
    // each → "signing_field_invalid": role "boss"; only "cliente"; signer-1 + signer-3 (gap); signer with only initials;
    // overlapping boxes; signature 99 wide; initials 43 wide; height 19; page 0; page past the end; NaN; 257 fields
}
#[test] fn own_pdfs_that_cannot_be_stamped_are_refused() {
    // signed fixture → "pdf_already_signed"; form fixture → "pdf_has_form_fields"; empty-password.pdf → "invalid_document"
}
```

- [ ] **Step 2: Run** the `prepare` tests. Expected: FAIL.
- [ ] **Step 3: Implement** the split, `page_sizes` and both functions. Also run `$CARGO test -p pressjet-engine --locked layout` to confirm the template signing tests and their messages are unchanged.
- [ ] **Step 4: Run the tests and the gates.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(envelope): prepare revisions from templates and own PDFs`.

---

### Task 5: `open`, `view`, `revoke`

**Files:**
- Create: `envelope/rules.rs`, `envelope/tests/rules.rs`
- Modify: `envelope.rs`

**Interfaces:**
- Consumes: Tasks 2–4.
- Produces:

```rust
pub const CONSENT: &str = "I have reviewed this version of the agreement and agree to sign it electronically.";
pub const CONSENT_VERSION: &str = "pressjet-en-v1";
pub const DEFAULT_LIFETIME_DAYS: i64 = 7;
pub fn open(revision: &Revision, recipients: &[String], expires_at: Option<Instant>, now: Instant, keys: &KeyRing)
    -> Result<Transition, EnvelopeError>;
pub fn view(envelope: &Envelope, token: &str, now: Instant, keys: &KeyRing) -> Result<View, EnvelopeError>;
pub fn revoke(envelope: &Envelope, now: Instant, keys: &KeyRing) -> Result<Transition, EnvelopeError>;

pub struct View { pub status: String /* Status or "expired" */, pub revision_id: String, pub pdf_sha256: String,
    pub fields: Vec<SigningField>, pub pages: Vec<PageSize>, pub role: String, pub decision: Option<Receipt>,
    pub prior_acceptance: Option<PriorAcceptance>, pub consent_version: &'static str, pub consent: &'static str }
pub struct PriorAcceptance { pub receipt_id: String, pub name: Option<String>, pub role: String }
```

`open` follows the pilot's `envelopes.rs::open`, in this order:
1. `check_revision`.
2. Recipient count 1..=32 → `signer_count_invalid` `{max}`.
3. `email_valid` (copy the pilot's function), distinct case-insensitively → `distinct_recipients_required`.
4. Count equals the role groups of the fields → `recipient_count_mismatch` `{expected}`.
5. `expires_at`, default `now + 7 days`. It must be after `now` and at most 365 days ahead → `expiry_invalid`.

The new envelope has `version 0`, `headHash` GENESIS, `tokenKid = keys.current()`, and every participant's `tokenSha256` filled. It is then advanced with `Opened`. The transition's effects are `effects(new, now)`.

`view` checks the seal, then resolves the token. A missing participant, or one whose predecessor has not accepted, → `invitation_invalid`. Otherwise it returns the pilot's body. `status` is `"expired"` when `open` and `now >= expiresAt`.

`revoke` is allowed only while `open` and not expired. Otherwise it returns `envelope_closed` or `envelope_expired`. It advances with `Revoked`. Revoking an envelope that is already `revoked` → `envelope_closed`. The library has no idempotent no-op transition. Saving is conditional on `version`, so the integrator sees that the first revoke won.

- [ ] **Step 1: Write the failing tests** in `envelope/tests/rules.rs`:

```rust
#[test] fn open_checks_recipients_like_the_pilot() {
    // 0 and 33 recipients → signer_count_invalid {"max":32}; "a@b" twice with different case → distinct_recipients_required;
    // "no-at-sign" → distinct_recipients_required; 3 recipients for 2 roles → recipient_count_mismatch {"expected":2};
    // tampered revision → envelope_seal_invalid; expires_at == now → expiry_invalid; now+366d → expiry_invalid
}
#[test] fn open_builds_a_sealed_first_version() {
    // version 1, status Open, one Opened event (seq 1, prevHash GENESIS), headHash == event.hash,
    // expiresAt == now+7d, effects == [Invite p1]; envelopeId == envelope_id(revision.id); opening twice gives the same envelopeId
}
#[test] fn view_shows_each_signer_their_turn() {
    // p1 token → role cliente, priorAcceptance None, consent constants; p2 token before p1 accepts → invitation_invalid;
    // after p1 accepts → p2 sees priorAcceptance {receiptId,name,role}; expired → status "expired"; garbage token → invitation_invalid
}
#[test] fn revoke_only_stops_an_open_envelope() { /* open → Revoked event, status revoked, effects []; again → envelope_closed; expired → envelope_expired */ }
```

The envelope states these tests need come from `support::accept(envelope, position)`. It calls Task 6's `decide`, so write it in Task 6. Until then, build the state by hand with `chain::advance` in `support.rs`.

- [ ] **Step 2: Run** the `rules` tests. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run the tests and the gates.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(envelope): open, view and revoke`.

---

### Task 6: `decide`, with typed and drawn signatures

**Files:**
- Modify: `envelope/rules.rs`, `envelope/tests/rules.rs`, `envelope/tests/support.rs`, `src/stamp/image.rs` (crate-visible PNG check)
- Create: `envelope/tests/scenarios.rs`

**Interfaces:**
- Consumes: Task 5; `stamp::image::decode` (phase 1), exposed as `pub(crate) fn check_png(bytes: &[u8]) -> Result<(), StampError>`. That function applies the 128 KiB and 1,000,000-pixel limits.
- Produces:

```rust
pub struct DecisionInput { pub action: Action, pub name: Option<String>, pub initials: Option<String>,
    pub revision_id: String, pub pdf_sha256: String, pub prior_acceptance_id: Option<String>,
    pub consent_version: Option<String>, pub consent: bool }       // serde camelCase, deny_unknown_fields
pub struct ClientFacts { pub ip_address: Option<IpAddr>, pub user_agent: Option<String> }
pub struct DecisionImages<'a> { pub signature: Option<&'a [u8]>, pub initials: Option<&'a [u8]> }
pub struct Decided { pub receipt: Receipt, pub transition: Option<Transition> }   // None = identical repeat
pub fn decide(envelope: &Envelope, token: &str, decision: &DecisionInput, client: &ClientFacts,
    images: DecisionImages<'_>, now: Instant, keys: &KeyRing) -> Result<Decided, EnvelopeError>;
```

Checks, in this order (the pilot's `decide` plus §5.14 and Decisions 5–7):
1. Verify the seal.
2. Resolve the token; none → `invitation_invalid`.
3. Compute `requestSha256`. If the participant already has a decision: an equal hash returns `Decided { receipt, transition: None }`; a different one → `decision_already_recorded`.
4. The status is not `open` → `envelope_closed`; `now >= expiresAt` → `envelope_expired`.
5. The revision id or PDF hash differs → `revision_hash_mismatch`.
6. The predecessor has not accepted → `waiting_for_previous_signer`. The prior acceptance id differs → `prior_acceptance_changed`.
7. **Accept:**
   - **Signature fields.** Without a signature image, the name must `fits_text` every one of the signer's signature fields. With an image, apply Decision 7. On failure → `signature_name_invalid`.
   - **Initials fields.** Each needs either an initials text that fits or an initials image. Initials or an initials image when the signer has no initials fields → `signature_initials_invalid`.
   - **Images.** Each must pass `check_png` → `signature_image_invalid`.
   - **Consent.** `consent` must be true and `consentVersion == CONSENT_VERSION` → `consent_required`.
   - Note (phase 5): the signature and initials boxes are now checked together, in the order of the signer's boxes in the revision, to match the pilot; the signer's first refused box names the error.
8. **Decline:** any of consent, consent version, name, initials or an image → `decline_has_signature_values`.
9. Build the receipt:
   - `receiptId = receipt_id(participant)`, `acceptedAt = now`, `accessMethod "invitation-link"`, and `consent` = CONSENT on accept.
   - On accept also: `initials` if given, `ipAddress`, `ipAddressSource` (`"integrator"` when an IP is given, absent otherwise), and `userAgent` trimmed (absent when empty or over 512 bytes).
   - The image hashes, if any.
10. Write `decision` and `requestSha256`. Then:
    - a decline → status `declined`, event `Declined`;
    - an accept by the last signer → status `finalizing`, event `Accepted`;
    - any other accept → event `Accepted`.

- [ ] **Step 1: Write the failing tests.** Add every branch of the list above to `rules.rs`, one test per code, named after the code (`decide_names_envelope_closed`, …). Also add:

```rust
#[test] fn a_repeated_decision_returns_the_same_receipt() {
    // decide twice with the same input but a different ClientFacts.ip → second is transition None, same receipt;
    // after the envelope expired, the identical repeat still returns the receipt; a changed name → decision_already_recorded
}
#[test] fn a_drawn_signature_is_recorded_by_hash() {
    // support::png(300, 80) as signature image, name "Ана Руис" (not Latin-1) → accepted; receipt.signature_image_sha256 == sha256(png);
    // same name without the image → signature_name_invalid; a JPEG or a 2001×600 PNG → signature_image_invalid
}
#[test] fn initials_follow_the_document() {
    // fields with an initials box: neither text nor image → signature_initials_invalid; image alone → ok;
    // both → ok and receipt.initials recorded; document without initials boxes + initials image → signature_initials_invalid
}
#[test] fn declines_carry_no_signature_values() { /* decline with signatureImage → decline_has_signature_values; plain decline → status declined, no ip in receipt */ }
```

`envelope/tests/scenarios.rs` is a table of flows. Each runs `open`, `decide` and `revoke`, and after every step checks `verify(envelope, Some(&all_events))`:

| Flow | End status | Events |
|---|---|---|
| 2 signers accept | finalizing | 3 |
| second declines | declined | 3 |
| revoke after first accept | revoked | 3 |
| expiry between signers: second `decide` at `expiresAt` | `envelope_expired`, envelope unchanged | 2 |
| repeated decision | no new event | 2 |
| out-of-turn: p2 first | `waiting_for_previous_signer` | 1 |
| 32 signers accept | finalizing | 33 |

- [ ] **Step 2: Run** `rules` and `scenarios`. Expected: FAIL.
- [ ] **Step 3: Implement** `decide` and `check_png`. Replace the hand-built states in `support.rs` with `support::accept`.
- [ ] **Step 4: Run the tests and the gates.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(envelope): decide with typed and drawn signatures`.

---

### Task 7: `seal`: marks, certification and evidence v2

**Files:**
- Create: `envelope/documents.rs`, `envelope/tests/documents.rs`
- Modify: `src/stamp.rs` (internal entry with an image cap), `envelope.rs`

**Interfaces:**
- Consumes: Tasks 2–6; `stamp`; `sign::{read_signature_details, sign_document, sign_evidence, Signer}`.
- Produces:

```rust
// stamp.rs
pub(crate) fn stamp_with(pdf: &[u8], request: &StampRequest<'_>, limits: &Limits, max_images: usize)
    -> Result<Vec<u8>, StampError>;   // `stamp` calls it with MAX_STAMP_IMAGES

// envelope/documents.rs
pub const MAX_SEAL_IMAGES: usize = 64;
pub struct Sealed { pub transition: Transition, pub pdf: Vec<u8>, pub evidence: Vec<u8> }
pub fn seal(envelope: &Envelope, pdf: &[u8], images: &[&[u8]], signer: &Signer, now: Instant,
    keys: &KeyRing, limits: &Limits) -> Result<Sealed, EnvelopeError>;
pub(crate) fn evidence_v2(envelope: &Envelope, sealed_at: Instant) -> serde_json::Value;
```

`seal` steps:
1. Verify the seal. The status must be `finalizing` → otherwise `envelope_closed`.
2. `sha256(pdf) == revision.pdfSha256` → otherwise `revision_hash_mismatch`.
3. Collect the image hashes named by the receipts. Each must be one of `images`, matched by SHA-256 → otherwise `signature_image_missing`. Images not named are ignored. More than 64 → `limit_exceeded`.
4. Build one `StampMark` per field of each acceptance. A signature field takes the signature image if there is one, otherwise `Text(name)`. An initials field takes the initials image if there is one, otherwise `Text(initials)`.
5. Run `stamp_with(…, MAX_SEAL_IMAGES)`.
6. Certify with `sign_document`, using name `PressJet`, reason `Final document following the recorded acceptances`, `signingTime = now`, `certify: true`.
7. Build the evidence:
   - `evidence_v2` gives, in this order: `format: "pressjet-signing-evidence-v2"`, `custody: "integrator"`, `envelopeId`, `revisionId`, `source`, `templateId`, `templateSha256`, `originalPdfSha256`, `sealedAt`, `chainHead` (the `headHash` before sealing), `fields`, `acceptances` (the receipts in position order);
   - add `finalPdfSha256`;
   - sign the result with `sign_evidence`.
8. Advance with `Sealed {pdfSha256, evidenceSha256}`. Status becomes `available`, and `final = {pdfSha256, evidenceSha256, sealedAt: now}`.

No certificate means the caller has no `Signer`. That case is the server's (`signing_not_configured`, phase 3).

- [ ] **Step 1: Write the failing tests** in `envelope/tests/documents.rs`. The signer is `spec/fixtures/test-signer.p12` with passphrase `pressjet-test`.

```rust
#[test] fn a_sealed_template_agreement_shows_the_names_and_is_certified() {
    // servicio template, 2 typed acceptances → status Available, 4 events, verify(Some(events)) ok;
    // raster page 1 (crate::raster) has dark pixels inside each field box and none outside them that weren't there before;
    // the PDF's catalog has /Perms /DocMDP; evidence decodes (CMS content) to JSON with format v2, custody integrator,
    // ipAddressSource "integrator", chainHead == headHash before sealing, finalPdfSha256 == sha256(sealed.pdf)
}
#[test] fn a_drawn_signature_is_painted() {
    // signer 1 with a solid red PNG signature → the field box raster is mostly red; signer 2 typed
}
#[test] fn missing_or_wrong_images_and_pdfs_are_refused() {
    // images [] → signature_image_missing; another PNG → signature_image_missing; wrong pdf → revision_hash_mismatch;
    // open envelope → envelope_closed
}
#[test] fn seal_can_be_repeated_until_saved() { /* seal twice on the same finalizing envelope: both succeed, equal transitions' envelope.version */ }
#[test] fn an_own_pdf_goes_through_the_whole_flow() {
    // spec/fixtures/stamp/reportlab.pdf, fields for cliente and empresa, drawn signature for cliente:
    // prepare_pdf → open → decide ×2 → seal → evidence.originalPdfSha256 == sha256(uploaded bytes), templateId null,
    // the signature image hash is in acceptances[0].signatureImageSha256, the sealed PDF verifies as certified
}
#[test] fn thirty_two_signers_with_drawn_signatures_and_initials_seal() { /* 64 distinct small PNGs → success */ }
```

- [ ] **Step 2: Run** the `documents` tests. Expected: FAIL.
- [ ] **Step 3: Implement** `stamp_with` with no change to `stamp`'s public behaviour, then `seal`.
- [ ] **Step 4: Run the tests and the gates.** Expected: PASS, and the phase 1 stamp tests still pass.
- [ ] **Step 5: Commit** `feat(envelope): seal with marks, certification and evidence v2`.

---

### Task 8: `void` and `voidCopy`

**Files:**
- Modify: `envelope/rules.rs`, `envelope/documents.rs`, `envelope/tests/documents.rs`

**Interfaces:**
- Consumes: Tasks 3, 7.
- Produces:

```rust
pub const MAX_VOID_REASON_CHARS: usize = 256;
pub fn void(envelope: &Envelope, reason: &str, now: Instant, keys: &KeyRing) -> Result<Transition, EnvelopeError>;
pub fn void_copy(envelope: &Envelope, pdf: &[u8], label: Option<&str>, signer: &Signer, now: Instant,
    keys: &KeyRing, limits: &Limits) -> Result<Vec<u8>, EnvelopeError>;
pub(crate) fn strip_pressjet_certification(pdf: &[u8]) -> Result<Vec<u8>, EnvelopeError>;   // Decision 12
```

`void`:
- The status must be `available` → otherwise `envelope_closed`.
- The reason must be 1–256 characters, already trimmed, with no control characters → otherwise `void_reason_invalid`.
- It sets `voided = {at: now, reason}` and advances with `Voided {reason}`. There are no effects.

`void_copy`:
- **Allowed** when `declined`, `revoked`, `voided`, or `open` with `now >= expiresAt`. Otherwise → `envelope_closed`.
- **The PDF:**
  - when `voided`, it must hash to `final.pdfSha256` and goes through `strip_pressjet_certification` first;
  - otherwise it must hash to `revision.pdfSha256`;
  - either mismatch → `revision_hash_mismatch`.
- **The label** defaults to `VOIDED`. An invalid label → `Document(InvalidWatermark)`.
- **Then** stamp the watermark (no marks) and certify. The signature's reason is `Voided copy of envelope <envelopeId> made from PDF <sha256 of the input>`.

`void_copy` is not a transition: the envelope is unchanged.

- [ ] **Step 1: Write the failing tests:**

```rust
#[test] fn only_a_completed_agreement_can_be_voided() {
    // available → Voided event, status voided, voided.reason kept, effects []; again → envelope_closed;
    // open/finalizing → envelope_closed; reason "" / " x" / 257 chars / "a\nb" → void_reason_invalid
}
#[test] fn void_copies_are_refused_while_the_agreement_can_still_complete() { /* open (not expired), finalizing, available → envelope_closed */ }
#[test] fn a_declined_agreement_gets_a_watermarked_certified_copy() {
    // declined: void_copy(original pdf, None) → page raster shows red watermark pixels; /Perms DocMDP present;
    // signature /Reason contains envelopeId and sha256(original); label "ANULADO" works; label of 25 chars refused
}
#[test] fn a_voided_sealed_agreement_loses_its_old_certification() {
    // seal → void → void_copy(sealed pdf): exactly one /Sig in the result, its /Reason names the sealed PDF's hash;
    // the revision's original PDF is refused (revision_hash_mismatch); the original sealed PDF is byte-unchanged
}
#[test] fn only_pressjet_certifications_are_stripped() {
    // a sealed PDF with an extra /Sig object, with /T changed, with a second widget → pdf_already_signed
}
```

- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement.** `strip_pressjet_certification` follows these steps:
  1. Load with `merge::load`.
  2. Match the exact shape, otherwise `pdf_already_signed`.
  3. Remove `/Perms`, the widget from `/Annots` and `/Fields`, and the `/AcroForm` when its `Fields` becomes empty. Delete both objects.
  4. Save.
  5. Assert `!protected_by_signature` on the reloaded result.
- [ ] **Step 4: Run the tests and the gates.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(envelope): void agreements and issue voided copies`.

---

### Task 9: The pilot paints through the stamp code; public surface and changelog

**Files:**
- Modify: `src/signing_flow.rs` (`seal` paints with `stamp_with`; remove `appearance`), `src/lib.rs` (re-exports), `CHANGELOG.md`, `plans/signing-library/00-design.md` (status line)
- Create: `envelope/tests/pilot.rs`

**Interfaces:**
- Consumes: `stamp_with` (Task 7).
- Produces: `pressjet_engine::envelope::*` as the documented public surface. In `lib.rs`, `pub mod envelope;` exists since Task 1. Now give the module a doc comment carrying the guarantee statement of §5.9, verbatim in substance.

The pilot's `signing_flow::seal` keeps its wire format, its checks, its signing details and its evidence v1. Only the painting changes:
- the actors' typed names and initials become `StampMark { content: Text }`, one per field;
- the marks go through `stamp_with(&pdf, …, MAX_STAMP_IMAGES)`;
- the result is certified with `sign_document`.

- [ ] **Step 1: Write the failing test** `envelope/tests/pilot.rs::the_pilot_seal_still_places_names_in_their_boxes`. It runs `crate::run` with `Operation::SealSigning` on a `servicio` prepared PDF (from `signing_flow::prepare`) with two v1 acceptances. It asserts:
  - the evidence is v1, with `project` present;
  - dark pixels appear inside each field box;
  - the page content has no `PressJetAcceptance` name.

  The last assertion is the one that fails before the change.
- [ ] **Step 2: Run.** Expected: FAIL on the `PressJetAcceptance` assertion.
- [ ] **Step 3: Implement.** Add to `CHANGELOG.md` under `Unreleased` → `Added`: "`pressjet_engine::envelope`: the multi-signer signing flow as a pure library over a sealed JSON envelope the integrator stores in their own database; own PDFs, drawn signatures and voided copies." Set the design's status line to "Phases 1–2 implemented".
- [ ] **Step 4: Run the full gates**, including `$CARGO test --workspace --locked`. Expected: PASS, including the server's signing tests.
- [ ] **Step 5: Commit** `refactor(signing): pilot seal paints through stamp; envelope public surface`.

---

## Manual check (after Task 9, reported in the hand-off, not committed)

From a scratch Rust example under the scratchpad, using the engine as a path dependency, run the tester's case in-process:
1. `prepare_pdf` on `spec/fixtures/stamp/chrome.pdf` with two signature boxes;
2. `open`, then `decide` with a drawn PNG for signer 1 and a typed name for signer 2, storing the envelope in SQLite as JSON between calls;
3. `seal`;
4. `void`, then `void_copy`.

Open the sealed PDF and the voided copy in poppler (`pdftoppm`) and check where the marks and the watermark land. Run `pdfsig` on both to confirm that each has exactly one certification.
