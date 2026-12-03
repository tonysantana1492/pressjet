# Signing with the integrator's own database and documents: design

Status: approved by Tony 2026-12-02, including the extension with own PDFs, drawn signatures and
voiding after tester feedback · All five phases implemented on this branch · Plans: `01-stamp.md` to `05-pilot.md` · Branch `feat/signing-library` · Base and PR target
`release/beta-8` (`c05ade5`) · Research: `reports/Firmas con base de datos propia.md` and
`research_notes/Firmas con base de datos propia/`.

## 1. Goal

Let an integrator run PressJet's whole multi-signer flow (prepare the agreement, order the signers,
issue invitations, record acceptances, seal with the certificate, produce evidence) while keeping
every record in **their own database, with their own schema, on any engine** (PostgreSQL, MySQL,
MongoDB, SQLite, a key-value store). PressJet designs no tables for them and ships no database
adapters.

Why: today the flow only exists inside `pressjet signing serve`, which owns eight `signing_*` tables
in a PostgreSQL it must reach on loopback. A team that already has infrastructure cannot adopt
signing without adopting that database. Storage must stop being a condition of use.

The same holds for documents. A tester on beta-8 reported: placing signatures and initials "lives
inside the signing pilot and only works with your templates. We need to put the signature (an
image) on our own already-frozen PDF, also on contracts the owner uploads, and mark copies as
VOIDED." So the second goal: **signing must work on any PDF the integrator brings, with drawn
signatures, and voided copies must be markable**, both inside the flow and as a plain tool for teams
that keep their own flow.

## 2. How it works today (`release/beta-8`)

- **Engine, stateless.** `Operation::PrepareSigning` renders a template into a PDF plus the signing
  fields and page sizes (`signing_flow::prepare`). `Operation::SealSigning` paints each signer's
  marks, certifies the PDF once with the PKCS#12 identity and CMS-signs the evidence JSON
  (`signing_flow::seal`). Neither touches a database.
- **Server pilot, stateful.** `crates/pressjet-server/src/signing/` holds the rules *inside SQL
  handlers*: `http/envelopes.rs` (`open`, `view`, `decide`, `revoke`, artifacts), `http/revisions.rs`
  (`prepare` with idempotency), `database.rs` (closing worker with leases), `mail.rs` (local SMTP),
  `http/sessions.rs` (sender panel). About 42 SQL statements.
- **The rules that matter** live in `envelopes.rs::decide`: signers act in order, each acceptance
  names the previous receipt (`priorAcceptanceId`), names and initials must fit their fields, the request must
  carry `consent: true` and the current `consentVersion` (the text is a server constant written into
  the receipt), a decline closes the envelope, the last acceptance moves it to
  `finalizing`, a repeated identical request returns the same receipt.
- **Only PressJet templates can be signed.** `prepare` takes a template id plus data. There is no
  entry for an existing PDF.
- **Marks are text.** `seal` paints the signer's typed name or initials in Helvetica
  (`signing_flow::appearance`). There are no image marks.
- **Nothing marks a document as void.** `revoke` changes the envelope's status and touches no PDF.
- **Drawing on someone else's PDF already exists once, for forms.** `flatten_form` paints onto
  arbitrary PDFs: it isolates the existing content in `q`…`Q`, resolves inherited resources and
  picks XObject names that cannot collide (`form_flatten.rs`). `seal` does none of that: it assumes
  a page PressJet rendered (origin 0, no CropBox, no rotation) and uses fixed names
  (`PressJetAcceptance{n}`). No code embeds a PNG with transparency into an existing PDF; images go
  through krilla in the render path only.
- **Signed PDFs are always refused, never cleaned.** `merge`, forms, redaction and `sign` refuse a
  PDF that `pdf_signature::protected_by_signature` flags: any signature or timestamp object, a
  filled signature field, or a catalog `/Perms`. Nothing removes a signature.
- **Signers do not sign cryptographically.** Their acceptances are recorded; the organisation's
  certificate seals the final PDF and the evidence once. There is no per-signer two-phase signature.
- **The Go, PHP, Python and TypeScript SDKs are HTTP clients.** `docs/sdk-design.md`: "The HTTP API
  and the document format are the contract. SDKs add no behavior the server lacks." There is no FFI.
  `@pressjet/wasm` runs the engine in-process and `pressjet/local` spawns a short-lived native
  process, both for rendering only.
- **The Rust SDK (`crates/pressjet`) is in-process** and already covers merge, sign, approvals,
  forms and redaction. It has no signing-flow surface: `signing_flow::prepare` and `seal` are
  `pub(crate)`, reachable only through `pressjet_engine::run` with a private request format.

