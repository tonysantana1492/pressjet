# Render inside an application

Run these examples with the same sample invoice and compare their pages with `pdftotext -layout`.
All three call the PressJet engine directly from the application.

- **Rust.** Run `cargo run --locked -p pressjet-engine --example in-process` from a checkout. The sample invokes the exported HTML compiler and engine request APIs.
- **Node.js.** Install the browser SDK tarball in an empty project and load the exported engine with `WebAssembly.compile`. Follow the [SDK package guide](../../sdks/wasm/README.md).
- **Python.** Install `wasmtime` into a virtual environment and run `python examples/in-process/wasm_invoice.py target/wasm32-wasip1/release/examples/browser_sdk.wasm invoice.pdf`. The renderer caches the compiled module. Each request gets its own bounded guest, and the sample uses temporary files for the WASI streams.

The Rust example uses a checkout dependency and the Python sample uses an installed Wasmtime runtime.
Record your operating system, architecture, cold compile time, repeated render time and peak memory
before selecting an integration for production.
