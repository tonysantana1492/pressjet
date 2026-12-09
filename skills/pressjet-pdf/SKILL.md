---
name: pressjet-pdf
description: Make and check PDF files with PressJet MCP tools or the `pressjet` command (invoices, reports, contracts, statements, labels, letters, any paginated document) from JSON, reusable templates, HTML or grouped CSV, TSV, JSONL, Excel and Parquet data, including recurring sales and margin reports, and preview, merge, sign, redact or flatten PDFs. Use for PDF work with PressJet or when the project has the pressjet package.
license: Apache-2.0
---

# PDFs with PressJet

Start with the input the user has. Read only the linked reference for that task.
Resolve reference and asset paths relative to this skill. For tools that deliver files on
demand, request them by their paths. Keep outputs in the user's workspace.

## Choose a tool

- For native documents or templates with PressJet MCP available, use `check_document`,
  correct diagnostics, then call `render_document` with the same inputs. Pass `document`
  or both `template` and `data` as paths inside the server workspace. Copy bundled examples
  there first. Use `authoring_guide` for format details.
- For local CLI work, run the [CLI resolver](scripts/resolve-cli.sh) from the project
  root with `sh "<skill-dir>/scripts/resolve-cli.sh"`. Substitute the actual skill directory.
  It checks `PRESSJET_BINARY`, the project CLI and PATH without downloading anything.
  If files arrive on demand, save the helper to a temporary path and run it there.
  For a standalone guide without the helper, use the existing CLI with `--version`.
- On exit 3, ask once for permission to fetch and run the reported PressJet version
  from npm locally. Respect an exact project pin by naming that version instead.
  After approval, run the same helper with `--allow-download` (append the approved
  version for a project pin). On refusal or any other error, explain the missing
  prerequisite and stop. Never switch to a remote service without authorization.
- Use the returned path, quoted, in place of `pressjet` for the rest of the task.
  Check `--help` for supported operations. Continue with the requested document,
  verify the result and return its path. Use the sample only when requested.

## Choose a workflow

- **CSV, TSV, JSONL, Excel or Parquet report** — [Local analytics](references/analytics.md).
  Use the bundled analyzer for grouped totals, margins and comparisons. For recurring
  reports use [recipes and scheduled runs](references/recurring.md).
  Confirm the measure and units, reconcile exclusions and verify the PDF totals.
- **New document or HTML** — [Rendering](references/rendering.md). For print HTML,
  run `pressjet render page.html -o page.pdf`. For a native JSON tree, run
  `pressjet render doc.json -o out.pdf`. Generate scripts yourself only when useful. For running headings,
  footnotes or cross-references, see [print HTML with paged media](references/rendering.md#print-html-with-paged-media).
- **Invoices and repeated exports** — [Templates](references/templates.md).
  Bind data to one reusable layout and check the populated result.
- **Existing PDFs** — [Forms, assembly and signing](references/operations.md).
  Use `preview_pages` for visual checks and `merge_pdfs` for ordered inputs.
- **Permanent redaction** — [Plan and review](references/redaction.md).
  Inspect the masked preview before applying a plan.

Read the layout report, fix diagnostics at their JSON Pointers and render again.
Verify requested values and pagination, preview pages when appearance matters, and
return the output path or authorized download link. Report any unresolved issues.

## CLI guide topics

`pressjet guide styles` (styles), `pressjet guide pagination`, `pressjet guide document`
(images, barcodes and links), `pressjet guide structure` (tags, PDF/A and PDF/UA)
and `pressjet guide report` (diagnostic codes).
