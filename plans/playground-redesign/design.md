# Playground redesign

Date: 2026-12-08. Status: approved in conversation (Tony), with the change "keep JSON as its own experience".

## Why

The current playground (`web/playground/`, `web/assets/playground*.js`) confuses visitors:
- Two crossed controls (sample select + HTML/JSON toggle that disables itself per sample).
- Reload jumps to another sample: the browser restores the `<select>` and overrides `?example=`.
- Every edit flickers: `clearResult()` removes the PDF and shows a PNG/iframe before the new canvas.
- "Render now" and "Open file" are hidden in a "Tools" menu mixed with links to other tools.
- JSON samples only expose data for a hidden template, so nobody sees what is happening.
- Samples are small and say little about what the engine handles.

A developer comes to a playground to answer: "does my real document, with its hard parts, come out
right as a PDF, and how would I write it?". They want to pick a real document, change it, see the
PDF update without surprises, and take the code or the PDF away.

## Goals

- Two clear experiences, chosen with one top-level switch: **HTML** (HTML + print CSS) and
  **JSON** (a template plus its data, the native format). Each has its own example list.
- Complete, mature, good-looking examples, several pages each, that deliberately exercise edge cases.
- The URL is the source of truth: `?mode=html&example=report`. Reload shows the same thing.
- Edits are kept per example in `localStorage`; a "Reset" button returns to the original.
- No flicker: the previous PDF stays on screen until the new one has been painted.
- All pages in one continuous scroll (lazy per page), no Previous/Next/Go controls.
- Diagnostics in a panel under the editor; clicking one jumps to the line (HTML) or the page.
- Visible actions: Open file, Reset, Download PDF. Status line: ready / rendering / error, time, pages, size.
- Mobile: tabs "Code" and "PDF".

## Non-goals

- No new engine features; examples only use what `docs/html.md` and `docs/document-format.md` document.
- No server rendering; everything stays on-device in the WASM worker.
- No sharing links with content encoded in the URL (drafts stay local).
- Links to other tools (Combine, Redact) leave the playground toolbar.

## Anti-goals

- Anything that makes a visitor guess what to click or why something changed on its own.
- Toy samples of a few lines.
- Documents that break the template visual rules: grays, no black bands, no orange inside documents,
  red only for the shipping label priority band and one chart scale, no synthetic photos.

## Approaches

1. **Rewrite the page and its script, reuse the engine pieces (chosen).** New `playground/index.html`,
   new `playground.js` split into small modules; keep `render.js`/`render-worker.js`, `editor.js`
   (Monaco), `playground-preview.js` (pdf.js) adapted for continuous scroll and double buffering.
   Fresh state model without the accumulated flags.
2. Patch the current page (fix restore, flicker, labels). Cheaper, but keeps the crossed controls and
   the hidden-template JSON that are the core of the confusion.
3. A framework app (React/Vite). Adds a build step the static site does not have; no gain.

## Design

### Layout (desktop)

```
Playground.   [HTML | JSON]   [Example: Quarterly report ▾ — "TOC, charts, footnotes"]
              ● PDF ready · 38 ms · 9 pages · 84 KiB        [Open file] [Reset] [Download PDF]
┌ editor (HTML: one file · JSON: tabs data.json / template.json) ┐┌ PDF, all pages scrolling ┐
├ Issues (2) — click to go to the line/page                       ┤│                           │
```

The example picker is a custom listbox: each option shows the name and one line of what it tests.
Buttons follow the press-room rules (black keys, same 3 px bottom edge for neighbours; tags flat).

### State

`{ mode, exampleId, file (json: "data" | "template") }` from the URL; drafts in
`localStorage["pj-playground:<mode>:<example>:<file>"]`. Form controls get `autocomplete="off"`
and are set from state after load, never read back from restored form state.

### Render loop

Debounce 500 ms after the last edit; one render in flight, the newest edit wins. On success, render
the visible pages into an off-screen container and swap it in one step, keeping scroll position.
On error, keep the last PDF, show the error in the status line and in Issues.

### HTML examples

1. **Invoice** — 60 lines, repeated `<thead>`, totals that do not split, tabular numbers, page x of y.
2. **Quarterly report** — cover, TOC with dotted leaders and `target-counter`, bar/line/donut
   `<pressjet-chart>`, footnotes, `string-set` running section, landscape appendix (`@page` named).
3. **Contract** — justified hyphenated text, numbered clauses, widows/orphans, `<pressjet-signature>` fields.
4. **Fillable form** — inputs, checkboxes, radios, selects, textarea → AcroForm.
5. **Event badges / label sheet** — exact grid on A4, absolute positioning, gradients, radius.
6. **Résumé** — two-column grid, typography features, `line-clamp`.
7. **Field guide (paged media)** — the current sample, extended.

### JSON examples (from `templates/`)

Curated catalog templates, shown with `data.source.json` (images as `asset:<file>`, resolved in the
browser from a copy of the used `templates/_assets`). Candidates: shipping label (Data Matrix + Code
128, priority band), sales dashboard (charts bound to data), detailed invoice (long repeated table),
event ticket (QR), annual report, name badges (batch). Final list picked by the edge cases each covers.

## Left to the builder

Exact module split, CSS, the picker's markup, which catalog templates make the final JSON list,
copy for each example's one-line description, and check-site/check-render updates.