## 3. Goals, non-goals, anti-goals

**Goals**

1. The full flow is usable with zero PressJet-owned storage.
2. The integrator's stored record is plain, readable JSON they may keep whole or split across their
   own columns or documents.
3. A record edited outside PressJet (for example `pending` → `accepted`) is rejected.
4. The rules exist once, in Rust, and behave identically from every SDK.
5. Same evidence strength for the final artefacts as the pilot, with an honest statement of what
   library mode cannot guarantee (§5.9).
6. The flow accepts a PDF PressJet did not render, unchanged, with signature positions given by the
   integrator (§5.13).
7. A signer can sign with a drawn signature image (§5.14).
8. Any unfinished, declined, revoked or voided agreement can be issued as a copy marked VOIDED
   (§5.15).
9. Marks, images and the VOIDED watermark can be put on a PDF without using the flow at all (§5.12).

**Non-goals (this design)**

- Database adapters, an ORM layer or a storage trait with per-engine implementations.
- Rebuilding state from events alone. Events are an audit trail; the envelope is the source of truth.
- A hosted signer page for library mode. PressJet returns everything the page needs (§5.7 `view`);
  the integrator serves it. `examples/signing/custom-ui` is the starting point.
- Sending email, scheduling, retries. PressJet says what is due; the integrator does it.
- In-process (FFI/WASM) envelope logic for Go, PHP, Python and TypeScript. The module is pure, so
  this stays possible later.
- Tenant isolation between API keys on one server. The key ring is one trust domain (§6).
- Per-signer cryptographic signatures, RFC 3161 timestamps, asymmetric (Ed25519) seals.
- A Redis recipe. No library was found that does compare-and-append on Redis; untested.
- Finding signature positions by searching text in an uploaded PDF. Positions are coordinates.
- A UI for placing signature boxes. The existing `rasterize` operation returns the page images to
  build one (§5.12 says how its pixels map to stamp coordinates).
- Deciding whether a signer must draw or may type. The integrator's page enforces it.
- Signing or stamping PDFs that are encrypted, already signed by anyone, have form fields, or need
  xref recovery. Removing third-party signatures. (`flatten_form` already exists for forms.)
- Keeping a PDF/A or PDF/UA claim true on an own PDF after marks are added. Other active content
  (JavaScript, attachments) in an own PDF is not inspected: the document is the integrator's.
- Style options for stamp text, and an MCP tool for `stamp`.
- JPEG or SVG signature images. PNG only.
- Adding own PDFs, drawn signatures or voiding to the pilot's routes and pages.

**Anti-goals (would make this a failure even if it works)**

- The integrator has to create tables that PressJet names or shapes.
- Two diverging rule sets (pilot SQL handlers vs library) left in place indefinitely.
- Documentation that promises tamper-proofing against an operator who holds both the database and
  the key.

## 4. Approaches considered

| | Approach | Trade-off | Verdict |
|---|---|---|---|
| A | **Pure state machine.** PressJet functions take the stored envelope plus a command and return the new envelope, audit events and due effects. No I/O. | One contract for every database. Needs a seal so stored state can be trusted, and optimistic concurrency by the integrator. | **Chosen** (by Tony, 2026-12-01; confirmed by the research). |
| B | Low-level functions only (`prepare`, `seal`). | Smallest. Every integrator reimplements order, consent and evidence rules, which is where signatures lose their value. | Rejected. |
| C | Storage adapters per database. | Familiar. Lucia's author deprecated the library calling adapters "a significant complexity tax"; here it would multiply by five SDKs. It is also PressJet designing their schema. | Rejected. |

Within A, "store a state object" versus "store a list of events" is not a real choice: each call
returns both. The envelope is required; storing the events is optional and recommended (§5.4).

B's useful part comes back as a complement, not as the flow: one public `stamp` operation (§5.12).
The flow's `seal` and voided copies are built on it, and a team with its own flow can use it alone.

## 5. Design

### 5.1 Shape

```
integrator's app  ──SDK──▶  PressJet server (stateless, no database)
      │                        ├─ envelope rules   pressjet_engine::envelope   (pure, in-process)
      │                        ├─ prepare          Operation::PrepareSigning    (worker, exists)
      │                        ├─ seal, void copy  Operation::SealSigning       (worker, exists)
      ▼                        └─ stamp            Operation::Stamp             (worker, new)
integrator's database + file storage
```

- **`pressjet_engine::envelope`**, a new pure module in `pressjet-engine`. It takes the clock value
  and the keys as arguments and never reads the OS clock, an RNG, files or network. It owns the
  rules, the seal, the key-ring type, token derivation and the assembly of the evidence JSON. It
  takes over `SigningField`, `SigningMark`, `MAX_SIGNING_PARTICIPANTS` and the name/initials checks
  (today `#[doc(hidden)]` re-exports, which stay for the pilot).
  *(My call: a module, not a new crate. A new crate adds a crates.io publication for no user
  benefit. Adds the `hmac` dependency to the engine.)*
