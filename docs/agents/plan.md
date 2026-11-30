# Pressjet for AI agents: plan

The initial 16-session study established a baseline for the agent workflow. The follow-up
compares the default and Pressjet configurations across 72 sessions. Beta 2 ships the native CLI
through npm and PyPI, with clean installs verified on both supported Linux architectures. The
TypeScript SDK includes local templates with data and bounded expansion.
[Agent benchmark](../../reports/pdf-agent-benchmark.md) · [Template authoring and scaling](../../reports/pdf-generation-tokens.md)

## Goal

An AI agent should reach a correct PDF in fewer rounds and fewer tokens with Pressjet than by
writing and running a program (ReportLab, HTML with a browser, Typst). "Correct" is measured, not
claimed: every number published about this comes from the harness in
[bench/agents](../../bench/agents/README.md), with its raw runs committed.

Non-goals for now: a hosted service, payments, framework wrappers, streaming render.

## What the product is for an agent

The engine is fast, but a turn of an agent is dominated by token generation and by rounds of
trial and error. The parts that reduce those are:

1. **One command that renders and reports.** `pressjet render doc.json -o out.pdf` writes the PDF
   and prints what is wrong with it. No server, no network, no code written by the model.
2. **A layout report as data.** Defects a model cannot see without looking at the page (missing
   glyphs, content outside the page, words broken by a narrow column, a nearly empty last page)
   come back as short diagnostics with the place in the document and a stated fix.
3. **Refusals that teach.** Every unknown key is reported at once, with the nearest valid key or
   the supported way to get the same effect.
4. **A guide that fits in a context window.** One file teaches the format; the binary prints it
   (`pressjet guide`) and the Agent Skill carries it.

## Decisions

