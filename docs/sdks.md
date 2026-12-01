# SDKs

Choose a client for the language you already use. HTTP clients call a [PressJet server](self-hosting.md) with its base URL and a bearer key. Server-side code should keep that key in the application's secret configuration.

| SDK | Run options | Start here |
| --- | --- | --- |
| JavaScript / TypeScript | HTTP client or local Node.js renderer on supported Linux architectures | [TypeScript SDK](../sdks/typescript/README.md) |
| Python | HTTP client. Linux platform wheels also install the CLI. | [Python SDK](../sdks/python/README.md) |
| Go | HTTP client | [Go SDK](../sdks/go/README.md) |
| PHP | HTTP client | [PHP SDK](../sdks/php/README.md) |
| Other languages | HTTP and JSON | [HTTP API](http-api.md) |

Find versioned packages and copyable commands in [Install PressJet](beta.md#choose-an-sdk).

## Browser and edge

The WebAssembly SDK renders in-process with HTML or the native document format. Use its framework adapters if your templates are already React, Preact, Vue, or Svelte components. See [installation](beta.md#render-in-the-browser-or-on-an-edge-worker) and the [WASM SDK guide](../sdks/wasm/README.md) for loading the module and rendering.