- **Typed public `prepare` and `seal`** in the engine, so the whole flow can run in-process from
  Rust and the server operations are thin. The `Operation::PrepareSigning`/`SealSigning` wire
  format stays for the worker pool.
- **Stateless HTTP operations** on the ordinary `pressjet serve`, behind the existing API keys. This
  is what "library mode" means for Go, PHP, Python and TypeScript, because those SDKs are HTTP
  clients by design. No PostgreSQL is involved. The keys and the certificate stay in the PressJet
  server, so the application and its database administrator never hold them.
- **SDK methods** that are thin wrappers of those operations, and a `signing` surface on the Rust
  SDK (`crates/pressjet`) that calls the module in-process.

### 5.2 The storage contract

This is everything PressJet asks of the integrator's database:

1. **Save the returned `envelope`** under `envelope.envelopeId`, **only if** the stored `version` is
   the one that was loaded (a new envelope: only if absent). On a mismatch, reload and repeat the
   call.
2. **Append the returned `events`**, unique on `(envelopeId, seq)`, in the same transaction.
   Optional, recommended.
3. **Then run the returned `effects`** (§5.8). They can always be recomputed from the envelope, so a
   crash between 1 and 3 loses nothing.
4. **Keep the files** by hash: the PDF to sign, any drawn signature images, then the sealed PDF and
   the evidence.

The integrator may store the envelope as one JSON value or map each field to their own columns. The
only rule is to hand back the same values (§5.5 says exactly what "same" means for numbers, instants
and text). Their own data lives beside it, not inside it (unknown fields are rejected).

"One envelope per prepared document" is kept without a PressJet table: `envelopeId` is derived from
`revision.id`, so opening the same revision twice yields the same id and rule 1 ("only if absent")
refuses the second insert. The integrator then loads the existing envelope.

### 5.3 The envelope

Readable, typed, no free-form JSON inside. Shown abbreviated:

```json
{
  "schemaVersion": 1,
  "envelopeId": "q0Yw…",
  "version": 2,
  "status": "open",
  "createdAt": "2026-12-02T10:00:00.000Z",
  "expiresAt": "2026-12-09T10:00:00.000Z",
  "revision": {
        "id": "Jm3c…", "source": "template", "templateId": "servicio", "templateSha256": "…",
    "pdfSha256": "…",
    "pages": [{"width": 595.28, "height": 841.89}],
    "fields": [{"anchorId": "sig:cliente", "role": "cliente", "mark": "signature",
                "page": 1, "x": 72, "y": 640, "width": 180, "height": 40}]
  },
  "participants": [
    {"id": "p1…", "position": 0, "role": "cliente", "email": "ana@example.test",
     "tokenSha256": "…", "requestSha256": "…",
     "decision": {"receiptId": "…", "action": "accept", "name": "Ana Ruiz", "acceptedAt": "…", "…": "…"}},
    {"id": "p2…", "position": 1, "role": "empresa", "email": "luis@example.test",
     "tokenSha256": "…", "requestSha256": null, "decision": null}
  ],
    "final": null,
  "voided": null,
  "headHash": "…",
  "seal": {"kid": "2026-12", "mac": "…"}
}
```

- `status`: `open`, `declined`, `revoked`, `finalizing`, `available`, `voided`. As today, "expired"
  is not stored: it is `open` with `now >= expiresAt`, and every operation computes it.
- `revision.source` is `template` or `pdf`; for `pdf` the two template fields are null (§5.13).
- An acceptance may carry `signatureImageSha256` and `initialsImageSha256` (§5.14).
- `voided` becomes `{at, reason}` when a completed agreement is voided (§5.15).
- `version` equals the number of events so far and increases by one per transition.
- Every id is derived, not random: `envelopeId` from `revision.id`, participant ids from the
  envelope id and position, receipt ids from the participant id. Only `revision.id` is random, so the
  same data can be sent for signing again after a decline. `prepare` receives it from its caller:
  the server generates it, a Rust integrator passes random bytes. The module itself needs no source
  of randomness.
- `decision` is the same receipt the pilot stores today, with the differences in §5.9.
- `final` becomes `{pdfSha256, evidenceSha256, sealedAt}` after sealing.
- No PDF or image bytes, only hashes. Typical size is a few kilobytes; the bound is 32 participants and 256
  marks.

### 5.4 Events

One per transition: `opened`, `accepted`, `declined`, `revoked`, `sealed`, `voided`.

