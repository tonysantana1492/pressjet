# PressJet for Claude Code

Generate and check PDFs from native document JSON or reusable templates.
Use Claude Code on Linux (x86-64 or ARM64) or macOS with Node.js 22 or newer.

```text
/plugin install pressjet --marketplace tonysantana1492/pressjet
```

The plugin launches the pinned PressJet npm package over local stdio. npm downloads the
package on first use. PressJet reads inputs within your workspace, writes output files
there, and makes no network requests while rendering. Its tools return diagnostics and
local paths to Claude Code.

[Setup and invoice example](https://pressjet.dev/beta.html#mcp) ·
[PressJet in the MCP Registry](https://registry.modelcontextprotocol.io/?q=dev.pressjet%2Fpressjet) ·
[Component licenses](https://github.com/tonysantana1492/pressjet/blob/main/docs/licensing.md)
