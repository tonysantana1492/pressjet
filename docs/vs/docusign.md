# PressJet vs Docusign

Docusign eSignature is a managed agreement service with an envelope REST API, SDK examples,
multiple documents per envelope, embedded and remote signing, Connect webhooks and signer
authentication options. PressJet runs comparable electronic signature workflows on your own
infrastructure, and also generates the documents being signed.

## Choose PressJet when

- Agreements and personal data must **stay on your servers**, or must live **in your own
  database** next to your application data ([Signing API](../signing-library.md)).
- You want to **generate and sign in one system**: render the contract from a template, send it
  for signature and seal the final PDF.
- You want **no per-envelope fee**: PressJet is free to self-host.
- You need [PressJet Cloud](../cloud.md) features: envelopes of up to 16 PDFs and 128 recipients
  with signer, approver, witness, reader and copy roles, reminders, embedded signing, signed
  webhooks, envelope templates, CSV bulk send, public forms, conditional workflows, teams with
  OIDC single sign-on and MFA, an audit chain, PAdES B-LTA seals, and advanced and qualified
  signatures through eID Easy and CSC.

## Choose Docusign when

- You want a **managed service** with its published compliance programs and a vendor that
  operates it. PressJet is self-hosted, and you validate your own deployment.
- You need **SMS delivery, mobile apps or in-person signing**, which PressJet does not offer, or
  ready-made connectors to other business systems.
- Your signers expect the Docusign experience, or your legal team has already approved it.

## Key differences

| | PressJet | Docusign eSignature |
| --- | --- | --- |
| Hosting | Your infrastructure | Managed |
| Where agreements live | PostgreSQL you run, or your own database | Docusign |
| Generate the documents | Yes: JSON, HTML, templates | Upload documents |
| Embedded signing and webhooks | Yes | Yes |
| Signer checks | Email codes, access codes, eID, MFA | Signer authentication options |
| Sealing | PAdES up to B-LTA with your certificate | — |
| SMS and mobile apps | No | — |

[Electronic signing overview](../signing-workflows.md) · [Signature feature matrix](../comparison.md#electronic-signature-feature-matrix)

[All comparisons](../comparison.md) · [Everything PressJet does](../features.md) · [Performance](../performance.md)
