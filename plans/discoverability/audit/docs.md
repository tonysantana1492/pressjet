# PressJet documentation audit — why an outside AI reaches the wrong conclusions

Scope: read-only copy of `main` at `scratchpad/main` (no build, nothing modified). Read in full:
README.md, llms.txt, mkdocs.yml, CHANGELOG.md (all 730 lines), docs/index, comparison, capabilities
(.md and .json), templates, agents/templates, agents/README, agents/examples/README, examples/*,
guides/visual-templates, release-notes, roadmap, compatibility, documentation-audit,
signing-workflows, signing, signing-pages, signing-api, cloud, cloud-validation, sdks,
pdf-operations, http-api, api/*, security, licensing, migrations/forme, migrations/gotenberg,
migrate-to-pressjet, beta (most), self-hosting (intro, Vercel, signing, templates, jobs sections),
signing-library (about 80%). Read by opening paragraph, outline and targeted grep (not line by
line): html, document-format, typography, verification, layout-report, errors, performance,
architecture, durable-jobs, server-configuration, tenancy, scaling, troubleshooting, redaction,
rust, browser, render-tickets, charts, pagination, resources, pdf-profiles, standards,
pdf-signatures, the other five migration pages, sdk-design, reader-acceptance. Rows for those
pages in section 1 are based on that lighter read.

---

## 0. Executive diagnosis

The three wrong conclusions each have a specific, traceable cause in the published text.

**"The description is vague."** No page says in plain sentences what the product is and lists
what it does. `docs/index.md` is 28 lines: one sentence, four cards, a link table. The README
tagline is "Native Rust infrastructure for generating, inspecting, processing and signing PDFs."
The only full feature list is `capabilities.md`, whose rows are a name, an interface list, "Beta 9
(...)" and links to `.rs` files — no description of any feature. `capabilities.json` has no
`description` field at all. A real feature overview exists at `pressjet.dev/features/` (marketing
site) but no docs page, the README or llms.txt links to it.

**"Forme is superior because it has templates and PressJet doesn't."** `comparison.md` gives Forme
a row that says "renders inline or stored compiled JSON templates … The hosted API adds stored
resources and asynchronous jobs", and its MCP "exposes schema discovery, template render and custom
JSX rendering". PressJet has **no row**. The PressJet paragraph below the table never uses the word
"template" about PressJet; the only occurrence is "Forme overlaps substantially across the native
and WASM, **template**, framework and self-hosted surfaces". The page titled for templates
(`templates.md`) is 18 lines and opens with "Use a template when each invoice, report, or label
shares a layout", never "PressJet has a template system". The stored-template HTTP endpoint is
documented under **Self-hosting**, introduced as "The template endpoint is available in builds that
advertise `template-render`". The versioned registry with revisions and activation is under
**Tenancy**. The template routes are absent from the endpoint table in `http-api.md`. llms.txt
links none of the six Templates pages.

**"PressJet lacks DocuSign-like infrastructure and adapters."** The DocuSign-class layer is fully
described in `cloud.md` (975 lines: multi-document envelopes, 128 recipients, signer / approver /
witness / reader / cc roles, parallel stages, reminders, deadlines, delegation, email OTP, private
access codes, embedded signing, signed webhooks, envelope templates, CSV bulk send, public forms,
conditional workflows, reports, team roles, OIDC SSO, Google/Microsoft sign-in, MFA, Stripe billing,
CSC remote certificates, eID Easy advanced/qualified signatures, B-LTA seals, public verification
page, audit chain with SIEM export, 21 CFR Part 11 mode, encrypted backups). But:

- Its title is "PressJet Cloud **development** API" and its first sentence is an instruction
  ("Start the PostgreSQL signing service, the sealing worker and … the mail worker"), then "The
  Cloud API is served alongside the **pilot**".
- It is linked from exactly two places in the published docs: one line in `signing.md` and one in
  `guides/server-configuration.md`. It is **not** mentioned in README, `docs/index.md`,
  `signing-workflows.md` (the signing overview), `comparison.md`, `capabilities.md`,
  `capabilities.json`, `release-notes.md`, `CHANGELOG.md` or `llms.txt`.
- The signing overview compares only two columns, "PostgreSQL **pilot**" and "Storage-neutral
  signing". The comparison page's PressJet paragraph says: "Pressjet's PostgreSQL signing pilot
  includes sender and recipient screens … A managed platform or packaged signing application
  handles more of that workflow."
- The word "pilot" appears 12 times in `signing.md`, 6 each in `signing-workflows.md`,
  `signing-pages.md`, `signing-library.md`, `durable-jobs.md` and `documentation-audit.md`, 7 in
  `self-hosting.md`, and on the docs home card ("Choose the PostgreSQL pilot or your own storage").
- The database adapters (PostgreSQL, MySQL, MongoDB recipes; SQLite example) appear only in
  `signing-library.md` and one paragraph of `signing-workflows.md`, where they are called
  "integrator examples with a repository check".

A careful reader therefore concludes exactly what the AI concluded. The text is accurate about
limits and almost silent about what is there.

Additional structural causes:

- The docs header "Changelog" link opens `release-notes.md` (36 lines, a channel table plus two
  paragraphs). The real 730-line changelog is only on GitHub.
- All SDK reference content lives in `sdks/*/README.md` (2,000 lines total); every link to them is
  rewritten to github.com by `tools/docs/repository_links.py`. Same for both OpenAPI files.
- A page called "Documentation audit" is in the public nav and lists "Remaining gaps" and a
  "Bounded or pilot" maturity table. It is the most negative page on the site and an AI that
  reads it will quote it.
- The prose style avoids affirmative statements. Typical openings are instructions ("Start with
  the page dimensions your users need to print") or scope disclaimers ("No formal product
  certification or independent security assessment was found in the audited release").

---

## 1. Page-by-page review

Legend: **Plain?** = do the first sentences say what the feature is and does. **Ex** = has a
runnable example (Y / N / partial). **Type** = U user-oriented, E evidence/process-oriented, R
reference, M mixed. Line counts are source Markdown lines.

### Get started

| Page | Purpose | Opening (quoted) and Plain? | Lines | Ex | Hedging / understating phrases | Type | Missing |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `index.md` | Docs home | "Generate paginated PDFs from native JSON or print HTML, inspect their layout, process existing files and integrate signatures. Choose between a Linux CLI or HTTP server, the native Rust library and the WebAssembly renderer." Partly: one sentence, no feature list; says "Linux CLI" though macOS binaries ship. | 28 | N | Card: "Choose the PostgreSQL pilot or your own storage." Links "Documentation audit" from the home table. | U | What PressJet is; full feature list; templates card; Cloud; link to Features page; who it is for; licence in one line |
| `quickstart.md` | First PDF via Docker + curl | "Run the **Beta 9** API with Docker, OpenSSL and curl. You will send one HTML invoice and save the PDF locally." Yes. | 101 | Y (curl, Node, Python tabs) | None | U | Next steps to templates, JSON, signing |
| `run-modes.md` | Choose CLI / Node / HTTP / Rust / WASM | "Start with the place that already owns the document data." Advice, not description; table is clear. | 25 | N | Says CLI is for "a Linux machine" (macOS exists) | U | MCP and Cloud as modes; code per mode |
| `beta.md` ("Install PressJet") | Install binaries, SDKs, WASM | Opens with a link row, then a 90-word sentence listing artifacts. Not plain. | 129 | Y | Title "Install Pressjet Beta 9"; "Evaluate the beta"; npm/PHP installs are from GitHub tarballs | U | One-line install (`install.sh` exists and is not mentioned here); registry commands (`npm i pressjet`, `cargo add`) |
| `capabilities.md` | Capability × interface matrix | "The main interfaces describe the source tree. The published column records the release that carries each capability. A dash indicates that the catalog has no published artifact for that capability." No: explains the table mechanics. | 66 | N | "Stateful signing **pilot** and signer UI"; "Basic PAdES B-B signing"; evidence column is `.rs` links | E | A description per capability; link to the guide for each row; rows for Cloud, charts, batches, visual builder, web tools, tenancy admin, Helm |

### Build documents

| Page | Purpose | Opening and Plain? | Lines | Ex | Hedging | Type | Missing |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `rendering.md` | Pipeline overview | "The Rust renderer turns a typed document tree into paginated PDF. Send a version 1 JSON document … use a template and data for repeatable layouts, or compile print-ready HTML and CSS into the same tree. The renderer runs without a browser." Yes. | 39 | N | "applies a **bounded** print CSS cascade"; "bounded look-ahead window"; third column is source links | M/E | Any example; feature list (tables, charts, barcodes, forms) |
| `typography.md` | Shaping, line breaking, fonts | "Pressjet composes a paragraph from shaped glyphs, inline objects and Unicode break opportunities. The engine uses **HarfRust 0.16**. Beta 7 used Rustybuzz…" Implementation-first. | 100 | N | "There is no Arabic-specific justification"; version archaeology in sentence 2 | E/R | A user summary ("supports RTL, ligatures, hyphenation in N languages, balanced text"); JSON example; language list |
| `html.md` | HTML/print CSS support | "Pressjet prints HTML with the same engine as JSON documents. The HTML and its print CSS are compiled into the native document format, then laid out, paginated and written like any document…" Yes. | 273 | Y | Section "How close it is to Chrome"; "What it cannot honour" | U/R | Supported-property table at top; nav label "HTML and print CSS" vs H1 "HTML" |
| `guides/pagination.md` | Page size, running headers, breaks | "Start with the page dimensions your users need to print. Set page margins before laying out the body. Test with enough records to reach a second page." Instructions; never says what PressJet supports. | 40 | Partial (CSS only, no render command) | None | U | One-sentence capability statement; JSON equivalent; link to `table` node |
| `guides/resources.md` | Fonts and images | "Keep the input and assets together. PressJet's HTML renderer reads resources supplied by the caller." Partly. | 22 | Y | None | U | Supported image/font formats; fallback chain; limits |
| `standards.md` | PDF/A, PDF/UA, PAdES matrix | "The table distinguishes generation or validation support in Pressjet, its automated checks, and checks performed with independently maintained tools. The external tools are run on selected fixtures by the project. **No formal product certification or independent security assessment was found in the audited release and repository records.** Profile success applies to a specific output and **does not establish legal compliance or guarantee accessibility** for users." No: disclaimer before any claim. | 46 | N | "None documented" appears 10 times (a whole column); "selected fixtures" ×5; "Bounded X.509 path" | E | Plain statement "PressJet generates PDF/A-2b, 3b, 4, 4f and PDF/UA-1, UA-2, validated with veraPDF in CI"; request example |
| `guides/pdf-profiles.md` | How to request a profile | "Choose the profile your recipient or workflow requires. PDF/UA targets document accessibility. PDF/A targets long-term preservation." Defines the standards, not the feature. | 51 | Y | "A combination requires validation for each requested profile" | U | List of accepted `profile` values up front |
| `verification.md` | Barcodes and signed page codes | "Pressjet draws barcodes as vectors, and can stamp every page of a document with a code that says where the document came from." Yes — a good model. | 198 | Y | Section "What a code does not prove" (appropriate) | U | Barcodes deserve their own page; symbologies list is not in the first screen |
| `guides/charts.md` | Chart node | "A `chart` node draws a bar, line, area, pie, donut or scatter chart from numbers in your document. The chart is vectors and selectable text…" Yes — the best opening in the docs. | 108 | Y | None | U | Not in capabilities or llms.txt |

### Templates

| Page | Purpose | Opening and Plain? | Lines | Ex | Hedging | Type | Missing |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `examples/index.md` ("Template gallery") | Four examples | "Choose an example close to the document you need. Each one supplies its source and explains what to check in the rendered PDF." No. | 12 | N | "Signing packet — Native signing pilot"; "Replace the synthetic data" | U | Thumbnails; the three starters bundled in the npm package; link to the visual builder; only 2 of 4 entries are templates |
| `templates.md` ("Invoice with JSON data") | CLI template render | "Use a template when each invoice, report, or label shares a layout. Keep the template and the sample data in separate files so you can check changes to either one." No: advice. Never says PressJet has a template system. | 18 | Y (2 CLI commands) | "If you operate a template-enabled server" | U | Everything: syntax, binding, registry, HTTP, SDK, builder (see section 3) |
| `examples/statement.md` | HTML statement sample | "This sample contains 22 synthetic line items and a total of $550.00." | 20 | Y | "synthetic" | U | It is plain HTML, not a template with data binding, yet sits under Templates |
| `examples/shipping-labels.md` | Label template | "Generate one 105 × 148 mm label per package." Yes. | 21 | Y | None | U | Barcode in the example itself |
| `agents/templates.md` ("Author a template") | Template grammar, limits, agent prompt | "Use the native document schema for PDF layout and the versioned template format for authoring that layout. A template expands into an ordinary document with the same properties and child order." Partly; abstract. | 114 | Y | "request bounded groups"; framed around "what needs a model" | M (agent-oriented) | Directive reference table; conditionals; relation to builder format; it lives under `agents/` so its URL is `/docs/agents/templates/` |
| `guides/visual-templates.md` | Browser template builder | "Use the PressJet template builder to compose a document from pages and blocks. Drag a block by its handle…" Yes. | 31 | N (UI walkthrough) | "its authoring subset" (in `sdks.md`) | U | Screenshot; how a builder template is rendered server-side; the two formats (`"v":1` vs `"version":1`) are mentioned without explanation |

### Migrate

| Page | Purpose | Opening and Plain? | Lines | Ex | Hedging | Type | Missing |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `comparison.md` | Competitor tables | "This comparison uses published upstream product documentation checked on December 4, 2026. Capabilities depend on the version, runtime and deployment." Method statement. | 57 | N | "Forme overlaps substantially…"; "A managed platform or packaged signing application handles more of that workflow"; quotes losses in benchmarks ("Forme had the lower median for…") | E | A PressJet row/column; a feature matrix; when to choose PressJet (see section 2) |
| `migrate-to-pressjet.md` | Migration hub | "Start with a document people already receive." Advice. | 70 | Y | None | U | Why migrate / what you gain |
| `migrations/chromium.md` | From Puppeteer/Playwright | "Move the final HTML your application prints." | 25 | Y | None | U | Unsupported-feature list |
| `migrations/gotenberg.md` | From Gotenberg | "For a Chromium HTML workflow in Gotenberg, keep the populated HTML and replace the API request. If the existing pipeline converts URLs or uses LibreOffice … plan a separate step…" | 21 | Y | None | U | Route-by-route mapping (merge, encrypt, sign, PDF/A, split, flatten, metadata) |
| `migrations/weasyprint.md` | From WeasyPrint | "Keep your HTML and CSS generation in the application." | 16 | Y | None | U | CSS feature differences |
| `migrations/wkhtmltopdf.md` | From wkhtmltopdf | "Keep the HTML that contains the final invoice or report data." | 23 | Y | None | U | — |
| `migrations/dompdf.md` | From Dompdf | "Keep PHP in charge of the view…" | 31 | Y | None | U | — |
| `migrations/react-pdf.md` | From react-pdf | "Keep your data interfaces and component boundaries." | 39 | Y | "supported subset" | U | Unsupported components list |
| `migrations/forme.md` | From Forme | "Start by identifying what your app sends today. Forme HTML, Forme JSX, and Forme hosted template slugs carry different inputs." | 16 | N | "Review the durable render jobs **pilot**"; "validate those operations separately" | U | Any code; a feature mapping; it confirms PressJet templates only by a link to Self-hosting |
| `migrations/verify.md` | Compare outputs | "Choose a normal record, the largest expected input…" | 27 | Y | None | U | — |

### Signing

| Page | Purpose | Opening and Plain? | Lines | Ex | Hedging | Type | Missing |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `signing-workflows.md` | Signing overview | "An electronic acceptance records what a participant reviewed, the decision and consent they gave, and the context your application captured. The final PDF and signed evidence can be sealed with an organization's certificate." Defines a concept; does not say what PressJet ships. | 81 | Partial (verifier command) | Column header "PostgreSQL pilot"; "integrator examples with a repository check"; "A server with both the database and its keys can alter state" | M/E | Cloud entirely; the list of what is included; screenshots; a decision guide between three options |
| `signing.md` ("Native signing") | Run the stateful signing server | Front matter `badge: Pilot`. H1 "Local native signing pilot". "This guide describes the pilot. A workflow has up to 32 participants." | 166 | Y | "pilot" ×12; "Use synthetic contracts and a test certificate. The HTTP listener binds to loopback…"; "local test inbox" | U | Production path; feature list; the word "pilot" is not explained (maturity? naming?) |
| `cloud.md` ("PressJet Cloud") | Full agreement platform API and panel | H1 "PressJet Cloud development API". "Start the PostgreSQL signing service, the sealing worker and, for email delivery, the mail worker. The Cloud API is served alongside the pilot at `/cloud/v1`." No. | 975 | Y (many) | "development API"; "initialize a local evaluation"; "served alongside the pilot" | R/M | Overview and feature list; split into about 12 pages; SDK; rendered API reference; whether a hosted service exists |
| `cloud-validation.md` | Blank validation record for regulated use | "Copy this record for each environment and release under review." | 51 | N | Entire page is a compliance worksheet | E | Belongs under Deploy/Compliance, not in the main Signing nav at position 4 |
| `signing-library.md` ("Signing with your own database") | Stateless signing + storage recipes | Line 1 is a link row; line 2 "**Requires Beta 9 or a newer server.**"; then "PressJet can run a multi-signer agreement without keeping any of it. Your application stores each agreement, called an *envelope*, in its own database: PostgreSQL, MySQL, MongoDB or any store that can save a JSON value under a key with a version check." Yes once you reach paragraph 3. | 600 | Y (Python, SQL) | "The other way to sign is the native signing pilot"; "PressJet does not witness the signer" | U | Recipes as separate adapter pages; only Python samples inline (other SDKs link to GitHub) |
| `signing-pages.md` | Built-in sender/signer UI and custom UI | "The signing server includes a sender dashboard, a workspace and a signer page. You can open them from your own application, or replace either side with your own interface." Yes. | 119 | Y | "Start the local signing pilot first" | U | Screenshots |
| `signing-api.md` | Route reference for the stateful server | "The signing server exposes sender, recipient and browser session routes under `/v1/signing`. Start the local signing pilot to call them…" Yes. | 96 | N (tables) | "The pilot stores PDFs and evidence in PostgreSQL" | R | Request/response examples; note that the stateless API uses the same `/v1/signing/` prefix on a different server |
| `pdf-signatures.md` | PAdES, validation, encryption | "Beta 9 supports the four PAdES baseline levels in the `pressjet-pades` Rust crate, signature validation for supported detached CMS/CAdES PDFs, and an AES-256 encryption operation. Beta 7 supported PAdES B-B…" Yes, but version-first. | 229 | Y | "simulated transports"; "Acrobat and production cloud or HSM deployments remain separate interoperability checks"; links a "local signature pilot" | M | Provider list (PKCS#12, PKCS#11, AWS KMS, Azure Key Vault, Google Cloud KMS) in the first screen |

### Integrate

| Page | Purpose | Opening and Plain? | Lines | Ex | Hedging | Type | Missing |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `sdks.md` | SDK index + 3 snippets | "Choose a client for the language you already use." | 86 | Y | "On main, the … SDKs can also run multi-signer agreements" (contradicts "Beta 9" elsewhere); "its authoring subset" | U | Per-SDK pages; method tables; every SDK link leaves the site for GitHub |
| `pdf-operations.md` | Table of PDF operations | "Create or assemble a PDF, apply edits and review the output before certifying or signing it." Partly. | 23 | N | "This is page imaging."; "local document processing pilots"; "bounded CLI child process" | M/E | One example per operation; split/rotate/extract are browser-tool only and that is easy to miss |
| `http-api.md` | HTTP overview + saved documents | "The PressJet API runs on your own deployment." | 73 | Partial | "The table below describes the current source tree."; "Integrate the signing pilot" | R | Template, jobs, batch, ticket, admin and Cloud routes are not in the endpoint table; no rendered OpenAPI |
| `api/render.md` | Render and preview | "Use the server from the quickstart." | 61 | Y | "durable jobs pilot" | U | Options reference |
| `api/check.md` | Layout check | "`POST /v1/check` runs layout and reports findings." Yes. | 23 | Y | None | U | Sample report |
| `api/operations.md` | Merge, overlay, rasterize, sign | "These endpoints operate on existing files." | 86 | Y | "read the native signing pilot" | U | Encrypt, validate, flatten |
| `guides/redaction.md` | Redaction (CLI, browser tool) | "Use the local PressJet CLI to remove sensitive content from an unsigned PDF. It renders every page at 144 dpi, replaces the selected pixels with black, and writes a new image-only PDF." Yes. | 92 | Y | Long list of what the output loses in sentence 3 | U | Says nothing of HTTP availability (it is CLI/Rust only) |
| `guides/rust.md` | In-process Rust SDK | "The in-process SDK is distributed separately from the HTTP server. crates.io has the crate up to Beta 8; Beta 9 is used from its release tag" Distribution-first. | 136 | Y | Version caveat in sentence 2 | U | What the crate can do, as a list |
| `guides/browser.md` | WASM SDK | "Use `@pressjet/wasm` when the caller already has the document HTML or native tree…" | 51 | Y | "supported subset"; "Signing and PDF mutation belong to the server or native surfaces" | U | Edge platforms tested; bundle size |
| `guides/render-tickets.md` | Browser render tickets | "A render ticket lets a web page get a PDF straight from Pressjet without holding a key." Yes. | 194 | Y | None | U | — |
| `agents/README.md` ("AI agents and MCP") | CLI loop, MCP, skill, benchmarks | "An agent that can run a command can make a PDF with Pressjet: it writes the document as JSON, runs the native CLI, and reads diagnostics it can use for a targeted correction." Yes. | 157 | Y | "Build the current source with `cargo build`" for MCP although the release binary and `install.sh` provide it; reports an unfavourable benchmark result prominently | M | MCP tool reference page; the one-line installer |

### Deploy and operate

| Page | Purpose | Opening and Plain? | Lines | Ex | Hedging | Type | Missing |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `architecture.md` | Crates, server, engine | Opens with an ASCII diagram. | 106 | Partial | "subset" | R | One-paragraph summary |
| `self-hosting.md` | Docker, Vercel, keys, TLS, sizing, signing keys, stored templates, jobs | "Pressjet is one binary, `pressjet`, shipped as the image `ghcr.io/…` and as release binaries." Yes. | 614 | Y | "signing **demo**" ×11; "two-recipient signing workflow"; "Temporary data"; "The current self-hosted pilot connects to PostgreSQL over loopback" | U/R | Too many subjects; stored templates and certification are product features hidden in an ops page |
| `security.md` | Security boundaries | "Pressjet's native HTTP server authenticates requests, applies per-key operation, origin and rate limits, and bounds input, output, concurrent work and time." Yes. | 28 | N | None significant | M | Threat model; hardening checklist |
| `performance.md` | Benchmarks | "The numbers below come from recorded repository runs. … The tables describe those samples and do not define production capacity, minimum memory requirements or latency guarantees." Disclaimer-first. | 146 | N | "do not define production capacity" | E | A headline result |
| `guides/server-configuration.md` | Env var reference | "Use this reference to configure the HTTP server from the current source tree." | 166 | N | "current source tree" | R | — |
| `guides/troubleshooting.md` | Symptom tables | "Keep the request ID, renderer version, input type…" | 21 | N | None | U | Short |
| `durable-jobs.md` | Async jobs, batches, artifact store, webhooks | Front matter `badge: Pilot`. H1 "Durable render API pilot". "Enable jobs alongside the regular PressJet API by setting `PRESSJET_JOBS_DATABASE_URL`…" Setup-first. | 212 | Y | "pilot" ×6 | U | "PressJet has async jobs, batches up to 10,000 records, S3 storage and signed webhooks" as an opening |
| `guides/scaling.md` | API/worker roles, KEDA | "With durable jobs the work of a render is a row in PostgreSQL, so the processes that accept requests and the processes that render them can be separate…" Yes. | 42 | N | None | U | — |
| `guides/tenancy.md` | Multi-tenant mode, admin API, template revisions, quotas | "`PRESSJET_AUTH=postgres` moves the things a key file and a template directory hold into PostgreSQL, so one deployment can serve many organizations…" Env-var-first. | 92 | Y | None | U/R | Plain statement that this is the versioned template registry |

### Reference and not-in-nav

| Page | Purpose | Opening and Plain? | Lines | Ex | Hedging | Type | Missing |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `document-format.md` | JSON document reference | "A Pressjet document is JSON: a tree of nodes, each `{ "type", "properties", "children" }`." Yes. | 469 | Y | "subset" | R | — |
| `layout-report.md` | Check and inspection report | "`POST /v1/check` and `pressjet check` answer what is wrong with a document, as data a program or an AI agent can act on without looking at the page." Yes. | 164 | Y | Section "What it does not see" | R | — |
| `errors.md` | Error codes | "Every refusal is an RFC 9457 problem document…" Yes. | 124 | Y | None | R | — |
| `compatibility.md` | What to verify before adopting | "Check the release notes and feature matrix before selecting a package. The GitHub prerelease, Cargo release and source workspace can have different interfaces." Caution-first. | 21 | N | Whole page is a list of things to doubt; "The signing pilot and storage-neutral state machine have different ownership and feature boundaries." | E | Actual compatibility data (OS, runtimes, readers) |
| `release-notes.md` (header "Changelog") | Channel availability + two paragraphs | "The latest tagged GitHub release is **v0.1.0-beta.9**. The documentation site builds from `main`. Pin deployments and SDKs to an artifact version." | 36 | N | "prerelease"; "Its signing pilot supports two ordered recipients" | E | The changelog itself (section 5) |
| `licensing.md` | Licences explained | "Pressjet uses two licenses." Yes — clear. | 90 | N | None | U | Pricing/commercial terms summary |
| `documentation-audit.md` | Internal audit record | "The technical baseline was upstream `main` at `8f5f887…`, checked December 4, 2026. The audit compared it with GitHub Beta 7…" | 110 | N | "Bounded or pilot"; "Public with limited independent validation"; "Remaining gaps" (8 bullets); "do not establish formal certification" | E | Should not be public nav content |
| `roadmap.md` (not in nav) | "Areas for further work" | "The release notes and capability matrix track implemented work and availability." | 17 | N | Lists only gaps | E | Planned features, dates |
| `sdk-design.md` (not in nav) | Cross-SDK method contract | "Every Pressjet SDK offers the same two things…: builders … and a client…" Yes. | 227 | Y | None | R | It is the closest thing to an SDK reference and is hidden |
| `agents/examples/README.md` (not in nav) | Starter gallery with previews | "Each starter has a v1 source and synthetic sample data." | 21 | Y | "PressJet beta.5 generated the gallery images" | U | Duplicates the nav "Template gallery" title with different content |
| `product-delivery/reader-acceptance.md` (not in nav) | Reader/AT acceptance procedure | "Use the release build to generate synthetic fixtures…" | 65 | Y | "fixture" ×8 | E | — |
| `agents/plan.md`, `product-delivery/*`, `legal/*` | Excluded from the site, present on GitHub | `legal/README.md`: "**Status: draft, not in force.** These documents are for the hosted Pressjet API (Pressjet Cloud), **which does not exist yet**." | — | — | An AI browsing GitHub reads that Pressjet Cloud does not exist | E | — |

Patterns across the set:

1. Openings are instructions or disclaimers in roughly 40 of 68 pages. Only `charts.md`,
   `verification.md`, `render-tickets.md`, `layout-report.md`, `signing-pages.md`, `licensing.md`,
   `document-format.md` and `html.md` open with a plain statement of what the thing is.
2. "Evidence" columns linking to `.rs` files and check scripts replace descriptions in
   `capabilities.md`, `rendering.md`, `pdf-operations.md`, `standards.md`, `documentation-audit.md`.
3. Two pages carry a `badge: Pilot` front matter (`signing.md`, `durable-jobs.md`) for features
   that are shipped in Beta 9 and depended on by other features.
4. No page has screenshots except one label preview, although there are a sender dashboard,
   signer page, workspace, template builder, redaction tool, packet builder and local console.

---

## 2. Comparison page and a feature matrix with a PressJet column

`comparison.md` structure: two tables whose rows are competitors only (Forme, Gotenberg, react-pdf,
WeasyPrint, Puppeteer, Browserless, Dompdf, jsPDF, DocRaptor; SignuDoc, Docusign). PressJet gets
one prose paragraph after each table. The page credits competitors with about 45 distinct
capabilities and names about 6 for PressJet (validated JSON tree, HTML compiler, portable targets,
layout reports, "sender and recipient screens", storage-neutral interface). It also never states
PressJet's licence while stating Forme's ("MIT-licensed").

### 2a. Document generation and processing

| Capability credited to a competitor | Credited to | PressJet docs claim it? | Where |
| --- | --- | --- | --- |
| Rust engine, native + WASM builds | Forme | Yes | `architecture.md`, `guides/browser.md`, `capabilities.md` |
| Open licence stated | Forme (MIT) | Yes (FSL-1.1-ALv2 server/engine, Apache-2.0 SDKs/spec; converts to Apache after 2 years) | `licensing.md` — not on the comparison page |
| Print HTML/CSS input | Forme, WeasyPrint, Dompdf, DocRaptor | Yes | `html.md` |
| React / Preact / Vue / Svelte components | Forme | Yes (WASM adapters) | `guides/browser.md`, `capabilities.md` row "React, Preact, Vue and Svelte" |
| React document components (react-pdf style) | react-pdf | Yes (`@pressjet/wasm/react-pdf` adapter; native JSX builders in the TS SDK) | `migrations/react-pdf.md`, `guides/browser.md` |
| Self-hosted Docker API | Forme, Gotenberg, Browserless | Yes | `quickstart.md`, `self-hosting.md` (also Compose, Kubernetes, Helm, Vercel) |
| Inline templates (template + data in one call) | Forme | Yes via CLI (`pressjet template render`), MCP (`render_document {template,data}`), TS SDK `expandTemplate`, admin `templates/preview`. No public HTTP route that takes an inline template is documented | `templates.md`, `agents/templates.md`, `agents/README.md`, `guides/tenancy.md` |
| Stored templates rendered by ID | Forme | Yes: `POST /v1/templates/{id}/render` from `PRESSJET_TEMPLATE_DIR`, or per-project revisions with activation in PostgreSQL | `self-hosting.md#render-a-stored-template`, `guides/tenancy.md#stored-templates` |
| X.509 certification of a PDF | Forme | Yes (`"certify"` on `/v1/sign`, DocMDP levels 1–3) | `self-hosting.md#certify-a-pdf`, `pdf-signatures.md` |
| Redaction | Forme, Gotenberg | Yes, but CLI and Rust only (plus a browser tool); not an HTTP route | `guides/redaction.md`, `capabilities.md` |
| Merge | Forme, Gotenberg | Yes (HTTP, SDKs, CLI, Rust, WASM, MCP; keeps tags) | `api/operations.md`, `pdf-operations.md` |
| Rasterize PDF pages | Forme | Yes | `api/operations.md#rasterize-an-existing-pdf` |
| Hosted (managed) API | Forme, DocRaptor, Browserless | **Not addressed clearly.** `http-api.md`: "The PressJet API runs on your own deployment." "PressJet Cloud" is documented as self-hosted. The unpublished `legal/README.md` says the hosted service "does not exist yet" | — |
| Stored resources | Forme hosted | Yes: saved documents (`"store": true`), artifact store in PostgreSQL, files or S3/MinIO | `http-api.md#saved-documents`, `durable-jobs.md` |
| Asynchronous jobs | Forme hosted | Yes: durable jobs, batches of 1–10,000 records, merged or per-file output, signed completion webhooks | `durable-jobs.md` (labelled "pilot") |
| Bearer authentication | Forme (optional) | Yes: single key, key file, secret and publishable keys, per-key operations, origins and rate limits, render tickets, PostgreSQL tenancy | `self-hosting.md#api-keys`, `guides/render-tickets.md`, `guides/tenancy.md` |
| Basic auth / OIDC on the render API | Gotenberg | Not addressed (bearer keys only; OIDC exists only for the Cloud panel) | — |
| TLS | Gotenberg | Addressed as deployment responsibility (reverse proxy) | `self-hosting.md#tls-and-reverse-proxy`, `security.md` |
| Outbound restrictions / no URL fetching | Gotenberg, WeasyPrint | Yes, stronger: renderer "does not fetch websites or execute scripts" | `security.md` |
| Resource limits, concurrency, queue | Gotenberg, Browserless | Yes | `guides/server-configuration.md`, `architecture.md` |
| PDF/A-2/3/4 | Forme, Gotenberg, WeasyPrint, DocRaptor | Yes: PDF/A-2b, 3b, 4, 4f | `standards.md`, `guides/pdf-profiles.md` |
| PDF/UA-1/2 | Forme, Gotenberg, WeasyPrint, DocRaptor | Yes: PDF/UA-1 and UA-2, combinable with PDF/A-4 | `standards.md` |
| veraPDF fixture validation | Forme | Yes (CI) | `standards.md` |
| PDF/A or PDF/UA conversion/remediation of an *existing* PDF, validation route | Gotenberg | **Never addressed either way** (PressJet generates profiles; no convert/validate-profile route is documented) | — |
| PDF/X | DocRaptor | **Never addressed** | — |
| Factur-X / ZUGFeRD | (none credited) | Yes — a PressJet feature the comparison never mentions | `html.md`, `guides/pdf-profiles.md` |
| MCP server with tools | Forme (schema discovery, template render, custom render), react-pdf (docs search) | Yes: stdio and Streamable HTTP; tools `check_document`, `render_document`, `preview_pages`, `merge_pdfs`, `sign_pdf`, `authoring_guide`; Agent Skill; Claude Code plugin; MCP Registry entry | `agents/README.md` |
| In-process Python | Forme (WASI via Wasmtime) | Not offered and not stated: Python is an HTTP client plus a wheel that installs the CLI | `sdks.md`, `capabilities.md` |
| URL-to-PDF, live pages, JavaScript execution | Gotenberg, Puppeteer, Browserless | Addressed as out of scope | `security.md`, `migrations/chromium.md` |
| Markdown conversion | Gotenberg | **Never addressed** | — |
| Office-file conversion (LibreOffice) | Gotenberg | Addressed as out of scope ("plan a separate step") | `migrations/gotenberg.md` |
| Encrypt | Gotenberg | Yes: AES-256 (V5/R6) with permissions | `pdf-signatures.md#encrypt` |
| Sign | Gotenberg | Yes: PAdES B-B, B-T, B-LT, B-LTA; RSA/RSA-PSS/ECDSA; PKCS#12, PKCS#11, AWS KMS, Azure Key Vault, Google Cloud KMS; validation | `pdf-signatures.md` |
| Pagination, dynamic content, navigation | react-pdf | Yes (running headers, counters, outlines, named destinations, links) | `guides/pagination.md`, `document-format.md` |
| Forms | react-pdf, WeasyPrint | Yes: AcroForm creation, fill, extract, flatten | `document-format.md#fillable-fields`, `pdf-operations.md` |
| Knuth–Plass / optimal line breaking | react-pdf | Yes: `textWrap: "pretty"` total-fit and `"balance"` | `typography.md` — while `documentation-audit.md` still says "no … paragraph-wide optimization" |
| Hyphenation | react-pdf | Yes: `hyphens: "auto"` by language with exceptions | `typography.md` — while `documentation-audit.md` still says "no dictionary hyphenation" |
| Python API and CLI | WeasyPrint | CLI yes; Python is HTTP | `sdks.md` |
| Font subsetting / embedding | WeasyPrint | Yes | `typography.md` |
| Links, bookmarks | WeasyPrint | Yes | `document-format.md` |
| Split, rotate, reorder, extract pages | (Gotenberg has them; not listed) | Browser packet builder only | `pdf-operations.md` |
| Watermark / stamp | (not listed) | Yes: `/v1/overlay` | `api/operations.md` |
| Charts, barcodes (QR, PDF417, Data Matrix, Code 128), signed page verification codes, layout check with JSON Pointer diagnostics, inspection report, render tickets, multi-tenancy with quotas, visual template builder, VS Code preview | none credited to anyone | Yes — PressJet-only strengths missing from the comparison | `guides/charts.md`, `verification.md`, `layout-report.md`, `guides/render-tickets.md`, `guides/tenancy.md`, `guides/visual-templates.md`, `sdks.md` |

### 2b. Electronic agreements

| Capability credited to a competitor | Credited to | PressJet docs claim it? | Where |
| --- | --- | --- | --- |
| Deployable app with upload + field-placement UI | SignuDoc | Yes: sender panel "Edit document fields" on a page image, drag or keyboard placement | `cloud.md#prepare-the-documents-and-send` |
| Sender and signer pages | SignuDoc | Yes, built in, replaceable | `signing-pages.md` |
| Vercel deployment | SignuDoc | Yes, as a temporary-data demo | `self-hosting.md#deploy-the-signing-demo-to-vercel` |
| Postgres storage | SignuDoc | Yes; plus own-database mode with PostgreSQL, MySQL, MongoDB recipes and a SQLite app | `signing.md`, `signing-library.md#recipes` |
| Blob/object storage for signing files | SignuDoc (Vercel Blob) | Not addressed for signing (PDFs and evidence are stored in PostgreSQL; S3 store is documented for render jobs only) | `signing-api.md` |
| Transactional email provider | SignuDoc (Resend) | Yes: SMTP relay worker with durable outbox | `cloud.md#deliver-email-with-an-smtp-relay` |
| Bearer API keys | SignuDoc | Yes: project keys; workspace integration keys with Read / Read-and-send scope and expiry | `cloud.md#workspace-integration-keys-and-agreement-policy` |
| OpenAPI description | SignuDoc | Yes: `spec/cloud.openapi.yaml` (98 paths) and `spec/openapi.yaml` (51 paths); linked only as GitHub files | `cloud.md`, `http-api.md` |
| Envelope REST API | Docusign | Yes: `/cloud/v1/envelopes`, drafts, duplicate, deadline | `cloud.md` |
| SDK examples | Docusign | Partly: the stateless signing API has a `signing` group in Python, TypeScript, Go, PHP and Rust. **No SDK is documented for the Cloud API** | `signing-library.md`, `sdk-design.md` |
| One PDF per envelope / multiple documents per envelope | SignuDoc / Docusign | Yes: up to 16 PDFs, 24 MiB each, 128 recipients, 256 fields | `cloud.md` |
| Sequential order or parallel groups | SignuDoc | Yes: `signingStages`, e.g. `[1,2,2]` | `signing-api.md#signing-stages`, `cloud.md` |
| Signed webhooks / Connect | SignuDoc, Docusign | Yes: HMAC-SHA-256 signed, retries, delivery log and manual retry, SSE event stream | `cloud.md#events-and-reporting` |
| Embedded signing | SignuDoc, Docusign | Yes: embed sessions, iframe, `postMessage` events, origin allow-list | `cloud.md#embedded-signing` |
| Remote (email) signing | Docusign | Yes | `signing.md`, `cloud.md` |
| Idempotency | SignuDoc | Yes: `Idempotency-Key` on revisions, generate-and-send, batches, public forms | `signing-api.md`, `cloud.md` |
| Access code / email code | SignuDoc | Yes: `email_otp`, `external_code` (private code), plus eID Easy identity check | `cloud.md`, `cloud.md#private-codes-and-shared-mailboxes` |
| Signer authentication options | Docusign | Yes: email OTP, private code, eID (national eID / mobile ID via eID Easy), authenticator re-auth at decision, workspace account binding | `cloud.md` |
| SMS / phone / knowledge-based authentication | Docusign (implied by "options") | **Never addressed** | — |
| Hash-chained audit log | SignuDoc | Yes: per-workspace linked log with SIEM export script; event chain in storage-neutral mode | `cloud.md#audit-chain-and-siem-export`, `signing-library.md` |
| Organization PAdES seal | SignuDoc | Yes: B-B to B-LTA | `cloud.md#timestamped-cloud-seals` |
| Verification page | SignuDoc | Yes: public `/verify` by SHA-256 digest (off by default) plus offline verifier script | `cloud.md#workspace-settings-and-public-verification` |
| Optional TSA, long-term validation | SignuDoc | Yes | `cloud.md`, `pdf-signatures.md` |
| External-provider signatures | SignuDoc | Yes: individual certificates, CSC remote signing with OAuth, eID Easy advanced and qualified, ID cards | `cloud.md#individual-certificate-signatures` |
| Trust Center / compliance claims | Docusign | Partly: validation worksheets for 21 CFR Part 11 and SOC 2 evidence; `standards.md` states no formal certification | `cloud-validation.md`, `standards.md` |
| Managed service | Docusign | **Not addressed** (see hosted row above) | — |
| Envelope templates, CSV bulk send, public forms, conditional workflows, reminders, deadlines, reassign, delegation, witness/approver/reader/cc roles, reports, team roles, SSO, MFA, branding, retention, privacy export/erasure, Stripe billing | not credited to anyone on the page | Yes — all in `cloud.md`, none on the comparison page | `cloud.md` |
| Mobile apps, CRM/drive integrations, in-person signing, payments, notarization, signer attachments, signer-UI localization | Docusign has them; not listed | **Never addressed** | — |

Capabilities credited to competitors that PressJet's docs never address either way: managed
hosting status, PDF/A-PDF/UA conversion or validation of existing PDFs, PDF/X, Markdown input,
basic-auth/OIDC on the render API, object storage for signing artifacts, SMS/phone signer
authentication, Cloud API SDKs. Each needs an explicit "yes", "no" or "planned".

---

## 3. Templates: what exists and where it is said

There is no page that states "PressJet has templates" and enumerates the parts. The parts are
real and spread over 14 locations:

| Part | Where it is documented | Problem |
| --- | --- | --- |
| Concept and why | `templates.md` line 3; `rendering.md` line 5; `run-modes.md` last line | One sentence each |
| Authoring syntax (`{"v":1,"root":[kind, props, ...children]}`, `["field",key]`, `["each",key,child]`) | `agents/templates.md` "A short prompt for a new layout" and "Authoring contract v1" | Filed under AI agents; grammar is given as prose inside a prompt, not as a reference table |
| Bindable things (text, image `src`, barcode `value`, chart `categories`/`values`) | `agents/templates.md`; `guides/charts.md#charts-in-templates`; `sdks/typescript/README.md` | Three places; "Tables are not part of the JSON template grammar" appears only in the TS README on GitHub |
| Limits (depth 32, 500,000 steps, 16 Mi UTF-16 units) | `agents/templates.md` | — |
| Schema | `spec/template.schema.json` (GitHub raw link in llms.txt) | No rendered page |
| CLI (`pressjet template check|render`, `pressjet inspect --data`, `pressjet dev TEMPLATE --data`) | `templates.md`, `beta.md`, `agents/templates.md`, `agents/examples/README.md`, `layout-report.md` | `pressjet dev` (live preview) appears only in a not-in-nav page |
| Node tooling (`pressjet-template` binary, `expandTemplate`, `pressjet/template`) | `agents/templates.md`; TS README | — |
| Bundled starters (`dispatch-slips`, `dispatch-list`, `section-report` in `sdks/typescript/templates`) | `agents/templates.md` one paragraph | Not in the "Template gallery" |
| Gallery | `examples/index.md` (4 rows; one is plain HTML, one is the signing pilot) and `agents/examples/README.md` (2 starters with previews, not in nav) | Two different pages both titled "Template gallery"; the release also ships a "template gallery" bundle (`beta.md`) that neither describes |
| HTTP render by ID (`POST /v1/templates/{id}/render`, `PressJet-Template-Digest`) | `self-hosting.md#render-a-stored-template`; `templates.md` last paragraph | Not in the `http-api.md` endpoint table; introduced with "available in builds that advertise `template-render`" |
| Registry from a directory (`PRESSJET_TEMPLATE_DIR`, 128 files) | `self-hosting.md`, `guides/server-configuration.md` | — |
| Versioned registry (per-project revisions, validate on store, activate, roll back, admin API, preview) | `guides/tenancy.md#stored-templates` and admin API table | Never called a "template registry" in a heading; reachable only by someone reading about multi-tenancy |
| Local console (validate and activate revisions) | `self-hosting.md#try-the-local-console` (2 lines) → GitHub README | — |
| Async and batch render of a template | `durable-jobs.md` (`/v1/templates/{id}/jobs`, `/batch`) | Under a "pilot" page |
| Template-scoped render tickets | `guides/render-tickets.md` | — |
| MCP (`check_document`/`render_document` with `template` + `data`) | `agents/README.md` | — |
| Visual builder | `guides/visual-templates.md` | Has conditionals ("Show when JSON key is true") that the v1 grammar does not have; two file formats (`"v":1` compact, `"version":1` editor) with no explanation of which one the server renders |
| HTML as a template (`pressjet compile lease.html > lease.json  # … to keep as a template`) | `html.md` line 10 | A comment in a code block |
| Signing templates, envelope templates, workspace templates/forms | `signing.md`, `signing-api.md`, `cloud.md` | Four more meanings of "template" |
| Capability row | `capabilities.md`: "Versioned templates and native binding — HTTP, HTTP SDKs, CLI, Rust, MCP" | The only place that says "versioned templates"; no description |

Missing outright: a Templates overview page; a syntax reference with a table of directives and an
example of each; a statement of what templates do not have (conditionals, expressions, formatting
helpers, partials/includes, tables in the grammar) or that they do; HTML templates with data
binding (the docs imply the application populates HTML itself — say so, because Forme and
DocRaptor users will ask); SDK `renderTemplate` examples per language (`sdk-design.md` lists it,
not in nav); a registry how-to (upload revision → activate → render → roll back) with curl; a
gallery with thumbnails and one-click open in the builder/playground.

---

## 4. E-signature: what a reader understands on the first screen

First screen of each entry point:

- **README**: "Collect electronic acceptances with the self-hosted signing **pilot**. Beta 9 also
  provides a storage-neutral signing workflow and PAdES signing, timestamping and validation APIs."
- **Docs home card**: "Collect signatures — Choose the PostgreSQL **pilot** or your own storage."
- **`signing-workflows.md`**: a definition of "electronic acceptance", then a two-column table
  "PostgreSQL pilot | Storage-neutral signing". No mention of Cloud, of multiple documents, of
  embedded signing, of webhooks, of templates, of the sender dashboard as a product.
- **`signing.md`**: Pilot badge, "Local native signing pilot", "This guide describes the pilot."
- **`cloud.md`**: "PressJet Cloud development API. Start the PostgreSQL signing service…"

So no: on no first screen does a reader learn that there is a complete envelope workflow. The
multi-signer part is visible (32 signers, stages). The sender/signer UI is visible in the table.
Evidence and sealing are visible. Database recipes are one sentence at line 55 of the overview.
The Vercel demo is only in `self-hosting.md`. Cloud is invisible.

### Sentences that make an AI say "this is only a pilot"

| Source | Quote |
| --- | --- |
| `README.md` | "Collect electronic acceptances with the self-hosted signing pilot." |
| `docs/index.md` | "Choose the PostgreSQL pilot or your own storage." |
| `signing.md` | front matter `badge: Pilot`; "# Local native signing pilot"; "This guide describes the pilot."; "Use synthetic contracts and a test certificate. The HTTP listener binds to loopback, the PostgreSQL connection uses loopback or a Unix socket, and the email worker uses a loopback SMTP test server." |
| `signing-workflows.md` | column "PostgreSQL pilot"; "In the local pilot, everyone in a signing stage can act…"; "The PostgreSQL, MySQL and MongoDB recipes are integrator examples with a repository check." |
| `comparison.md` | "Pressjet's PostgreSQL signing pilot includes sender and recipient screens. … A managed platform or packaged signing application handles more of that workflow." and "The repository contains no matched SignuDoc or Docusign benchmark." |
| `capabilities.md` / `.json` | "Stateful signing pilot and signer UI"; note: "Beta 9 supports up to 32 ordered recipients." (no parallel stages, no Cloud) |
| `documentation-audit.md` | "Bounded or pilot — … the PostgreSQL signing pilot is a self-hosted example with project and deployment prerequisites."; "Database recipes exercise persistence with their documented drivers" under "Public with limited independent validation"; "Integrators own identity proofing, rollback protection, reliable notification dispatch and retention" |
| `compatibility.md` | "The signing pilot and storage-neutral state machine have different ownership and feature boundaries. Deploy with your own authentication and governance requirements." |
| `self-hosting.md` | "This demo deploys the PDF API and the two-recipient signing workflow"; "**Temporary data.** Use fictitious recipients and sample documents."; "The current self-hosted pilot connects to PostgreSQL over loopback or a Unix socket." |
| `cloud.md` | "PressJet Cloud development API"; "initialize a local evaluation"; "The Cloud API is served alongside the pilot" |
| `http-api.md` | "Integrate the signing pilot"; "The separate PostgreSQL signing pilot has its own route reference." |
| `api/operations.md` | "For a multi-party approval flow, read the native signing pilot" |
| `examples/index.md` | "Signing packet — Native signing pilot" |
| `release-notes.md` | "Its signing pilot supports two ordered recipients." (Beta 7 paragraph, the last signing sentence on the page) |
| `signing-library.md` | "The other way to sign is the native signing pilot"; "In this mode PressJet does not witness the signer" |
| `standards.md` | "No formal product certification or independent security assessment was found…" |
| `web/digital-signatures/` (site) | "Digitally sign finished PDFs with PAdES B-B" — stale, B-LTA ships |
| `docs/legal/README.md` (GitHub only) | "the hosted Pressjet API (Pressjet Cloud), which does not exist yet" |

### Every adapter, recipe and integration mentioned, and where

| Integration | Kind | Where |
| --- | --- | --- |
| PostgreSQL (built-in store of the stateful server) | storage | `signing.md`, `signing-api.md`, `cloud.md` |
| PostgreSQL recipe (own database, `jsonb`, compare-and-swap SQL) | recipe | `signing-library.md#postgresql`; one sentence in `signing-workflows.md`; `documentation-audit.md` |
| MySQL recipe | recipe | `signing-library.md#mysql`; same two mentions |
| MongoDB recipe | recipe | `signing-library.md#mongodb`; same two mentions |
| SQLite runnable app (`examples/signing/own-database`) | example | `signing-library.md`, `signing-workflows.md`, `guides/rust.md`, `self-hosting.md` link text |
| "any store that can save a JSON value under a key with a version check" | contract | `signing-library.md` |
| Recipe checker `scripts/check-signing-recipes.py` (PostgreSQL 18, MySQL 9, MongoDB 8) | test | `signing-library.md#recipes` |
| Python, TypeScript, Go, PHP signing groups (11 methods), Rust `pressjet::signing` | SDK | `signing-library.md`, `sdk-design.md` (not in nav), `guides/rust.md`; details on GitHub READMEs |
| Custom signer UI sample (`examples/signing/custom-ui`) | example | `signing-pages.md`, `signing-library.md` |
| Vercel signing demo (`deploy/vercel-signing-demo`) | deploy | `self-hosting.md#deploy-the-signing-demo-to-vercel` only |
| Mailpit local inbox | email (test) | `signing.md` |
| SMTP relay (STARTTLS / implicit TLS) | email | `cloud.md#deliver-email-with-an-smtp-relay` |
| Webhooks with HMAC signatures; Python receiver with durable inbox | events | `cloud.md#events-and-reporting` |
| SSE event stream | events | `cloud.md` |
| OpenID Connect (generic), Google, Microsoft sign-in | identity | `cloud.md#workspace-single-sign-on`, `#google-and-microsoft-sign-in` |
| Passwordless email sign-in; authenticator-app MFA with recovery codes | identity | `cloud.md` |
| eID Easy: hosted identity, advanced/qualified signatures, ID cards | identity / QES | `cloud.md` |
| CSC (Cloud Signature Consortium) `signHash` with OAuth | remote signing | `cloud.md#remote-certificates-through-csc` |
| Individual certificates with detached RSA signatures (OpenSSL example) | signing | `cloud.md#individual-certificate-signatures` |
| PKCS#12, PKCS#11 HSM (SoftHSM tested), AWS KMS, Azure Key Vault, Google Cloud KMS | key providers | `pdf-signatures.md`; `capabilities.md` row "External signing providers" (Rust only) |
| RFC 3161 TSA, OCSP/CRL hosts allow-list | trust services | `cloud.md#timestamped-cloud-seals`, `pdf-signatures.md` |
| Stripe: Checkout subscriptions, webhook, usage draft invoices | billing | `cloud.md#organization-administration-and-subscription-billing` |
| SIEM export (`scripts/pressjet-cloud-audit.py`, NDJSON) | audit | `cloud.md#audit-chain-and-siem-export` |
| Encrypted backups with `age`, systemd units (`deploy/cloud-backup`) | ops | `cloud.md#scheduled-encrypted-backups` |
| Embedded iframe signing with `postMessage` | front end | `cloud.md#embedded-signing` |
| Panel links from your backend (`/v1/signing/panel-links`) | front end | `signing-pages.md`, `signing-api.md`, `self-hosting.md` |
| MCP `sign_pdf` tool | agent | `agents/README.md` |
| Offline verifier (`scripts/verify_signing_agreement.py`), pyHanko | verification | `signing-workflows.md`, `signing.md`, `signing-library.md`, `cloud.md` |
| S3 / MinIO | storage (render jobs only) | `durable-jobs.md`, `self-hosting.md` |

None of these has its own page. An AI asked "does PressJet have a MongoDB adapter / Stripe
integration / Google sign-in / webhooks" finds a heading only by reading inside two very long
pages that llms.txt does not link.

Further signing gaps: no page explains the relation between the three products (stateless
`/v1/signing/*` on `pressjet serve`; stateful `/v1/signing/*` on `pressjet signing serve` with a
different route set under the same prefix; `/cloud/v1` on the same signing server); no diagram;
no screenshots; no statement of legal frameworks supported (ESIGN/UETA/eIDAS levels) even though
simple, advanced and qualified paths exist; `cloud-validation.md` sits in the main Signing nav.

---

## 5. Changelog

- `mkdocs.yml` `extra.sections` maps the header link "Changelog" to `release-notes.md`.
- `release-notes.md` is 36 lines: a 9-row availability table, one 5-line paragraph for Beta 9, one
  3-line paragraph for Beta 7. It links to `CHANGELOG.md` three times, always on github.com
  (`../CHANGELOG.md` is rewritten to a GitHub blob URL by the docs hook).
- **The real changelog is not published on the docs site.** No page under `docs/` includes it.
- `CHANGELOG.md` itself: "Unreleased" is empty; there is **no 0.1.0-beta.8 section** although
  crates.io is said to carry "Beta 8"; only beta.1 has a date; the beta.9 section is about 490
  lines with roughly 45 "Added" bullets, 70 "Changed" and 5 "Fixed".

### Named in CHANGELOG.md and nowhere in the published docs

| Feature (CHANGELOG) | Docs status |
| --- | --- |
| `https://pressjet.dev/install.sh` one-line installer (Linux/macOS, no sudo, SHA-256 check, wires MCP + skill into Claude Code, Codex, Cursor) | Not in any docs page (`beta.md`, `quickstart.md`, `agents/README.md`); only in llms.txt and `web/get-started.md` |
| `https://pressjet.dev/get-started.md` agent setup playbook | Only in llms.txt |
| Cursor integration | No docs mention |
| Local console managing a tenancy server (`PRESSJET_ADMIN_URL`, orgs, projects, keys, template revisions with preview, usage, saved documents, batch status) | `self-hosting.md` has 2 lines on the console; the tenancy mode is not mentioned |
| `pressjet render build.py` / `.js` / `.mjs` builder scripts | Only a security caution in `security.md`; no how-to |
| `pressjet render --text` and the first/last-line page summary in the report | Not documented |
| SDK errors expose problem-document members as `extensions` | Not documented |
| `pressjet-pades` builds for `wasm32-unknown-unknown` (Web Crypto) | Only "has separate WebAssembly target checks" in `guides/browser.md` |
| cargo-fuzz targets, mutation tests for PAdES | Not documented |
| `pressjet_engine::with_cache_scope`, `generate_with_images_owned` | Not documented |
| Beta 1 "WebAssembly PDF playground and optional on-device AI", "benchmark explorer", "six static guides" | Playground linked once from `quickstart.md`; on-device AI and benchmark explorer never described |
| VS Code live preview with source navigation (beta.6) | One sentence in `sdks.md` linking to a GitHub README |
| `pressjet dev` local live preview (beta.6) | Only in not-in-nav `agents/examples/README.md` and one line of `layout-report.md` |
| Template gallery release bundle (beta.6) | One phrase in `beta.md` |
| `engine: "reference"` WeasyPrint path, `PRESSJET_HTML_NATIVE_ROWS` | Present in `html.md`/`self-hosting.md` but no page explains when to use it |
| Horizontal scaling benchmark results (no lost or duplicated document with a killed worker; 1.7–2.2× at four workers) | Present in `performance.md`; not surfaced in `scaling.md` or any overview |
| Helm chart capabilities | One sentence in `self-hosting.md`; details on GitHub |
| Signed-PDF re-signing as incremental revisions; CMSAlgorithmProtection | Not stated in user docs |
| glibc build "about 1.4 times as many one-page documents per second" | Not in docs |
| ~25 "**Breaking:**" behaviour changes in beta.9 (verification code format, key-file `operations` default, `Server-Timing`, HTML depth/element limits, font limits, redaction plan IDs, per-key admission) | No upgrade or migration guide page; individual facts are scattered through reference pages |

Present in docs but with only a keyword hit and no explanation: `x-pressjet-served`,
`pressjet_responses_cut_total`, `signVerificationCodes`, `keyScope`.

### The reverse gap (in docs, absent from CHANGELOG)

The entire Cloud layer of `cloud.md` — `/cloud/v1`, workspaces, multi-document envelopes, roles,
reminders, delegation, embedded signing, signing webhooks, envelope templates, batches, forms,
workflows, reports, team and SSO, MFA, Stripe billing, CSC, eID Easy, audit chain, regulated
records, backups — has **zero** entries in `CHANGELOG.md` (the string "Cloud" matches only "Google
Cloud KMS"). Also absent: parallel signing stages, the visual template builder, the browser redact
tool, the packet builder, panel links/sessions. An AI that reads the changelog to learn what
shipped will not learn any of it; one that reads `capabilities.json` will not either.

---

## 6. Pages that should exist and do not

| Missing page | What exists today instead |
| --- | --- |
| "What is PressJet" / product overview (what, for whom, how it is delivered, licence, status) | README tagline; 28-line `index.md` |
| Features overview (every feature, one sentence each, link to its guide) | `capabilities.md` (names + source links); marketing page `pressjet.dev/features/` not linked from docs or llms.txt |
| Templates overview and template syntax reference | Section 3: 14 scattered locations |
| Template registry how-to | Paragraphs in `self-hosting.md` and `guides/tenancy.md` |
| Signing overview that includes Cloud; product decision guide | `signing-workflows.md` (two of three options) |
| Cloud overview + split Cloud guides (envelopes, recipients and roles, authentication, templates and bulk, forms, embedded, webhooks, team/SSO, billing, certificates/QES, compliance, operations) | One 975-line `cloud.md` |
| Database adapters page(s) for own-database signing | Sections inside `signing-library.md` |
| Integrations index (Stripe, OIDC providers, eID Easy, CSC, SMTP, S3, KMS/HSM, webhooks, MCP clients, Vercel, Kubernetes/Helm) | Nothing; see table in section 4 |
| Per-competitor "PressJet vs X" pages (Forme, Gotenberg, Puppeteer, WeasyPrint, react-pdf, DocRaptor, DocuSign, SignuDoc) with a matrix | `comparison.md` rows about competitors; migration pages (how to move, not why) |
| FAQ | None |
| Glossary (envelope, revision, effect, seal, evidence, stage, project, workspace, organization, profile, ticket, template vs envelope template) | None; terms are defined inline in different pages |
| Per-SDK reference pages (TypeScript, Python, Go, PHP, Rust, WASM) | `sdks.md` (86 lines) + GitHub READMEs (341–564 lines each) + hidden `sdk-design.md` |
| CLI reference (`serve`, `worker`, `render`, `check`, `compile`, `inspect`, `dev`, `template check|render`, `form flatten`, `redact plan|preview|apply|batch`, `signatures validate|extend|prepare|complete`, `signing serve|worker|mail`, `keys new|verification|ticket`, `verify`, `mcp`, `guide`, `healthcheck`) | Commands appear across about 15 pages; none lists them |
| MCP tool reference | A table of 4 tools plus prose for 2 more in `agents/README.md` |
| Configuration reference | Exists: `guides/server-configuration.md` (good); signing/Cloud variables are partly there and partly only in `cloud.md` |
| Rendered API reference from OpenAPI (render API and Cloud API) | Links to `spec/openapi.yaml` and `spec/cloud.openapi.yaml` on GitHub; `http-api.md` table covers 17 of 51 paths |
| Changelog on the site | `release-notes.md`; CHANGELOG on GitHub |
| Upgrade guide (Beta 7 → Beta 9 breaking changes) | "**Breaking:**" bullets inside CHANGELOG |
| Roadmap in nav, with planned features | `roadmap.md` (17 lines, not in nav, lists only test-corpus work) |
| Pricing / licensing summary; hosted-service status | `licensing.md` (good on licence; nothing on price, support or hosted offering) |
| Limits and quotas reference (one table) | Limits stated inside each page |
| Use cases / solution guides (invoices, contracts, labels, statements, e-invoicing) | Marketing page `pressjet.dev/use-cases/`; blog posts; not in docs |
| Web tools page (playground, template builder, packet builder, redact tool, benchmarks) | Individual links from four different pages |
| Barcodes page | First half of `verification.md` |
| Forms (AcroForm) guide | A section of `document-format.md`, a row in `pdf-operations.md` |
| E-invoicing (Factur-X / ZUGFeRD) guide | A section of `html.md`, a paragraph in `guides/pdf-profiles.md` |
| Compliance and trust page | `standards.md` disclaimers; `cloud-validation.md` worksheet |
| Support / community / status of the project | None |

Pages that should leave the public nav: `documentation-audit.md` (internal record), and
`cloud-validation.md` should move under an operations/compliance group.

---

## 7. Machine-readable surface

**llms.txt** (root, copied to `web/llms.txt` by `pages.yml`, so served at `pressjet.dev/llms.txt`):
43 lines, 25 links.

- Covers 15 of 65 nav pages. Not linked (50): quickstart, run-modes, beta, rendering,
  guides/pagination, guides/resources, guides/pdf-profiles, verification, guides/charts,
  **examples/index, templates, examples/statement, examples/shipping-labels, agents/templates,
  guides/visual-templates** (the whole Templates group), **comparison**, migrate-to-pressjet, all
  eight migrations pages, **signing, cloud, cloud-validation, signing-library, signing-pages,
  signing-api** (six of eight Signing pages), http-api, api/render, api/check, api/operations,
  guides/redaction, guides/rust, guides/browser, guides/render-tickets, self-hosting, security,
  guides/server-configuration, guides/troubleshooting, durable-jobs, guides/scaling,
  guides/tenancy, errors, compatibility, licensing, documentation-audit.
- The agents line says "CLI, stdio/HTTP tools, templates and the correction loop" — the only
  occurrence of "templates" as a feature.
- The summary blockquote does not mention templates, the Cloud API, MCP, SDK languages, or
  self-hosting.
- Six links go to `raw.githubusercontent.com` (SKILL.md, four JSON Schemas, OpenAPI). The schemas
  and OpenAPI are not served from pressjet.dev. `spec/cloud.openapi.yaml` and
  `spec/flow.schema.json` are not linked at all.
- No `llms-full.txt`. No per-page `.md` mirrors (MkDocs emits HTML only; the hooks in `tools/docs`
  add none). The only Markdown served on the site is `get-started.md`.
- Marketing pages (`/features/`, `/signing/`, `/use-cases/`, `/html-to-pdf/`,
  `/digital-signatures/`, tools) are not linked.
- The version sentence leads with a registry discrepancy ("npm has Beta 7 and crates.io Beta 8"),
  which is the second line an agent reads.

**capabilities.json** (802 lines, 31 features): keys per entry are exactly `id`, `name`,
`surfaces`, `published`, `source`, `checks`, `notes`, `openapi`. There is **no description field
and no docs URL**. Example entry:

```json
{
 "id": "templates",
 "name": "Versioned templates and native binding",
 "surfaces": ["HTTP", "HTTP SDKs", "CLI", "Rust", "MCP"],
 "published": {"Beta 9": "HTTP, HTTP SDKs, CLI, Rust, MCP"},
 "source": ["crates/pressjet-engine/src/template.rs",
            "crates/pressjet-server/src/template_registry.rs",
            "spec/template.schema.json"],
 "checks": ["crates/pressjet-engine/src/template.rs", "scripts/check-local-delivery.py"],
 "notes": "The hosted registry is configured separately. Node has local template tooling; WASM callers can expand templates before rendering.",
 "openapi": ["/v1/templates/{id}/render"]
}
```

`notes` is mostly caveats ("Supported unsigned inputs only", "Cloud KMS tests use stand-ins",
"Integrator supplies persistence, identity, UI, and notification delivery"). Not in the catalog at
all: the Cloud API and every Cloud feature, charts, batch rendering, S3 artifact store, the visual
template builder, the web tools, parallel signing stages, the local console, Helm, the installer,
VS Code preview, page organizing. Template `/jobs` and `/batch` routes are under `durable-jobs`
only; admin template routes under `tenancy` only. It is an evidence index, sufficient to locate
source files, insufficient to answer "what does PressJet do".

Other machine-readable facts: the site has `sitemap.xml` for both site and docs and a permissive
`robots.txt`; there is no JSON-LD/`SoftwareApplication` metadata check in scope; `server.json`
(MCP registry manifest) is at 0.1.0-beta.9 while `release-notes.md` says the registry record is
Beta 7.

---

## 8. Naming and version consistency

**Product name.** Both spellings are used throughout: "PressJet" 106 times and "Pressjet" 167
times across docs, README, llms.txt, mkdocs.yml and CHANGELOG. README, llms.txt and CHANGELOG use
only "Pressjet"; `mkdocs.yml` has `site_name: PressJet Docs` and `site_description: … with
Pressjet.`; `cloud.md`, `signing-library.md` use only "PressJet"; `self-hosting.md` mixes 4/11;
`migrate-to-pressjet.md` 2/2 in one page; the site uses "PressJet" on most pages and "Pressjet" on
`/html-to-pdf/` and `/digital-signatures/`. A model may treat these as two products or pick the
less common form.

**Version statements.** README, llms.txt, `release-notes.md`, `guides/rust.md` and
`capabilities.json` agree with each other: GitHub/OCI/PyPI/Go at Beta 9, npm at Beta 7, crates.io
at Beta 8. Problems:

- CHANGELOG has no Beta 8 section and `release-notes.md` jumps from Beta 9 to "Earlier release ·
  Beta 7", so "Beta 8" is a version with no described contents.
- `release-notes.md` says npm `pressjet` is "Beta 7 on npm (`beta` tag)". If Beta 9 has since been
  published to npm and crates.io (and to the `latest` tag), README, llms.txt, `release-notes.md`,
  `beta.md` (tarball installs), `guides/rust.md` (git tag dependency) and `capabilities.json`
  `channels` are all stale together. Worth checking against the registries before any rewrite.
- `sdks.md`: "**On main**, the … SDKs can also run multi-signer agreements" vs
  `signing-library.md` "Requires Beta 9" vs `capabilities.md` "Beta 9 (HTTP, HTTP SDKs, Rust)".
- `agents/README.md`: "**On main**, `pressjet inspect …`" vs `capabilities.md` inspection "Beta 9
  (CLI, Rust, WASM)"; and "Build the current source with `cargo build`" for MCP, which shipped in
  Beta 4.
- `http-api.md`: "The table below describes the current source tree"; `capabilities.md`: "The main
  interfaces describe the source tree"; `server-configuration.md`: "from the current source tree".
  A reader cannot tell released from unreleased.
- `documentation-audit.md` says it "compared it with GitHub Beta 7" and "checked the quickstart
  layout with the published Beta 7 image", baseline commit `8f5f887…`, 4 December;
  `capabilities.json` says `auditedCommit` `70e9ed9…`, `checkedOn` 2026-12-06, tag beta.9.
- `documentation-audit.md` "Remaining gaps": "no dictionary hyphenation, paragraph-wide
  optimization" contradicts `typography.md` (`hyphens: "auto"`, `textWrap: "pretty"`) and the
  CHANGELOG.
- Signer counts: "two-recipient signing workflow" (`self-hosting.md` Vercel demo), "two ordered
  recipients" (`release-notes.md`, Beta 7), "up to 32 ordered recipients" (`capabilities.json`),
  "up to 32 signers in sequential or parallel stages" (`signing.md`), "128 recipients" and "16
  PDFs" (`cloud.md`), "up to 128 RSA signers" (certificate mode).
- `agents/examples/README.md`: "PressJet beta.5 generated the gallery images"; `comparison.md` and
  `performance.md` cite "Pressjet Beta 6" results.
- `index.md` and `run-modes.md` say "Linux CLI"/"a Linux machine"; `capabilities.md` and `beta.md`
  list macOS binaries; `web/get-started.md` adds Windows under WSL 2.
- MCP Registry "Beta 7" (`release-notes.md`) vs `server.json` 0.1.0-beta.9.
- `web/digital-signatures/` advertises PAdES B-B only.

**Feature names with several labels** (each a place where a model can decide they are different
things or that one is missing):

- Stateful signing server: "signing pilot", "native signing pilot", "Local native signing pilot",
  "Native signing" (nav), "PostgreSQL pilot", "PostgreSQL signing pilot", "Stateful pilot",
  "Stateful signing pilot and signer UI", "PostgreSQL signing service", "signing service",
  "signing demo", "PressJet Sign" (marketing site).
- Stateless signing: "storage-neutral signing", "Storage-neutral electronic agreements",
  "Signing with your own database", "stateless signing API", "signing library" (file name),
  "envelope signing", "envelope library".
- Cloud: "PressJet Cloud" (nav), "PressJet Cloud development API" (H1), "Cloud API", "Cloud
  envelopes", "Hosted Pressjet" (legal drafts, "does not exist yet").
- Route prefix `/v1/signing/*` names two different APIs on two different servers.
- Agreement vocabulary: "electronic acceptance", "agreement", "envelope", "signing packet",
  "contract"; "signer", "recipient", "participant"; "evidence", "receipt", "completion
  certificate", "manifest".
- Templates: "template", "v1 template", "authoring template", "native template", "JSON template",
  "starter", "stored template", "saved template", "registry template", "template revision",
  "editor template", "envelope template", "workspace template", "PDF template", "text template".
- Async: "Durable render API pilot" (H1), "Durable render jobs" (nav), "durable jobs pilot",
  "Durable rendering jobs".
- Capability catalogue: "Capability matrix", "feature matrix", "capability catalog", "Capability
  and runtime matrix".
- Install page: file `beta.md`, nav "Install PressJet", H1 "Install Pressjet Beta 9"; the site
  also has `/beta.html`.
- PAdES crate vs operation names: "Digital signatures", "PDF signatures", "certificate-based
  signatures", "certify", "seal".

---

## 9. What to change first (ordered by effect on an outside reader)

1. Add a PressJet row to both tables in `comparison.md` (or a full matrix built from section 2),
   and say "templates" and "Cloud" in it.
2. Write a Templates overview page and make it the first item of the Templates nav group; link it
   from README, `index.md`, llms.txt.
3. Write a Signing overview with three options (own database, signing server, Cloud) and a
   feature list; retitle `signing.md` and `cloud.md`; decide whether "pilot" is a maturity label
   and, if it stays, define it once.
4. Write a Features page inside the docs (one sentence per feature, link to guide) and add
   `description` and `docs` fields to `capabilities.json`; add the missing entries.
5. Publish the changelog on the site and point the header link at it; add the Cloud work and a
   Beta 8 note to CHANGELOG.
6. Rebuild llms.txt from the nav, add an `llms-full.txt`, serve schemas and OpenAPI from
   pressjet.dev, render both OpenAPI files as reference pages.
7. Move `documentation-audit.md` out of the public nav; rewrite the openings of `standards.md`,
   `performance.md`, `compatibility.md` to state the capability first and the limit second.
8. Pick one spelling of the product name and one name per feature (section 8).
9. Move SDK READMEs into the docs as per-SDK pages; add CLI and MCP references.
10. Split `cloud.md` and `self-hosting.md`; give each integration its own short page.
