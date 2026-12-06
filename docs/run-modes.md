# Choose where to run PressJet

PressJet runs in five places: the `pressjet` CLI on Linux and macOS, an HTTP server you deploy with Docker, Kubernetes or Vercel, the Node.js SDK's local renderer, the Rust crate inside your process, and WebAssembly in browsers and edge workers. All of them use the same engine and produce the same PDFs.

Start with the place that already owns the document data. An export button in an offline web app and a billing service that runs every night have different requirements.

| Mode | Use it when | What runs where |
| --- | --- | --- |
| CLI | A script or person exports files from a Linux or macOS machine | The `pressjet` executable reads local files and writes the PDF |
| Local Node.js renderer | One Linux app generates its own PDFs | Node launches the native renderer on demand |
| HTTP API | Multiple apps need a shared service or a language-independent contract | A Docker container or native binary runs in your infrastructure |
| Native Rust | A Rust process owns documents and resource policy | The in-process renderer returns bytes and typed errors |
| WebAssembly | The browser or an edge worker owns the document data | The caller loads the engine module and gets PDF bytes directly |

The CLI, HTTP API, Rust SDK and WebAssembly SDK accept HTML or native documents. The local Node.js renderer takes a native document. Start from HTML if you already have print templates and stylesheets. Use the [native format](document-format.md) when you build document layouts directly from data. If each record shares a stable design, [bind records to a template](templates.md).

## First render

- [Run the CLI on a local file](beta.md#print-your-first-pdf).
- [Start Docker and call the API](quickstart.md).
- [Install the Node.js SDK and platform package](beta.md#choose-an-sdk).
- [Embed the Rust renderer](guides/rust.md).
- [Load the WebAssembly module in your app](guides/browser.md).

## Prepare for production

With the HTTP API, plan [credentials, worker limits, and observability](self-hosting.md). Keep secret keys in the calling backend, and keep the [key type and allowed origin](self-hosting.md#api-keys) explicit if a browser needs access. For a browser-contained deployment, [use a worker and reuse the compiled module](guides/browser.md).
