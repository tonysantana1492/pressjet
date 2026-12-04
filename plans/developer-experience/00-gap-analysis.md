# Developer experience: audit and gap analysis against Forme

Status: audit of `release/beta-8` at 69de20e (2026-12-03). Forme reference: `@formepdf/*` 0.34.1, the
version our benchmarks pin (`bench/competitors/forme/package.json`). Internal plan; keep out of
`docs/`.

Legend: **Have** = implemented, **Part** = partly there, **None** = missing. "Forme" says what
Forme 0.34.1 offers, from its README, docs and npm pages.

## 1. Framework integrations

| Capability | PressJet today | Forme |
|---|---|---|
| React, Preact, Vue, Svelte | **Part**: `@pressjet/wasm/{react,preact,vue,svelte}` render the framework to HTML, then `renderHtml`. No PressJet components inside those frameworks. | Same components (`Document`, `Page`, `View`, `Text`…) in all four |
| Own JSX | **Have**: `jsxImportSource: "pressjet"`, typed `Document/Page/View/Text/Image/Table/Barcode/PageNumber` (`sdks/typescript/src/components.ts`) | Have, plus charts, QR, SVG, canvas, watermark, form fields |
| react-pdf compatibility | **Have** (`sdks/wasm/frameworks/react-pdf.js`) | None |
| Next.js, Nuxt, SvelteKit | **None** | Docs for Next.js/Vite/Remix browser use; no packages |
| Vanilla TS/JS | **Have** (`sdks/wasm/examples`) | Have |
| Typed templates | **Part**: JSON Schemas in `spec/`, no TS types for templates, `renderDocument(layout: object)` untyped, schemas not wired to editors | Typed props |

## 2. Studio (`pressjet dev`)

| Capability | PressJet today | Forme |
|---|---|---|
| Live preview, last good PDF on error | **Have** (`crates/pressjet-server/src/dev.rs`, `dev.html`) | Have (`forme dev`, port 4242) |
| Change detection | **Part**: hashes polled every 300 ms, page polls every 500 ms | File watcher |
| `npx pressjet dev` | **Part**: Linux x64/arm64 only (native binary wrapper) | Any OS (Node) |
| Inspector: box model, computed styles, component tree | **None** (an "Inspect layout" overlay of fragments only) | Have |
| Click-to-source in editor | **Part**: VS Code picker for JSON pointers; no HTML/JSX lines | Have (VS Code, Cursor, WebStorm, Zed) |
| Overlays: bounds, margins, breaks | **Part**: fragment bounds only | Have |
| Page-size switching, JSON data editor | **None** | Have |
| Thumbnails, zoom, dark mode, preserved state | **None** | Unverified |
| Browser playground | **Have** (`web/playground`, `web/template-builder`) | Have |

## 3–4. DevTools and diagnostics

| Capability | PressJet today | Forme |
|---|---|---|
| Structured diagnostics with code, pointer, fix | **Have**: 14 layout codes (`/v1/check`), 6 HTML codes | None (one render warning) |
| Serializable layout tree (all margins, resolved styles) | **None**: `Node`/`Frame`/`Style` private, `Frame` keeps only `margin_bottom`; trace fragments give ink boxes only | Have (`renderDocumentWithLayout`, `LayoutInfo`) |
| HTML source locations | **None**: HTML diagnostics carry `pointer: ""` | JSX lines |
| Overlap, blank page, clipping detection | **None** (barcode cover and sparse last page only) | None |
| Missing fonts, unsupported CSS, low-res images | **Have** (`missing_glyph`, `font_substituted`, `ignored_css`, `low_resolution_image`) | Partial |
| Accessibility | **Part**: lint for title/lang/alt; krilla UA validation flattened into one string | Unverified |

## 5. Visual regression

| Capability | PressJet today | Forme |
|---|---|---|
| Rasterizer | **Have** (`raster.rs`, `/v1/rasterize`, `render --png`) | Engine tests only |
| Byte and pagination fingerprints | **Have** (internal tests, `scripts/compare-render-output.py`) | Engine tests only |
| User-facing snapshot test, pixel diff, layout diff, baselines, reports | **None** | None |

## 6. VS Code

| Capability | PressJet today | Forme |
|---|---|---|
| Extension | **Part**: `tools/vscode` (unpublished): starts `pressjet dev` in the external browser, jumps from fragments to JSON source | Published `formepdf.forme-pdf`: webview preview, component tree, inspector, overlays, open in editor |
| Inline diagnostics, autocomplete, quick fixes | **None** | None documented |

## 7–8. Pagination debugger and profiler

| Capability | PressJet today | Forme |
|---|---|---|
| Pagination rules (orphans/widows, keep-together, keep-with-next, repeated headers) | **Have** (`layout/paginate.rs`, `table.rs`) | Have |
| Record of why each break happened | **None**: `Plan`/`Fate` built and discarded | Breaks overlay only |
| Per-phase timing, memory | **None** in the engine; per-request ms and Prometheus in the server | None |

## 9. WASM

| Capability | PressJet today | Forme |
|---|---|---|
| Browser/Node/edge renderer, instance reuse | **Have** (`sdks/wasm/renderer.js`) | Have |
| Worker | **Part**: site-only `web/assets/render-worker.js`; not packaged | Unverified |
| Cancellation (AbortSignal) | **None** (worker terminate after timeout on the site) | Unverified |
| Persistent module/font caching | **None** | Unverified |
| Native parity assertion | **Part**: same engine; tests compare text, not output | n/a |

## 10. CLI

| Command | PressJet today |
|---|---|
| `render`, `check` (validate), `dev`, `template check/render`, `compile`, `redact`, `form`, `mcp`, `guide`, `verify`, `signing` | **Have** |
| `init` with starters (invoice, contract, report, certificate, multipage) | **None**; starters scattered (`docs/agents/examples`, `sdks/typescript/templates`, `spec/fixtures`), no certificate |
| `inspect`, `benchmark`, `test`, `diff` | **None** (`examples/speed.rs` and `compare-render.rs` cover part of benchmark) |

Forme's CLI has `dev` and `build`.

## 12. Evidence we already have

`bench/results/forme-2026-11-30/README.md` (PressJet vs Forme 0.34.1, median ms): 500-line invoice
WASM 70.6 vs 309.7, native CLI 199.7 vs 396.3; one-line invoice native 26.3 vs 20.6; Anvil 62.6 vs
31.1; Sparksuite 113.9 vs 72.1; mixed load 11.8 vs 5.3 PDFs/s. No DX measurements yet (setup
time, hot-reload latency).

## Summary

PressJet already leads on structured diagnostics, react-pdf compatibility, large-document speed,
HTML coverage and the operations around PDFs (sign, redact, merge, overlay). Forme leads on the
interactive authoring loop: inspector, component tree, click-to-source, overlays, data editor,
page-size switching, a published VS Code webview extension, cross-platform `forme dev`, and the
same components in four frameworks. Nobody has visual regression testing, a pagination "why"
debugger or a profiler for users.

The missing engine hook under almost every gap is one dev-only introspection report: a
serializable box tree with all margins and resolved styles, source locations (HTML line and
column, JSX file and line), the reason for each page break, and per-phase timings, all switched off
in production.
