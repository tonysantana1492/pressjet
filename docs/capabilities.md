# Capability and runtime matrix

The main interfaces describe the source tree. The published column records the
release that carries each capability. A dash indicates that the catalog has no published
artifact for that capability. See [release notes](release-notes.md) for package names and
version pins. Download the [machine-readable capability catalog](capabilities.json) for
more detail and exact OpenAPI paths.

**HTTP SDKs** means the JavaScript/TypeScript, Python, Go and PHP clients where listed.
**Rust** includes the facade and lower-level crates. **WASM** means the JavaScript renderer
unless a row explicitly identifies a crate target. **MCP** means the operations exposed by
PressJet's native tool server. Generic HTTP calls can reach additional routes. A test link
identifies coverage to inspect. Third-party validators and profile evidence are listed in
the [standards matrix](standards.md).

<!-- BEGIN GENERATED CAPABILITIES -->

| Capability | Main interfaces | Published availability | Evidence |
| --- | --- | --- | --- |
| Native JSON, Flexbox and pagination | HTTP, HTTP SDKs, CLI, Rust, WASM, MCP | Beta 9 (HTTP, HTTP SDKs, CLI, Rust, WASM, MCP) | [source](../crates/pressjet-engine/src/layout/engine.rs) · [source](../crates/pressjet-engine/src/layout/paginate.rs) · [source](../spec/document.schema.json) · [check](../crates/pressjet-engine/src/layout/paginate.rs) · [check](../crates/pressjet-server/tests/service.rs) · [check](../scripts/check-spec.py) |
| Native print HTML and CSS | HTTP, HTTP SDKs, CLI, Rust, WASM | Beta 9 (HTTP, HTTP SDKs, CLI, Rust, WASM) | [source](../crates/pressjet-html/src/lib.rs) · [source](../crates/pressjet-html/src/build.rs) · [source](../services/html/worker.py) · [check](../crates/pressjet-html/src/lib.rs) · [check](../bench/leases/check.py) |
| HarfRust typography | HTTP, HTTP SDKs, CLI, Rust, WASM, MCP | Beta 9 (HTTP, HTTP SDKs, CLI, Rust, WASM, MCP) | [source](../crates/pressjet-engine/src/layout/text.rs) · [source](../crates/pressjet-engine/src/fonts.rs) · [check](../crates/pressjet-engine/src/layout/text.rs) · [check](../crates/pressjet-engine/src/fonts.rs) |
| Versioned templates and native binding | HTTP, HTTP SDKs, CLI, Rust, MCP | Beta 9 (HTTP, HTTP SDKs, CLI, Rust, MCP) | [source](../crates/pressjet-engine/src/template.rs) · [source](../crates/pressjet-server/src/template_registry.rs) · [source](../spec/template.schema.json) · [check](../crates/pressjet-engine/src/template.rs) · [check](../scripts/check-local-delivery.py) |
| Box, font and page-break inspection | CLI, Rust, WASM | Beta 9 (CLI, Rust, WASM) | [source](../crates/pressjet-engine/src/inspect/mod.rs) · [source](../crates/pressjet-server/src/inspect.rs) · [source](../sdks/wasm/renderer.js) · [source](../spec/inspection.schema.json) · [check](../crates/pressjet-engine/src/inspect/tests.rs) · [check](../scripts/check-spec.py) |
| SVG and vector barcodes | HTTP, HTTP SDKs, CLI, Rust, WASM | Beta 9 (HTTP, HTTP SDKs, CLI, Rust, WASM) | [source](../crates/pressjet-engine/src/layout/vector.rs) · [source](../crates/pressjet-html/src/svg.rs) · [source](../crates/pressjet-engine/src/barcode/mod.rs) · [check](../crates/pressjet-html/src/lib.rs) · [check](../tools/site/check-render.mjs) |
| Merge PDFs | HTTP, HTTP SDKs, CLI, Rust, WASM, MCP | Beta 9 (HTTP, HTTP SDKs, CLI, Rust, WASM, MCP) | [source](../crates/pressjet-engine/src/merge.rs) · [source](../crates/pressjet-engine/src/merge/tags.rs) · [source](../crates/pressjet-wasm/src/packet.rs) · [check](../crates/pressjet-engine/src/merge.rs) · [check](../crates/pressjet-server/tests/service.rs) · [check](../tools/site/check-render.mjs) |
| Overlay stamps and watermarks | HTTP, HTTP SDKs, CLI, Rust | Beta 9 (HTTP, HTTP SDKs, CLI, Rust) | [source](../crates/pressjet-engine/src/overlay.rs) · [source](../crates/pressjet/src/lib.rs) · [check](../crates/pressjet-engine/src/overlay.rs) · [check](../crates/pressjet-server/tests/service.rs) |
| Rasterize existing PDFs and preview layouts | HTTP, HTTP SDKs, CLI, Rust, MCP | Beta 9 (HTTP, HTTP SDKs, CLI, Rust, MCP) | [source](../crates/pressjet-engine/src/raster.rs) · [source](../crates/pressjet-engine/src/job.rs) · [check](../crates/pressjet-engine/src/raster.rs) · [check](../crates/pressjet-server/tests/service.rs) |
| AcroForm creation, fill and flatten | HTTP, HTTP SDKs, CLI, Rust, WASM | Beta 9 (HTTP, HTTP SDKs, CLI, Rust, WASM) | [source](../crates/pressjet-engine/src/layout/fields.rs) · [source](../crates/pressjet-engine/src/acroform.rs) · [source](../crates/pressjet-engine/src/form_flatten.rs) · [check](../crates/pressjet/tests/pipeline.rs) · [check](../scripts/check-pdf-readers.py) |
| Redaction plan, preview and apply | CLI, Rust | Beta 9 (CLI, Rust) | [source](../crates/pressjet-engine/src/redact.rs) · [source](../crates/pressjet-server/src/redaction.rs) · [check](../crates/pressjet-engine/src/redact/tests.rs) · [check](../scripts/check-redaction.py) |
| PDF/A, PDF/UA and associated files | HTTP, HTTP SDKs, CLI, Rust, WASM | Beta 9 (HTTP, HTTP SDKs, CLI, Rust, WASM) | [source](../crates/pressjet-engine/src/layout/paint.rs) · [source](../crates/pressjet-engine/src/layout/ua2.rs) · [source](../crates/pressjet-engine/src/layout/attachments.rs) · [check](../bench/pdf-profiles/check-native.py) · [check](../bench/leases/check.py) |
| Factur-X and ZUGFeRD packaging | HTTP, HTTP SDKs, CLI, Rust, WASM | Beta 9 (HTTP, HTTP SDKs, CLI, Rust, WASM) | [source](../crates/pressjet-engine/src/layout/factur_x.rs) · [source](../crates/pressjet-engine/src/job.rs) · [check](../bench/pdf-profiles/check-factur-x.py) |
| Signed page verification codes | HTTP, HTTP SDKs, CLI, Rust | Beta 9 (HTTP, HTTP SDKs, CLI, Rust) | [source](../crates/pressjet-engine/src/verification.rs) · [source](../crates/pressjet-server/src/keys.rs) · [check](../crates/pressjet-engine/src/verification.rs) · [check](../crates/pressjet-server/tests/service.rs) |
| Basic PAdES B-B signing | HTTP, HTTP SDKs, Rust, MCP | Beta 9 (HTTP, HTTP SDKs, Rust, MCP) | [source](../crates/pressjet-engine/src/sign.rs) · [source](../crates/pressjet-server/src/signatures.rs) · [check](../crates/pressjet/tests/pipeline.rs) · [check](../crates/pressjet-server/tests/service.rs) |
| PAdES B-T, B-LT, B-LTA and validation | HTTP, HTTP SDKs, CLI, Rust | Beta 9 (HTTP, HTTP SDKs, CLI, Rust) | [source](../crates/pressjet-pades/src/sign.rs) · [source](../crates/pressjet-pades/src/validate.rs) · [source](../crates/pressjet-server/src/signatures.rs) · [check](../crates/pressjet-pades/tests/signatures.rs) · [check](../scripts/check-pades-interop.py) |
| AES-256 PDF encryption | HTTP, HTTP SDKs, CLI, Rust | Beta 9 (HTTP, HTTP SDKs, CLI, Rust) | [source](../crates/pressjet-engine/src/encrypt.rs) · [source](../crates/pressjet-engine/src/job.rs) · [check](../crates/pressjet-engine/src/encrypt.rs) · [check](../crates/pressjet-server/tests/service.rs) |
| PressJet Sign: signing server with sender and signer pages | HTTP, CLI | Beta 9 (HTTP, CLI) | [source](../crates/pressjet-server/src/signing/schema.sql) · [source](../crates/pressjet-server/src/signing/http/envelopes.rs) · [source](../crates/pressjet-server/src/signing/mail.rs) · [check](../scripts/check-native-signing.py) · [check](../scripts/check-pilot-scenarios.py) |
| PressJet Cloud: self-hosted e-signature platform | HTTP | Beta 9 (HTTP) | [source](../crates/pressjet-server/src/signing/http/cloud.rs) · [source](../crates/pressjet-server/src/signing/http/cloud_templates.rs) · [source](../crates/pressjet-server/src/signing/http/embed.rs) · [source](../spec/cloud.openapi.yaml) · [check](../scripts/check-cloud-product.py) · [check](../scripts/check-cloud-signing.py) · [check](../scripts/check-cloud-webhooks.py) · [check](../scripts/check-cloud-roles.py) · [check](../scripts/check-cloud-oidc.py) |
| Signing API: agreements stored in your own database | HTTP, HTTP SDKs, Rust | Beta 9 (HTTP, HTTP SDKs, Rust) | [source](../crates/pressjet-engine/src/envelope/job.rs) · [source](../crates/pressjet-engine/src/envelope/rules.rs) · [source](../crates/pressjet/src/lib.rs) · [check](../crates/pressjet-engine/src/envelope/tests/seal.rs) · [check](../scripts/check-signing-library.py) · [check](../scripts/check-signing-recipes.py) |
| Durable jobs and signed webhooks | HTTP | Beta 9 (HTTP) | [source](../crates/pressjet-server/src/server/jobs.rs) · [source](../crates/pressjet-server/src/server/jobs/webhook.rs) · [check](../scripts/check-durable-jobs.py) |
| Saved documents | HTTP, HTTP SDKs | Beta 9 (HTTP, HTTP SDKs) | [source](../crates/pressjet-server/src/server/documents.rs) · [source](../crates/pressjet-server/src/server/documents/schema.sql) · [check](../crates/pressjet-server/tests/service.rs) |
| PostgreSQL tenancy, quotas and usage | HTTP | Beta 9 (HTTP) | [source](../crates/pressjet-server/src/tenancy/mod.rs) · [source](../crates/pressjet-server/src/tenancy/admin.rs) · [source](../crates/pressjet-server/src/tenancy/quota.rs) · [source](../crates/pressjet-server/src/tenancy/schema.sql) · [check](../scripts/check-tenancy.py) · [check](../crates/pressjet-server/src/tenancy/tests.rs) |
| Render tickets for browsers | HTTP, HTTP SDKs, CLI | Beta 9 (HTTP, HTTP SDKs, CLI) | [source](../crates/pressjet-server/src/tickets.rs) · [source](../crates/pressjet-server/src/server/ticket_http.rs) · [check](../crates/pressjet-server/tests/service.rs) · [check](../crates/pressjet-server/src/tickets.rs) |
| react-pdf component compatibility | WASM | Beta 9 (WASM) | [source](../sdks/wasm/frameworks/react-pdf.js) · [check](../sdks/wasm/tests/consumer.mjs) |
| MCP and Agent Skill | CLI, HTTP, MCP | Beta 9 (CLI, HTTP, MCP) | [source](../crates/pressjet-server/src/mcp/tools.rs) · [source](../crates/pressjet-server/src/server/mcp_http.rs) · [source](../skills/pressjet-pdf/SKILL.md) · [check](../scripts/check-mcp-stdio.py) · [check](../scripts/check-mcp-http.py) |
| Fixed-page flow drawing and append | HTTP, HTTP SDKs, CLI, Rust | Beta 9 (HTTP, HTTP SDKs, CLI, Rust) | [source](../crates/pressjet-engine/src/flow.rs) · [source](../spec/flow.schema.json) · [check](../crates/pressjet-engine/src/flow.rs) · [check](../scripts/check-spec.py) |
| Custom fonts and fallback | HTTP, HTTP SDKs, CLI, Rust, WASM | Beta 9 (HTTP, HTTP SDKs, CLI, Rust, WASM) | [source](../crates/pressjet-engine/src/fonts.rs) · [source](../crates/pressjet-server/src/fonts.rs) · [source](../crates/pressjet-html/src/lib.rs) · [check](../crates/pressjet-engine/src/fonts.rs) · [check](../crates/pressjet-engine/src/layout/mod.rs) |
| React, Preact, Vue and Svelte | WASM | Beta 9 (WASM) | [source](../sdks/wasm/package.json) · [source](../sdks/wasm/renderer.js) · [check](../sdks/wasm/tests/consumer.mjs) · [check](../sdks/wasm/tests/browser.mjs) |
| Sequential certificate approvals | Rust | Beta 9 (Rust) | [source](../crates/pressjet-engine/src/sign.rs) · [source](../crates/pressjet/src/lib.rs) · [check](../crates/pressjet/tests/pipeline.rs) |
| External signing providers and detached workflows | Rust | Beta 9 (Rust) | [source](../crates/pressjet-pades/src/provider.rs) · [source](../crates/pressjet-pades/src/provider/remote.rs) · [source](../crates/pressjet-pades/src/provider/pkcs11.rs) · [check](../crates/pressjet-pades/tests/kms.rs) · [check](../scripts/check-pkcs11.sh) |
| CMS evidence and audit primitives | HTTP, HTTP SDKs, Rust | Beta 9 (HTTP, HTTP SDKs, Rust) | [source](../crates/pressjet-pades/src/evidence.rs) · [source](../crates/pressjet-engine/src/envelope/documents.rs) · [check](../crates/pressjet-pades/tests/evidence.rs) · [check](../scripts/tests/test_verify_signing_agreement.py) |