```json
{"envelopeId": "q0Yw…", "seq": 1, "type": "accepted", "at": "…",
 "prevHash": "…", "data": {"participantId": "p1…", "receiptId": "…"}, "hash": "…"}
```

`hash` covers the event including `prevHash`; the first `prevHash` is 64 zeros. The envelope's
`headHash` is the last event's `hash` and is covered by the seal, so the stored events are
verifiable against the envelope without a MAC of their own. An envelope with 2 signers produces 4
events (5 if it is later voided); with 32, 34.

### 5.5 The seal

`seal.mac = HMAC-SHA256(state key, "pressjet-signing-envelope-v1\0" || canonical(envelope without seal))`.

- **Canonical bytes are produced only by the Rust module**: it parses the JSON into typed structs
  and re-serialises them itself (declaration order, no whitespace). The MAC therefore depends on
  the *values*, not on the text the database returned. Key order, whitespace and number formatting
  may change in storage (`180` vs `180.0`, PostgreSQL `jsonb`, MongoDB doubles).
- **Numbers.** Coordinates are `f32`. A value survives a round trip through an IEEE double
  (JavaScript, MongoDB, MySQL JSON) because the shortest decimal form of an `f32` parses back to
  the same `f32`. Tests pin this, including values below 1 (§8).
- **Instants** are typed, with **millisecond** precision (the pilot uses microseconds). The module
  accepts any RFC 3339 spelling of the same instant, so native date types work: MongoDB `Date`,
  PostgreSQL `timestamptz`, MySQL `DATETIME(3)`. A column with less than millisecond precision
  breaks the seal.
- **Text** must come back byte for byte. The recipes warn about padded `CHAR` columns, trimming and
  case-folding collations.
- Every operation that receives an envelope verifies the seal first and fails with
  `envelope_seal_invalid`. No SDK serialises or verifies anything itself.

### 5.6 Keys and invitation tokens

- **Key ring.** `PRESSJET_SIGNING_KEYS` (or `_FILE`): `{"current": "2026-12", "keys": {"2026-12":
  "<32 random bytes, base64url>", …}}`. New seals use `current`; any listed key verifies. The state
  key and the invitation key are derived from each secret with distinct domain strings.
- **Tokens** are `<envelopeId>.<mac>` where `mac = HMAC(invitation key,
  "pressjet-signing-invitation-v2\0" || envelopeId || participantId)`. The envelope stores only
  `tokenSha256`, as the pilot does. Carrying the `envelopeId` lets the integrator load the right
  record without a second index, which matters on key-value stores. The envelope records the `kid`
  that derived its tokens so invitations can be re-issued after a rotation. Checking a token is a
  separate step from applying a decision, so the pilot can keep its v1 tokens and its own lookup
  (§7).

### 5.7 Operations

Every operation that reads a PDF or an image runs in a worker, as untrusted files do today:
`prepare`, `seal`, `voidCopy`, and `decide` when it carries an image. The rest are pure.

| Operation | Input | Output | Notes |
|---|---|---|---|
| `prepare` (template) | template id, optional `templateSha256`, data | `revision`, prepared PDF | Existing engine operation. If the hash is given and differs, `template_changed`; the actual hash is always returned. `revision` (id, source, hashes, pages, fields) carries its own MAC so `open` can trust it. Retry-safe; no idempotency table. |
| `prepare` (own PDF) | the PDF, signature fields | `revision` | §5.13. The PDF is checked, never changed or returned. |
| `open` | `revision`, recipient emails in role order, optional `expiresAt` (default 7 days) | transition | Same checks as the pilot: 1–32 distinct valid emails, one per role. |
| `view` | envelope, token | what the signer's page needs: status (including `expired`), pdf hash, fields, pages, role, own decision, prior acceptance, consent text and version | Same body as the pilot's `GET /v1/signing/invitation`. Fails `invitation_invalid` for a wrong token or when it is not this signer's turn yet. Works in every status; how long to keep serving a finished envelope is the integrator's choice. |
| `decide` | envelope, token, decision (`action`, `name`, `initials`, `revisionId`, `pdfSha256`, `priorAcceptanceId`, `consentVersion`, `consent`), client facts (`ipAddress`, `userAgent`), optional `signatureImage` and `initialsImage` | transition + receipt | The pilot's rules, moved. A repeated identical decision returns the stored receipt with no transition. An expired envelope answers `envelope_expired` (the pilot hides it as 404 because there the caller is the signer; here it is the integrator's backend). |
| `revoke` | envelope | transition | Only while `open` and not expired. |
| `seal` | envelope in `finalizing`, the PDF, the drawn images named by the receipts | transition + sealed PDF + evidence | Checks the PDF against `revision.pdfSha256` and each image against its hash (`signature_image_missing` otherwise), paints marks, certifies, signs evidence, moves to `available`. If the result is lost before saving, call it again: the envelope is still `finalizing`. |
| `void` | envelope in `available`, `reason` | transition | §5.15. Moves to `voided`. |
| `voidCopy` | envelope that is declined, revoked, expired or voided; its PDF; optional `label` | PDF marked VOIDED | §5.15. Not a transition; repeatable. |
| `effects` | envelope | effects currently due | For crash recovery and reminders. |
| `verify` | envelope, optional events | ok or the first inconsistency | Seal, chain, `version == events`. |

