# PressJet for AI agents

An agent that can run a command can make a PDF with PressJet: it writes the document as JSON,
runs the native CLI, and reads diagnostics it can use for a targeted correction. The
[document schema](../../spec/document.schema.json) constrains the tree and helps a model emit
structured output. The [layout checker](../layout-report.md) measures the same layout the renderer
uses and reports where an edit is needed, down to a JSON Pointer. Layout and rendering can run
offline with supplied resources.

## Choose an agent interface

Install the [published CLI, npm or Python package](../beta.md). Claude Code and Codex can load
the [Agent Skill](../../skills/README.md) from a project. The repository includes a
[Claude Code plugin](../../plugins/claude-code) and an [MCP Registry manifest](../../server.json).
Agents that support MCP can discover tools, render PDFs on demand, merge and preview them,
or use an authorized signing tool. Use the CLI for path-scoped local iteration and Streamable
HTTP when the deployment owns authentication and artifacts.

## Install a project skill

Install the skill from GitHub. On Linux or macOS (x64 or arm64) with Node.js 22+,
an agent with shell access can fetch the CLI on first use. It checks for an existing
installation first and asks before downloading a specific release into the npm cache.

```sh
npx skills add tonysantana1492/pressjet --skill pressjet-pdf
```

For npm builds with `dist/skills/pressjet-pdf`, run
`npx skills sync --include 'pressjet#pressjet-pdf'` instead. Run the local CLI with
`./node_modules/.bin/pressjet`. GitHub installs take precedence over npm sync.
See [installation and updates](../../skills/README.md) for agent selection and offline use.

Ask the agent to render the bundled invoice and confirm the 24 rows and $600.00 total.
The examples live in the skill's `assets/` directory. Copy them into the workspace for MCP.

### Platform and Python requirements

| System | Local PressJet CLI |
| --- | --- |
| Linux, including Ubuntu | Native x86-64 and ARM64 builds. |
| macOS 12 or later | Native builds for Apple silicon and Intel. |
| Windows | Run the Linux installer and the agent's shell inside [WSL 2](https://learn.microsoft.com/en-us/windows/wsl/install). The published CLI builds target Linux and macOS. |

