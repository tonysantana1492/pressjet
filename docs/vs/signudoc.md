# PressJet vs SignuDoc

SignuDoc is an MIT-licensed signing app you deploy to your own Vercel account, with an
upload and field-placement interface, sender and signer pages, Postgres, Vercel Blob and Resend,
signed webhooks, embedded signing and a PAdES organization seal. PressJet covers the same ground
with PressJet Cloud and adds document generation and a storage-neutral Signing API.

## Choose PressJet when

- Envelopes need **several documents** (up to 16) or many recipients (up to 128) with **roles**
  such as approver, witness, reader and copy.
- You want **envelope templates, CSV bulk send, public forms, conditional workflows**, teams with
  **SSO and MFA**, billing, or **qualified signatures** through eID Easy and CSC.
- You want to keep agreements in **your application's own database** with the
  [Signing API](../signing-library.md).
- You also **generate** the documents: JSON or HTML templates rendered by the same engine.
- You run on any infrastructure: Docker, Kubernetes or Vercel.

## Choose SignuDoc when

- You want a small signing app that deploys to **Vercel** with its Vercel-native storage and email
  providers.
- You prefer an **MIT** license for the whole application.
- One PDF per envelope is enough.

## Key differences

| | PressJet | SignuDoc |
| --- | --- | --- |
| Documents per envelope | Up to 16 | One |
| Roles | Signer, approver, witness, reader, copy | — |
| Templates, bulk send, forms | Yes | — |
| Storage | PostgreSQL, or your own database | Postgres, Vercel Blob |
| Email | Any SMTP relay | Resend |
| Document generation | Yes | — |
| License | FSL-1.1-ALv2, Apache 2.0 after two years | MIT |

[Electronic signing overview](../signing-workflows.md) · [Signature feature matrix](../comparison.md#electronic-signature-feature-matrix)

[All comparisons](../comparison.md) · [Everything PressJet does](../features.md) · [Performance](../performance.md)
