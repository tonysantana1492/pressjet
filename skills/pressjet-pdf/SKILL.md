---
name: pressjet-pdf
description: Make and check PDF files with PressJet MCP tools or the `pressjet` command (invoices, reports, contracts, statements, labels, letters, any paginated document) from JSON, reusable templates or HTML, and preview, merge, sign, redact or flatten PDFs. Use for PDF work with PressJet or when the project has the pressjet package.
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
- For CLI examples below and in references, run from the project root. Use
  `./node_modules/.bin/pressjet` in place of `pressjet` if installed there, otherwise
  use `pressjet` on PATH. Check `--version` and `--help` for the installed capabilities.
  If neither route supports the task, explain what's missing. With permission and Node 22+
  on Linux or macOS, use `npx --package pressjet@VERSION -- pressjet` with the project's
  chosen version. Keep private inputs local unless the user chose a remote service.

## Choose a workflow

- **New document or HTML** — [Rendering](references/rendering.md). For print HTML,
  run `pressjet render page.html -o page.pdf`. For a native JSON tree, run
  `pressjet render doc.json -o out.pdf`. Generate scripts yourself only when useful.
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
