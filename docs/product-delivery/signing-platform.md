# PressJet signing platform delivery plan

Proposed work starting at 0.2.5 (f6e2834). Check items only after recording test
evidence. Keep current availability in [the catalog](../capabilities.md).
The first users are small teams sending recurring agreements and software teams
embedding signing in their own applications.

## Starting point and boundaries

Reuse [Cloud](../cloud.md), its sender and signer pages, the existing signing
worker, PostgreSQL, [the HTTP contract](../../spec/cloud.openapi.yaml), billing,
and verification. Keep self-hosting fully usable without a hosted account.
Keep delivery channels and business policy out of the PDF engine. Use one
validation path for the UI, API, templates and embedded flows. Preserve existing
envelopes, receipts and clients. Introduce optional fields and additive migrations
before enabling changes per workspace.

## 1. Establish the baseline and launch a private pilot

- [ ] PR 1. Add a repeatable browser journey using synthetic documents, two
  workspaces, a local mail sink and a test signing identity. Register, upload,
  place fields, send to two sequential signers, complete on a phone viewport,
  download and independently verify. Repeat with a generated template and
  parallel signers. Exercise decline, expiry, duplicate submission and retries.
  Check access boundaries for originals, previews, receipts and downloads.
- [ ] PR 2. Simplify first send and mobile completion. Add keyboard navigation,
  focus recovery, a next-required-field action, accessible errors, English and
  Spanish UI and email copy. Record the language and consent version used.
  Test at 360 px, with keyboard only, and on physical iOS and Android devices.
- [ ] PR 3. Prepare managed operations. Exercise signup, quotas, Stripe test
  events, email bounces, queue recovery, backup restoration, key rotation and
  rollback in staging. Assign owners for alerts and incident response. Verify
  [operational evidence](../cloud-validation.md) before taking real documents.

Pilot gate: complete both journeys with zero cross-workspace reads, duplicate
charges or duplicate finalizations. Verify every completed artifact. Record
median first-send time, completion rate, delivery failures, p95 seal latency
and cost per completed agreement. Keep document content and tokens out of metrics.
Proposed usability target: four of five new senders finish unaided within five
minutes. Publish actual sample size and failures internally.

## 2. Reduce manual document preparation

- [ ] PR 4. Add conditional visibility, required states and choice-group limits
  to versioned field definitions. Begin with same-recipient dependencies.
  Reject cycles and unknown references at publish time. Recompute on acceptance,
  exclude hidden answers from output and record the rule version in evidence.
  Test changing an answer after entering a dependent value.
- [ ] PR 5. Map native layout anchors, imported PDF form widgets before flattening
  and explicit text markers into editable field proposals. Require sender review
  for ambiguous matches. Test rotated pages, repeated labels, missing fonts and
  page breaks. Compare placement against rendered pages and the sealed PDF.
- [ ] PR 6. Collect requested attachments from recipients with size and type
  limits, quarantine, scanning, scoped access, retention and manifest hashes.
  Add a guided shared-device flow that clears the previous signer's session.
  Test interrupted uploads and handoff between recipients.

Gate: saved templates reproduce the approved fields. The browser and server
agree on every conditional case. No recipient can read another's private uploads.

## 3. Deliver an embedded product

- [ ] PR 7. Extend [signing sessions](../cloud/embedded-signing.md) with scoped
  preparation and template-editing sessions. Restrict actions, resources,
  origin and lifetime. Test revocation, stale drafts and concurrent edits.
- [ ] PR 8. Ship a browser TypeScript SDK with a React example, typed events,
  cleanup and recovery. Provide a sandbox with isolated keys, test documents
  and simulated delivery. Validate custom sender domains and approved redirect
  targets. Support per-customer branding within workspace policy.
- [ ] PR 9. Publish a runnable integration from HTML and data through field
  placement, embedded signing, verified webhook and independent PDF validation.
  Benchmark the full journey on small and large documents, reporting CPU,
  memory, latency and total cost including storage, email and trust services.

Gate: a new developer completes the example without operator access or a secret
in the browser. Replayed events create no duplicate downstream actions. A signed
document remains verifiable after the application is offline.

## 4. Expand according to pilot demand

- [ ] Add SMS invitations and one-time codes with consent, rate limits, provider
  failure handling and auditable delivery states. Test expired and reused codes.
- [ ] Start with one storage connector and one automation connector. Test token
  revocation, least-privilege access and idempotent export before adding more.
- [ ] Add SAML and SCIM alongside OIDC. Test deprovisioning, session termination
  and administrator recovery. Validate certificate trust in target readers with
  production providers. Track independent audits and contractual requirements
  separately from software delivery.

## Release discipline

For each PR, record fixtures, commands, results and rollback steps. Start with
the relevant scripts under `scripts/check-cloud-*.py` and the native signing
suite. Run the full affected CI matrix before merging. Compare PDF output,
performance and verification against the baseline on the same machine.
Stop rollout on isolation failures, invalid seals or lost evidence. Disable new
creation first and preserve completion and verification of in-flight agreements.
Choose release numbers after reviewing API compatibility and pilot results.
