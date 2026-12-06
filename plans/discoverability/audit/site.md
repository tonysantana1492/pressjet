# PressJet site audit (main branch, web/ + docs/) — 2026-12-06

Scope: static read of `web/` (20 HTML pages + get-started.md), `tools/docs/theme`, `docs/*.md`, `mkdocs.yml`, `llms.txt`, `scripts/check-site.py`. Nothing built or run. Line numbers refer to source files on `main`.

## 0. Why an AI with web access concluded "no templates, no DocuSign-like signing, no adapters, vague"

1. **The crawler-visible identity is "fast HTML/JSON-to-PDF engine".** `<title>`, h1, meta description, OG, Twitter and JSON-LD on the home page never say *templates*, *e-signature workflow*, *envelopes*, *SDKs*, *adapters*. JSON-LD `featureList` has 6 items. "Signing included" (3 words) is the only hero mention of signing.
2. **Templates have no home on the site.** No "Templates" nav item, no templates section on home or /features/, zero links from any site page to `/docs/examples/` (template gallery), `/docs/guides/visual-templates/`, or the stored-template API (`POST /v1/templates/{id}/render`). The word "template" appears on home only incidentally ("JSON templates and HTML", "inside your templates"). The Template builder is footer-only and its page is an empty JS shell.
3. **The DocuSign-like product is hidden and labelled "pilot".** `/signing/` eyebrow is "PressJet Sign · pilot"; `/digital-signatures/` and `beta.html` say "pilot … build it from source". **PressJet Cloud** (workspaces, envelope templates, CSV bulk send, public forms, embedded signing, reports, members/permissions, billing — 975 lines in docs/cloud.md) is mentioned on **zero** site pages and is absent from llms.txt. `/docs/signing-workflows/` (the overview) is never linked from the site.
4. **"Adapters" are scattered words, not a section.** React/Preact/Vue/Svelte appear only in a tab label on get-started, a sentence on beta.html and one use-case card; DB recipes (PostgreSQL/MySQL/MongoDB) only in one home tile; KMS/PKCS#11/HSM only on home; the react-pdf adapter only on home. /features/ mentions none of them. No Rust SDK mention on any site page.
5. **41 of the docs nav pages are never linked from any marketing page** (list in §4), including release notes, comparison, all 8 migration guides, HTTP API, capability matrix, Cloud, licensing, PDF operations.
6. **Docs pages are weak for crawlers:** all ~80 docs pages share one meta description ("Generate, inspect, process and sign PDFs with Pressjet."), no OG/JSON-LD, and 435 docs links leave for GitHub (139 from the capability matrix alone, which has no "guide" column).
7. **llms.txt lists 19 doc URLs** (of ~70) and 6 raw.githubusercontent links; it omits templates, signing library/pages/API, Cloud, comparison, migrations, HTTP API, self-hosting, SDK install, site pages. Home claims it is "Every guide and schema" (index.html:211). No llms-full.txt.

---

## 1. Link audit

### 1a. Every GitHub link in site HTML

No JS file in `web/assets/*.js`, `web/*/*.js|mjs` injects a GitHub link (grep clean). `web/install.sh` (lines 52, 85) and `web/get-started.md` (line 36, skill folder) reference GitHub releases/raw — genuine downloads. `tools/docs/theme/main.html` has templated links: header "GitHub" (`config.repo_url`, line 56), "Ask a question" (`repo_url/issues`, line 160), "Edit this page"/"Edit on GitHub" (lines 105, 162) — all keep. `mkdocs.yml` nav "Contribution guide" → GitHub CONTRIBUTING.md (keep, or publish as docs page).

