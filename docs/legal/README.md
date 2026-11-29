# Legal documents for Hosted Pressjet

**Status: draft, not in force.** These documents are for the hosted Pressjet API
([roadmap](../roadmap.md), "Hosted Pressjet"), which does not exist yet. Self-hosted Pressjet is
covered only by the licenses in [licensing.md](../licensing.md). A lawyer admitted in the United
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

- Request bodies and documents are held only in memory and never written to disk or a database.
  The server has no database or object storage.
- Eligible output may be cached in memory per API key. Entries expire and are purged at the
  configured TTL, which defaults to 60 seconds and can be increased for self-hosted deployments.
  Signing and verification results are excluded from this cache.
- The access log records request id, key id, operation, status, duration and byte counts. It
  records no IP address, user agent or document content.
- API keys are stored only as SHA-256 digests.
- Verification codes are stateless. Pressjet keeps no record of the documents it signed.

The drafts also commit the AWS deployment to specific settings. [retention.md](retention.md#settings-that-implement-this-policy)
lists them, and the infrastructure must match before launch:

- a 60 s cache TTL;
- a dedicated worker per job and deny-by-default outbound traffic;
- failure logging off;
- CloudWatch retention of 30 and 7 days;
- ALB access logs off;
- read-only containers, with swap and core dumps disabled for the renderer;
- TLS 1.2+;
- MFA on admin accounts.

Changes that would need new text include templates stored on the server, document storage,
webhooks and per-customer usage metering.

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
