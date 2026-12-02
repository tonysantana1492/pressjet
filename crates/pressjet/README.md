# Pressjet for Rust

Use one renderer in-process for print HTML and CSS, tagged PDFs, forms, signing, merging,
and reviewed redaction. The caller provides all document data, images, fonts, and certificates.
No server or browser runtime is required.

```toml
[dependencies]
pressjet = { git = "https://github.com/tonysantana1492/pressjet", branch = "release/beta-8" }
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

The SDK is prepared as a versioned package. Registry publication depends on publishing the
`pressjet-html` and `pressjet-engine` dependencies and enabling publication in the release
manifests. The Git dependency above is available before that registry release.
