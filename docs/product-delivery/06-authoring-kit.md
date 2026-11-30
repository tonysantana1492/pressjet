# 06 · Ship reusable templates and an embedded preview

A team should be able to pick an invoice, replace its sample data, preview it inside its own application and download the same pages. Deliver these three pieces independently.

| Piece | Implementation | Acceptance |
| --- | --- | --- |
| Template gallery | Start with the existing invoice and dispatch or report starter. Give each a stable ID, version, source, sample data, asset licenses, thumbnail and expected page count. Generate previews from those files during release. | Copy each example into an empty directory. Render it with the documented CLI. Try empty rows, long labels, Unicode and multiple pages. Match the gallery preview and label the package version that produced it. |
| Embedded preview | Ship a framework-neutral mount/dispose API taking a worker-backed renderer and document input. Return revision-tagged success or diagnostic events. Offer zoom, page navigation and download of the exact PDF revision displayed. Use the CLI preview's coordinate model for overlays. | Mount two previews, update them rapidly, then unmount one. Verify independent state, no stale download, cleanup of workers and object URLs, and keyboard access. Test a small screen and the four adapter examples. |
| Print CSS helpers | Ship a small optional stylesheet for page breaks, keeping a heading with its following paragraph, repeating table headers where supported, and page margins. Provide a Tailwind integration recipe with literal classes and compiled CSS attached to the renderer. | Compare each helper to its equivalent plain print CSS. Page count, line positions and diagnostics must agree. Document unsupported declarations and verify the minimal project builds with the pinned toolchain. |

**Release order.** Publish the source examples first. Add embedded preview after the SDK tarball and local preview data contract pass their own tests. Add each styling helper only after there is a fixture proving the emitted CSS is supported. Build all public screenshots and downloads from the released example sources.

[Browser SDK](02-browser-sdk.md) · [Local preview](04-local-preview.md)
