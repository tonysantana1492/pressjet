# 02 · Deliver the browser and edge SDK

An app can render a PDF inside a browser worker or an edge isolate from the same package. The existing playground and local SDK prototype supply the starting implementation.

## Package contract

Ship ESM and TypeScript declarations for `@pressjet/wasm`. Export `createRenderer(module)`, `./engine.wasm`, and optional `./react`, `./preact`, `./vue` and `./svelte` imports. Preserve the prototype's `renderDocument(layout)` and `renderHtml(html, options?)` calls. Success returns PDF bytes as a Uint8Array and structured diagnostics. Invalid input rejects the call with a documented error. Bundle the runtime, engine license, wrapper license and dependency notices. Document the actual compressed and unpacked sizes.

1. Rebuild the prototype from the candidate revision. Align wrapper and engine versions. Pack the tarball and install it in a clean project outside the repository. Verify every export, peer dependency, type declaration and bundled license from that installation.
2. Supply one downloadable invoice in a browser Web Worker with a static Wasm asset and one local edge-worker example importing a compiled Wasm module. Compile once per worker and reuse the renderer. Set a documented input limit and recycle a failed guest. Isolate unrelated tenants. Attach images, CSS and fonts explicitly.
3. Add small fixtures for React and Preact elements, a Vue SSR component and a server-compiled Svelte component. Render the component as static markup and pass its print CSS to the same HTML entry point. Each example installs only its own framework peers.
4. Run a dry release with a versioned tarball and checksums. Publish to the preview distribution tag only after the clean-install tests pass. Verify a fresh registry install before documenting that version as available. Keep the last verified tag available if the candidate fails.

## Acceptance

Render native JSON and HTML invoices in Chromium, Microsoft Edge and a local edge-worker runtime. Record browser/runtime versions and test the browser and edge execution paths separately. Compare pages, lines, links and diagnostics to the native fixtures in 01. Test missing fonts, oversize input, concurrent calls, failure followed by success and repeated calls with different customer data. Each adapter must match its equivalent static HTML. Confirm the UI stays responsive while a long job runs. Publish cold start, warm p95 and memory measurements for each measured target.

[Release baseline](01-release-baseline.md)
