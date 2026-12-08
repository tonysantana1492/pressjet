# pressjet-engine

The rendering engine behind [PressJet](https://github.com/tonysantana1492/pressjet): documents
described as a tree of pages, views, text and images, laid out with flexbox, paginated and written as
PDF. It also produces PDF/A, PDF/UA and Factur-X files, fillable forms, barcodes and charts, and
draws flowing text, rasterizes, merges, overlays, redacts, encrypts and signs PDFs.
[Documentation](https://pressjet.dev/docs/)

The engine is pure computation: no files, no network, no threads. Fonts are compiled in, and every
input is validated against closed sets and bounded by `Limits`, so it can render documents from
untrusted callers.

```rust
use pressjet_engine::{run, Limits, Operation};

let body = br#"{"version":1,"layout":{"type":"document","properties":{},"children":[
  {"type":"page","properties":{"size":"A4"},"children":[
    {"type":"text","properties":{},"children":["Hello"]}]}]}}"#;

let pdf = run(Operation::Generate, body, &Limits::default(), None)?;
```

`run` takes the same request bodies as the HTTP API (see `spec/openapi.yaml`) and returns the
output bytes or an `Error` whose `kind` tells a malformed request from an unrenderable document or
an exceeded limit.

The engine is published on [crates.io](https://crates.io/crates/pressjet-engine):

```toml
[dependencies]
pressjet-engine = "0.1.0-beta.11"
```

To track `main` instead of a release, depend on the Git repository:

```toml
pressjet-engine = { git = "https://github.com/tonysantana1492/pressjet" }
```

Licensed under the [Functional Source License 1.1](https://github.com/tonysantana1492/pressjet/blob/main/LICENSE.md) (FSL-1.1-ALv2); see
[docs/licensing.md](https://pressjet.dev/docs/licensing/).
