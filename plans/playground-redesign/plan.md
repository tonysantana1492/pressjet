# Playground Redesign Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace pressjet.dev/playground with a clear two-mode (HTML | JSON) playground: complete examples, stable URL state, no flicker, continuous PDF scroll.

**Architecture:** Static page `web/playground/index.html` + ES modules in `web/assets/playground/`. Pure logic (state, drafts, catalog, asset resolution) lives in modules with no DOM so Node tests run them. Rendering reuses `render.js`/`render-worker.js` (WASM), `editor.js` (Monaco) and pdf.js through a new double-buffered viewer.

**Tech Stack:** Plain ES modules, Monaco, pdf.js, PressJet WASM worker, `node:test`, Python `scripts/check-site.py`.

**Spec:** `plans/playground-redesign/design.md`

## Global Constraints

- Work in worktree `/run/media/tony/d/proyectos/pressjet-playground`, branch `feat/playground-redesign` from `origin/main`.
- No Rust on the host: build WASM in Docker (`rust:1.100-slim-trixie`, target `wasm32-wasip1`, `cargo build --release --locked --target wasm32-wasip1 -p pressjet-wasm --lib`), then `scripts/build-site-runtime.sh`.
- URL params: `mode` ∈ `html|json` (default `html`), `example` = example id. Old links `?example=paged-media` → html/`field-guide`; `?example=invoice&input=html` → html/`invoice`; other old ids (`dispatch-slip`, `project-brief`, `meeting-agenda`) → json first example.
- Draft key: `pj-playground:v1:<mode>:<exampleId>:<file>`; `file` ∈ `html|data|template`. Every `localStorage` access in try/catch.
- Debounce 500 ms; newest edit wins; last good PDF stays visible on error.
- Document visual rules: grays (ink `#111111`, text `#262626`, secondary `#5c5c5c`, rule `#cfcfcf`, hairline `#e5e5e5`, panel `#f2f2f2`); no black bands; no orange in documents; red `#c8102e` only on the shipping label priority band; no synthetic photos; numbers `tabular-nums`.
- Fonts available: Archivo (400/600/700 + italics), Helvetica, Times-Roman, Courier. Nothing fetched from the network.
- Site chrome: press-room style (`press.css`), black keys `#0b0b0b` with 3 px orange bottom edge, neighbours share the edge, tags flat, no tiny icons. Headings as live site.
- Every HTML example renders with zero `ignored_css`/`ignored_html` diagnostics and ≥ 3 pages (form: ≥ 2).

## Review Focus

- Reload after editing: same mode, example and draft shown; picker and toggle agree with the URL (browser form restore must not win).
- Corrupt/oversize localStorage or private mode (throws): page still loads the original example.
- Invalid JSON or HTML that fails to render mid-typing: previous PDF stays, error shown, next valid edit recovers.
- Switching example while a render is in flight: the stale result never replaces the new example's PDF.
- Uploading a file of the other mode (`.json` in HTML mode): switches to the right mode instead of failing silently.

---

### Task 1: Local runtime and test harness

**Files:**
- Modify: `tools/site/package.json` (add `"test": "node --test test/"` script)
- Create: `tools/site/test/` (empty dir with `.gitkeep` replaced by later tests)

- [ ] Build WASM in Docker into `target/wasm32-wasip1/release/pressjet_wasm.wasm`, build `sdks/typescript` dist (`npm ci && npm run build` in `sdks/typescript`), run `scripts/build-site-runtime.sh`.
- [ ] Verify: `node tools/site/check-render.mjs` exits 0 on the untouched branch.
- [ ] Add `.claude/launch.json` entry `site` → `python3 -m http.server 8765 --directory web`; open `/playground/` in the preview and confirm the old page renders.
- [ ] Commit (`chore(site): add playground test script`).

### Task 2: State and drafts (pure)

