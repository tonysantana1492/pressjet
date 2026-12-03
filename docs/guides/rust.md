# Render and edit PDFs in Rust

Add the in-process SDK from [crates.io](https://crates.io/crates/pressjet/0.1.0-beta.8).

```toml
[dependencies]
pressjet = "=0.1.0-beta.8"
```

```rust
use pressjet::{Accessibility, Html, Renderer};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let renderer = Renderer::default();
    let html = "<!doctype html><html lang='en'><title>Invoice</title><h1>Invoice</h1>";
    let document = renderer.render_html(Html {
        html,
        stylesheets: &["h1 { font-family: Helvetica; margin-bottom: 1em }"],
        accessibility: Accessibility::PdfUa2,
    })?;
    std::fs::write("invoice.pdf", document.pdf)?;
    Ok(())
}
```

Pass `Limits` to `Renderer::new` and choose `with_maximum_input_bytes` for the workload.
Register a compressed image with `add_image` and a font with `add_font`. The renderer
resolves named image sources against its resources. HTML can also carry embedded images and
inline CSS. Resource access belongs to the caller, so the SDK never fetches a URL or reads a path.

For interactive forms, render the native tree or HTML controls and call `form_values` or
`fill_form`. `flatten_form` accepts supported unsigned forms and preserves field reading order in tagged documents. `merge` borrows PDF
slices and refuses signed inputs. Redaction uses a plan and preview bound to the original bytes
and to the key that issued the plan: by default a random key per process, or the
`RedactionPlanKey` set with `with_redaction_options` when plans must outlive the process. The
same `RedactionOptions` set the time budget (`with_maximum_millis`, default 30 000 ms). Match
`RedactionReviewReason` with a wildcard arm: new reasons may be added. Redaction runs in your
process, where its static bounds are best effort (mesh shadings, soft-mask re-renders, glyph area,
curves far off the page, drawing inside patterns, soft masks and Type 3 glyphs, and ICC profiles
are not fully modelled): redact untrusted PDFs with `pressjet redact`, which
isolates each one in a limited child process, or in a subprocess you limit yourself.
`sign` uses a caller-supplied identity and ISO 8601 time. Use typed errors to distinguish invalid
documents, operation failures, and budget limits. See the runnable [in-memory example](../../crates/pressjet/examples/in-memory.rs)
and the [redaction guide](redaction.md).

## Collect sequential approvals

Declare a separate empty signature field for each approval on the original PDF. Start with
`Renderer::start_approvals`, call `approve` with each field name and signing identity, then
consume the chain with `into_bytes`. The caller owns the chain for the duration of the
workflow. Each step creates an incremental revision and preserves all earlier signed bytes.
This API covers approvals of supported unlocked fields on a single unsigned source revision.
Certification and resumed external revisions require their own workflow. The in-memory
example can write a PDF approved by two separate PKCS#12 identities.

## Package the SDK for release

The release script builds and verifies the `pressjet-engine`, `pressjet-html`, and
`pressjet` crates from the current Git commit. Supply the Cargo release version and
an output directory. The script writes the source commit and SHA-256 checksums with
the archives.

```sh
scripts/package-rust-sdk.sh 0.1.0-beta.8 ./dist/rust-sdk
```

Append `--publish` for a registry release after authenticating Cargo with the
account that owns the release. The release build uses a staging workspace, and the
three library crates carry the requested version together.

The SDK and each dependency have version and licensing metadata in their Cargo manifests.
The engine and HTML packages must be available in the selected registry before publishing the
SDK there. The Git installation works directly from the release branch.

GitHub Actions verifies the three packages in CI and attaches them to tagged GitHub releases.
See the [release workflow in the repository](https://github.com/tonysantana1492/pressjet/blob/release/beta-8/CONTRIBUTING.md#creating-a-release)
for crates.io publication and the clean-install check.