A **transition** is `{envelope, events, effects}`.

### 5.8 Effects

Derived from the envelope, each with a stable `effectId = sha256(envelopeId, kind, participantId)`
so the integrator can deduplicate:

- `invite {participantId, role, email, token}`: the next signer who has not decided, while `open`.
- `seal {}`: while `finalizing`.
- `notifyCompletion {participantId, role, email}`: for each participant, once `available`.

### 5.9 Evidence and what is guaranteed

The evidence JSON becomes `pressjet-signing-evidence-v2`: the v1 fields without `project`, plus
`"custody": "integrator"` and `"chainHead": <headHash before sealing>`. In each acceptance
receipt, `ipAddress` and `userAgent` are reported by the integrator, so `ipAddressSource` is
`"integrator"` instead of `"connection"` or `"trusted-proxy"` (declines carry neither, as today).
Acceptances carry the hashes of drawn images, and
`templateId`/`templateSha256` are null for an own PDF. Instants have millisecond precision. The
pilot keeps writing v1. `scripts/verify_signing_agreement.py`
accepts both.

Statement for the documentation, verbatim in substance:

> PressJet rejects a stored envelope or event that was changed without the signing key, and the
> sealed PDF and evidence fix the final history under the organisation's certificate. In this mode
> PressJet does not witness the signer: the integrator reports who accepted, from where and when
> the request arrived. PressJet cannot detect an older, valid copy of an envelope restored before
> sealing, nor any change by someone who holds both the database and the key. Keep the key in the
> PressJet server, away from the database.

### 5.10 Errors

The pilot's codes are reused with the same HTTP statuses (`signer_count_invalid`,
`distinct_recipients_required`, `recipient_count_mismatch`, `revision_hash_mismatch`,
`envelope_closed`, `envelope_expired`, `decision_already_recorded`, `waiting_for_previous_signer`,
`prior_acceptance_changed`, `signature_name_invalid`, `signature_initials_invalid`,
`consent_required`, `decline_has_signature_values`, and for `prepare`: `template_changed`,
`incompatible_template`, `layout_invalid`, `prepared_pdf_too_large`, `invalid_template_sha256`).
The body is the RFC 9457 problem document every `pressjet serve` endpoint returns, not the pilot's
`{"error": …}`; the pilot's structured details (`max`, `expected`) become extension members. New:
`envelope_seal_invalid` (422),
`envelope_version_unsupported` (422), `invitation_invalid` (404), `signing_keys_not_configured`
(501), `pdf_already_signed` (422), `pdf_has_form_fields` (422), `signing_field_invalid` (422, a field
that fails the checks of §5.13), `signature_image_invalid` (422, not a PNG or over the limits),
`signature_image_missing` (422, at `seal`). Added while building phase 2: `expiry_invalid` (422),
`void_reason_invalid` (422), `event_chain_broken` (422, from `verify`), `clock_behind` (409, the
given instant is earlier than one already recorded in the envelope) and `signing_failed` (500, the
certificate could not sign). A PDF that is encrypted, damaged or over budget answers
what `merge` answers for it today. These codes come from workers, and a worker failure reaches HTTP
today as one of three codes plus free text (`pool.rs`), which the pilot flattens into
`incompatible_template`. The worker protocol gains a stable failure code; `stamp` needs it too. `seal` without a certificate answers the existing `signing_not_configured` (501).

### 5.11 Versioning

`schemaVersion` is in the first release. The module reads every version it has ever written and
always returns the current one, so upgrading happens on the next transition with no migration step
for the integrator. An unknown version fails with `envelope_version_unsupported`.

### 5.12 `stamp`: marks on any PDF, without the flow

A new public engine operation, usable on its own: `stamp(pdf, images, marks, watermark?) → pdf`.