**Files:**
- Create: `web/assets/playground/state.js`, `tools/site/test/state.test.mjs`

**Interfaces:**
- Produces: `parseLocation(search: string, catalog) -> { mode, exampleId }` (applies legacy mapping, falls back to first example of mode); `toSearch({mode, exampleId}) -> string`; `createDrafts(storage) -> { get(mode, id, file): string|undefined, set(mode, id, file, text), clear(mode, id) }` (swallows storage exceptions).

- [ ] Tests: `parseLocation("?example=paged-media")` → `{mode:"html", exampleId:"field-guide"}`; `"?example=invoice&input=html"` → html/invoice; `"?mode=json&example=nope"` → json first id; `""` → html first id; drafts with a storage whose methods throw return `undefined` and never throw; `clear` removes only that example's files.
- [ ] Run `npm test --prefix tools/site` → FAIL, implement, → PASS. Commit.

### Task 3: Example catalog format and JSON asset resolution

**Files:**
- Create: `web/assets/playground/catalog.js`, `web/assets/playground/examples/index.json`, `tools/site/test/catalog.test.mjs`
- Create: `scripts/build-playground-examples.py` (copies chosen `templates/<id>/{template.json,data.source.json}` and their `_assets` files into `web/assets/playground/examples/json/<id>/`)

**Interfaces:**
- `index.json`: `{ html: [{id, title, tests, file}], json: [{id, title, tests, dir}] }` — `tests` is the one-line "what it exercises".
- Produces: `loadCatalog(base: URL) -> Promise<Catalog>`; `loadExample(catalog, mode, id) -> Promise<{html}|{template, data}>` (texts, pretty-printed JSON); `resolveAssets(data: object, fetchAsset) -> Promise<object>` replaces every string `"asset:<file>"` (any depth) with `data:<mime>;base64,…`.
- JSON list (from `templates/`): `shipping-label`, `sales-dashboard`, `invoice-detailed`, `event-ticket`, `annual-report`, `name-badges`. Drop one only if it fails Task 7's render check, and say so in the commit.

- [ ] Tests: `resolveAssets` on nested arrays/objects with a fake fetch returns data URLs with `image/png`/`image/jpeg` by extension; leaves non-asset strings alone; rejects an asset name containing `/` or `..`.
- [ ] FAIL → implement → PASS. Run the build script; commit generated files.

### Task 4: HTML examples

**Files:**
- Create: `web/assets/playground/examples/html/{invoice,quarterly-report,contract,intake-form,badge-sheet,resume,field-guide}.html`

Each is a complete self-contained document (inline `<style>`, images as `data:` from `templates/_assets` only when needed) exercising, at minimum:
- `invoice`: 60 line items, `<thead>` repeated, totals block `break-inside: avoid`, `tabular-nums`, `@bottom-right` "Page x of y", running header from page 2 via `position: running()`.
- `quarterly-report`: cover page; TOC with `target-text` + `leader(dotted)` + `target-counter`; `<pressjet-chart>` bar, line and donut with `alt`; `float: footnote` notes; `string-set` section in `@top-left`; named `@page appendix { size: A4 landscape }` table.
- `contract`: Times-Roman, `text-align: justify; hyphens: auto` with `lang="en"`, `ol` nested numbering, `orphans/widows: 3`, two `<pressjet-signature>` fields with labels, initials line in `@bottom-left`.
- `intake-form`: text, email, date inputs, checkbox group, radio group, `select`, `textarea`, every control labelled; `required`.
- `badge-sheet`: A4, 2×4 grid of 85×54 mm badges with crop-mark corners via absolute positioning, `linear-gradient` header strip in grays, radius, `text-overflow: ellipsis` on long names (include one very long name).
- `resume`: two-column `grid-template-columns: 1fr 2.2fr`, `font-variant-numeric: oldstyle-nums`, `text-wrap: balance` headings, `line-clamp: 3` on summaries, `break-inside: avoid` per job; ≥ 2 pages.
- `field-guide`: current `web/assets/samples/paged-media.html.txt` extended with a third chapter and a mixed-size page; keep the file at its old path too (docs link it).

