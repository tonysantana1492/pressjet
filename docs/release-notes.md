# Release notes

The published server and SDK downloads are on [GitHub Releases](https://github.com/tonysantana1492/pressjet/releases). The documentation also describes features on the current development branch.

## Release candidate · 0.1.0-beta.9

The candidate adds the overlay API, storage-neutral signing and the browser react-pdf adapter.
See the [changelog](../CHANGELOG.md) for the full list of changes.

## Published release · Beta 7 { #pressjet-beta-7 }

- Generate an accessible PDF/UA-2 archive with PDF/A-4 or PDF/A-4f from native JSON or HTML.
- Embed Factur-X invoice XML in a PDF/A-3b document, with optional PDF/UA-1 tagging.
- Run self-hosted render jobs with PostgreSQL, per-project limits, idempotency and signed webhook
  retries. A job keeps the template revision it was submitted with and recovers after a worker restart.
- Render SVG in WebAssembly across Node.js, the browser and edge workers. Reuse decoded images
  on documents that repeat the same assets.
- Compare the published Forme measurements and try the migration examples for Puppeteer and react-pdf.

[Changelog](https://github.com/tonysantana1492/pressjet/blob/v0.1.0-beta.7/CHANGELOG.md)
· [Install Beta 7](beta.md)
· [Beta 7 OpenAPI contract](https://github.com/tonysantana1492/pressjet/blob/v0.1.0-beta.7/spec/openapi.yaml)
