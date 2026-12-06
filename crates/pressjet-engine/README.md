# pressjet-engine

The rendering engine behind [Pressjet](https://github.com/tonysantana1492/pressjet): documents
described as a tree of pages, views, text and images, laid out with flexbox, paginated and written as
PDF. It also draws flowing text, rasterizes, merges and signs PDFs.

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

The engine is published on [crates.io](https://crates.io/crates/pressjet-engine) up to `0.1.0-beta.8`.
Beta 9 is attached to the [GitHub release](https://github.com/tonysantana1492/pressjet/releases/tag/v0.1.0-beta.9)
and can be used from its tag:

```toml
[dependencies]
pressjet-engine = { git = "https://github.com/tonysantana1492/pressjet", tag = "v0.1.0-beta.9" }
```

To track `main` instead of a release, depend on the Git repository:

```toml
pressjet-engine = { git = "https://github.com/tonysantana1492/pressjet" }
```

Licensed under the [Functional Source License 1.1](../../LICENSE.md) (FSL-1.1-ALv2); see
[docs/licensing.md](../../docs/licensing.md).
