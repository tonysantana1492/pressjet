# PressJet product delivery plan

These are the delivery plans as written. The current state is in [release notes](../release-notes.md) and [capabilities](../capabilities.md).

The first milestone is complete when an application developer installs the browser package, renders a two-page invoice in a worker, and gets the same pages from the native CLI. In parallel, the engine team fixes two cases where the printed text is visibly wrong. The next milestone takes that invoice from a live local preview to an authenticated Docker endpoint that accepts its data.

These are proposed contracts. The starting point is the beta.5 release and the main branch at `fbc4b38`. PressJet already ships a native CLI, local template expansion, an HTTP service, versioned container images for two CPU architectures, SDKs and a browser playground.

## Delivery order

Each row links to a spec with implementation steps and a release decision. Estimates are proposed engineering days for one experienced contributor, including tests and documentation. They are planning ranges. Re-estimate after the first fixture or integration test passes.

| Order | Deliverable | Accountable role | Needs | Effort |
| --- | --- | --- | --- | --- |
| 01 | [Release baseline](01-release-baseline.md) | Engine maintainer | Current release | 2–4 days |
| 02 | [Browser and edge SDK with four adapters](02-browser-sdk.md) | SDK maintainer | 01 | 5–10 days |
| 03 | [Mixed-direction text and discretionary hyphens](03-text-layout.md) | Text layout maintainer | 01, can run alongside 02 | 6–12 days |
| 04 | [Local preview and editor integration](04-local-preview.md) | Developer tools maintainer | 01, reuse 02 for the embedded view | 5–9 days for CLI, 4–8 more for editor |
| 05 | [Named templates over HTTP and Docker](05-template-service.md) | Server maintainer | 01 and the existing native template API | 5–9 days |
| 06 | [Template gallery, embedded preview and print CSS](06-authoring-kit.md) | SDK maintainer | 02 and 04, use 05 for server examples | 4–8 days |
| 07 | [Local API console and usage records](07-local-console.md) | Service maintainer | 05 | 6–12 days |
| 08 | [In-process Rust, Node.js and Python integrations](08-language-bindings.md) | SDK maintainer | 01 and a measured integration need | 2–4 discovery days per language |
| 09 | [Fillable PDF fields](09-pdf-fields.md) | PDF maintainer | 01 and a real intake workflow | 2–4 discovery days |
| 10 | [Permanent redaction](10-redaction.md) | PDF maintainer | 01, sample corpus and independent verification | 3–5 discovery days |
| 11 | [Document certification](11-certification.md) | Signing maintainer | 01 and a recipient that checks signature policy | 3–5 discovery days |
| 12 | [Additional archival and accessibility profiles](12-pdf-profiles.md) | PDF maintainer | 01 and a recipient with an explicit profile requirement | 3–5 discovery days per profile |

**Beta exit.** Prioritize 01–03. Review the SDK and the text fixes independently. Require a clean install, the native/worker fidelity checks, a published list of supported scripts and limits, and the regression evidence in 01. A failed gate keeps the affected feature in preview. The CLI preview and template service may ship independently after their own gates. The remaining items follow adoption and documented recipient needs. The console milestone runs on loopback with local storage. A hosted service requires a separate operating plan, budget and deployment decision.

**First implementation ticket.** Take the existing invoice template and its sample data. Check it with the released CLI, generate its two pages, save the reference measurements described in 01 and repeat on the candidate. Attach the two commands, exact versions and results to the ticket. This gives the SDK, template endpoint and editor teams one document against which to test their first change.

**Review evidence.** Each implementation pull request names the user workflow, links its numbered spec, records the candidate and baseline revisions, and attaches the relevant acceptance results. Use project-owned examples, synthetic records and redistributable fonts. Public compatibility and speed claims must identify the tested inputs, build and environment. Record an unavailable tool or target as unverified.

[Existing template guide](../agents/templates.md) · [Self-hosting guide](../self-hosting.md) · [HTTP contract](../../spec/openapi.yaml)