Installing `pressjet-pdf` copies its files. Install Python packages only for the report
feature you use. The CLI renders PDFs from HTML, JSON and templates without Python.
CSV, TSV and JSONL analysis uses Python 3.10+ and its standard library, including
sales, margin and period comparisons. Add a reader for Excel or Parquet, or SciPy
for statistical tests, when you need that feature. The full optional environment
was validated on CPython 3.12 on Linux x86-64. Use Linux for scheduled reports and
the project analytics MCP workflow. See the [dependency list by feature](../../skills/pressjet-pdf/references/recurring.md#optional-dependencies).

## Compare sales from a local file

With Python 3.10+ and a local CLI, ask the agent to “Use PressJet to compare Q2
with Q1 by region from the sample sales CSV. Sum revenue in USD, explain excluded
records and save the report and its audit summary.” The example has 15 records.
Twelve contribute to the two totals, one belongs to Q3 and two have unusable amounts.
Check for a change of +12.86% from 49,350.75 to 55,696.25.

The [analytics guide](../../skills/pressjet-pdf/references/analytics.md) describes
CSV, TSV and JSONL inputs. The agent can read aggregates while the raw rows stay
local. The PDF shows up to six groups. All groups are available in the summary or
a separate JSONL breakdown when using disk-backed grouping.

For a [recurring close](../../skills/pressjet-pdf/references/recurring.md), use a
versioned recipe. Try the bundled `close.csv` and `close.json` to explain how profit
fell as sales rose. Optional readers support Excel and Parquet. A project operator
can expose approved reports over stdio MCP or schedule them with the same recipe.
See [validation and reproducible comparisons](../../reports/analytics-validation.md).

## Export from application data

When the app already has the rows or prose, send the model a field contract and a layout brief.
Save its template and bind the real data in the app. A known layout can render again with zero
model calls. The Node SDK includes `pressjet-template` to render or check these documents and
three starter layouts. [Workflow, prompt and limits](templates.md)

## Connect an MCP client over stdio

Install the `pressjet` binary with `curl -fsSL https://pressjet.dev/install.sh | sh`, which also
connects it to Claude Code, Codex and Cursor, or from the [install guide](../beta.md). To configure
another client by hand, launch that binary and point it at the directory containing the documents. For clients
that use an `mcpServers` setting, replace the two absolute paths in this example.

```json
{
  "mcpServers": {
    "pressjet": {
      "command": "/absolute/path/to/target/release/pressjet",
      "args": ["mcp", "--workspace", "/absolute/path/to/documents"]
    }
  }
}
```

The workspace defaults to the launch directory. Copy the [invoice template and data](../examples/index.md)
into it. Call `check_document` with the arguments below to get the page count, up to three
diagnostics, and the number omitted. Pass the same arguments to `render_document` for a new PDF.

```json
{"template": "invoice.template.json", "data": "invoice.data.json"}
```

Both tools also accept `{"document":"report.json"}` for a native document or a v1 layout request
with embedded fonts and images. Inputs are regular files under the workspace. Paths may be relative
or absolute. Symlinks and parent traversal are rejected. Input files are parsed as data.

| Tool | Arguments | Result |
| --- | --- | --- |
| `preview_pages` | `pdf`, optional `firstPage`, `count` (1–8), `scale` (0–4, exclusive of 0) | Total pages and paths to PNGs of the requested range |
| `merge_pdfs` | `pdfs` in reading order (1–32 paths) | Path to a merged PDF |
| `sign_pdf` | `pdf` and `signature` with `name`, `reason`, `signingTime` (optional over HTTP, where the server records its own clock) | Path to a signed copy. Advertised when the process has a [signing certificate](../self-hosting.md#signing) |
| `authoring_guide` | Optional `topic` | Available topics, or the selected section |

Output files have unique names in the workspace, remain available after exit, and can be passed
directly to another tool. The caller manages their lifetime. Each call has a 32 MiB combined input
budget and a 32 MiB combined output budget. One render runs at a time, with up to eight tool calls
outstanding per process. The server supports per-request discovery (2026-07-28) and the
initialize handshake (2025-11-25). Closing stdin ends the process.
[Stdio transport](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/stdio)

## Connect an MCP client over HTTP

Start the source-built server with its usual authentication settings. Set the MCP client's
Streamable HTTP URL to `http://127.0.0.1:8080/mcp` for a local server and configure its Bearer
header with your PressJet API key. Use the deployment's HTTPS URL when connecting remotely.
The server responds to each POST with a single JSON reply. Both the 2026-07-28 revision and
the sessionless 2025-11-25 initialize flow are supported.
[Server configuration](../self-hosting.md) · [Streamable HTTP specification](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/streamable-http)

Call `check_document` and `render_document` with the *contents* of the invoice template and
data in the `template` and `data` arguments, or send a native JSON object in `document`.
Each returned PDF or PNG has a `resource_link` with a `pressjet://artifacts/…` URI. Pass that
URI to `resources/read`, or download the raw bytes with an authenticated GET to the returned
`structuredContent.downloadPath` on the same server. Pass a PDF URI directly to `preview_pages`,
`merge_pdfs` or `sign_pdf`. For previews, each entry of `structuredContent.pages` contains its own
URI and download path.

Tools run with the key's existing operation permissions, rate limit and admission limits.
Signing requires the server's certificate and either the single `PRESSJET_API_KEY` or a key whose
`operations` list names `sign`. Over HTTP, `signingTime` is optional: the signature records the server's clock, and a time more than 300
seconds from it is refused. Browser clients also need an
origin listed for their key. Files belong to the credential that created them. With authentication
disabled, callers share one anonymous identity. Tool calls and downloads use the server's memory.
Each key may hold up to 32 files and 16 MiB of artifacts, and each instance up to 256 files and
64 MiB, for at most five minutes. When a key goes over its limit its own oldest files are removed
first; another key's files are removed only when the instance limit is reached. A single artifact
or group of artifacts over 16 MiB is refused with 422 `limit_exceeded`. Older links can expire
sooner under pressure or on restart. Route the render and subsequent reads to the same
instance in a multi-replica deployment, and download any file you need to retain.

## The three pieces

1. **The binary.** `pressjet render doc.json -o out.pdf` writes the PDF and prints the layout
   report. `pressjet check doc.json` prints the report only. `--png page --scale 0.6 --pages 1,3`
   writes chosen pages as images when the agent needs to look.
2. **The guide.** `pressjet guide` prints the format, the rules that prevent most mistakes and the
   meaning of each diagnostic, in about 2,200 words. It is
   [crates/pressjet-server/src/guide.md](../../crates/pressjet-server/src/guide.md).
3. **The Agent Skill.** [skills/pressjet-pdf](../../skills/README.md) carries a short version of
   the guide as a `SKILL.md`, so Claude Code, Codex and other agents that read skills pick it up
   when a task asks for a PDF. It sends the agent to `pressjet guide <topic>` for the rest.

## The loop

```text
write doc.json (by hand, or with a short script for documents built from data)
pressjet render doc.json -o out.pdf
  out.pdf: 4 pages, 1 error
  error missing_glyph at /children/0/children/2 (page 4): 1 character(s) have no glyph ...: U+4E2D
    fix: Replace them with characters the fonts cover ...
edit the node the pointer names, render again
  out.pdf: 4 pages, no layout problems
```

Use the finding's code and JSON Pointer to edit a small part of the layout, then check again.
Preview important pages and validate the final PDF against independent assertions for its
content, geometry or profile. `pressjet inspect input.json --json-report`
or WASM `inspect: true` gives box trees, font use, page-break reasons and phase timings.
The application can implement its own correction loop using these reports.
[Diagnostic and inspection contracts](../layout-report.md)

## Over HTTP

A system that calls the server instead of the binary has the same report at `POST /v1/check`
(same body as `/v1/generate`; see [spec/openapi.yaml](../../spec/openapi.yaml)). A document that
cannot be rendered answers 200 with a report that lists everything refused.

## What is measured

The [agent benchmark](../../bench/agents/README.md) supplies tasks, reproduction scripts,
provider usage counters, generated PDFs and independent Poppler checks. It tests correct
document generation as well as token usage and time. The conditions give the same agent,
model, prompts and tool environment to each lane, with PressJet and its skill added to the
PressJet lane. Dispatch and guided reuse experiments have their own conditions.

| Run | Observed outcomes |
| --- | --- |
| Matched replication | Claude Code passed 12/12 by default and 11/12 with PressJet, with higher mean total input in the PressJet condition. Codex passed 12/12 in each condition with lower total input and wall time in the PressJet lane. [Matched results](../../bench/agents/results/2026-11-28-matched/README.md) |
| Short skill plus tables and running headers | Claude Code passed 20/20 in each condition. Codex passed 19/20 by default and 20/20 with PressJet. Measured mean total input and output tokens fell for both agents. Codex mean fresh input was higher in the PressJet lane. [Phase 2 results](../../bench/agents/results/2026-11-29-phase2/README.md) |
| Reusable layouts and data binding | Separate studies compare literal JSON, template authoring, SDK code and template selection, including tasks with original prose. [Template trials](../../bench/agents/template-trials/README.md) · [Scaling and payload counts](../../bench/agents/tokens/README.md) |

The Phase 2 report pins Claude Code 2.1.310 with `claude-sonnet-5-5`, Codex 0.164.0 with
`gpt-6.1-terra`, and the PressJet build used for that run. The checks cover text, page counts,
geometry and task constraints and leave subjective design quality and exhaustive language
coverage open. Cache order affects provider-reported costs. Compare matched lanes and distinguish
total input from fresh input. Re-read only the current diagnostic or guide topic to limit
context, and keep application-owned data outside a generation prompt when a reusable template
can bind it directly.
[Reproduction commands](../../bench/agents/results/2026-11-29-phase2/README.md#method)