| page | line | link text | href | location | equivalent on pressjet.dev? | recommendation |
|---|---|---|---|---|---|---|
| web/benchmarks/index.html | 32 | GitHub | `https://github.com/tonysantana1492/pressjet` | header | n/a | keep (genuine repo link) |
| web/benchmarks/index.html | 37 | GitHub | `https://github.com/tonysantana1492/pressjet` | header (mobile menu) | n/a | keep (genuine repo link) |
| web/benchmarks/index.html | 188 | Batch method | `https://github.com/tonysantana1492/pressjet/blob/main/bench/invoice-batch/README.md` | body: section.wrap (under "Every number, in one table.") | YES https://pressjet.dev/docs/performance/ (#warm-http-renders) | REPOINT to docs/performance/; create a "Batch method" subsection there if missing |
| web/benchmarks/index.html | 200 | Full method, adapters and raw data | `https://github.com/tonysantana1492/pressjet/blob/main/bench/competitors/README.md` | body: div#method (under "Every number, in one table.") | YES https://pressjet.dev/docs/performance/#reproduce-and-interpret-a-change and /benchmarks/#method | REPOINT to docs/performance/#reproduce-and-interpret-a-change; keep GitHub as secondary "source" link |
| web/benchmarks/index.html | 241 | Reproduce the service comparison | `https://github.com/tonysantana1492/pressjet/blob/main/bench/competitors/README.md` | body: section.band-sand (under "More measurements.") | YES https://pressjet.dev/docs/performance/#reproduce-and-interpret-a-change and /benchmarks/#method | REPOINT to docs/performance/#reproduce-and-interpret-a-change; keep GitHub as secondary "source" link |
| web/benchmarks/index.html | 246 | Individual requests | `https://github.com/tonysantana1492/pressjet/blob/main/bench/results/competitors-2026-11-30.csv` | body: section.band-sand (under "More measurements.") | partly: summary CSV is hosted at /assets/service-benchmark-summary.csv | keep (raw data) or host the CSV under /assets/ like the others |
| web/benchmarks/index.html | 443 | Method and reproduction | `https://github.com/tonysantana1492/pressjet/tree/main/bench/leases` | body: article#migration (under "Move documents off Gotenberg") | YES https://pressjet.dev/docs/migrations/gotenberg/ and /docs/performance/ | REPOINT to docs/migrations/gotenberg/ (method) ; keep GitHub as secondary |
| web/benchmarks/index.html | 448 | Individual requests | `https://github.com/tonysantana1492/pressjet/blob/main/bench/leases/results/resources.csv` | body: article#migration (under "Move documents off Gotenberg") | partly: summary CSV is hosted at /assets/service-benchmark-summary.csv | keep (raw data) or host the CSV under /assets/ like the others |
| web/benchmarks/index.html | 466 | GitHub | `https://github.com/tonysantana1492/pressjet` | footer | n/a | keep (genuine repo link) |
| web/benchmarks/index.html | 467 | Sponsor | `https://github.com/sponsors/tonysantana1492` | footer | none (GitHub Sponsors) | keep |
| web/beta.html | 69 | GitHub | `https://github.com/tonysantana1492/pressjet` | header | n/a | keep (genuine repo link) |
| web/beta.html | 74 | GitHub | `https://github.com/tonysantana1492/pressjet` | header (mobile menu) | n/a | keep (genuine repo link) |
| web/beta.html | 81 | Release notes → | `https://github.com/tonysantana1492/pressjet/blob/main/CHANGELOG.md` | hero masthead | YES https://pressjet.dev/docs/release-notes/ (docs header already calls it "Changelog") | REPOINT to docs/release-notes/. That page is only a 36-line summary that itself links back to GitHub CHANGELOG; publish the full CHANGELOG.md as a docs page (e.g. /docs/changelog/) so the reader never leaves |
| web/beta.html | 92 | Download Linux x86-64 | `https://github.com/tonysantana1492/pressjet/releases/download/v0.1.0-beta.9/pressjet-v0.1.0-beta.9-x86_64-u…` | body: main#main (under "Install PressJet Beta 9.") | partly: /docs/beta/ has install commands | keep (binary download), but add checksum + "install guide" link to /docs/beta/ |
| web/beta.html | 93 | Download Linux ARM64 | `https://github.com/tonysantana1492/pressjet/releases/download/v0.1.0-beta.9/pressjet-v0.1.0-beta.9-aarch64-…` | body: main#main (under "Install PressJet Beta 9.") | partly: /docs/beta/ has install commands | keep (binary download), but add checksum + "install guide" link to /docs/beta/ |
| web/beta.html | 94 | Download macOS Apple silicon | `https://github.com/tonysantana1492/pressjet/releases/download/v0.1.0-beta.9/pressjet-v0.1.0-beta.9-aarch64-…` | body: main#main (under "Install PressJet Beta 9.") | partly: /docs/beta/ has install commands | keep (binary download), but add checksum + "install guide" link to /docs/beta/ |
| web/beta.html | 95 | Download macOS Intel | `https://github.com/tonysantana1492/pressjet/releases/download/v0.1.0-beta.9/pressjet-v0.1.0-beta.9-x86_64-a…` | body: main#main (under "Install PressJet Beta 9.") | partly: /docs/beta/ has install commands | keep (binary download), but add checksum + "install guide" link to /docs/beta/ |
| web/beta.html | 103 | Beta 9 release | `https://github.com/tonysantana1492/pressjet/releases/tag/v0.1.0-beta.9` | body: article.prose (under "Print a PDF locally") | /docs/release-notes/#pressjet-beta-9 | keep (checksums live on the release); add docs/release-notes link next to it |
| web/beta.html | 129 | WebAssembly SDK | `https://github.com/tonysantana1492/pressjet/releases/download/v0.1.0-beta.9/pressjet-wasm-0.1.0-beta.9.tgz` | body: article.prose (under "Install the SDK for your app") | partly: /docs/beta/ has install commands | keep (binary download), but add checksum + "install guide" link to /docs/beta/ |
| web/beta.html | 192 | Report a beta issue | `https://github.com/tonysantana1492/pressjet/issues` | body: article.prose (under "Run the HTTP service") | none | keep (issue tracker) |
| web/beta.html | 202 | Deploy the API to Vercel ↗ | `https://vercel.com/new/clone?repository-url=https%3A%2F%2Fgithub.com%2Ftonysantana1492%2Fpressjet&env=PRESS…` | body: article.prose (under "Deploy the PDF API to Vercel") | n/a (Vercel needs the repo URL) | keep; guide link beside it already goes to /docs/self-hosting/ |
| web/beta.html | 248 | Deploy signing demo to Vercel ↗ | `https://vercel.com/new/clone?repository-url=https%3A%2F%2Fgithub.com%2Ftonysantana1492%2Fpressjet&root-dire…` | body: article.prose (under "Deploy the PDF API and signing demo") | n/a (Vercel needs the repo URL) | keep; guide link beside it already goes to /docs/self-hosting/ |
| web/beta.html | 301 | GitHub | `https://github.com/tonysantana1492/pressjet` | footer | n/a | keep (genuine repo link) |
| web/beta.html | 302 | Sponsor | `https://github.com/sponsors/tonysantana1492` | footer | none (GitHub Sponsors) | keep |
| web/blog/accessible-invoice.html | 104 | GitHub | `https://github.com/tonysantana1492/pressjet` | header | n/a | keep (genuine repo link) |
| web/blog/accessible-invoice.html | 109 | GitHub | `https://github.com/tonysantana1492/pressjet` | header (mobile menu) | n/a | keep (genuine repo link) |
| web/blog/accessible-invoice.html | 289 | Reference invoice | `https://github.com/tonysantana1492/pressjet/blob/ac8e676a6030781a4e2bf28c46c9f9e3b9f2436e/services/html/inv…` | body: article.prose (under "Inspect a page break with a reader") | NO (could be hosted at /docs/examples/files/) | keep, or host the file under docs/examples/files/ like statement.html |
| web/blog/accessible-invoice.html | 326 | GitHub | `https://github.com/tonysantana1492/pressjet` | footer | n/a | keep (genuine repo link) |
| web/blog/accessible-invoice.html | 327 | Sponsor | `https://github.com/sponsors/tonysantana1492` | footer | none (GitHub Sponsors) | keep |
| web/blog/export-pdf-in-node.html | 104 | GitHub | `https://github.com/tonysantana1492/pressjet` | header | n/a | keep (genuine repo link) |
| web/blog/export-pdf-in-node.html | 109 | GitHub | `https://github.com/tonysantana1492/pressjet` | header (mobile menu) | n/a | keep (genuine repo link) |
| web/blog/export-pdf-in-node.html | 351 | Local SDK setup and options | `https://github.com/tonysantana1492/pressjet/blob/ac8e676a6030781a4e2bf28c46c9f9e3b9f2436e/sdks/typescript/R…` | body: article.prose (under "Wire the result to the download action") | partly: https://pressjet.dev/docs/sdks/#typescript-and-javascript (docs has no full SDK reference; it links to the same README) | CREATE per-SDK docs pages (/docs/sdks/typescript/ etc. built from the READMEs) and repoint |
| web/blog/export-pdf-in-node.html | 388 | GitHub | `https://github.com/tonysantana1492/pressjet` | footer | n/a | keep (genuine repo link) |
| web/blog/export-pdf-in-node.html | 389 | Sponsor | `https://github.com/sponsors/tonysantana1492` | footer | none (GitHub Sponsors) | keep |
| web/blog/index.html | 40 | GitHub | `https://github.com/tonysantana1492/pressjet` | header | n/a | keep (genuine repo link) |
| web/blog/index.html | 45 | GitHub | `https://github.com/tonysantana1492/pressjet` | header (mobile menu) | n/a | keep (genuine repo link) |
| web/blog/index.html | 114 | GitHub | `https://github.com/tonysantana1492/pressjet` | footer | n/a | keep (genuine repo link) |
| web/blog/index.html | 115 | Sponsor | `https://github.com/sponsors/tonysantana1492` | footer | none (GitHub Sponsors) | keep |
| web/blog/migrate-one-invoice.html | 104 | GitHub | `https://github.com/tonysantana1492/pressjet` | header | n/a | keep (genuine repo link) |
| web/blog/migrate-one-invoice.html | 109 | GitHub | `https://github.com/tonysantana1492/pressjet` | header (mobile menu) | n/a | keep (genuine repo link) |
| web/blog/migrate-one-invoice.html | 316 | GitHub | `https://github.com/tonysantana1492/pressjet` | footer | n/a | keep (genuine repo link) |
| web/blog/migrate-one-invoice.html | 317 | Sponsor | `https://github.com/sponsors/tonysantana1492` | footer | none (GitHub Sponsors) | keep |
| web/blog/one-layout-two-hundred-labels.html | 104 | GitHub | `https://github.com/tonysantana1492/pressjet` | header | n/a | keep (genuine repo link) |
| web/blog/one-layout-two-hundred-labels.html | 109 | GitHub | `https://github.com/tonysantana1492/pressjet` | header (mobile menu) | n/a | keep (genuine repo link) |
| web/blog/one-layout-two-hundred-labels.html | 241 | Direct authoring trial | `https://github.com/tonysantana1492/pressjet/blob/d9803fa3fb6f4c6c88f6f9ca81c4d320d57d16a9/bench/agents/temp…` | body: article.prose (under "Choose the denominator before quoting a saving") | YES https://pressjet.dev/docs/agents/#what-is-measured | REPOINT (or keep as raw-data link next to a docs link) |
| web/blog/one-layout-two-hundred-labels.html | 246 | Full agent sessions | `https://github.com/tonysantana1492/pressjet/blob/d9803fa3fb6f4c6c88f6f9ca81c4d320d57d16a9/bench/agents/resu…` | body: article.prose (under "Choose the denominator before quoting a saving") | YES https://pressjet.dev/docs/agents/#what-is-measured | REPOINT (or keep as raw-data link next to a docs link) |
| web/blog/one-layout-two-hundred-labels.html | 280 | GitHub | `https://github.com/tonysantana1492/pressjet` | footer | n/a | keep (genuine repo link) |
| web/blog/one-layout-two-hundred-labels.html | 281 | Sponsor | `https://github.com/sponsors/tonysantana1492` | footer | none (GitHub Sponsors) | keep |
| web/blog/price-a-print-job.html | 104 | GitHub | `https://github.com/tonysantana1492/pressjet` | header | n/a | keep (genuine repo link) |
| web/blog/price-a-print-job.html | 109 | GitHub | `https://github.com/tonysantana1492/pressjet` | header (mobile menu) | n/a | keep (genuine repo link) |
| web/blog/price-a-print-job.html | 261 | Reproduction procedure | `https://github.com/tonysantana1492/pressjet/blob/main/bench/competitors/README.md` | body: article.prose (under "Match the test to the buying decision") | YES https://pressjet.dev/docs/performance/#reproduce-and-interpret-a-change and /benchmarks/#method | REPOINT to docs/performance/#reproduce-and-interpret-a-change; keep GitHub as secondary "source" link |
| web/blog/price-a-print-job.html | 293 | GitHub | `https://github.com/tonysantana1492/pressjet` | footer | n/a | keep (genuine repo link) |
| web/blog/price-a-print-job.html | 294 | Sponsor | `https://github.com/sponsors/tonysantana1492` | footer | none (GitHub Sponsors) | keep |
| web/blog/sign-the-final-packet.html | 104 | GitHub | `https://github.com/tonysantana1492/pressjet` | header | n/a | keep (genuine repo link) |
| web/blog/sign-the-final-packet.html | 109 | GitHub | `https://github.com/tonysantana1492/pressjet` | header (mobile menu) | n/a | keep (genuine repo link) |
| web/blog/sign-the-final-packet.html | 356 | GitHub | `https://github.com/tonysantana1492/pressjet` | footer | n/a | keep (genuine repo link) |
| web/blog/sign-the-final-packet.html | 357 | Sponsor | `https://github.com/sponsors/tonysantana1492` | footer | none (GitHub Sponsors) | keep |
| web/digital-signatures/index.html | 48 | GitHub | `https://github.com/tonysantana1492/pressjet` | header | n/a | keep (genuine repo link) |
| web/digital-signatures/index.html | 53 | GitHub | `https://github.com/tonysantana1492/pressjet` | header (mobile menu) | n/a | keep (genuine repo link) |
| web/digital-signatures/index.html | 142 | GitHub | `https://github.com/tonysantana1492/pressjet` | footer | n/a | keep (genuine repo link) |
| web/digital-signatures/index.html | 143 | Sponsor | `https://github.com/sponsors/tonysantana1492` | footer | none (GitHub Sponsors) | keep |
| web/features/index.html | 32 | GitHub | `https://github.com/tonysantana1492/pressjet` | header | n/a | keep (genuine repo link) |
| web/features/index.html | 37 | GitHub | `https://github.com/tonysantana1492/pressjet` | header (mobile menu) | n/a | keep (genuine repo link) |
| web/features/index.html | 46 | Changelog → | `https://github.com/tonysantana1492/pressjet/blob/main/CHANGELOG.md` | hero masthead | YES https://pressjet.dev/docs/release-notes/ (docs header already calls it "Changelog") | REPOINT to docs/release-notes/. That page is only a 36-line summary that itself links back to GitHub CHANGELOG; publish the full CHANGELOG.md as a docs page (e.g. /docs/changelog/) so the reader never leaves |
| web/features/index.html | 105 | VS CodeLive preview in your editorPressJet Preview opens … | `https://github.com/tonysantana1492/pressjet/tree/main/tools/vscode` | body: a#vscode (under "Agents and editors") | NO docs page (docs/sdks.md only links to the same GitHub README) | CREATE docs page (e.g. /docs/guides/vscode/) and repoint |
| web/features/index.html | 125 | GitHub | `https://github.com/tonysantana1492/pressjet` | footer | n/a | keep (genuine repo link) |
| web/features/index.html | 126 | Sponsor | `https://github.com/sponsors/tonysantana1492` | footer | none (GitHub Sponsors) | keep |
| web/get-started/index.html | 32 | GitHub | `https://github.com/tonysantana1492/pressjet` | header | n/a | keep (genuine repo link) |
| web/get-started/index.html | 37 | GitHub | `https://github.com/tonysantana1492/pressjet` | header (mobile menu) | n/a | keep (genuine repo link) |
| web/get-started/index.html | 206 | GitHub | `https://github.com/tonysantana1492/pressjet` | footer | n/a | keep (genuine repo link) |
| web/get-started/index.html | 207 | Sponsor | `https://github.com/sponsors/tonysantana1492` | footer | none (GitHub Sponsors) | keep |
| web/html-to-pdf/index.html | 48 | GitHub | `https://github.com/tonysantana1492/pressjet` | header | n/a | keep (genuine repo link) |
| web/html-to-pdf/index.html | 53 | GitHub | `https://github.com/tonysantana1492/pressjet` | header (mobile menu) | n/a | keep (genuine repo link) |
| web/html-to-pdf/index.html | 129 | GitHub | `https://github.com/tonysantana1492/pressjet` | footer | n/a | keep (genuine repo link) |
| web/html-to-pdf/index.html | 130 | Sponsor | `https://github.com/sponsors/tonysantana1492` | footer | none (GitHub Sponsors) | keep |
| web/index.html | 86 | GitHub | `https://github.com/tonysantana1492/pressjet` | header | n/a | keep (genuine repo link) |
| web/index.html | 91 | GitHub | `https://github.com/tonysantana1492/pressjet` | header (mobile menu) | n/a | keep (genuine repo link) |
| web/index.html | 102 | Changelog → | `https://github.com/tonysantana1492/pressjet/blob/main/CHANGELOG.md` | hero masthead | YES https://pressjet.dev/docs/release-notes/ (docs header already calls it "Changelog") | REPOINT to docs/release-notes/. That page is only a 36-line summary that itself links back to GitHub CHANGELOG; publish the full CHANGELOG.md as a docs page (e.g. /docs/changelog/) so the reader never leaves |
| web/index.html | 208 | 01 · GUIDANCEClaude Code pluginThe skill and the MCP serv… | `https://github.com/tonysantana1492/pressjet/tree/main/plugins/claude-code` | body: section#agents-setup (under "Set up your coding agent.") | YES https://pressjet.dev/docs/agents/ (#choose-an-agent-interface) — but it only links back to the GitHub folder | REPOINT to docs/agents/; add a "Claude Code plugin" section/page in docs (install command, what it adds) |
| web/index.html | 780 | Read the study → | `https://github.com/tonysantana1492/pressjet/blob/main/bench/agents/results/2026-11-29-phase2/README.md` | body: section#agents (under "Generate PDFs from an agent. Codex used 53% fewer ") | YES https://pressjet.dev/docs/agents/#what-is-measured (features page already uses it) | REPOINT to docs/agents/#what-is-measured; keep raw study as secondary link from the docs page |
| web/index.html | 989 | Deploy to Vercel | `https://vercel.com/new/clone?repository-url=https%3A%2F%2Fgithub.com%2Ftonysantana1492%2Fpressjet&project-n…` | body: section#deploy (under "Deploy in one click. Test it yourself.") | n/a (Vercel needs the repo URL) | keep; guide link beside it already goes to /docs/self-hosting/ |
| web/index.html | 1081 | Deploy signing demo → | `https://vercel.com/new/clone?repository-url=https%3A%2F%2Fgithub.com%2Ftonysantana1492%2Fpressjet&project-n…` | body: section#deploy (under "Deploy in one click. Test it yourself.") | n/a (Vercel needs the repo URL) | keep; guide link beside it already goes to /docs/self-hosting/ |
| web/index.html | 1123 | GitHub | `https://github.com/tonysantana1492/pressjet` | footer | n/a | keep (genuine repo link) |
| web/index.html | 1124 | Sponsor | `https://github.com/sponsors/tonysantana1492` | footer | none (GitHub Sponsors) | keep |
| web/packet-builder/index.html | 32 | GitHub | `https://github.com/tonysantana1492/pressjet` | header | n/a | keep (genuine repo link) |
| web/packet-builder/index.html | 37 | GitHub | `https://github.com/tonysantana1492/pressjet` | header (mobile menu) | n/a | keep (genuine repo link) |
| web/packet-builder/index.html | 138 | GitHub | `https://github.com/tonysantana1492/pressjet` | footer | n/a | keep (genuine repo link) |
| web/packet-builder/index.html | 139 | Sponsor | `https://github.com/sponsors/tonysantana1492` | footer | none (GitHub Sponsors) | keep |
| web/playground/index.html | 32 | GitHub | `https://github.com/tonysantana1492/pressjet` | header | n/a | keep (genuine repo link) |
| web/playground/index.html | 37 | GitHub | `https://github.com/tonysantana1492/pressjet` | header (mobile menu) | n/a | keep (genuine repo link) |
| web/playground/index.html | 110 | GitHub | `https://github.com/tonysantana1492/pressjet` | footer | n/a | keep (genuine repo link) |
| web/playground/index.html | 111 | Sponsor | `https://github.com/sponsors/tonysantana1492` | footer | none (GitHub Sponsors) | keep |
| web/redact-pdf/index.html | 33 | GitHub | `https://github.com/tonysantana1492/pressjet` | header | n/a | keep (genuine repo link) |
| web/redact-pdf/index.html | 38 | GitHub | `https://github.com/tonysantana1492/pressjet` | header (mobile menu) | n/a | keep (genuine repo link) |
| web/redact-pdf/index.html | 116 | GitHub | `https://github.com/tonysantana1492/pressjet` | footer | n/a | keep (genuine repo link) |
| web/redact-pdf/index.html | 117 | Sponsor | `https://github.com/sponsors/tonysantana1492` | footer | none (GitHub Sponsors) | keep |
| web/signing/index.html | 32 | GitHub | `https://github.com/tonysantana1492/pressjet` | header | n/a | keep (genuine repo link) |
| web/signing/index.html | 37 | GitHub | `https://github.com/tonysantana1492/pressjet` | header (mobile menu) | n/a | keep (genuine repo link) |
| web/signing/index.html | 165 | GitHub | `https://github.com/tonysantana1492/pressjet` | footer | n/a | keep (genuine repo link) |
| web/signing/index.html | 166 | Sponsor | `https://github.com/sponsors/tonysantana1492` | footer | none (GitHub Sponsors) | keep |
| web/use-cases/index.html | 32 | GitHub | `https://github.com/tonysantana1492/pressjet` | header | n/a | keep (genuine repo link) |
| web/use-cases/index.html | 37 | GitHub | `https://github.com/tonysantana1492/pressjet` | header (mobile menu) | n/a | keep (genuine repo link) |
| web/use-cases/index.html | 166 | GitHub | `https://github.com/tonysantana1492/pressjet` | footer | n/a | keep (genuine repo link) |
| web/use-cases/index.html | 167 | Sponsor | `https://github.com/sponsors/tonysantana1492` | footer | none (GitHub Sponsors) | keep |

