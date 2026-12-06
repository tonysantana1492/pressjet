# Security and deployment boundaries

PressJet's native HTTP server authenticates requests, applies per-key operation, origin and
rate limits, and bounds input, output, concurrent work and time. The Linux service uses worker
processes with limited allocation and deadlines. Request-scoped caches are isolated per API
key, and workers that receive signing material are retired after use. TLS termination,
network isolation and downstream policy are deployment responsibilities.
[Server code](../crates/pressjet-server/src/server.rs) ·
[Worker pool](../crates/pressjet-server/src/pool.rs) ·
[Service checks](../crates/pressjet-server/tests/service.rs)

The native renderer accepts supplied resources and does not fetch websites or execute scripts
embedded in HTML. Local CLI input can read local assets and can execute a deliberately supplied
`.py`, `.js` or `.mjs` builder. Treat builders as code. Rust and WASM run within their
host's resource and trust boundary. A deployment can route specified HTML to a separate,
restricted WeasyPrint sidecar. TSA, revocation, notifications and other configured services
have their own network paths.
[Architecture](architecture.md) · [Deployment](self-hosting.md) ·
[CLI dispatch](../crates/pressjet-server/src/main.rs)

For signing, keep keys and trust anchors outside document storage and caller input. Restrict
signing, timestamp and validation permissions to the required interfaces. Maintain certificate
rotation and revocation policies. For electronic signing, authorize sender and recipient access,
handle personal data and verify the evidence and final artifact before relying on an agreement.
[Digital signatures](pdf-signatures.md) · [Electronic signing](signing-workflows.md)

Report suspected vulnerabilities privately via the [project security policy](../SECURITY.md).
The [standards matrix](standards.md) records the scope of independent tools used in CI.