- [ ] Write each file; check each in Task 7's render test before moving on.
- [ ] Commit per two or three examples.

### Task 5: Double-buffered continuous PDF viewer

**Files:**
- Create: `web/assets/playground/viewer.js`
- Modify: `web/assets/playground-preview.js` (export `pdfViewer` unchanged)

**Interfaces:**
- Produces: `createViewer(container: HTMLElement) -> { show(pdfBytes: Uint8Array, token: number) -> Promise<{pages:number}|null>, scrollToPage(n, box?), clear() }`. `show` loads with pdf.js, builds a hidden stack of page placeholders sized from each page's viewport, paints pages intersecting the viewport (IntersectionObserver, others on demand), then swaps the stack in one `replaceChildren`, keeping `scrollTop` proportionally. Returns `null` if a newer `token` arrived (stale).

- [ ] Manual check in preview (Task 8): edit text repeatedly; no blank frame (record with `javascript_tool` a MutationObserver counting moments with 0 canvases in the container → must stay 0 after first render).

### Task 6: Page, controller and styles

**Files:**
- Replace: `web/playground/index.html` (keep site header/footer blocks and meta; title "PressJet playground · HTML and JSON to PDF in your browser")
- Create: `web/assets/playground/app.js`, `web/assets/playground/picker.js`, `web/assets/playground.css`
- Delete: `web/assets/playground.js`, `playground-thumbnails.js`, `playground-inspector.js` (move diagnostic formatting it contains into `app.js` issues list if still needed); keep `examples.json` only if other pages import it (grep first).

**Interfaces:**
- Consumes: Tasks 2, 3, 5; `renderOnDevice({html}|{template, data, inspect:true})`; `createEditor`.
- `picker.js`: `createPicker(button, items: {id,title,tests}[], onPick(id))` — ARIA listbox, keyboard (arrows, Enter, Escape, type-ahead), shows title + `tests` line.

Behaviour (from spec): toggle HTML|JSON; picker; status line (`ready · ms · pages · KiB` / `Rendering…` / error text); buttons Open file, Reset, Download PDF; JSON mode editor tabs `data.json` / `template.json`; Issues panel under editor (count, click → `revealLine` for HTML or `scrollToPage` with box); every control `autocomplete="off"`; state written with `history.replaceState`; render token increments on each edit and each example switch; mobile < 900 px shows tabs Code | PDF.

- [ ] Implement; old Tools menu, prev/next/go controls and thumbnails removed.
- [ ] Commit.

### Task 7: Render checks for every example

**Files:**
- Modify: `tools/site/check-render.mjs` (or create `tools/site/test/examples.test.mjs` importing the worker the same way)
- Modify: `scripts/check-site.py` (assert playground page references `assets/playground/app.js`, no `id="examples"` select, every `index.json` file exists)

- [ ] Test: for each HTML example, render with `inspect:true`; assert no error, diagnostics with code `ignored_css|ignored_html|font_substituted|missing_resource` count 0, page count ≥ 3 (`intake-form` ≥ 2). For each JSON example, `resolveAssets` from disk then render; assert no error and ≥ 1 page.
- [ ] Run; fix examples until PASS. Commit.

### Task 8: Browser verification

- [ ] In the preview at 1440×900 and 375×812 (light and dark site theme where applicable): each example in both modes renders; reload keeps state; Reset restores; invalid JSON keeps old PDF with error; switching examples quickly never shows a wrong PDF; no console errors.
- [ ] Screenshots of desktop and phone; contact sheet of page 1–2 of every example checked against the document visual rules.
- [ ] Update `docs/html.md` playground paragraph (button is now "Open file"; link `?mode=html&example=field-guide`). Commit.