Total GitHub-bound anchors in site HTML: **104**; of these **14** should be repointed or need a docs page created; the rest are genuine repo/release/sponsor/Vercel links.

Additional non-anchor GitHub dependence a reader sees in copy (not links): get-started/index.html tabs and beta.html tell users to `gh release download …` / `npm install "$release/pressjet-0.1.0-beta.9.tgz"` from GitHub release tarballs for Node, PHP and WASM; docs/release-notes.md and llms.txt say "npm has Beta 7, crates.io Beta 8". **Verify this is still true** — if Beta 9 is on npm/crates.io, the install copy is stale and makes the product look unpublished.

### 1b. Home → features anchor mismatches (internal links that land on the wrong content)

| home link (index.html) | lands on | problem |
|---|---|---|
| "Overlay API" masthead (l.101) and tile "Stamp the PDFs you already have / POST /v1/overlay" (l.~429) → `features/#watermarks` | card about a *fixed node watermark in the document format* | The overlay API is not described on /features/ at all. Repoint to `/docs/api/operations/#paint-marks-over-pdf-pages`. |
| "Fillable forms" use-case card → `features/#layout` | Flexbox/print HTML/pagination/fonts | Forms are not on /features/. Repoint to `/docs/document-format/#fillable-fields` and add a forms card. |
| "Vector art, natively (SVG)" → `features/#layout` | no SVG mention | add card or repoint to docs/document-format. |
| "PDF/UA-2 output", "PDF/A-4 archives and Factur-X" → `features/#standards` | card says "PDF/A-2b, PDF/UA-1 or both" | Inconsistent levels; Factur-X absent. Repoint to `/docs/standards/` (never linked from site). |
| "Locked before it leaves (AES-256)" → `docs/pdf-signatures/` | top of page | use `#encrypt`. |
| "1.4× more pages per core / glibc build" → `get-started/` | no such content | repoint to docs/performance/ or docs/beta/. |
| "SDKs" agent card → `beta.html` | install page | better `/docs/sdks/`. |
| /signing/ hero "Set up signing" + "Signing guide →" → `docs/signing/` | page titled "Local native signing pilot", badge "Pilot" | should go to `/docs/signing-workflows/` (overview comparing pilot / own-database / Cloud). |

### 1c. Docs (`docs/*.md`) links that leave for GitHub

`tools/docs/repository_links.py` rewrites every `](../…)` whose target resolves outside `docs/` but inside the repo to `https://github.com/tonysantana1492/pressjet/{blob|tree}/<commit-sha>/<path>` (SHA of the build, so URLs are not even stable `main` links). Absolute github.com links pass through.

Totals over all docs md (incl. pages excluded from the build): **399 repo-relative links rewritten to GitHub + 36 absolute GitHub links, on 47 pages.** By target: crates/ source 183, bench/ 53, **SDK READMEs 38**, **spec/ (OpenAPI + JSON schemas) 37**, scripts/ 34, sdks other 12, deploy/ 7, services/ 6, tools/ 5, skills/ 4, examples/ 4, releases 4, CHANGELOG 3, SECURITY 3, CONTRIBUTING 2, LICENSE 2.

Per page (github-absolute / repo-relative → main categories):

