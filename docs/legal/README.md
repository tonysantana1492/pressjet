# Legal documents for a hosted PressJet service

**Status: draft, not in force.** These documents are for a hosted PressJet API, which is not
offered yet. Self-hosted PressJet, including the self-hosted [PressJet Cloud](../cloud.md) signing
platform, is covered only by the licenses in [licensing.md](../licensing.md). A lawyer admitted in the United
States, with GDPR experience, should review these drafts before the hosted service takes payment or
customer documents. Then publish them on the site and link them from the footer.

| Document | Purpose |
| --- | --- |
| [terms.md](terms.md) | Terms of Service: the contract with every customer |
| [privacy.md](privacy.md) | Privacy Policy: what Pressjet collects as a controller (accounts, billing, site) |
| [dpa.md](dpa.md) | Data Processing Addendum: how Pressjet processes customers' documents as a processor (GDPR art. 28, CCPA service provider) |
| [subprocessors.md](subprocessors.md) | Subprocessors and where they process data |
| [retention.md](retention.md) | What is kept, where and for how long |
| [trademark.md](trademark.md) | Preliminary clearance search for the "Pressjet" name, and steps to register it |

## Facts these drafts rely on

They describe the code as it is in this repository. If the code changes, update them in the same
pull request.

- The stateless render API holds request bodies and documents only in memory and does not write
  them to disk, a database or object storage.
- The code also has optional features that store data when an operator enables them, and these
  drafts do not yet describe them: durable render jobs (`PRESSJET_JOBS_DATABASE_URL`), which keep
  succeeded PDFs in an artifact store (PostgreSQL, files or S3-compatible) and job metadata;
  the signing service (`PRESSJET_SIGNING_DATABASE_URL`), which stores agreements, PDFs, evidence
  and acceptance receipts that include the signer's IP address and browser; templates read from
  `PRESSJET_TEMPLATE_DIR`; completion webhooks; and per-project job usage counts. The text below
  applies to the stateless render API only.
- The only copy of output is the in-memory result cache, partitioned per API key, with a TTL of
  at most 1 hour (`PRESSJET_CACHE_TTL_MS`).
- The access log records request id, key id, operation, status, duration and byte counts. It
  records no IP address, user agent or document content.
- API keys are stored only as SHA-256 digests.
- Verification codes are stateless. The stateless signing operation keeps no record of the documents it signed. The signing service keeps its own records, as above.

The drafts also commit the AWS deployment to specific settings. [retention.md](retention.md#settings-that-implement-this-policy)
lists them, and the infrastructure must match before launch:

- a 60 s cache TTL;
- failure logging off;
- CloudWatch retention of 30 and 7 days;
- ALB access logs off;
- read-only containers;
- TLS 1.2+;
- MFA on admin accounts.

Using the optional features listed under the facts above in the hosted service would need new
text.

## Placeholders to fill before publishing

| Placeholder | Meaning |
| --- | --- |
| `[[EFFECTIVE_DATE]]` | Date the documents take effect |
| `[[STATE]]` | US state whose law governs and whose courts hear disputes |
| `[[POSTAL_ADDRESS]]` | Postal address for legal notices (a registered agent or virtual address is fine) |
| `[[AWS_REGION]]` | AWS region or regions that run the API |
| `[[EU_REPRESENTATIVE]]` | EU representative under GDPR art. 27, if one is required (see below) |

## Open decisions for the lawyer

1. **Operating entity.** The drafts name Tony Santana as an individual doing business as
   Pressjet. Before charging customers, consider forming an LLC to limit personal liability. If you
   form one, assign the code and the brand to it (see `NOTICE`) and replace the party name in every
   document.
2. **EU customers and transfers.** Pressjet operates from the United States. For EU, UK and Swiss
   customers, the DPA relies on the EU Standard Contractual Clauses (with the UK Addendum and the
   Swiss amendments). Self-certifying under the EU-US Data Privacy Framework is an alternative that
   simplifies sales. Running EU customers in an EU AWS region reduces, but does not remove, the
   transfer question.
3. **Art. 27 representative.** A non-EU processor that regularly serves EU customers may need an
   EU representative. Confirm whether this applies, and appoint one if so.
4. **US state privacy laws.** The CCPA/CPRA thresholds (such as $25M+ revenue) probably do not
   apply yet. The DPA still includes service-provider terms, because customers ask for them.
5. **Sanctions and export.** The terms forbid use from sanctioned countries and by listed persons.
   Stripe screens payments. Confirm whether the cryptography (Ed25519, RSA signatures, TLS) needs
   any classification or notice for the hosted service.