| # | Decision | Why |
| --- | --- | --- |
| D1 | The agent channel is the command line plus an Agent Skill; MCP comes second. | Skills run where the demand is (the agent's sandbox). PDF-generation MCP servers show almost no use. |
| D2 | The report is data first, pixels second. | A diagnostic is one line of text naming the node to change; a page preview is an image. Previews stay available at a chosen scale and page set. |
| D3 | The report format is specified apart from the engine ([spec/check.schema.json](../../spec/check.schema.json)). | It is the part other renderers could implement; see "Open specification" below. |
| D4 | `check` answers 200 with a report for a document that cannot be rendered. | The refusal is the report. Only a malformed request (not JSON, wrong version) is an HTTP error. |
| D5 | Diagnostics never repeat document text. | Same rule as error details: structure and code points only, so reports are safe to log. |
| D6 | No diagnostic is a guess about taste. | Each code has a geometric or font-coverage definition in [layout-report.md](../layout-report.md). Aesthetic review stays with the preview image. |
| D7 | The authoring format stays the JSON tree until the benchmark says otherwise. | The research found no measurement comparing formats for document layout. Phase 1 ends with that measurement. |
| D8 | Benchmark arms differ only in the skill and the binary. | Same model, prompt, task files, machine and preinstalled PDF libraries. |

## What the first run changed in this plan

The run of 2026-11-28 ([results](../../bench/agents/results/2026-11-28/README.md)) had one
repetition per cell, so it indicates and does not prove.

- Current models produce a correct PDF with ReportLab on all four tasks. The claim "Pressjet makes
  agents correct" is not supported; the supported claim is narrower: about 28% fewer output tokens
  and less time, with the same correctness.
- Every Pressjet run wrote a script that builds the JSON tree. For documents built from data the
  agent still writes code; the gain is that the code describes a layout instead of drawing one.
  Templates with data (phase 3), with loops in the format, would remove the script and are now
  the item with the largest expected effect on tokens.
- The authoring format gate: 5 of 8 Pressjet runs rendered on the first try and the other 3 were
  refused once and rendered on the second. The refusals were two mistakes: `marginVertical` (which
  the format lacks although it has `paddingVertical`) and `fixed` written inside `style`. Both
  point at the format, not at the model: add `marginVertical` and `marginHorizontal` to the
  specification, and the report now says where `fixed` belongs. The JSON tree stays; no new markup
  is needed on this evidence.
- The pilot found a real engine trap (inherited `lineHeight`), fixed the same day. More runs on
  more kinds of documents are the cheapest way to find the next one.
- Next measurements: 5 repetitions per cell, a task with a chart or an image, a task edited
  after the first render (where the report should matter most), and weaker or cheaper models,
  where correctness may separate the arms.

## Phases

### Phase 0: measure (first run done)

- Harness that runs an agent headless on a task in a fresh workspace and records tokens, turns,
  tool calls, wall time and the produced file.
- Checks of the produced PDF that do not use Pressjet (poppler only), so the comparison is not
  judged by its own contestant.
- Exit: a results table for Claude Code and Codex, with and without Pressjet, in the README.

### Phase 1: the sandbox channel

| Item | Where | State |
| --- | --- | --- |
| Layout report in the engine | `crates/pressjet-engine/src/layout/check.rs` | done |
| `pressjet check`, report on `render`, `--png`, `pressjet guide` | `crates/pressjet-server/src/main.rs` | done |
| `POST /v1/check` | server, `spec/openapi.yaml` | done |
| Report schema and conformance fixture | `spec/check.schema.json`, `spec/fixtures/` | done |
| Agent Skill | `skills/pressjet-pdf/` | done |
| Agent docs | `docs/agents/`, `llms.txt` | done |
| `check()` in the four SDKs | `sdks/*` | done |
| GitHub Releases binaries for Linux x86-64 and ARM64 | release workflow | available since Beta 1 |
| Binary on npm and PyPI | [Installation guide](../beta.md#choose-an-sdk) | published, with clean installs verified on Linux x86-64 and ARM64 |
| A symbol fallback font (arrows, check marks, technical symbols) | `crates/pressjet-engine/fonts` | done: DejaVu Sans |

Exit: an agent with only the binary and the skill produces and corrects a PDF with no server and
no network. Then the **authoring format gate**: if first-pass validity of the JSON tree in the
benchmark is below that of the baselines by more than the run-to-run spread, evaluate (a) semantic
nodes (`table`, `heading`, `keyValue`) and (b) a text markup that parses to the same tree. If it is
not, keep the tree and publish provider-safe schema profiles for structured outputs only.

### Phase 2: MCP in the binary

- Implemented in source: [`pressjet mcp` over stdio](README.md#connect-an-mcp-client-over-stdio),
  with the 2026-07-28 stateless revision and the 2025-11-25 handshake.
- Implemented in source: [`POST /mcp` over Streamable HTTP](README.md#connect-an-mcp-client-over-http)
  on the existing server, with scoped artifact links and authenticated downloads.
- Tools, one operation each, with `title` and `readOnlyHint` or `destructiveHint`:
  `check_document` (read), `render_document` (write), `preview_pages` (writes local PNGs over stdio), `merge_pdfs`
  (write), `sign_pdf` (write), `authoring_guide` (read).
- Results are small `structuredContent` plus a `resource_link` (HTTP) or a file path (stdio). No
  base64 PDF in a tool result: clients cut results at about 25,000 tokens.
- Beta 4 is published on npm and PyPI. Clean installs on Linux x86-64 and ARM64 passed both
  transport checks with both MCP revisions.
  [Registry verification](https://github.com/tonysantana1492/pressjet/actions/runs/46321908666)
- List Pressjet in the official MCP Registry. Package the local integration for Codex,
  Claude Code and Gemini CLI. For Codex, document the stdio setup and evaluate a desktop plugin
  that bundles the Pressjet Agent Skill and MCP configuration. Verify tool discovery and
  multipage invoice rendering in each client.
  [Codex MCP setup](https://learn.chatgpt.com/docs/extend/mcp?surface=cli)
- Evaluate public listings for a hosted integration in phase 4, alongside production remote MCP.

### Phase 3: reuse

- Local templates with data and bounded expansion are available through the TypeScript SDK and
  `pressjet-template`. Beta 3 also provides `pressjet template check` and
  `pressjet template render` for the same v1 files.
  [Authoring contract and examples](templates.md)
- Hosted templates stored by content digest and rendered with data (`template` + `data`), so a repeated
  document spends no layout tokens. The agent designs the template once and proves it with the
  layout report.
- JSON Patch editing for the remote MCP channel only. In the sandbox the document is a file the
  agent edits with its own tools.
- Optional: the source document embedded in the PDF as an attachment, with an extract operation.
  Off by default; extracted content is data, never instructions.

### Phase 4: hosted

Remote MCP with OAuth (Client ID Metadata Documents first), agent-scoped keys with budgets,
`pressjet login`, directory submissions.

## Open specification

The ambition is a format other tools can implement, not only a Pressjet feature. It becomes a
standard by use, so it is offered after the numbers exist, in the same article that publishes them.

What is specified, apart from the engine and under Apache-2.0:

- **The document format** ([spec/document.schema.json](../../spec/document.schema.json)), already
  public with a conformance fixture every SDK rebuilds.
- **The layout report** ([spec/check.schema.json](../../spec/check.schema.json)): diagnostic codes
  with geometric definitions, severity, place as a JSON Pointer, and a stated fix. This is the
  original part: no public vocabulary exists for "what went wrong on this page".

What it still needs before it is proposed as a standard:

1. A name and repository separate from Pressjet, with Pressjet as the reference implementation.
2. A second implementation of the report. The cheapest is an adapter that reads the same document
   format and lays it out with react-pdf.
3. Conformance fixtures for every diagnostic code: a document, and the report it must produce.
4. Schema profiles that work in strict structured-output mode of each provider. Anthropic refuses
   recursive schemas, OpenAI caps nesting at 10 levels, and Gemini compiles to a state machine
   with unpublished limits, so one canonical schema does not pass all three unchanged.

## Risks

| Risk | Signal | Response |
| --- | --- | --- |
| Models write the nested tree badly on the first pass. | First-pass validity in the benchmark. | The format gate at the end of phase 1. |
| The baseline wins on simple documents. | Tokens and rounds per task. | Publish it. Position on documents with pagination, tables and repeated headers. |
| The agent ignores the skill. | Skill adoption rate per run (did it call `pressjet`). | Sharper skill description; measure again. |
| Glyph coverage is narrower than a system font. | `missing_glyph` rate on the multilingual task. | The fallback font item in phase 1; custom fonts on the roadmap. |
| A vendor-run benchmark is not believed. | Reactions to the article. | Open harness, raw transcripts and PDFs committed, checks that do not use Pressjet. |
