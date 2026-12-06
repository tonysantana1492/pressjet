# Integrations

Everything PressJet connects to, and the guide for each. PressJet is self-hosted: each
integration below runs with services you choose and operate.

## Storage

| Integration | Used for | Guide |
| --- | --- | --- |
| Your own database: PostgreSQL, MySQL, MongoDB, SQLite or any store with a version check | Keeping agreements with the [Signing API](signing-library.md). PressJet returns the state; you store it. Tested with PostgreSQL 18, MySQL 9 and MongoDB 8; SQLite has a runnable example. | [Databases for the Signing API](integrations/databases.md) |
| PostgreSQL | PressJet Sign and PressJet Cloud agreements, durable jobs and batches, multi-tenancy | [PressJet Sign](signing.md) · [Durable jobs](durable-jobs.md) · [Tenancy](guides/tenancy.md) |
| S3-compatible storage (AWS S3, MinIO and others), filesystem | PDFs of jobs, batches and saved documents, with presigned downloads | [Where PDFs are kept](durable-jobs.md#where-pdfs-are-kept) |

## Email, identity and sign-in

| Integration | Used for | Guide |
| --- | --- | --- |
| SMTP relay (STARTTLS or implicit TLS) | Invitations, reminders and completion emails | [Email delivery](cloud/email.md) |
| OpenID Connect single sign-on, Google and Microsoft sign-in, email sign-in links | Team members signing in to PressJet Cloud | [Team and sign-in](cloud/team-and-sign-in.md) |
| Authenticator apps (TOTP) with recovery codes | MFA for administrators and re-authentication at the point of signing | [Security and compliance](cloud/security-and-compliance.md) |
| Email one-time codes and private access codes | Proving a signer controls the invited mailbox | [Envelopes](cloud/envelopes.md) |
| eID Easy | Verifying signers' legal names with national eIDs and mobile IDs | [Certificates and qualified signatures](cloud/certificates.md#hosted-recipient-identity-through-eid-easy) |

## Signatures and trust services

| Integration | Used for | Guide |
| --- | --- | --- |
| PKCS#12 certificate files | The server's signing and sealing certificate | [Sign over HTTP](pdf-signatures.md#sign-over-http) |
| PKCS#11 hardware security modules, AWS KMS, Azure Key Vault, Google Cloud KMS | Keeping signing keys outside the application, from the Rust SDK | [Algorithms and trust](pdf-signatures.md#algorithms-and-trust) |
| Cloud Signature Consortium (CSC) providers | Signers using a remote certificate | [Remote certificates through CSC](cloud/certificates.md#remote-certificates-through-csc) |
| eID Easy | Advanced and qualified electronic signatures and ID cards | [Certificates and qualified signatures](cloud/certificates.md) |
| RFC 3161 timestamp authorities, OCSP and CRL | PAdES B-T, B-LT and B-LTA signatures | [PDF signatures](pdf-signatures.md) |

## Events, billing and monitoring

| Integration | Used for | Guide |
| --- | --- | --- |
| Signed webhooks (HMAC-SHA-256) | Render job and batch completion; agreement events | [Completion webhooks](durable-jobs.md#completion-webhooks) · [Agreement webhooks](cloud/webhooks-and-reports.md) |
| SIEM (NDJSON export) | Shipping the tamper-evident audit chain | [Security and compliance](cloud/security-and-compliance.md) |
| Stripe | Subscription plans and usage invoices in PressJet Cloud | [Organizations and billing](cloud/billing.md) |
| Prometheus, Kubernetes ServiceMonitor, KEDA | Metrics and autoscaling | [Observability](self-hosting.md#observability) · [Scaling](guides/scaling.md#on-kubernetes) |

## Deployment

| Integration | Guide |
| --- | --- |
| Docker and Docker Compose | [Self-host PressJet](self-hosting.md) |
| Kubernetes and the Helm chart | [Self-host PressJet](self-hosting.md) · [Scaling](guides/scaling.md) |
| Vercel (rendering API and signing demo) | [Deploy to Vercel](self-hosting.md#deploy-to-vercel) |
| Linux and macOS binaries, Windows through WSL 2 | [Install PressJet](beta.md) |

## Languages, frameworks and agents

| Integration | Guide |
| --- | --- |
| TypeScript and JavaScript, Python, Go, PHP | [SDKs](sdks.md) |
| Rust | [Rust SDK](guides/rust.md) |
| Browsers, Node.js and edge workers (WebAssembly) | [Browser and edge](guides/browser.md) |
| React, Preact, Vue, Svelte and react-pdf components | [Render framework components](guides/browser.md#render-framework-components) · [react-pdf](migrations/react-pdf.md) |
| Claude Code, Codex, Cursor and other MCP clients | [AI agents and MCP](agents/README.md) |
| VS Code | [SDKs](sdks.md) |

## Not available today

PressJet does not send SMS, offer SAML sign-in, call email provider APIs directly (use their
SMTP relay), or write to object stores other than S3-compatible ones. Ask in
[GitHub Discussions](https://github.com/tonysantana1492/pressjet/discussions) if you need one.