- **`images`** is a list of PNGs (at most 32, each at most 128 KiB and 1,000,000 pixels; together
  they count against the server's pixel budget). Marks refer to an image by its position in the
  list, so one signature repeated on forty pages travels once.
- **A mark** is a box (`page`, `x`, `y`, `width`, `height`) holding either `image` (an index) or
  `text`. An image is scaled to fit its box, keeping its proportions, centred, and keeps its
  transparency. At most 256 marks.
- **A text mark** is what `seal` draws today, and nothing more: Latin-1 text of at most 64
  characters in Helvetica, one fixed colour, left-aligned, sized to fit up to 12 pt, in a box of at
  least 44×20 points. A text that does not fit is refused.
- **`watermark: {label}`** draws the label (same character set, at most 24 characters) diagonally
  across every page, semi-transparent. This is how a copy is marked VOIDED outside the flow.
- **Coordinates** are measured from the top-left corner of the page **as `rasterize` draws it**:
  a mark at `(x, y)` appears at pixel `(x × scale, y × scale)` of that page's `rasterize` image. So
  a placement screen built on `rasterize` is exact, and a page's size in stamp units is its pixel
  size divided by `scale`. A test pins the two operations to each other across CropBox, MediaBox
  origin, inherited attributes and `/Rotate`. A page geometry the engine cannot place marks on
  consistently with `rasterize` is refused, not approximated.
- **Input PDF:** at most 16 MiB and within the page budget. Refused: encrypted (including an empty
  user password), needing xref recovery, carrying form fields (`pdf_has_form_fields`; flatten them
  first), or flagged by `protected_by_signature` (`pdf_already_signed`), because drawing on a
  signed PDF invalidates its signature. These checks are new: `merge::load` refuses only encrypted
  and unparseable input.
- **No certificate.** The result is an ordinary PDF. The existing `sign` operation certifies it
  when wanted.

The painting is new code modelled on `flatten_form` (content isolation, inherited resources,
collision-free names), plus PNG embedding with a soft mask. `seal` and `voidCopy` switch to it, so a
mark lands in the same place on every path and a sealed PDF can be painted again.

### 5.13 Signing a PDF PressJet did not render

`prepare` takes a second kind of input: the PDF plus the signature fields, each `{role, mark, page,
x, y, width, height}` in the coordinates of §5.12.

- The PDF must pass the `stamp` input checks.
- The fields go through **the same validation templates get today** (`layout/mod.rs`), reused, not
  rewritten: roles are `cliente` (signer 1), `empresa` (signer 2) or `signer-N`; signers are
  numbered from 1 with no gaps and act in that order; `cliente` needs `empresa`; every signer has a
  full signature box; boxes do not overlap, lie inside their page and meet the minimum sizes
  (signature 100×20 points, initials 44×20). The limits stay 32 signers and 256 fields.
- The result is a `revision` with `source: "pdf"`, the page sizes as a reader sees them, and
  `pdfSha256` **of exactly the bytes received**. PressJet does not rewrite, return or keep the PDF,
  so a document the integrator has already frozen keeps the hash they recorded.
- From `open` onwards nothing differs from a template revision.

### 5.14 Drawn signatures

`decide` accepts `signatureImage` and `initialsImage` (PNG, limits of §5.12).

- The receipt records `signatureImageSha256` / `initialsImageSha256`; the evidence carries them.
  PressJet returns no image and keeps none: the integrator stores what the signer sent, by hash.
- `name` stays required: it identifies the signer in the receipt and the evidence. With a signature
  image the name is not painted, so it may be any text of up to 64 characters (not only Latin-1) and
  need not fit the box. Without an image, today's rules apply.
- Initials: text or `initialsImage`, at least one when the document has initials fields; either one
  when it has none is refused (`signature_initials_invalid`, as today). If both are given, the image
  is painted and the text recorded.
- At `seal`, signature fields of that signer show the image when there is one, the typed name
  otherwise; likewise for initials.

### 5.15 Voiding

Two separate things:

- **Voiding a completed agreement** is a transition: `void(envelope, reason)` from `available` to
  `voided`, recording `voided: {at, reason}` (reason at most 256 characters) and a `voided` event. No
  effects follow. The evidence was signed at sealing and is not rewritten; the voiding is recorded
  in the envelope, its event and the voided copy. Whether an agreement may be
  voided, and by whom, is the integrator's business rule. (`revoke` stays the way to stop an
  agreement that is still `open`.)
- **Issuing a VOIDED copy** is `voidCopy(envelope, pdf, label?)`, allowed when the envelope is
  declined, revoked, expired or voided. The PDF must be the envelope's own: the one being signed
  (`revision.pdfSha256`) or, for a `voided` envelope, the sealed one (`final.pdfSha256`) and only
  that one. The
  copy has the watermark on every page (`label` defaults to `VOIDED`; up to 24 characters, for
  example `ANULADO`), and is certified with the organisation's certificate. The signature's reason
  names the envelope and the hash of the PDF it was made from. Without a certificate it answers
  `signing_not_configured`, like `seal`.

