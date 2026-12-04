# Documentation audit

The technical baseline was upstream `main` at
[`8f5f8879363cf5db7fa1dfdc19b0d9afdd407679`](https://github.com/tonysantana1492/pressjet/tree/8f5f8879363cf5db7fa1dfdc19b0d9afdd407679),
checked December 4, 2026. The audit compared it with GitHub Beta 7 and the actual published Cargo
Beta 8 artifacts. The work covers the six Cargo workspace crates, four HTTP SDKs and WASM
package, HTTP contract and schemas, deploy configurations and examples, optional services,
release and security automation, and historical research and benchmark artifacts.

Treat the sources in the [capability catalog](capabilities.json) as evidence for the implemented
surface. Unit and integration tests show how behavior is exercised. The [standards matrix](standards.md)
lists independently maintained readers and validators used on specific fixtures. Release records
establish distribution separately.

## Implemented capabilities that were missing or hard to find

| Finding in the previous documentation | Evidence and new entry point |
| --- | --- |
| Typography was described as basic wrapping and the format reference still treated RTL as future. It lacked the distinction between OpenType shaping and paragraph composition, and details on font admission, fallback, shaping plans and buffers. | [Shaper and tests](../crates/pressjet-engine/src/fonts.rs) · [Bidi and line tests](../crates/pressjet-engine/src/layout/text.rs) · [Typography](typography.md) |
| Layout inspection was buried in the diagnostics reference and release notes. JSON box trees, source maps, break decisions, resolved fonts and timings now have an entry point from the rendering, AI and runtime guides. | [Inspection and tests](../crates/pressjet-engine/src/inspect/tests.rs) · [Rendering](rendering.md) · [Inspection schema](../spec/inspection.schema.json) |
| The HTML guide implied equal speed after compilation and classified every `:not()` selector as unsupported. The CSS Grid subset and SVG vector/raster paths needed clearer descriptions. | [Compiler tests](../crates/pressjet-html/src/lib.rs) · [SVG frontend](../crates/pressjet-html/src/svg.rs) · [Print CSS](html.md) |
| AcroForm mutation and flattening, redaction preview and application, tagged merge, overlays and provenance had separate entry points without a usable feature index. | [Rust pipeline](../crates/pressjet/tests/pipeline.rs) · [Redaction checks](../scripts/check-redaction.py) · [PDF operations](pdf-operations.md) |
| Profile coverage and validation lived in several guides and CI jobs. The project records combined PDF/A and PDF/UA outputs, forms and navigation fixture tests, and Factur-X carrier checks. | [Profiles](../bench/pdf-profiles/check-native.py) · [Factur-X validation](../bench/pdf-profiles/check-factur-x.py) · [Standards matrix](standards.md) |
| The advanced signing guide had substantial API examples. Key policy, validator scope, provider isolation, production evidence and release applicability were easy to misread. | [Core](../crates/pressjet-pades/src/lib.rs) · [Interoperability checks](../scripts/check-pades-interop.py) · [Digital signatures](pdf-signatures.md) |
| Storage-neutral signing was implemented and documented in a long integration guide. The public entry points did not clearly distinguish it from the PostgreSQL pilot, provisioning or proof of signer identity. | [Envelope engine](../crates/pressjet-engine/src/envelope.rs) · [Storage recipe tests](../scripts/check-signing-recipes.py) · [Workflow overview](signing-workflows.md) |
| React-family browser adapters and the react-pdf adapter were easy to confuse. Rust registry releases were separate from the server release, and the roadmap still listed published crates as future work. | [WASM package exports](../sdks/wasm/package.json) · [Rust facade](../crates/pressjet/src/lib.rs) · [Release availability](release-notes.md) |
| Agent studies included unfavorable outcomes and distinct template and token trials. The entry points emphasized favorable results and made it harder to trace the method and usage counters. | [Agent corpus and scripts](../bench/agents/README.md) · [Matched results](../bench/agents/results/2026-11-28-matched/README.md) · [Agent guide](agents/README.md) |
| Benchmark detail made the README hard to scan. Performance and competitive claims needed separate identification of static containers, WASM, workload fidelity, build versions and operational scope. | [Performance](performance.md) · [Comparison](comparison.md) · [Raw results](../bench/results) |

## Evidence and maturity

| Status | Examples and evidence |
| --- | --- |
| Public and exercised | JSON and HTML rendering, HTML compiler diagnostics, Linux server limits, MCP, PDF profile fixtures, Rust form handling, advanced PAdES and the storage-neutral state machine. The [catalog](capabilities.md) records where each ships. |
| Internal and exercised | HarfRust plan reuse, cache keys and memory budgets, windowed pagination and worker selection. Look at [font tests](../crates/pressjet-engine/src/fonts.rs), [pagination tests](../crates/pressjet-engine/src/layout/paginate.rs) and [pool tests](../crates/pressjet-server/src/pool.rs). |
| Public with limited independent validation | Encryption has handler and decrypt round-trip tests. Cloud KMS uses simulated transports, while PKCS#11 integration is tested against SoftHSM. Database recipes exercise persistence with their documented drivers. [Encryption](../crates/pressjet-engine/src/encrypt.rs) · [Provider tests](../crates/pressjet-pades/tests) · [Database check](../scripts/check-signing-recipes.py) |
| Bounded or pilot | The print CSS and react-pdf adapters have explicit subsets, and the PostgreSQL signing pilot is a self-hosted example with project and deployment prerequisites. The original PDF/UA-2 writer experiment is historical. Production native output has its own checks. [CSS](html.md) · [WASM adapter](guides/browser.md) · [Pilot](signing.md) · [Profile experiments](../bench/pdf-profiles/README.md) |

## Prevent documentation drift

1. Keep one source for the capability table in [capabilities.json](capabilities.json). For
   a new or changed feature, record the API, published artifact or development scope, the
   implementation and a representative check. Run `python3 scripts/check-docs.py --write`
   and review the resulting table.
2. Keep field definitions in the [OpenAPI contract](../spec/openapi.yaml) and the JSON Schemas.
   Guides link to them for exact shapes. The existing
   [spec checker](../scripts/check-spec.py) validates the schemas, fixtures, signing wire
   examples and generated inspection reports. The catalog checker validates route references,
   version metadata, evidence paths and the generated Markdown table. Evidence links do not
   substitute for checking the behavior when an API changes.
3. Build the docs with MkDocs strict mode and run [the site checker](../scripts/check-site.py)
   against the built output. The Website workflow checks navigation, public paths, search
   entries and site metadata. The native binary CI also executes the published getting-started
   fixture and the template commands against the source-built CLI.
4. Verify each release channel independently. Check the Git tag, registry package versions
   and tag aliases before editing the install guidance. Update [release notes](release-notes.md),
   the catalog and `llms.txt` together. [Release automation](../.github/workflows/release.yml)
5. Use [contribution setup](../CONTRIBUTING.md#documentation-site) for local reproduction.
   Keep measured data in the benchmark harness and connect descriptions to the relevant artifacts.

## Remaining gaps

- Typography has focused bidi and glyph tests and a limited visual corpus. It has no dictionary
  hyphenation, paragraph-wide optimization or comprehensive script and reader certification.
- HTML and React-adapter coverage are purpose-built subsets. General browser JS, CSS and font
  parity are open. The repository does not establish portability across all edge services.
- The available profile automation covers selected fixtures. Production PDF/UA acceptance
  needs assistive-technology and human review. Existing controls do not establish formal
  certification, a qualified signature service or a legal compliance assessment.
- Advanced signature tests cover a fixture PKI, simulated cloud KMS and SoftHSM. Broader
  Acrobat, production TSA/KMS and certificate-policy validation remain open.
- Password-based encryption applies to supported unsigned PDFs. Signatures and restrictions
  make many rewrites incompatible, and redaction trades searchable structure for flattened output.
- Integrators own identity proofing, rollback protection, reliable notification dispatch and
  retention for storage-neutral signing. The pilot and examples document separate responsibilities.
- The benchmark corpus has pinned native and browser experiments and explicit limitations,
  with no matched signing-platform comparison or production workload guarantee.
- The [release notes](release-notes.md) record the current channel split. Development features
  gain registry or release availability only when their corresponding artifact is published.

## Verification during this audit

- Built the native server and WASI renderer with Rust 1.100, ran the Rust workspace tests and
  validated generated inspection reports and wire fixtures against the schemas.
- Built the site with MkDocs strict mode and ran the site, catalog, release metadata, benchmark
  table, browser render and template builder checks. Executed the native CLI examples and
  checked the quickstart layout with the published Beta 7 image.
- Exercised both MCP transports, the two- and four-signer PostgreSQL pilot, and durable job
  idempotency, isolation and signed webhook retries. The storage-neutral SQLite flow verified
  its sealed PDF and CMS evidence offline. The PostgreSQL, MySQL and MongoDB storage recipes
  each persisted and verified the sealed event chain.
- Ran native PDF/A-4, PDF/A-4f, PDF/UA-1 and PDF/UA-2 sample checks with veraPDF. The PAdES
  fixture suite passed pyHanko verification for all four levels and Poppler CMS signature checks.
- The standard TypeScript run passed 132 tests and skipped one signing-key-ring case.
  With the envelope key ring explicitly enabled, that existing integration test submits
  `cliente` as a lone role and fails. The current engine reserves that legacy role for a workflow
  with `empresa`. The same HTTP prepare, open and view sequence passed with `signer-1`.
  [Integration test](../sdks/typescript/test/integration.test.ts) ·
  [Role validation](../crates/pressjet-engine/src/layout/mod.rs) ·
  [Supported role contract](signing-library.md#your-own-pdfs)

## Changed files

| Area | Files |
| --- | --- |
| Entry points and navigation | `README.md`, `CONTRIBUTING.md`, `mkdocs.yml`, `llms.txt`, `docs/index.md`, `docs/beta.md`, `docs/quickstart.md`, `docs/examples/files/hello.document.json` |
| Rendering and document authoring | `docs/architecture.md`, `docs/rendering.md`, `docs/typography.md`, `docs/html.md`, `docs/document-format.md`, `docs/layout-report.md`, `docs/pdf-operations.md`, `docs/standards.md` |
| Security and signing | `docs/security.md`, `docs/pdf-signatures.md`, `docs/signing.md`, `docs/signing-library.md`, `docs/signing-workflows.md`, `web/digital-signatures/index.html` |
| Runtime, integrations and evaluation | `docs/agents/README.md`, `docs/http-api.md`, `docs/sdks.md`, `docs/guides/browser.md`, `docs/guides/rust.md`, `docs/run-modes.md`, `docs/self-hosting.md`, `docs/compatibility.md`, `docs/release-notes.md`, `docs/roadmap.md`, `docs/comparison.md`, `docs/performance.md` |
| Evidence and validation | `docs/capabilities.json`, `docs/capabilities.md`, `docs/documentation-audit.md`, `scripts/check-docs.py`, `scripts/check-site.py`, `.github/workflows/ci.yml`, `.github/workflows/pages.yml` |