<!-- END GENERATED CAPABILITIES -->

## Read the matrix by runtime

| Runtime | Execution and prerequisites |
| --- | --- |
| CLI | Binaries for Linux x86-64 and ARM64 as a glibc build (the default, glibc 2.28 or later) and a static musl build, and for macOS Apple silicon and Intel. [Install](beta.md) |
| Native Rust | Rust 1.100, edition 2024. Embedding gives callers control of isolation, limits and resources. Rust APIs vary by crate. [In-process SDK](guides/rust.md) |
| TypeScript and JavaScript | Node 22+ for the Node tooling. The local entry point spawns the CLI on supported Linux and macOS architectures, with matching renderer package or `PRESSJET_BINARY`. The HTTP entry point uses a configured server. [SDKs](sdks.md) |
| Python | Python 3.11+ with sync and async HTTP clients. The Linux and macOS platform wheels install the CLI. The universal wheel provides the HTTP client. [Install](beta.md#choose-an-sdk) |
| Go | Go 1.26+, tagged module or GitHub ZIP. [Install](beta.md#choose-an-sdk) |
| PHP | PHP 8.3+, Composer and ext-curl. [Install](beta.md#choose-an-sdk) |
| WASI and JavaScript | `wasm32-wasip1` engine with a JS in-memory WASI host. Node, browsers and compatible edge bundlers use the same renderer API. [WASM package](../sdks/wasm/README.md) |
| React, Preact, Vue, Svelte | The WASM adapters render framework components to static HTML before compiling it. Pass print CSS separately. Beta 9 also has a separate subset adapter for react-pdf components. [Framework options](guides/browser.md#render-framework-components) |
| HTTP and containers | Authenticated version 1 requests to a Linux server. OCI and Kubernetes run the worker pool. PostgreSQL is needed for the durable jobs and stateful signing options. [Deployment](self-hosting.md) |