A voided copy of a sealed agreement does not carry the original certification: drawing on the pages
invalidates it, and `sign` refuses a PDF that still has one, so it is removed and replaced by the
new one. This removal is new code and handles **only PDFs sealed by PressJet**, whose signature
objects have a known shape. A PDF signed by anyone else cannot be stamped or voided (non-goal). The
sealed original remains the proof of what was signed; the voided copy is what circulates
afterwards.

## 6. HTTP and SDK surface

`POST /v1/signing/{prepare,open,view,decide,revoke,seal,void,void-copy,effects,verify}` on
`pressjet serve`, JSON in and out, PDFs as base64 like `preview`, added to `spec/openapi.yaml`. Enabled when the key ring
is configured. The server supplies the clock, so an integrator cannot backdate a transition through
the API.

- **Size.** The caps are fixed: PDFs 16 MiB, images 128 KiB. The request limit stays the
  operator's (`PRESSJET_MAX_REQUEST_BYTES`, default 20 MiB), and no operation overrides it. A 16 MiB
  PDF is 21.3 MiB as base64, so the default fits PDFs up to about 14 MiB. The worst `seal` (a 16 MiB
  PDF plus 64 images) is about 32 MiB of base64; the documentation says to set 34 MiB to use the
  full caps. The same applies to `stamp` and `rasterize`.
- **`POST /v1/stamp`** is a separate operation with its own key permission, `stamp`, treated like
  `merge` (including for publishable keys). It needs neither the key ring nor a certificate.
- **Permission.** One new key permission, `signing`, covers the ten flow operations. Today a
  permission is exactly one `Operation`; this one is not, so the key-file format and the
  `info.operations` list gain a name that covers a group of routes. Secret keys only:
  publishable (browser) keys are refused, as they are for `sign`. *(My call.)*
- **Trust domain.** Envelopes are not bound to an API key. Any key with `signing` on a server can
  act on any envelope sealed by that server's key ring, and prepare any template in its registry.
  Separate tenants need separate servers or key rings. *(My call; the pilot's per-key `project`
  grant is not carried over.)*

Each HTTP SDK gains `stamp` and a `signing` group with the same ten methods, named in the
language's style, with typed envelope, event, effect, receipt and view values. No SDK-side logic
beyond encoding. The Rust SDK gains the same as in-process calls.

The pilot's routes (`/v1/signing/revisions`, `/envelopes`, …) are on a different listener
(`pressjet signing serve`) and do not change.

## 7. The PostgreSQL pilot

It becomes a user of the module: its handlers build an envelope from their rows through a
constructor that skips the seal and the event chain (the pilot owns its storage and resolves the
participant by its own v1 token hash), call the same rules, and write the result back with the SQL
they have. Tables, routes, tokens and evidence v1 do not change. This is the last phase, with its
own plan, and it may add entry points to the module; the envelope JSON format is frozen from phase
3. Until phase 5 lands the rules exist twice. Phase 5 starts by running the §8 scenario table
against the pilot, before touching its handlers.

Implemented: the pilot shares the rules through the storage-neutral checks
`envelope::{check_recipients, check_decision}` rather than an `Envelope` constructor, because its
receipts hold microsecond instants and random ids. Its answers and evidence are unchanged, pinned
by `scripts/check-pilot-scenarios.py`.

