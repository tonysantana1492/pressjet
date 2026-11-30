# 04 · Preview a document while editing it

A developer editing a local template should see the new pages, select an unexpected break and find the responsible node. Deliver the CLI preview first. The editor extension consumes the same preview data.

1. Add `pressjet dev invoice.template.json --data invoice.data.json`. Also accept a native document or a local HTML file by explicit input mode. Watch the selected source, data, attached fonts and CSS under the chosen project root. Bind to loopback on an available port and print the session URL. Route requests through a session token and check the browser origin. Exit cleanly on interrupt.
2. Share the CLI render/check pipeline and existing preview assets. After a save, debounce changes, assign a revision and show only the newest completed revision. On invalid input keep the last good pages, mark them stale and display the diagnostic. An initial error gets an empty view with the diagnostic.
3. Show page bounds, node boxes, margins and page breaks as switchable overlays. Use page-local coordinates in points. Extend the internal trace with a source file, range, node pointer and page where needed. A repeated template row links to its source definition. For an unmapped HTML node show the nearest known location and label it approximate.
4. Package a VS Code extension with a preview command and click-to-source. Use a workspace-local or configured CLI. Check CLI compatibility on start and honor workspace trust. Dispose watchers and the child process when the pane closes.

**Acceptance.** Save valid, invalid and valid inputs in succession. The last save wins and repair clears stale status. A two-page fixture opens the correct local source span when a node on page two is selected. Check zoom, keyboard navigation, multiple editor roots, missing CLI, external file references and repeated open/close. Compare downloaded PDF bytes to deterministic CLI output. Time save-to-visible preview for a warm invoice and a long document. Publish the CLI independently if the extension still needs editor compatibility testing.

[Layout diagnostics](../layout-report.md) · [Release baseline](01-release-baseline.md)
