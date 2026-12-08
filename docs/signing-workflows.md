# Electronic signing

PressJet runs electronic signature workflows on your own infrastructure. Send an agreement to
one or many people, let each review and sign in the order you choose, record their consent, and
finish with a PDF sealed by your organization's certificate and signed evidence of every step.
There are three ways to run it, from a complete platform with its own pages to an API that leaves
storage and screens to your application.

| | [PressJet Sign](signing.md) | [PressJet Cloud](cloud.md) | [Signing API](signing-library.md) |
| --- | --- | --- | --- |
| What it is | A signing server with sender and signer pages | A full e-signature platform on the same server | Stateless signing calls on the rendering server, or in your Rust process |
| Where agreements live | PostgreSQL, managed by PressJet | PostgreSQL, managed by PressJet | Your database, any engine. [Tested recipes](integrations/databases.md) |
| Screens | Sender dashboard and signer pages, or your own | Sender panel with visual field placement, signer pages, embedded signing | Yours, with a [sample signer page](signing-library.md#the-signers-page) |
| Documents | One template-based document | Up to 16 uploaded PDFs per envelope | A template or your own PDF with signature boxes |
| Signers | Up to 32, sequential or parallel stages | Up to 128 recipients: signers, approvers, witnesses, readers and copies | Up to 32, in order |
| Signatures | Typed names and initials | Typed or drawn, eleven field types, personal certificates, CSC remote signing, eID Easy advanced and qualified signatures | Typed or drawn signatures and initials |
| Delivery | Email through your SMTP relay, or links you share | Email with reminders and deadlines, delegation and reassignment | Effects your application delivers |
| Signer checks | Possession of the invitation link | Email codes, private access codes, eID checks, MFA at the point of signing | Your application's sign-in |
| Integration | Panel links from your backend | Webhooks, event stream, embedded signing, reports, integration keys | Your code calls the API |
| Reuse and scale | Signing templates | Envelope templates, CSV bulk send, public forms, conditional workflows | Your code |
| Teams | Projects with API keys | Workspaces, roles, OIDC SSO, Google and Microsoft sign-in, billing | Your application's users |
| Evidence | Sealed PDF and CMS evidence | Sealed PDF up to PAdES B-LTA, completion certificate, audit chain with SIEM export, public verification page | Sealed PDF, CMS evidence and an event chain you can verify offline |

Choose **PressJet Sign** to add signing to a product quickly with ready-made pages, **PressJet
Cloud** when your team needs a DocuSign-style platform it hosts itself, and the **Signing API**
when your application already has users, storage and email and the agreements must live next to
your data. All three run in the [current release image](beta.md) and are free to self-host.

## What every mode records

- The exact document each person reviewed, bound by its SHA-256.
- Each decision, the consent text and version shown, and the time.
- A sealed final PDF signed with your organization's certificate.
- CMS-signed evidence that anyone with your trust anchor can verify offline with the
  [bundled verifier](#verify-the-final-artifacts).

PressJet records this evidence; whether a signature meets the requirements of ESIGN, UETA, eIDAS
or another framework depends on how you identify signers and run the process. For signatures
made with a certificate over the PDF itself, see [PDF signatures](pdf-signatures.md).

## Which API is which

The three modes have separate APIs. Two of them use the `/v1/signing/` prefix on different servers.

| Mode | Server | Routes | Reference |
| --- | --- | --- | --- |
| Signing API | `pressjet serve` (the rendering server) | `POST /v1/signing/prepare`, `open`, `view`, `decide`, `revoke`, `seal`, `void`, `void-copy`, `effects`, `verify` | [Guide](signing-library.md) · [OpenAPI](/docs/spec/openapi.yaml) |
| PressJet Sign | `pressjet signing serve` | Sender, recipient and panel routes under `/v1/signing/` | [Route reference](signing-api.md) |
| PressJet Cloud | `pressjet signing serve`, the same process | `/cloud/v1/` envelopes, templates, forms, workflows, webhooks, team and billing | [Guides](cloud.md) · [OpenAPI](/docs/spec/cloud.openapi.yaml) |

## Follow the agreement lifecycle

1. **Prepare the exact document.** Resolve the template data or upload the PDF, validate
   fields and positions, then bind the review to its SHA-256. Keep the original bytes and
   revision available for the signer.
2. **Invite participants.** A bearer token authorizes the specified invitation. In PressJet Sign, everyone in a signing stage can act as soon as that stage opens.
   The default window is seven days. The Signing API accepts a configured future
   expiry up to 365 days. Expiration is evaluated against the transition clock.
3. **Capture the decision.** Return the review ID and PDF hash, consent and consent version,
   the mark and any prior receipt required for continuity. The state machine checks roles,
   turn order and competing state updates. A repeated decision can return the original receipt.
4. **Seal and publish.** Bind the rendered marks and exact PDF to the accepted state, seal the
   finished PDF and sign the evidence. Publish artifacts with the committed agreement. In the
   Signing API, an application can issue a separately derived voided copy while
   preserving the previously sealed bytes and history.

[Envelope rules and tests](../crates/pressjet-engine/src/envelope/rules.rs) ·
[Document preparation](../crates/pressjet-engine/src/envelope/prepare.rs) ·
[Sealing tests](../crates/pressjet-engine/src/envelope/tests/seal.rs) ·
[PressJet Sign integration check](../scripts/check-native-signing.py)

## Own identity, storage and delivery

Invitation access shows possession of the token. Your application determines how to establish
a signer's identity, tenancy and authority, and what written consent and evidence it requires.
PressJet Sign can observe request metadata, including IP with a configured trusted proxy. In the
Signing API the application supplies signer metadata and controls how artifacts and
personal data are presented, retained and deleted. A server with both the database and its
keys can alter state. A valid old envelope can also be replayed by an integrator without
appropriate sequence controls. Separate keys from storage and commit the state transition and
outbox atomically.

With the Signing API, the [PostgreSQL, MySQL and MongoDB recipes](integrations/databases.md) are
tested end to end in CI, and SQLite has a runnable example app. They demonstrate compare-and-swap,
idempotent insertion, event persistence and safe replay under the app's transaction model.
The stateless service itself makes no database connection for these routes. Use an
application-owned authentication and notification provider.
[Recipe checker](../scripts/check-signing-recipes.py) ·
[SQLite example](../examples/signing/own-database) ·
[SDK and Rust methods](signing-library.md) · [Independent evidence verifier](../scripts/verify_signing_agreement.py)

## Verify the final artifacts

Verify the certificate and signature over the final PDF, then check the CMS evidence against
a trust anchor you supply. The evidence carries the original and sealed PDF hashes, receipts
and identifiers for the agreement. For the Signing API, verify the stored event
chain when you need to check the sequence of transitions. An authorized party can independently
check the delivered PDF and evidence with the repository verifier and pyHanko.

```sh
python3 scripts/verify_signing_agreement.py sealed.pdf evidence.p7m \
  --trust-anchor root.pem --original original.pdf --events events.json
```

Pass the original PDF and, for v2, the events when those files are available. Trust the
recipient's approved anchor. A self-issued fixture certificate requires explicit trust.
[Verifier implementation](../scripts/verify_signing_agreement.py) ·
[Verifier tests](../scripts/tests/test_verify_signing_agreement.py) ·
[Signing API evidence](signing-library.md#what-is-guaranteed)
