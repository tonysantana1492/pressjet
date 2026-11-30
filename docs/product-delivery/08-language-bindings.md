# 08 · Evaluate in-process Rust, Node.js and Python integrations

Choose the first binding from a real application whose deployment, startup time or process overhead makes the existing CLI, HTTP SDKs or Wasm package a poor fit. Capture its target operating systems, CPU architectures, payload size and current integration cost.

| Track | First implementation slice | Shipping gate |
| --- | --- | --- |
| Rust | Carve out a small public API over the engine for native JSON and HTML, explicit fonts, byte output and typed diagnostics. Build a sample against the packaged crate in an empty workspace. | Document supported Rust versions, resource limits and stability commitments. Test error recovery and rendering from multiple threads using the documented ownership model. |
| Node.js | Benchmark the Wasm SDK first. If the application still misses its measured target, expose the same render result through a native addon with a stable Node ABI. Run blocking work off the JS event loop. | Clean install and render on every advertised OS/CPU pair. Verify cancellation or a documented bounded deadline, no event-loop stalls and parity with the Wasm and native invoices. |
| Python | Exercise an in-process Wasm-backed module against the existing Python client. Cache the compiled module and isolate guest instances by trust boundary. Return bytes and structured diagnostics. | Install the wheel in a clean virtual environment with the documented runtime dependency. Verify repeated calls, guest failure recovery, concurrent callers and native output parity. |

**Decision for each track.** Deliver a minimal application, versioned package manifest, licensing inventory and cold/warm measurements. Include packaging size, memory, CPU per valid PDF and maintenance cost for the target matrix. Graduate a binding only when it solves the recorded use case and passes 01. Keep the existing public client entry points compatible. Publish only the OS/CPU pairs exercised in the release job.

[Browser and edge SDK](02-browser-sdk.md) · [Release baseline](01-release-baseline.md)
