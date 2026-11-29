# Pressjet Data Processing Addendum

> Draft, not in force. See [README.md](README.md).

Effective [[EFFECTIVE_DATE]]

This addendum (the "DPA") forms part of the [Terms of Service](terms.md) between the customer
("Customer") and Tony Santana, doing business as Pressjet ("Pressjet"). It applies whenever
Pressjet processes personal data in Customer Content on Customer's behalf. Where it conflicts with
the Terms, the DPA prevails.

## 1. Roles and scope

- Customer is the controller, or a processor acting for its own customers. Pressjet is the
  processor, or a subprocessor in that case.
- For the CCPA/CPRA, Pressjet is a "service provider". Annex I describes the processing.
- The laws covered are the GDPR, the UK GDPR, the Swiss FADP, the CCPA/CPRA and other applicable
  data protection laws ("Data Protection Law").

## 2. Pressjet's obligations

Pressjet will:

1. **Instructions.** Process personal data only on Customer's documented instructions. Requests to
   the API, and Customer's configuration, are those instructions. Pressjet will tell Customer if
   it believes an instruction breaks Data Protection Law.
2. **No other use.** Not use personal data for any other purpose: not to train models, profile
   people or advertise. Not sell or share it as the CCPA defines those terms. Not combine it with
   other data.
3. **Confidentiality.** Make sure everyone authorized to process personal data is bound by
   confidentiality.
4. **Security.** Apply the technical and organizational measures in Annex II (GDPR art. 32).
5. **Subprocessors.** Use only the subprocessors in [subprocessors.md](subprocessors.md), under
   written terms at least as protective as this DPA. Give at least 30 days' notice of a new
   subprocessor, by email or by updating that page with a change feed Customer can subscribe to.
   Customer may object on reasonable data-protection grounds. If the parties cannot resolve the
   objection, Customer may terminate the affected Service and receive a refund of prepaid fees for
   the remaining term.
6. **Data subject requests.** Help Customer answer requests from data subjects. Pressjet keeps no
   Customer Content beyond the periods in Annex I, so in practice there is usually nothing to
   retrieve or delete. Pressjet will pass on any request it receives directly.
7. **Breach notice.** Notify Customer without undue delay, and in any case within 48 hours of
   becoming aware of a personal data breach affecting Customer's data. Give the information
   Customer needs to meet its own obligations.
8. **Assessments.** Help with data protection impact assessments and consultations with
   authorities, as far as they concern the Service.
9. **Deletion.** At the end of the Service, delete personal data as Annex I describes, unless the
   law requires Pressjet to keep it.
10. **Audits.** Make available the information needed to show compliance with this DPA, including
    this document, Annex II and answers to reasonable security questionnaires. Allow an audit by
    Customer or an independent auditor, at Customer's cost, with 30 days' notice, no more than once
    a year unless a breach or an authority requires it.

## 3. International transfers

Pressjet operates from the United States. Where Data Protection Law restricts a transfer of
personal data from the EEA, the UK or Switzerland to Pressjet, the parties agree to:

- **EEA:** the Standard Contractual Clauses adopted by Commission Implementing Decision (EU)
  2021/914. Module 2 applies where Customer is a controller and Module 3 where it is a processor.
  Clause 7 (docking) applies. In Clause 9, option 2 (general authorization) applies, with the
  notice period in section 2.5. The optional wording in Clause 11 does not apply. In Clauses 17
  and 18, the law and courts of Ireland apply. Annexes I and II of this DPA complete Annexes I and
  II of the Clauses, and [subprocessors.md](subprocessors.md) completes Annex III.
- **UK:** the International Data Transfer Addendum issued by the UK Information Commissioner,
  incorporating the Clauses above.
- **Switzerland:** the Clauses above, with the FDPIC as the competent authority and references to
  the GDPR read as references to the FADP.

If Pressjet self-certifies under the EU-US Data Privacy Framework, that certification applies
first, and the Clauses apply as a fallback.

## 4. Customer's obligations

Customer:

- has a lawful basis for the processing and gives data subjects the required notices;
- sends only the personal data needed to produce its documents;
- keeps its own copy of source documents. Pressjet keeps no archive of them.

## 5. Liability and term

Liability under this DPA is subject to the limits in the Terms, except where Data Protection Law
does not allow them. This DPA lasts as long as Pressjet processes personal data for Customer.

---

## Annex I: Description of the processing

| Item | Description |
| --- | --- |
| Data exporter | Customer, as identified in its account |
| Data importer | Tony Santana d/b/a Pressjet, [[POSTAL_ADDRESS]], privacy@pressjet.dev |
| Data subjects | Whoever appears in the documents Customer renders, for example Customer's clients, tenants, employees, suppliers and signers |
| Categories of data | Whatever Customer puts in a document: typically names, postal and email addresses, phone numbers, identification and tax numbers, contract terms, amounts, bank references and signatures |
| Special categories | Not expected. Customer should not send them unless needed and lawful |
| Frequency | Continuous, per API request |
| Nature of processing | Receiving, validating, laying out, rendering to PDF/PNG, signing and stamping verification codes, and returning the result |
| Purpose | Providing the Service to Customer |
| Retention | **Request bodies:** in memory until processing ends, subject to job deadlines, even if the client disconnects. **Output:** eligible results are evicted from the in-memory cache within 60 seconds (`PRESSJET_CACHE_TTL_MS=60000`), partitioned per API key. Signing and verification results are excluded from the cache. **Access log:** request id, key id, operation, status, duration and byte counts, with no content, IP address or user agent, for 30 days. See [retention.md](retention.md) |
| Transfers to subprocessors | Hosting only, as listed in [subprocessors.md](subprocessors.md) |

## Annex II: Security measures

1. **Memory-only processing.** Documents and output are never written to disk, a database or
   object storage. Containers run with a read-only root filesystem. The renderer runs without
   core dumps or swap in the hosted deployment.
2. **Isolation.** The hosted deployment sets `PRESSJET_ISOLATE_JOBS=true` for a dedicated native
   worker per job and denies outbound network access. Worker settings are limited to configured
   fonts and verification keys. Private verification material is available only in disposable
   workers handling an authorized signing job. Documents use supplied or preloaded resources.
   The HTML reference renderer runs in a separate container without a network interface and is
   reached through a private socket.
3. **Bounded input.** Every document property is validated against a closed schema with limits on
   size, depth, page count and time. Workers that exceed their time limit are killed.
4. **Credentials.** API keys are stored only as SHA-256 digests, can be limited to specific
   operations, origins, rates and concurrency, and can be revoked at once. Signing keys are held
   only in process memory and are never returned or logged.
5. **Logging without content.** Logs never contain document content, request bodies, IP addresses
   or user agents. Third-party diagnostics from workers are discarded.
6. **Cache partitioning.** Cached output is keyed by a hash of the API key digest, the operation
   and the request, so one key can never receive another key's output. Responses carry
   `Cache-Control: private, no-store`.
7. **Encryption in transit.** All traffic to the API uses TLS 1.2 or later.
8. **Infrastructure.** The Service runs on AWS ([[AWS_REGION]]), with access limited to the
   operator. Administrative accounts use multi-factor authentication.
9. **Software supply chain.** Dependencies are limited to permissive licenses and checked in CI,
   images are built from pinned versions, and security reports are handled as in
   [SECURITY.md](../../SECURITY.md).
10. **Incident response.** Suspected breaches are investigated, contained and reported as in
    section 2.7.
