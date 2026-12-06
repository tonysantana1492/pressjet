# SDKs

PressJet has SDKs for TypeScript and JavaScript, Python, Go and PHP that call a PressJet server, a Rust crate that renders inside your process, and a WebAssembly package for browsers and edge workers. Each SDK builds documents, renders templates, works with existing PDFs and signs them; each has its own reference page below.

Choose a client for the language you already use. HTTP clients call a [PressJet server](self-hosting.md) with its base URL and a bearer key. Server-side code should keep that key in the application's secret configuration.

| SDK | Run options | Start here |
| --- | --- | --- |
| Rust | Native in-process Cargo library | [Rust SDK](guides/rust.md) |
| JavaScript / TypeScript | HTTP client or local Node.js renderer on Linux and macOS (x64 and ARM64) | [TypeScript SDK](../sdks/typescript/README.md) |
| Python | HTTP client. Linux platform wheels also install the CLI. | [Python SDK](../sdks/python/README.md) |
| Go | HTTP client | [Go SDK](../sdks/go/README.md) |
| PHP | HTTP client | [PHP SDK](../sdks/php/README.md) |
| Other languages | HTTP and JSON | [HTTP API](http-api.md) |

Find versioned packages and copyable commands in [Install PressJet](beta.md#choose-an-sdk).
See the [feature matrix](capabilities.md) for operation coverage by runtime and the
[release notes](release-notes.md) for independently published package versions.

The Rust, TypeScript, Python, Go and PHP SDKs can also run multi-signer agreements that you keep in your
own database. See [Signing with your own database](signing-library.md).

## Browser and edge

The WebAssembly SDK renders in-process with HTML or the native document format. Use its framework adapters if your templates are already React, Preact, Vue, or Svelte components. See [installation](beta.md#render-in-the-browser-or-on-an-edge-worker) and the [WASM SDK guide](../sdks/wasm/README.md) for loading the module and rendering.

The [VS Code preview extension](../tools/vscode/README.md) uses the local binary and source
anchors to preview HTML, native documents and templates while editing. The browser
[template builder](guides/visual-templates.md) supports edits and preview for its authoring subset.

## TypeScript and JavaScript

With the [package installed](beta.md#choose-an-sdk), send the content of `invoice.html` to your API. The constructor reads `PRESSJET_API_KEY` and `PRESSJET_URL` from the server process environment.

```js
import { readFile, writeFile } from "node:fs/promises";
import { Pressjet } from "pressjet";

const pressjet = new Pressjet();
const html = await readFile("invoice.html", "utf8");
await writeFile("invoice.pdf", await pressjet.html(html));
```

## Python

```python
import os
from pathlib import Path
from pressjet import Client

html = Path("invoice.html").read_text(encoding="utf-8")
with Client(api_key=os.environ["PRESSJET_API_KEY"], base_url="http://127.0.0.1:8080") as client:
    Path("invoice.pdf").write_bytes(client.html(html))
```

## Go

```go
package main

import (
    "context"
    "log"
    "os"

    pressjet "github.com/tonysantana1492/pressjet/sdks/go"
)

func main() {
    html, err := os.ReadFile("invoice.html")
    if err != nil {
        log.Fatal(err)
    }
    pdf, err := pressjet.NewClient().HTML(context.Background(), string(html), nil)
    if err != nil {
        log.Fatal(err)
    }
    if err := os.WriteFile("invoice.pdf", pdf, 0600); err != nil {
        log.Fatal(err)
    }
}
```

The Go client reads `PRESSJET_API_KEY` and `PRESSJET_URL` from the process environment.

## PHP

See the [complete PHP example](migrations/dompdf.md#replace-the-pdf-step) for rendering a local HTML file through Composer. Use the same client method with the output of a PHP view in your application.
