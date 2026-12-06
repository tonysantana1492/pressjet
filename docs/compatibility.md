# Compatibility and limitations

What to check when you adopt or upgrade PressJet: the supported print CSS, fonts, PDF inputs,
profiles, WebAssembly runtimes, signatures and packages. PressJet ships the same Beta 9 on GitHub
Releases, the server image, npm, PyPI, crates.io and the Go module; pin a package and its engine
together when you compare output across versions. [Release notes](release-notes.md) ·
[What PressJet does not do](features.md#what-pressjet-does-not-do)

| Area | What to verify |
| --- | --- |
| HTML and CSS | Static print input, supported selectors and property subset, explicit grid columns, restricted floats and supplied resources. Use the [print profile](html.md) and compare the rendered output as part of a [migration](migrate-to-pressjet.md). |
| Fonts and composition | Font embedding rights and glyph coverage, text extraction in target readers, and line and page breaks after a dependency upgrade. The engine fills lines in turn unless `textWrap` asks for planned breaks, and hyphenates only at soft hyphens unless `hyphens: "auto"` is set. [Typography](typography.md) |
| PDF inputs | Operations have distinct rules for encrypted or signed PDFs, interactive fields, certification and prior revisions. Redaction produces a flattened copy. [PDF operations](pdf-operations.md) |
| PDF profiles | Structural and external fixture checks cover selected output profiles. Validate each finished PDF and review accessibility with target readers. [Standards matrix](standards.md) |
| WebAssembly | Renderer and JS SDK version, runtime support for the module, worker execution, and host budgets. Rendering adapters operate on documented subsets of framework output. [Browser and edge](guides/browser.md) |
| Signatures | Certificate algorithm and trust policy, vendor-specific inputs, timestamp and revocation services, and acceptable PDF changes. [Digital signatures](pdf-signatures.md) |
| Signing UX | PressJet Sign, PressJet Cloud and the Signing API have different ownership and feature boundaries. Deploy with your own authentication and governance requirements. [Electronic signing](signing-workflows.md) |
| Delivery | Linux and macOS binaries and matching SDK runtime versions are the packaged surface. Service isolation, deployed limits, load mix and large document memory determine achievable throughput. [Deployment](self-hosting.md) · [Performance](performance.md) |

Check output beyond byte comparison when upgrading. Extract text, compare page and box geometry,
inspect bookmarks and form state, and run the applicable standards validators. Compare signatures
using their trust inputs and modification rules.