```
capabilities.md | 0 | 139 | crates:102, scripts:17, sdks:7, spec:4, bench:4, tools:2, services:1, skills:1, sdks/*/README:1
documentation-audit.md | 1 | 33 | crates:15, scripts:6, bench:6, spec:2, sdks:2, 8f5f8879363cf5db7fa1dfdc19b0d9afdd407679:1, .github:1, CONTRIBUTING.md:1
performance.md | 0 | 25 | bench:22, web:2, plans:1
signing-library.md | 0 | 21 | sdks/*/README:17, scripts:2, examples:2
rendering.md | 0 | 18 | crates:15, scripts:1, spec:1, bench:1
typography.md | 1 | 16 | crates:15, bench:1, spec:1
self-hosting.md | 1 | 15 | deploy:4, bench:4, services:3, https::1, SECURITY.md:1, experiments:1, spec:1, sdks/*/README:1
pdf-operations.md | 0 | 15 | crates:11, scripts:2, bench:1, tools:1
agents/README.md | 0 | 13 | bench:6, spec:2, skills:2, plugins:1, server.json:1, crates:1
comparison.md | 11 | 1 | https::11, bench:1
pdf-signatures.md | 0 | 12 | crates:10, tools:1, plans:1
release-notes.md | 7 | 3 | CHANGELOG.md:3, releases:2, spec:2, https::1, Cargo.toml:1, .github:1
architecture.md | 4 | 5 | https::4, crates:3, skills:1, services:1
signing-workflows.md | 0 | 9 | scripts:5, crates:3, examples:1
agents/plan.md | 1 | 7 | spec:3, reports:2, bench:2, actions:1
beta.md | 2 | 6 | sdks/*/README:5, releases:1, issues/security:1, reports:1
sdks.md | 0 | 6 | sdks/*/README:5, tools:1
standards.md | 0 | 6 | bench:2, .github:1, scripts:1, plans:1, crates:1
document-format.md | 0 | 5 | spec:3, sdks:1, crates:1
guides/browser.md | 0 | 5 | sdks/*/README:3, crates:1, sdks:1
security.md | 0 | 5 | crates:4, SECURITY.md:1
layout-report.md | 0 | 4 | spec:3, sdks/*/README:1
http-api.md | 1 | 2 | spec:3
agents/examples/README.md | 0 | 2 | sdks:1, sdks/*/README:1
agents/templates.md | 0 | 2 | spec:2
cloud.md | 0 | 2 | spec:1, deploy:1
errors.md | 0 | 2 | spec:2
guides/rust.md | 1 | 1 | CONTRIBUTING.md#creating-a-release:1, crates:1
html.md | 0 | 2 | bench:1, examples:1
licensing.md | 0 | 2 | LICENSE.md:1, LICENSES:1
migrate-to-pressjet.md | 1 | 1 | releases:1, sdks/*/README:1
product-delivery/implementation.md | 0 | 2 | sdks/*/README:1, services:1
quickstart.md | 1 | 1 | spec:2
roadmap.md | 2 | 0 | docs:2
api/operations.md | 0 | 1 | spec:1
durable-jobs.md | 0 | 1 | deploy:1
guides/charts.md | 1 | 0 | spec:1
guides/render-tickets.md | 0 | 1 | spec:1
guides/scaling.md | 1 | 0 | deploy:1
index.md | 0 | 1 | CONTRIBUTING.md:1
legal/dpa.md | 0 | 1 | SECURITY.md:1
migrations/gotenberg.md | 0 | 1 | bench:1
migrations/react-pdf.md | 0 | 1 | sdks/*/README:1
product-delivery/05-template-service.md | 0 | 1 | spec:1
product-delivery/README.md | 0 | 1 | spec:1
product-delivery/follow-up-validation.md | 0 | 1 | bench:1
sdk-design.md | 0 | 1 | sdks/*/README:1
```
(product-delivery/*, agents/plan.md, legal/* are excluded from the public build.)

**Where the reader is thrown out for something that should be a docs page:**

| Missing docs page | Evidence (docs lines that exit to GitHub) | Recommendation |
|---|---|---|
| **API reference (OpenAPI)** | `spec/openapi.yaml` linked 10× relative + 3× absolute: http-api.md:5,9,36; quickstart.md:86; errors.md:36; api/operations.md:86; guides/render-tickets.md:193; self-hosting.md:545; agents/README.md:133; release-notes.md:29,36. `spec/cloud.openapi.yaml`: cloud.md:8 | Publish a rendered reference at `/docs/api/reference/` (Redoc/Scalar/Swagger static) and serve the YAML at `/docs/openapi.yaml`; same for Cloud. The docs header item "API reference" currently opens http-api.md, a 50-line overview. |
| **JSON Schemas** | document.schema.json 7×, inspection.schema.json 4×, check.schema.json 3×, template.schema.json 2×, flow.schema.json, fixtures (document-format.md:5,243,269; layout-report.md:5,7,125; errors.md:90; quickstart.md:100; agents/templates.md:100; typography.md:65; guides/charts.md:55). llms.txt links the same files on raw.githubusercontent | Copy `spec/*.schema.json` into the docs build (`/docs/schemas/…`) and link there; update llms.txt. |
| **SDK reference per language** | sdks/typescript/README 9×, wasm 10×, php 8×, go 7×, python 3×: sdks.md:8-11,23; beta.md:110,123; signing-library.md:36-39,96-98,145-147,171-173,231,487-489; guides/browser.md:26,43,51; migrate-to-pressjet.md:38; migrations/react-pdf.md:35; layout-report.md:164; self-hosting.md:614; capabilities.md:64 | Create `/docs/sdks/typescript/`, `/python/`, `/go/`, `/php/`, `/wasm/` (include the READMEs via snippet). Today the "SDKs" page's "Start here" column sends 4 of 6 rows to GitHub, and the react-pdf adapter + framework adapters are documented only in the GitHub WASM README. |
| **Changelog** | release-notes.md:5,29,36 → CHANGELOG.md (730 lines) on GitHub | Publish full changelog as `/docs/changelog/` (or include in release-notes). |
| **Examples** | signing-library.md:481,484 and signing-workflows.md:61 → examples/signing/{custom-ui,own-database}; html.md:267 → examples/forms/intake.html | Add example pages under docs/examples/ (signing own-database, custom UI, forms intake). |
| **Deploy manifests (Compose/K8s/Helm)** | self-hosting.md:30,31,32,528; guides/scaling.md:36; durable-jobs.md:13; cloud.md:942 | Keep source links but add a docs "Kubernetes and Helm" page; Helm chart README exists only on GitHub. |
| **Agent Skill / Claude Code plugin / MCP manifest** | agents/README.md:13,14,107; architecture.md:24; capabilities.md:44 | Add docs sections/pages for the skill and the plugin. |
| **VS Code extension** | sdks.md (tools/vscode/README.md) | Create docs page. |
| **Security policy / Contributing / License text** | security.md:27, self-hosting.md:297; index.md:28, mkdocs nav; licensing.md:7,8 | Acceptable as repo links; optional docs copies. |
| **Capability matrix evidence** | capabilities.md: 139 links, all `source`/`check` to GitHub, **none to the docs guide for that capability** | Add a "Guide" column (first link) to each row, generated from capabilities.json (add a `docs` field per feature; the JSON has none today). |

docs/comparison.md's 11 GitHub links are third-party upstream repos (keep).

---

## 2. Page inventory + crawler view

Shared chrome on 19 of 20 pages (not template-builder): header nav `Benchmarks · Use cases · Features · Signing · Playground · Docs · Blog` + `GitHub` + `Get started` (mobile menu swaps "Get started" for "Install beta"); footer tagline "A self-hosted engine that turns JSON and HTML into signed, accessible PDFs." and three columns (Product: Features, Signing, Benchmarks, Playground, Template builder · Developers: Get started, Install beta, Docs, HTML to PDF, GitHub · Learn: Use cases, Digital signatures, Blog, Sponsor).

**Exact product-description sentences a crawler gets from the home page:**
- title: "PressJet · Self-hosted PDF generation from JSON and HTML"
- meta description: "Generate invoices, contracts, labels and reports from JSON or HTML with PressJet, a self-hosted PDF engine. No headless browser, signing included, reproducible benchmarks."
- og:description: "A self-hosted PDF engine for invoices, contracts, labels and reports. Supports accessible PDF profiles and digital signatures."
- twitter:description: "Generate PDFs from JSON or HTML with a self-hosted engine."
- JSON-LD SoftwareApplication.description: "Generate PDFs from JSON or HTML with PressJet. Run the Rust engine locally or self-host the HTTP API. Explore reproducible benchmarks and install the SDKs." featureList: "PDF generation from JSON and HTML", "Local PDF export", "WebAssembly SDK for browsers and edge workers", "Self-hosted HTTP API", "Digital PDF signatures", "Ordered signatures from multiple recipients with signed evidence". operatingSystem "Linux, macOS"; no `offers`, no `license`, no `softwareHelp`, no `codeRepository`.
- eyebrow: "Self-hosted PDF engine · public beta"
- h1: "Generate PDFs from JSON and HTML, fast."
- lede: "Generate invoices, contracts, labels and reports without running a headless browser. Deploy the API on your infrastructure or try the engine in your browser."
- checks: "No headless browser / Runs on your servers / Signing included"
- features h2 + lede: "Everything the press can print." "Layout, signatures, standards and tooling in one engine. No plugins, no browser, nothing to bolt on."
- footer: "A self-hosted engine that turns JSON and HTML into signed, accessible PDFs."

None of these sentences contains: template, e-signature/electronic signature, envelope, SDK names, Rust (only in JSON-LD), CLI, MCP, merge/redact/forms, PDF/A, open source/licence, price.

**Static vs JS:** almost all marketing copy is in static HTML (good). JS-dependent content:
- home `#playground` section: editors/preview empty until JS+WASM (copy is static). Benchmark bars, agent race and task bars have static fallbacks.
- `/playground/`: example list `#examples` is `hidden` and filled from `assets/examples.json` by playground.js — the four bundled templates (Invoice, Dispatch slip, Project brief, Meeting agenda) are **invisible** to a fetcher. Static text is essentially "Playground." + button labels. No description paragraph.
- `/template-builder/`: no site header/footer, no explanatory copy; static text is control labels ("Pages", "Blocks", "Add block: Text, Image, Table, Header, Footer, Form field, Signature field, Container, Barcode", "Compare revisions"). A crawler learns nothing about what it is. No og:type/description/twitter tags.
- `/packet-builder/`, `/redact-pdf/`: one-sentence descriptions + control labels + limitation warnings; tools are JS/WASM.
- `/get-started/` and `/use-cases/`, `/blog/`: tab panels and filters use `hidden` attributes but all text is in HTML.
- blog posts: code samples inside `<template>` elements (2–5 per post; code tabs) — a fetcher that drops `<template>` loses alternate-language samples.
- `/benchmarks/`: all tables static.

**Per-page inventory** (title · description · canonical · OG/Twitter · JSON-LD · headings). Blog posts and beta.html use multi-line meta tags; their values are listed after the block.

```

######## web/benchmarks/index.html 40647 bytes
title: PressJet benchmarks · 7 PDF renderers, one invoice
description: PressJet against Gotenberg, Browserless, WeasyPrint, dompdf, react-pdf and jsPDF: median time, p95, CPU, memory and PDF size for the same invoice over HTTP.
robots: None
canonical: https://pressjet.dev/benchmarks/
  og:type: website
  og:title: PressJet benchmarks · 7 PDF renderers, one invoice
  og:description: PressJet against Gotenberg, Browserless, WeasyPrint, dompdf, react-pdf and jsPDF: median time, p95, CPU, memory and PDF size for the same invoice over HTTP.
  og:url: https://pressjet.dev/benchmarks/
  og:image: https://pressjet.dev/assets/pressjet-social-invoice-batch.jpg
  twitter:card: summary_large_image
  twitter:title: None
  twitter:description: None
    h1 @51 PDF rendering benchmarks.
    h2 @97 Faster, lighter, cheaper to run.
    h2 @147 Every number, in one table.
    h2 @209 More measurements.
    h3 @256 PressJet before and after
    h3 @294 PressJet and Forme on the same HTML invoice
    h3 @380 Move documents off Gotenberg
  scripts: ['../assets/common.js', '../assets/benchmarks.js']
  templates: 0  fetch-in-inline: 0  noscript: 0

######## web/beta.html 17958 bytes
title: Install Beta 9 · PressJet
description: None
robots: index, follow, max-image-preview:large
canonical: None
  og:type: website
  og:title: Install Beta 9 · PressJet
  og:description: None
  og:url: None
  og:image: None
  twitter:card: summary_large_image
  twitter:title: Install Beta 9 · PressJet
  twitter:description: None
    h1 @86 Install PressJet Beta 9.
    h2 @102 Print a PDF locally
    h2 @108 Install the SDK for your app
    h2 @139 Connect an MCP client
    h2 @163 Run the HTTP service
    h2 @196 Deploy the PDF API to Vercel
    h2 @235 Deploy the PDF API and signing demo
  scripts: ['assets/code.js', 'assets/common.js']
  templates: 0  fetch-in-inline: 0  noscript: 0

######## web/blog/accessible-invoice.html 16641 bytes
title: Give every invoice amount a column header · Pressjet Blog
description: None
robots: index, follow, max-image-preview:large
canonical: None
  og:type: article
  og:title: None
  og:description: None
  og:url: None
  og:image: None
  twitter:card: summary_large_image
  twitter:title: None
  twitter:description: None
  JSON-LD: {"@type": "BlogPosting", "url": "https://pressjet.dev/blog/accessible-invoice.html", "mainEntityOfPage": "https://pressjet.dev/blog/accessible-invoice.html", "headline": "Give every invoice amount a column header", "description": "Carry the meaning of an HTML table into a tagged PDF, then check the reading order.", "inLanguage": "en", "datePublished": "2026-11-28", "author": "…", "publisher": "…", "isPartOf": "…"}
    h1 @122 Give every invoice amount a column header
    h2 @149 Put structure into the markup
    h2 @271 Inspect a page break with a reader
  scripts: ['../assets/code.js', '../assets/common.js']
  templates: 5  fetch-in-inline: 0  noscript: 0

######## web/blog/export-pdf-in-node.html 18051 bytes
title: Put Export PDF inside a Node app · Pressjet Blog
description: None
robots: index, follow, max-image-preview:large
canonical: None
  og:type: article
  og:title: None
  og:description: None
  og:url: None
  og:image: None
  twitter:card: summary_large_image
  twitter:title: None
  twitter:description: None
  JSON-LD: {"@type": "BlogPosting", "url": "https://pressjet.dev/blog/export-pdf-in-node.html", "mainEntityOfPage": "https://pressjet.dev/blog/export-pdf-in-node.html", "headline": "Put Export PDF inside a Node app", "description": "Build a packing slip from application data and hand the resulting bytes to the user.", "inLanguage": "en", "datePublished": "2026-11-28", "author": "…", "publisher": "…", "isPartOf": "…"}
    h1 @122 Put Export PDF inside a Node app
    h2 @146 Build the slip where the order lives
    h2 @326 Wire the result to the download action
  scripts: ['../assets/code.js', '../assets/common.js']
  templates: 5  fetch-in-inline: 0  noscript: 0

######## web/blog/index.html 12243 bytes
title: Field notes · PressJet Blog
description: Six practical guides to exporting PDFs with PressJet: migrations, accessibility, performance, integrations and signing.
robots: index, follow, max-image-preview:large
canonical: https://pressjet.dev/blog/
  og:type: website
  og:title: Field notes · PressJet Blog
  og:description: Six practical guides to exporting PDFs with PressJet.
  og:url: https://pressjet.dev/blog/
  og:image: https://pressjet.dev/assets/pressjet-social-invoice-batch.jpg
  twitter:card: summary_large_image
  twitter:title: Field notes · PressJet Blog
  twitter:description: Six practical guides to exporting PDFs with PressJet.
    h1 @59 Real documents, real numbers.
    h2 @78 Sign the packet after the last merge
  scripts: []
  templates: 0  fetch-in-inline: 0  noscript: 0

######## web/blog/migrate-one-invoice.html 16001 bytes
title: Move one invoice off Gotenberg · Pressjet Blog
description: None
robots: index, follow, max-image-preview:large
canonical: None
  og:type: article
  og:title: None
  og:description: None
  og:url: None
  og:image: None
  twitter:card: summary_large_image
  twitter:title: None
  twitter:description: None
  JSON-LD: {"@type": "BlogPosting", "url": "https://pressjet.dev/blog/migrate-one-invoice.html", "mainEntityOfPage": "https://pressjet.dev/blog/migrate-one-invoice.html", "headline": "Move one invoice off Gotenberg", "description": "Keep the HTML, switch one export, and use a real invoice to decide when to move the rest.", "inLanguage": "en", "datePublished": "2026-11-28", "author": "…", "publisher": "…", "isPartOf": "…"}
    h1 @122 Move one invoice off Gotenberg
    h2 @146 Start with the HTML you already send
    h2 @260 Give both PDFs the same inspection
  scripts: ['../assets/code.js', '../assets/common.js']
  templates: 5  fetch-in-inline: 0  noscript: 0

######## web/blog/one-layout-two-hundred-labels.html 15325 bytes
title: One layout, 200 shipping labels · Pressjet Blog
description: None
robots: index, follow, max-image-preview:large
canonical: None
  og:type: article
  og:title: None
  og:description: None
  og:url: None
  og:image: None
  twitter:card: summary_large_image
  twitter:title: None
  twitter:description: None
  JSON-LD: {"@type": "BlogPosting", "url": "https://pressjet.dev/blog/one-layout-two-hundred-labels.html", "mainEntityOfPage": "https://pressjet.dev/blog/one-layout-two-hundred-labels.html", "headline": "One layout, 200 shipping labels", "description": "Let the model design a page once. Let the application supply the other 199 records.", "inLanguage": "en", "datePublished": "2026-11-28", "author": "…", "publisher": "…", "isPartOf": "…"}
    h1 @122 One layout, 200 shipping labels
    h2 @145 Give the model a field contract
    h2 @217 Choose the denominator before quoting a saving
  scripts: ['../assets/code.js', '../assets/common.js']
  templates: 2  fetch-in-inline: 0  noscript: 0

######## web/blog/price-a-print-job.html 14841 bytes
title: What does a 17-page invoice cost to print? · Pressjet Blog
description: None
robots: index, follow, max-image-preview:large
canonical: None
  og:type: article
  og:title: None
  og:description: None
  og:url: None
  og:image: None
  twitter:card: summary_large_image
  twitter:title: None
  twitter:description: None
  JSON-LD: {"@type": "BlogPosting", "url": "https://pressjet.dev/blog/price-a-print-job.html", "mainEntityOfPage": "https://pressjet.dev/blog/price-a-print-job.html", "headline": "What does a 17-page invoice cost to print?", "description": "Read wall time, CPU, memory and PDF size together before you choose a renderer.", "inLanguage": "en", "datePublished": "2026-11-28", "author": "…", "publisher": "…", "isPartOf": "…"}
    h1 @122 What does a 17-page invoice cost to print?
    h2 @148 Follow the request all the way back
    h2 @234 Match the test to the buying decision
  scripts: ['../assets/common.js']
  templates: 0  fetch-in-inline: 0  noscript: 0

######## web/blog/sign-the-final-packet.html 17060 bytes
title: Sign the packet after the last merge · Pressjet Blog
description: None
robots: index, follow, max-image-preview:large
canonical: None
  og:type: article
  og:title: None
  og:description: None
  og:url: None
  og:image: None
  twitter:card: summary_large_image
  twitter:title: None
  twitter:description: None
  JSON-LD: {"@type": "BlogPosting", "url": "https://pressjet.dev/blog/sign-the-final-packet.html", "mainEntityOfPage": "https://pressjet.dev/blog/sign-the-final-packet.html", "headline": "Sign the packet after the last merge", "description": "Assemble an invoice and its terms, apply a PAdES signature, and verify the file you deliver.", "inLanguage": "en", "datePublished": "2026-11-28", "author": "…", "publisher": "…", "isPartOf": "…"}
    h1 @122 Sign the packet after the last merge
    h2 @149 Make the final page order explicit
    h2 @285 Read two results from the verifier
  scripts: ['../assets/code.js', '../assets/common.js']
  templates: 4  fetch-in-inline: 0  noscript: 0

######## web/digital-signatures/index.html 11627 bytes
title: PDF Digital Signature API for PAdES · Pressjet
description: Digitally sign finished PDFs with PAdES B-B using the self-hosted Pressjet API and your PKCS#12 certificate. See an API example and learn how to verify the signed PDF.
robots: index, follow, max-image-preview:large
canonical: https://pressjet.dev/digital-signatures/
  og:type: website
  og:title: PDF Digital Signature API for PAdES · Pressjet
  og:description: Apply a PAdES B-B signature to a finished PDF with your PKCS#12 certificate and the self-hosted Pressjet API.
  og:url: https://pressjet.dev/digital-signatures/
  og:image: https://pressjet.dev/assets/features/signature.png
  twitter:card: summary
  twitter:title: PDF Digital Signature API for PAdES · Pressjet
  twitter:description: Apply a PAdES B-B signature to a finished PDF with your PKCS#12 certificate and the self-hosted Pressjet API.
  JSON-LD: {"@type": "BreadcrumbList", "itemListElement": "…"}
    h1 @66 Digitally sign PDFs with PAdES.
    h2 @88 Sign the finished PDF
    h3 @91 POST /v1/sign
    h3 @117 Verify the signature and certificate
    h2 @125 Collect ordered acceptances
  scripts: ['../assets/common.js']
  templates: 0  fetch-in-inline: 1  noscript: 0

######## web/features/index.html 20429 bytes
title: PressJet features · Layout, barcodes, signatures and PDF standards
description: Flexbox layout, print HTML, pagination, vector barcodes, page verification, PAdES signatures, PDF/A and PDF/UA, layout checks and an MCP server, in one engine.
robots: None
canonical: https://pressjet.dev/features/
  og:type: website
  og:title: PressJet features · Layout, barcodes, signatures and PDF standards
  og:description: Flexbox layout, print HTML, pagination, vector barcodes, page verification, PAdES signatures, PDF/A and PDF/UA, layout checks and an MCP server, in one engine.
  og:url: https://pressjet.dev/features/
  og:image: https://pressjet.dev/assets/pressjet-social-invoice-batch.jpg
  twitter:card: summary_large_image
  twitter:title: None
  twitter:description: None
    h1 @51 PDF generation, signing and validation.
    h2 @66 Layout and pages
    h2 @76 Marks and codes
    h2 @85 Trust and standards
    h2 @93 Quality checks
    h2 @101 Agents and editors
    h2 @111 Try rendering HTML or JSON.
  scripts: ['../assets/common.js']
  templates: 0  fetch-in-inline: 0  noscript: 0

######## web/get-started/index.html 17072 bytes
title: Get started with PressJet · Generate your first PDF
description: Run PressJet with Docker or the Linux binary, check that it is up, render your first invoice and install the SDK for Node, Python, Go, PHP or the browser.
robots: None
canonical: https://pressjet.dev/get-started/
  og:type: website
  og:title: Get started with PressJet · Generate your first PDF
  og:description: Run PressJet with Docker or the Linux binary, check that it is up, render your first invoice and install the SDK for Node, Python, Go, PHP or the browser.
  og:url: https://pressjet.dev/get-started/
  og:image: https://pressjet.dev/assets/pressjet-social-invoice-batch.jpg
  twitter:card: summary_large_image
  twitter:title: None
  twitter:description: None
    h1 @51 Generate your first PDF.
    h2 @82 Choose how to run PressJet.
    h2 @123 Check the API
    h2 @131 Render the sample invoice
    h2 @146 Connect your app
  scripts: []
  templates: 0  fetch-in-inline: 0  noscript: 0

######## web/html-to-pdf/index.html 10253 bytes
title: HTML to PDF Generator and API · Pressjet
description: Convert HTML and print CSS to PDF with the Pressjet CLI or self-hosted API. Set page sizes, repeat table headers and download a sample invoice.
robots: index, follow, max-image-preview:large
canonical: https://pressjet.dev/html-to-pdf/
  og:type: website
  og:title: HTML to PDF Generator and API · Pressjet
  og:description: Convert HTML and print CSS to PDF with the Pressjet CLI or self-hosted API.
  og:url: https://pressjet.dev/html-to-pdf/
  og:image: https://pressjet.dev/assets/invoice-html.png
  twitter:card: summary
  twitter:title: HTML to PDF Generator and API · Pressjet
  twitter:description: Convert HTML and print CSS to PDF with the Pressjet CLI or self-hosted API.
  JSON-LD: {"@type": "BreadcrumbList", "itemListElement": "…"}
    h1 @66 Convert HTML to PDF.
    h2 @81 Render through the HTML API
    h3 @84 POST /v1/html
    h3 @97 Render a local file
    h2 @105 Control the printed page
    h3 @108 Page sizes, breaks and tables
    h3 @113 Compare a real invoice
  scripts: ['../assets/common.js']
  templates: 0  fetch-in-inline: 0  noscript: 0

######## web/index.html 133200 bytes
title: PressJet · Self-hosted PDF generation from JSON and HTML
description: Generate invoices, contracts, labels and reports from JSON or HTML with PressJet, a self-hosted PDF engine. No headless browser, signing included, reproducible benchmarks.
robots: index, follow, max-image-preview:large
canonical: https://pressjet.dev/
  og:type: website
  og:title: PressJet · Generate PDFs from JSON and HTML, fast
  og:description: A self-hosted PDF engine for invoices, contracts, labels and reports. Supports accessible PDF profiles and digital signatures.
  og:url: https://pressjet.dev/
  og:image: https://pressjet.dev/assets/pressjet-social-invoice-batch.jpg
  twitter:card: summary_large_image
  twitter:title: PressJet · Generate PDFs from JSON and HTML, fast
  twitter:description: Generate PDFs from JSON or HTML with a self-hosted engine.
  JSON-LD: {"@type": "WebSite", "@id": "https://pressjet.dev/#website", "url": "https://pressjet.dev/", "name": "PressJet", "inLanguage": "en", "publisher": "…"}
  JSON-LD: {"@type": "Organization", "name": "PressJet", "url": "https://pressjet.dev/", "sameAs": "…", "@id": "https://pressjet.dev/#publisher", "logo": "https://pressjet.dev/pressjet-icon.svg"}
  JSON-LD: {"@type": "SoftwareApplication", "@id": "https://pressjet.dev/#software", "name": "PressJet", "url": "https://pressjet.dev/", "description": "Generate PDFs from JSON or HTML with PressJet. Run the Rust engine locally or self-host the HTTP API. Explore reproducible benchmarks and install the SDKs.", "applicationCategory": "DeveloperApplication", "operatingSystem": "Linux, macOS", "downloadUrl": "https://pressjet.dev/beta.html", "featureList": ["PDF generation from JSON and HTML", "Local PDF export", "WebAssembly SDK for browsers and edge workers", "Self-hosted HTTP API", "Digital PDF signatures", "Ordered signatures from multiple recipients with signed evidence"], "softwareVersion": "0.1.0-beta.9", "publisher": "…"}
    h1 @107 Generate PDFs from JSON and HTML, fast.
    h2 @166 Set up your coding agent.
    h2 @223 Faster, lighter, cheaper to run.
    h2 @300 Your data in. A finished PDF out.
    h2 @317 Everything the press can print.
    h3 @357 Signed today. Verifiable for decades.
    h3 @378 Every page break, explained.
    h3 @390 Locked before it leaves.
    h3 @407 Thirty-two signers. One order.
    h3 @429 Stamp the PDFs you already have.
    h3 @442 Your records never leave home.
    h3 @455 Keep your react-pdf code.
    h3 @472 Your PDF API, live in one click.
    h3 @485 Proof that holds up.
    h3 @511 Keys stay in your vault.
    h2 @537 What will you build?
    h2 @636 Know why it broke there.
    h2 @681 Signatures that outlive the certificate.
    h2 @717 Generate PDFs from an agent. Codex used 53% fewer output tokens in our four-task study.
    h2 @800 Bring your own invoice.
    h2 @864 Why teams switch.
    h3 @928 MEDIAN TIME
    h3 @941 PEAK MEMORY
    h3 @950 NEEDS CHROME RUNNING
    h3 @959 JSON TEMPLATES AND HTML
    h2 @985 Deploy in one click. Test it yourself.
    h2 @1094 Generate your first PDF.
  scripts: ['assets/common.js', 'assets/site.js']
  templates: 0  fetch-in-inline: 0  noscript: 0

######## web/packet-builder/index.html 10605 bytes
title: PDF packet builder · PressJet
description: Review and reorder PDF documents, then combine them into one PDF locally with PressJet.
robots: None
canonical: https://pressjet.dev/packet-builder/
  og:type: website
  og:title: PDF packet builder · PressJet
  og:description: Review and reorder PDF documents, then combine them into one PDF locally with PressJet.
  og:url: https://pressjet.dev/packet-builder/
  og:image: https://pressjet.dev/assets/pressjet-social-invoice-batch.jpg
  twitter:card: summary_large_image
  twitter:title: None
  twitter:description: None
    h1 @49 PDF packet builder.
    h2 @58 Documents
    h2 @76 Preview
    h2 @92 Organize pages
    h3 @116 Page preview
  scripts: ['../assets/common.js', 'packet.js']
  templates: 0  fetch-in-inline: 0  noscript: 0

######## web/playground/index.html 8803 bytes
title: PressJet playground · Render PDFs in your browser
description: Edit invoice HTML or try a JSON template for invoices, labels, briefs or agendas. Render a PDF with PressJet on your own device.
robots: None
canonical: https://pressjet.dev/playground/
  og:type: website
  og:title: PressJet playground · Render PDFs in your browser
  og:description: Edit invoice HTML or try a JSON template for invoices, labels, briefs or agendas. Render a PDF with PressJet on your own device.
  og:url: https://pressjet.dev/playground/
  og:image: https://pressjet.dev/assets/pressjet-social-invoice-batch.jpg
  twitter:card: summary_large_image
  twitter:title: None
  twitter:description: None
    h1 @42 Playground.
  scripts: ['../assets/playground.js']
  templates: 0  fetch-in-inline: 0  noscript: 0

######## web/redact-pdf/index.html 9303 bytes
title: Redact PDF · PressJet
description: Mark areas to redact, review the masked pages, and save a flattened copy locally with PressJet.
robots: None
canonical: https://pressjet.dev/redact-pdf/
  og:type: website
  og:title: Redact PDF · PressJet
  og:description: Mark areas to redact, review the masked pages, and save a flattened copy locally with PressJet.
  og:url: https://pressjet.dev/redact-pdf/
  og:image: https://pressjet.dev/assets/pressjet-social-invoice-batch.jpg
  twitter:card: summary_large_image
  twitter:title: None
  twitter:description: None
    h1 @50 Redact PDF.
    h2 @63 Source page
    h2 @78 Regions
  scripts: ['../assets/common.js', 'redact.js']
  templates: 0  fetch-in-inline: 0  noscript: 0

######## web/signing/index.html 15491 bytes
title: PressJet Sign · Self-hosted electronic signatures for PDFs
description: Send agreements to signers in order, seal the final PDF with your certificate and keep signed evidence, all on your own servers.
robots: None
canonical: https://pressjet.dev/signing/
  og:type: website
  og:title: PressJet Sign · Self-hosted electronic signatures for PDFs
  og:description: Send agreements to signers in order, seal the final PDF with your certificate and keep signed evidence, all on your own servers.
  og:url: https://pressjet.dev/signing/
  og:image: https://pressjet.dev/assets/pressjet-social-invoice-batch.jpg
  twitter:card: summary_large_image
  twitter:title: None
  twitter:description: None
    h1 @52 Sign it in ink.Seal it in math.
    h2 @100 The life of one agreement.
    h2 @114 Verify the signed agreement.
    h2 @141 Start an agreement from your app.
  scripts: ['../assets/common.js']
  templates: 0  fetch-in-inline: 0  noscript: 0

######## web/template-builder/index.html 8476 bytes
title: Template builder · PressJet
description: Build a reusable PDF template with PressJet and preview it in your browser.
robots: None
canonical: https://pressjet.dev/template-builder/
  og:type: None
  og:title: Template builder · PressJet
  og:description: None
  og:url: https://pressjet.dev/template-builder/
  og:image: https://pressjet.dev/assets/pressjet-social-invoice-batch.jpg
  twitter:card: None
  twitter:title: None
  twitter:description: None
    h1 @20 Template builder
    h2 @42 Pages
    h2 @48 Blocks
    h2 @61 PDF preview
    h2 @82 Document
    h2 @123 Compare revisions
    h3 @133 Kept revision
    h3 @134 Current revision
  scripts: ['editor.mjs']
  templates: 0  fetch-in-inline: 0  noscript: 0

######## web/use-cases/index.html 34133 bytes
title: PressJet use cases · Invoices, contracts, labels and accessible PDFs
description: What teams build with PressJet: invoices and statements, signed contracts, shipping labels with barcodes, accessible PDFs, printed HTML and PDF export in the browser.
robots: None
canonical: https://pressjet.dev/use-cases/
  og:type: website
  og:title: PressJet use cases · Invoices, contracts, labels and accessible PDFs
  og:description: What teams build with PressJet: invoices and statements, signed contracts, shipping labels with barcodes, accessible PDFs, printed HTML and PDF export in the browser.
  og:url: https://pressjet.dev/use-cases/
  og:image: https://pressjet.dev/assets/pressjet-social-invoice-batch.jpg
  twitter:card: summary_large_image
  twitter:title: None
  twitter:description: None
    h1 @51 PDFs for invoices, contracts and labels.
    h2 @98 Invoices and statements
    h2 @108 Contracts that get signed
    h2 @118 Labels, tickets and barcodes
    h2 @128 Accessible, archivable documents
    h2 @138 Print the HTML you already have
    h2 @148 PDF export inside your app
  scripts: []
  templates: 0  fetch-in-inline: 0  noscript: 0
```

Corrections to the block above for multi-line meta tags: `beta.html` description/og/twitter = "Download PressJet Beta 9 for Linux or macOS and install its TypeScript, Python, Go or PHP SDK.", canonical https://pressjet.dev/beta.html. Each blog post has description = og:description = twitter:description equal to its JSON-LD `description`, canonical = its URL, og:title "<post title> · Pressjet Blog", og:image the shared social image.

Inventory observations:
- JSON-LD exists only on home (WebSite/Organization/SoftwareApplication), blog posts (BlogPosting) and two landing pages (BreadcrumbList). `/features/`, `/signing/`, `/use-cases/`, `/benchmarks/`, `/get-started/` have none. No FAQPage, no Product/Offer, no HowTo anywhere.
- twitter:title/description missing on benchmarks, features, get-started, packet-builder, playground, redact-pdf, signing, template-builder, use-cases.
- Brand casing inconsistent: "Pressjet" in titles/body of digital-signatures, html-to-pdf, benchmarks body, all blog posts, docs h1s, llms.txt h1, README; "PressJet" elsewhere.
- `/digital-signatures/` meta + OG say "PAdES **B-B**" only (lines 8, 21, 26) although body says B-T/B-LT/B-LTA are available; the page never mentions KMS/HSM/PKCS#11 or validation routes beyond one sentence.
- `/signing/` h1 "Sign it in ink. Seal it in math." carries no keywords; title is good ("PressJet Sign · Self-hosted electronic signatures for PDFs").
- `/playground/` h1 "Playground."; `/blog/` h1 "Real documents, real numbers."
- Docs (mkdocs theme): `<title>` = "<page> · PressJet Docs"; meta description is `page.meta.description` else site_description — **0 of 92 md files set a description**, so every docs page has "Generate, inspect, process and sign PDFs with Pressjet."; canonical present; no OG/Twitter/JSON-LD; docs header brand links to docs home and there is **no link back to pressjet.dev** (features, signing, benchmarks, playground) from any docs page.
- No `web/404.html` for the marketing site.

---

## 3. Feature visibility

Legend: **Y** = named explicitly; **~** = only implied/one passing word; **–** = absent. "Docs link" = some marketing page links to the capability's docs page.

| Capability (catalog id / theme) | Home | /features/ | Other site page | Nav/footer | Site → docs link | llms.txt |
|---|---|---|---|---|---|---|
| native-layout: JSON, Flexbox, pagination | ~ ("lays it out") | Y | use-cases | – | document-format, guides/pagination | Y |
| html: print HTML + CSS | Y | Y | html-to-pdf, use-cases | footer "HTML to PDF" | docs/html | Y |
| typography (HarfRust, OpenType, bidi/RTL, hyphenation) | – | ~ "Set type with care" (fonts only) | – | – | **none** (docs/typography never linked) | Y |
| font-registration (custom fonts, fallback) | – | Y | html-to-pdf | – | guides/resources | – |
| **templates (versioned templates, data binding)** | ~ (word only) | **–** | use-cases ("Invoice guide"), blog post | – | docs/templates (1 link, use-cases), agents/templates (1 blog) | **–** (only "templates" inside the agents line) |
| **Template registry / stored templates `/v1/templates/{id}/render`** | – | – | – | – | none | – |
| **Template gallery / bundled examples (invoice, statement, labels, dispatch, brief, agenda)** | – | – | playground (JS only) | – | docs/examples/shipping-labels only; gallery index never linked | – |
| **Visual template builder** | – | – | template-builder (JS shell) | footer | docs/guides/visual-templates never linked | – |
| inspection (boxes, fonts, page-break reasons) | Y (section) | Y | – | – | layout-report | Y |
| layout check `/v1/check` | Y | Y | – | – | api/check | Y |
| vector: SVG | Y (one line) | – | – | – | none | – |
| vector barcodes (QR, PDF417, Data Matrix, Code 128) | Y | Y | use-cases | – | verification#barcodes | – |
| charts (bar/line/area/pie/donut/scatter) | **–** | **–** | – | – | none | – |
| merge | ~ (MCP tool list) | ~ (MCP tool list) | packet-builder | – | none to api/operations | – |
| page ops (reorder/rotate/split/extract/insert) | – | – | packet-builder | – | none | – |
| overlay / stamps | Y | – (wrong anchor) | – | – | none | – |
| watermark | ~ | Y (fixed node) | – | – | document-format#styles | – |
| rasterize / PNG preview | – | ~ ("preview") | – | – | none (api/render never linked) | – |
| forms: AcroForm create/fill/flatten | Y (use-case card) | – | template-builder label | – | none | – |
| redaction | Y (one line) | – | redact-pdf | – | guides/redaction | – |
| profiles: PDF/A-2b/3b/4/4f, PDF/UA-1/2 | Y (UA-2, A-4) | Y (A-2b, UA-1) | use-cases | – | guides/pdf-profiles; docs/standards never linked | Y |
| Factur-X / ZUGFeRD | Y (one line; ZUGFeRD never) | – | – | – | none | – |
| verification-codes (signed per-page codes, /v1/verify) | – | Y | – | – | verification | – |
| sign-basic PAdES B-B | Y | Y | digital-signatures | footer | pdf-signatures | Y |
| sign-advanced B-T/B-LT/B-LTA, RFC 3161, validation | Y (section) | ~ ("B-B to B-LTA" tag) | digital-signatures (1 sentence) | – | pdf-signatures | ~ ("PAdES, trust") |
| external-signing: PKCS#11/HSM, AWS KMS, Azure Key Vault, GCP KMS | Y | – | – | – | pdf-signatures (top) | – |
| encrypt AES-256 | Y | – | digital-signatures (1 sentence) | – | pdf-signatures (no #encrypt) | Y |
| native-approvals (sequential certificate approvals) | – | – | – | – | none | – |
| signing-pilot: envelopes, up to 32 signers, sequential/parallel stages, sender+signer pages, SMTP invitations, decline/revoke | Y (32 signers, order) | ~ ("PressJet Sign") | signing, digital-signatures, beta, use-cases | header "Signing" | signing, signing-pages, signing-api | ~ |
| signing-stateless: storage-neutral agreements, own DB, drawn signatures, void/expire | Y (tile + bullet) | – | **not on /signing/** | – | signing-library (home only) | – |
| DB recipes PostgreSQL / MySQL / MongoDB / SQLite | Y (PG/MySQL/Mongo) | – | – | – | signing-library | – |
| signed-evidence (CMS .p7m, receipts, event chain, independent verifier) | – | – | signing, use-cases | – | signing-api#acceptance-receipts… | ~ |
| **PressJet Cloud** (workspaces, envelope templates, CSV bulk send, workflows, public forms, embedded signing, reports, members/permissions, billing, individual certificate signatures, timestamped seals, retention, public verification) | **–** | **–** | **–** | – | **none** | **–** |
| durable-jobs + signed webhooks, batches | Y (one line) | – | – | – | durable-jobs | – |
| saved-documents | – | – | – | – | none | – |
| tenancy / quotas / usage | – | – | – | – | none | – |
| render-tickets (browser-safe tokens) | – | – | – | – | none | – |
| API keys with scoped permissions | – | – | beta (keys only) | – | none | – |
| flow-drawing (fixed-page flow, append) | – | – | – | – | none | – |
| outlines/bookmarks/metadata/attachments | – | – | – | – | none | – |
| WASM / browser | Y | – | use-cases, get-started, beta, playground | – | guides/browser | Y |
| edge workers | – (JSON-LD only) | – | get-started tab, beta | – | – | Y |
| wasm-frameworks React/Preact/Vue/Svelte | – | – | use-cases (1 sentence), get-started tab label, beta | – | guides/browser | – |
| react-pdf adapter | Y | – | – | – | none (links to playground; migrations/react-pdf never linked) | – |
| SDK Node/TS, Python, Go, PHP | ~ (one card line) | – | get-started, beta | – | docs/sdks (1 link) | ~ ("Language clients") |
| SDK Rust (in-process crate) | **–** | – | – | – | none (guides/rust never linked) | ~ |
| CLI | ~ (commands shown) | – | html-to-pdf, beta | – | docs/beta | Y |
| mcp + Agent Skill + Claude Code plugin | Y | Y | beta | – | docs/agents | Y |
| VS Code preview extension | ~ | Y | – | – | GitHub only | – |
| Self-hosting Docker | Y | – | get-started, beta | – | self-hosting | – (!) |
| Kubernetes / Helm | **–** | – | – | – | none | – |
| Vercel one-click | Y (large section) | – | beta, get-started | – | self-hosting#deploy-to-vercel | – |
| Prometheus metrics, security model, isolation, scaling, server config, troubleshooting | – | – | beta (one clause) | – | none | Architecture only |
| Migration guides (Puppeteer/Playwright, Gotenberg, WeasyPrint, wkhtmltopdf, Dompdf, react-pdf, Forme) | ~ ("Move off wkhtmltopdf or Puppeteer") | – | blog post, html-to-pdf | – | **none** | – |
| Comparison vs alternatives (docs/comparison incl. DocuSign, SignuDoc, Forme, DocRaptor) | Y (benchmark table only) | – | benchmarks | – | **none** | – |
| Benchmarks | Y | – | benchmarks | header | – (docs/performance never linked) | Y |
| HTTP API reference / OpenAPI / error codes | – | endpoints named | signing ("All signing endpoints") | – | none to http-api, api/render, api/operations, errors | raw GitHub YAML |
| Licensing (FSL-1.1-ALv2 → Apache-2.0 after 2 years; SDKs Apache-2.0) | **–** | – | – | – | none | – |
| Pricing | ~ ("$0.00 per PDF", "No fee per document") | – | – | – | – | – |
| Release notes / changelog | GitHub link | GitHub link | beta: GitHub link | – | none | Y |
| Capability matrix / catalog JSON | – | – | – | – | none | Y |

**Exists in catalog/docs but invisible on the site (no explicit mention on any marketing page):** PressJet Cloud (all of it); stored-template API / template registry; template gallery; charts; typography engine (shaping, bidi/RTL, hyphenation, OpenType features); Rust SDK; Kubernetes/Helm; tenancy/quotas/usage; render tickets; saved documents; scoped API keys; flow drawing; sequential certificate approvals; rasterize route; page verification outside /features/; ZUGFeRD; outlines/bookmarks/attachments; licensing; migration guides; comparison page; capability matrix; API reference; error codes; parallel signing stages; decline/revoke/expire/void; drawn signatures; signing SDK methods in 5 languages; independent evidence verifier; SQLite example.

**Only implicit / one line (easy for a summarizer to miss):** templates as a concept; forms; redaction; overlay; merge & page ops (only inside the tools under /playground/); Factur-X; SVG; durable jobs/webhooks; SDK list; framework adapters; react-pdf adapter; KMS/HSM providers (home only); own-database signing (home only, not on /signing/).

**/features/ is the weakest page relative to its role.** Its 16 cards cover layout, HTML, pagination, fonts, watermark, barcodes, verification codes, PAdES sign, PDF/A+UA, check, layout report, MCP, Claude plugin, VS Code. Missing: templates, template builder, e-sign workflow, own-DB signing, KMS/HSM, validation, encryption, forms, redaction, merge/page ops, overlay API, rasterize, Factur-X, charts, typography, SVG, WASM + framework adapters, react-pdf adapter, SDKs, CLI, durable jobs/webhooks, tenancy, render tickets, self-hosting/K8s. Home's "See every feature with its guide →" (index.html:~530) promises exactly what the page does not deliver.

Raw keyword counts per page (regex; contains false positives such as "Tickets", "workspace", "usage") are in `work/matrix.txt` next to this file.

---

## 4. Navigation / IA

**Header:** Benchmarks · Use cases · Features · Signing · Playground · Docs · Blog · [GitHub] · [Get started]. No Templates, Pricing/Licensing, Compare, Changelog, Cloud, SDKs.
**Footer:** see §2. Only place Template builder, HTML to PDF, Digital signatures, Install beta (desktop) appear.

How a visitor gets from home to:
| Goal | Path today | Verdict |
|---|---|---|
| Docs | header "Docs" → /docs/ | OK. But docs has no way back to the site (brand → docs home). |
| Changelog | hero "Changelog →" → **GitHub** CHANGELOG.md (index.html:102; also features:46, beta.html:81 "Release notes →") | Wrong target; /docs/release-notes/ exists and is not linked from any site page. |
| API reference | none from site. Docs → header "API reference" → http-api overview → OpenAPI on **GitHub** | Dead end for a rendered reference. |
| Templates | none in nav. Footer "Template builder" (tool with no copy). use-cases → "Invoice guide →" docs/templates | Effectively hidden. Docs has a "Templates" sidebar group (6 pages) that the site never points to. |
| Signing | header "Signing" → /signing/ (pilot framing) → docs/signing (pilot). Home also has PAdES section → /signing/ | Reachable, but lands on the weakest framing; overview /docs/signing-workflows/, own-DB library (from /signing/) and Cloud unreachable. |
| Comparison vs alternatives | home "Why teams switch" table (generic categories) → /benchmarks/. docs/comparison (names Forme, Gotenberg, react-pdf, WeasyPrint, Puppeteer, Browserless, Dompdf, jsPDF, DocRaptor, SignuDoc, Docusign) not linked | No "PressJet vs X" pages; migration guides (8) not linked from site. |
| Pricing / licensing | none. Only "$0.00 per PDF", "No fee per document", "Free on Vercel Hobby" in the deploy section | No pricing page, no licence statement anywhere on the site; docs/licensing (FSL-1.1-ALv2 + Apache-2.0) unlinked. A reader cannot tell if it is open source, free, or commercial. |
| Cloud | none | Not mentioned on the site at all; docs/cloud titled "PressJet Cloud development API". |

**Dead ends / weakly linked pages**
- `/template-builder/`: no header nav, no footer, 4 anchors total (skip, logo, 2 empty download hrefs). No link to docs/guides/visual-templates or templates docs.
- `/packet-builder/`, `/redact-pdf/`: linked only from /playground/ and each other (2 inbound pages each); not in nav/footer; no links to docs/pdf-operations or api/operations (redact links guides/redaction: no — only home does).
- `/digital-signatures/`, `/html-to-pdf/`: footer + 1–2 body links.
- `get-started.md`, `llms.txt`: linked from home only; not in footer.
- `/docs/` → site: none.
- `/signing/` → never mentions/link own-database library, Cloud, PAdES levels, KMS.

**Sitemap:** `web/sitemap.xml` lists all 20 HTML pages (check-site.py enforces canonical == sitemap). Not listed: `get-started.md`, `llms.txt` (fine). No `<lastmod>`. Docs have their own `/docs/sitemap.xml` (both in robots.txt).

**Docs nav pages never linked from any marketing page (41):** quickstart, run-modes, capabilities, rendering, typography, standards, guides/charts, examples/ (gallery), examples/statement, guides/visual-templates, comparison, migrate-to-pressjet, migrations/{chromium, gotenberg, weasyprint, wkhtmltopdf, dompdf, react-pdf, forme, verify}, signing-workflows, cloud, cloud-validation, pdf-operations, http-api, api/render, api/operations, guides/rust, guides/render-tickets, architecture, security, performance, guides/server-configuration, guides/troubleshooting, guides/scaling, guides/tenancy, errors, compatibility, release-notes, licensing, documentation-audit.
Docs pages that *are* linked: /docs/ (19 pages), agents, agents/templates, api/check, beta, document-format, durable-jobs, examples/shipping-labels, guides/{browser,pagination,pdf-profiles,redaction,resources}, html, layout-report, pdf-signatures, sdks, self-hosting, signing, signing-api, signing-library, signing-pages, templates, verification.

**llms.txt:** root `llms.txt` is the only source; `web/llms.txt` is git-ignored and created at deploy by `cp llms.txt web/llms.txt` (pages.yml), so `/llms.txt` is deployed and identical by construction. Content: 19 pressjet.dev URLs + 6 raw.githubusercontent URLs (SKILL.md, 4 schemas, OpenAPI). Missing: quickstart, install (docs/beta), templates + gallery + template builder, HTTP API + api/*, errors, signing-library, signing-pages, signing-api, native signing, Cloud, comparison, migrate + 8 migration guides, self-hosting, durable jobs, tenancy, render tickets, security, browser/edge guide, Rust guide, pdf-profiles, redaction, verification/barcodes, charts, pagination, fonts, licensing, compatibility; and all site pages (/features/, /signing/, /use-cases/, /benchmarks/, /playground/, /template-builder/). The summary blockquote is good ("…integrating electronic agreements and certificate-based digital signatures") but there is no feature list. **No llms-full.txt.** check-site.py only verifies that llms.txt links resolve, not coverage.

**Absent page types:** FAQ (none on site or docs), "PressJet vs X" pages (none), pricing page (none), licensing on site (none), templates landing page (none), SDK landing page (none), Cloud page (none), site 404 (none).

`scripts/check-site.py` has no rule against GitHub links where a docs page exists; adding an allowlist (repo root, releases, issues, sponsors, vercel clone) would keep this from regressing.

---

## 5. Tone: underselling, hedging, vagueness

**Hedging that reads as "not really there"**
- signing/index.html:51 — eyebrow "PressJet Sign · pilot".
- signing/index.html:59 — "The demo uses temporary storage. Use sample data and download the files you want to keep." (under the main hero CTA; the persistent PostgreSQL and own-database modes are not mentioned on the page).
- digital-signatures/index.html:126 — "The local signing pilot sends an agreement to up to 32 signers in order … Build it from source with PostgreSQL and a signing worker." and :129 "Read the pilot setup".
- beta.html:178-179 — "The multi-signer pilot runs from source with its own local database and signing worker."
- beta.html:160 — "For browser and edge apps, build @pressjet/wasm from source" (contradicts the published WASM tarball linked 30 lines above).
- beta.html:239-243 — "creates a temporary database and a test signing certificate automatically. Temporary data. Use sample documents."; index.html:1078 "Demo data clears on restart."
- index.html:106 — "Self-hosted PDF engine · public beta"; "VOL. 1 · BETA 9"; "New in beta 9".
- get-started/index.html:193 — "Set up signing: Add PostgreSQL and mail to send agreements." (signing reduced to an add-on).
- digital-signatures meta/OG (lines 8, 21, 26) — "PAdES B-B" only.
- features/index.html:87 — whole e-sign product is a subordinate clause: "…or send it to people with PressJet Sign."; :88 "PDF/A-2b, PDF/UA-1 or both" (home claims UA-2, A-4, Factur-X).
- beta.html:286 — "Four SDKs" (there are six surfaces: TS, Python, Go, PHP, Rust, WASM).
- Docs titles/badges an AI will quote: docs/signing.md "# Local native signing pilot" (badge: Pilot; "Use synthetic contracts and a test certificate"), docs/durable-jobs.md "# Durable render API pilot" (badge: Pilot), docs/cloud.md "# PressJet Cloud development API", catalog name "Stateful signing pilot and signer UI", docs/index card "Choose the PostgreSQL pilot or your own storage", docs/comparison.md "Pressjet's PostgreSQL signing pilot includes sender and recipient screens… A managed platform or packaged signing application handles more of that workflow." (this paragraph, next to the Docusign row and with no mention of Cloud, practically states the conclusion the AI reached). "pilot" appears in 22 public docs pages; "subset" in 13. docs/standards.md opens with "No formal product certification or independent security assessment was found".
- docs/sdks.md: "On main, the Rust, TypeScript, Python, Go and PHP SDKs can also run multi-signer agreements" — "on main" implies unreleased, while signing-library.md says Beta 9.

**Vague copy that never names the capability**
- h1 "Sign it in ink. Seal it in math." (/signing/); "Everything the press can print." + "Layout, signatures, standards and tooling in one engine. No plugins, no browser, nothing to bolt on."; "One engine, no plugins" (/features/ — "no plugins" can be read as "no integrations/adapters"); "Proof that holds up."; "Locked before it leaves."; "Your records never leave home."; "Gone means gone."; "And plenty more"; "Signing included"; "Your data in. A finished PDF out."; "What will you build?"; h1 "Playground."; blog h1 "Real documents, real numbers."; step 4 "Signed and sealed … OPTIONAL".
- "Why teams switch" compares against anonymous categories ("Headless browser", "PDF libraries") on four rows (time, memory, Chrome, input) — none of the differentiators (templates, signing, standards, SDKs, MCP) are rows.
- The term used for the e-sign product varies: "PressJet Sign", "signing pilot", "native signing", "electronic signing workflows", "storage-neutral signing", "signing library", "PressJet Cloud", "ordered acceptances", "envelopes", "agreements" — no page defines them or says "like DocuSign, self-hosted".
- "Templates" likewise: "JSON templates", "native template", "versioned templates", "registry template", "envelope template", "workspace templates", "template builder" with no page tying them together.

---

## 6. Prioritized fixes (derived from the above)

1. Repoint the 3 "Changelog/Release notes" links (index.html:102, features/index.html:46, beta.html:81) to `/docs/release-notes/`; publish the full changelog in docs.
2. Rewrite home `<title>`/description/OG/JSON-LD `featureList` to name: templates, e-signature workflows (envelopes, up to 32 signers, audit evidence), PAdES B-B–B-LTA, PDF/A + PDF/UA + Factur-X, merge/redact/forms/encrypt, SDKs (TS, Python, Go, PHP, Rust), WASM + React/Vue/Svelte/Preact, MCP, Docker/K8s/Vercel, licence.
3. Add a Templates section/page (templates + data, stored-template API, gallery, visual builder) and a nav entry; give `/template-builder/` real copy, header and footer.
4. Rebuild `/signing/` around the three modes (built-in service with sender/signer pages; own database via SDK with PG/MySQL/MongoDB recipes; Cloud workspace features) and drop "pilot" from the eyebrow; link /docs/signing-workflows/, signing-library, cloud.
5. Expand `/features/` to cover every catalog row with a docs link (fix the 6 wrong anchors in §1b); ideally generate it from capabilities.json (add a `docs` URL per feature, also used for a Guide column in docs/capabilities.md).
6. Add Integrations/SDKs block (languages, frameworks, databases, key providers, agents) on home and /features/.
7. Add pages: FAQ (with FAQPage JSON-LD), Pricing/Licensing, Compare (link docs/comparison + migration guides; consider "PressJet vs Gotenberg/Puppeteer/DocuSign").
8. Docs: per-page meta descriptions, link back to site, rendered OpenAPI + hosted schemas, per-SDK pages, changelog page, VS Code/plugin pages; retitle "pilot"/"development API" pages.
9. llms.txt: full index of docs + site pages with a capability list; add llms-full.txt; correct "Every guide and schema" claim; host schemas on pressjet.dev.
10. Add a check in scripts/check-site.py: GitHub hrefs only from an allowlist; llms.txt must cover every mkdocs nav page.
