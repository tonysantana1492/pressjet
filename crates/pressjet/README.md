# Pressjet for Rust

Use one renderer in-process for print HTML and CSS, tagged PDFs, forms, signing, merging,
and reviewed redaction. The caller provides all document data, images, fonts, and certificates.
No server or browser runtime is required.

Published on [crates.io](https://crates.io/crates/pressjet) up to `0.1.0-beta.8`. Beta 9 is attached to
the [GitHub release](https://github.com/tonysantana1492/pressjet/releases/tag/v0.1.0-beta.9) and can be
used from its tag:

```toml
[dependencies]
pressjet = { git = "https://github.com/tonysantana1492/pressjet", tag = "v0.1.0-beta.9" }
```

```toml
[dependencies]
pressjet = "0.1.0-beta.9"
```

```rust
use pressjet::{Accessibility, Html, Renderer};

let report = Renderer::default().render_html(Html {
    html: "<!doctype html><html lang='en'><title>Report</title><h1>Report</h1>",
    accessibility: Accessibility::PdfUa2,
    ..Html::default()
})?;
assert!(report.pdf.starts_with(b"%PDF-2.0"));
# Ok::<(), pressjet::Error>(())
```

Use `render_document` with the native JSON tree for programmatic layouts and AcroForms.
`add_image` stores compressed bytes once and `add_font` accepts a binary font without
first encoding it as base64. Each renderer has explicit byte, page, pixel, and layout limits.
Borrow PDF slices for merges, overlays, redaction, form edits and digital signatures.

Run `cargo run -p pressjet --example in-memory -- ./output` from a repository checkout
to generate a tagged form and its redaction preview. To sign its synthetic fixture, also
pass a PKCS#12 file and supply `PRESSJET_TEST_P12_PASSWORD` and an ISO 8601
`PRESSJET_TEST_SIGNING_TIME`.

To track `main` instead of a release, depend on the Git repository:
`pressjet = { git = "https://github.com/tonysantana1492/pressjet" }`.

## Signing with your own database

The `pressjet::signing` module runs a multi-signer agreement in-process, over a sealed
JSON envelope that you keep in your own database. PressJet stores nothing.

What you supply:

- **The clock.** Every operation that records a time takes a `signing::Instant`, for example
  `Instant::from_unix_millis(ms)`. An instant earlier than one the envelope already records is
  refused with `clock_behind`.
- **The randomness.** `prepare_signing_pdf` and `prepare_signing_template` take the 24 random
  bytes of the revision id (`[u8; 24]`) from your own secure random source.
- **The key ring.** Build a `signing::KeyRing` with `KeyRing::from_json` from your own secret
  store, never from the database that holds the envelopes.
- **The envelope.** Store the JSON that `Envelope::to_json` returns and read it back with
  `Envelope::parse`. Store each transition's `events` too if you want `signing::verify` to check
  the whole chain. Save a new envelope only if the stored `version` is still the one you loaded,
  and on `open` insert it only if no envelope with that `envelope_id` exists; see
  [the storage contract](../../docs/signing-library.md#the-storage-contract).

```rust
use pressjet::signing::{self, Instant, KeyRing};
use pressjet::Renderer;

let renderer = Renderer::default();
let keys = KeyRing::from_json(&key_ring_json)?;               // from your secret store
let revision = renderer.prepare_signing_pdf(&pdf, &fields, random_24, &keys)?;
let now = Instant::from_unix_millis(clock_ms).unwrap();
let opened = signing::open(&revision, &recipient_emails, None, now, &keys)?;
// Insert opened.envelope.to_json() and opened.events only if no envelope with that id
// exists, then send each Invite effect. After a later step on an envelope you loaded, save
// with the version you loaded: save(&transition.envelope.to_json(), loaded.version), which
// must change nothing if the stored version has moved on.
```

The function around this sample returns `Result<(), pressjet::Error>`; the `?` on `signing::open` works because `Error` implements `From<signing::EnvelopeError>`. `crates/pressjet/tests/pipeline.rs` has the full flow, from `prepare_signing_pdf` to `void_copy`.

The pure steps (`open`, `view`, `decide`, `revoke`, `void`, `effects`, `verify`) are plain
functions in `pressjet::signing`. The four that render a template or read a PDF need the
renderer's limits and are methods on `Renderer`: `prepare_signing_template`,
`prepare_signing_pdf`, `seal_envelope` and `void_copy`. They apply the renderer's input budget
first (the template's bytes and data for `prepare_signing_template`, the PDF and images for the
others). The engine functions that `pressjet::signing` re-exports for the same steps,
`signing::{prepare_pdf, prepare_template, seal, void_copy}`, bypass that budget. Every refusal comes back as
`Error::Signing(signing::EnvelopeError)`; `EnvelopeError::code()` gives the stable code (for
example `envelope_closed`). A decision is recorded once: a repeat returns the same receipt and
no transition.

`void_copy` is for agreements that cannot complete (declined, revoked, voided or expired); to
withdraw a completed one, call `signing::void` first.

What PressJet guarantees: it rejects a stored envelope or event that was changed without the
signing key, and the sealed PDF and evidence fix the final history under your certificate. In this
mode PressJet does not witness the signer: you report who accepted, from where and when the request
arrived. PressJet cannot detect an older, valid copy of an envelope restored before sealing, nor
any change by someone who holds both the database and the key. Keep the key away from the database.