Rules that intentionally stay in the pilot, because they are tied to its SQL, its clock or its
HTTP surface rather than to the module's values:
- Prepare checks (the template-sha format, `template_changed`, the 16 MiB limit, which uses
  `MAX_STAMP_PDF_BYTES`), the 7-day default lifetime in `schema.sql` (pinned equal to
  `DEFAULT_LIFETIME_DAYS`) and user-agent normalisation at the header level (a non-ASCII header is
  dropped; the rest is the module's `reported_user_agent`).
- View visibility and availability, decided in SQL; revoke (Decision 3 of `05-pilot.md`); and the
  accept, decline and finalizing transitions, written by the pilot's SQL with its own receipts.

## 8. Testing

- **Rules:** every branch of today's `decide`, `open`, `view`, `revoke` as unit tests of the module,
  with a fixed clock.
- **Scenarios:** a table of flows (2 signers accept; second declines; revoke; expiry between
  signers; repeated decision; out-of-turn decision; 32 signers) run against the module and, in
  phase 5, against the pilot.
- **Seal:** golden vectors in `spec/fixtures/`; changing any single field of a sealed envelope
  fails; reordering keys, reformatting numbers, a round trip through an `f64` (including values
  below 1) and re-spelling an instant do not; truncating an instant to seconds does.
- **Rotation:** an envelope sealed with an old key verifies and is re-sealed with `current`.
- **Stamp:** marks land where asked on pages with a non-zero MediaBox origin, a CropBox, inherited
  page attributes, `UserUnit`, each `/Rotate` value and unbalanced graphics state; checked by
  rasterising and comparing the mark's box. Transparent PNGs keep their transparency. Stamping a
  stamped PDF works. Refused: encrypted (also with an empty password), damaged, with form fields,
  signed.
- **Own PDF:** a fixture not rendered by PressJet goes through the whole flow, and the hash in the
  evidence is the hash of the uploaded bytes.
- **Drawn signatures:** the sealed PDF shows the image; a wrong or missing image at `seal` fails.
- **Voiding:** `voidCopy` is refused for `open`, `finalizing` and `available`; the copy of a sealed
  agreement validates under the new certification and no longer carries the old one.
- **End to end:** a script like `scripts/check-native-signing.py` drives the HTTP operations with
  storage in SQLite and checks the result with `scripts/verify_signing_agreement.py`.
- **SDKs:** client tests like the existing ones (`sdks/go/client_test.go`, `integration_test.go`
  and their equivalents) for the new methods.

## 9. Phases

1. **Stamp.** The engine operation, `POST /v1/stamp`, the SDK methods and its documentation. It
   depends on nothing else here and gives the tester signature images and VOIDED marks on their own
   PDFs first.
2. **Engine.** `pressjet_engine::envelope` (rules, seal, key ring, tokens, events, effects, evidence
   v2 assembly, own-PDF revisions, drawn images, voiding), typed public `prepare`/`seal`/`voidCopy`
   built on the stamp code, tests and vectors.
3. **Server.** Key ring config, the `signing` permission, the ten operations, OpenAPI, verifier
   script.
4. **SDKs and docs.** Methods in TypeScript, Go, PHP, Python and the Rust SDK.
   `docs/signing-library.md` with the storage contract, the guarantee statement and recipes for
   PostgreSQL, MySQL and MongoDB. A runnable example in `examples/signing/own-database/` (Python SDK
   + SQLite, no infrastructure) that signs an uploaded PDF with a drawn signature.
5. **Pilot adoption** (§7).

Each phase gets its own implementation plan.

## 10. Left to the builder

- The module's exact Rust signatures and internal layout.
- The canonical serialisation, as long as it is produced only by the module, covers every field
  except `seal`/`hash`, and is pinned by the golden vectors.
- Typed shape of `pages` (today passed through as free JSON from the layout report).
- Key-ring file format details and how subkeys are derived.
- SDK naming per language.
- How the watermark is drawn (angle, size, colour, opacity) and how images are embedded.
- Whether `stamp` writes an incremental update or a full rewrite for unsigned PDFs.
- `anchorId` values for fields of an own PDF.
- Marks on a tagged PDF: follow what `flatten_form` does for tags.
- The shape of the worker protocol's failure code.

## 11. Decisions made here that need Tony's confirmation

1. **"In the library" for Go, PHP, Python and TypeScript means a stateless PressJet server plus SDK
   methods**, not code running inside the application. Rust gets the in-process library. This
   follows `docs/sdk-design.md` and keeps the keys out of the application.
2. **The integrator builds the signer's page** in this version; PressJet returns its data and an
   example.
3. **A module inside `pressjet-engine`**, not a new crate.
4. **Events are returned and optional to store**; the envelope is the source of truth.
5. **The pilot adopts the module last**, in its own phase.
6. **One `signing` permission, secret keys only, one trust domain per server** (§6).
7. **Timestamps at millisecond precision** so native date columns work (§5.5).
8. **One envelope per prepared document**, enforced by a derived `envelopeId` (§5.2).
9. **`stamp` is a public operation usable without the flow**, and is built first (§5.12, §9).
10. **A completed agreement can be voided**, and its VOIDED copy is re-certified without the
    original certification (§5.15). Only PDFs sealed by PressJet; a PDF signed by someone else can
    be neither stamped nor voided.
11. **Drawn signatures are PNG, the typed name stays required**, and requiring a drawing is left to
    the integrator's page (§5.14).
12. **Positions on an own PDF are coordinates**, measured as `rasterize` draws the page; no text
    search (§5.12, §5.13).
13. **Own PDFs with form fields are refused** (flatten first), and their PDF/A or PDF/UA claims are
    not preserved (§3, §5.12).
14. **No per-operation request limit.** With the default 20 MiB limit, PDFs up to about 14 MiB fit;
    operators raise the limit for the full 16 MiB (§6).
