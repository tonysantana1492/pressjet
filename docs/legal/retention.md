# Pressjet Data Retention Policy

> Draft, not in force. See [README.md](README.md).

Effective [[EFFECTIVE_DATE]]

Pressjet keeps as little as it can. The rule is: **documents are never stored by the stateless render API**. The optional durable jobs and signing service, which do store documents, are not covered by this table (see [README.md](README.md)). Everything else
is kept only as long as the table below says, and then deleted automatically.

| Data | Where | Kept for | How it is deleted |
| --- | --- | --- | --- |
| Request bodies (documents, data, images, fonts, HTML attachments) | Process memory | Until the request finishes | Freed when the request ends. The stateless render API never writes them to disk, a database or object storage |
| Rendered output (PDF, PNG, layout reports) | In-memory result cache, partitioned per API key | At most 60 seconds | Evicted on expiry or when the cache is full. Cleared on restart |
| Signed and verified PDFs | Process memory | Until the request finishes | As above. Verification codes are stateless, so the stateless signing operation keeps no registry of signed documents |
| API access log (time, request id, key id, operation, status, duration, bytes) | CloudWatch Logs, [[AWS_REGION]] | 30 days | Log group retention set to 30 days |
| Failure diagnostics (structural reasons only, never document text) | Off in production (`PRESSJET_LOG_FAILURES=false`). When enabled for an investigation, CloudWatch Logs | 7 days | Log group retention set to 7 days |
| Load balancer access logs (which include client IPs) | Not enabled | — | — |
| Aggregate metrics (request counts and durations, with no key or customer) | Prometheus or CloudWatch Metrics | 15 months | Metric retention |
| Per-key usage totals for quotas and billing | Account database | While the account is open, then 30 days | Deleted with the account |
| Account data (name, email, company, API key ids and digests) | Account database | While the account is open, then 30 days | Deleted 30 days after closure, which allows for accidental closure |
| Invoices and tax records | Stripe; exported copies | 7 years | Deleted after the tax retention period |
| Support emails | Mailbox | 2 years after the last message | Manual yearly review |
| Database backups | Encrypted snapshots, [[AWS_REGION]] | 35 days | Rolling expiry. Deleted accounts disappear from backups within 35 days |

## Rules

- Customer Content is never placed in logs, metrics, crash reports, backups or support tooling.
  Engineers debug with synthetic documents only.
- A customer can ask for earlier deletion of account data at privacy@pressjet.dev, unless the law
  requires us to keep it (for example, invoices).
- A legal hold suspends deletion only for the data it names, and only for as long as it lasts.
- Any change that would store Customer Content needs this policy, the [DPA](dpa.md) and
  [subprocessors.md](subprocessors.md) updated first, and customers notified 30 days in advance.
  Enabling durable jobs, the signing service, server-stored templates or webhooks with retries in the hosted Service would count.

## Settings that implement this policy

These are the server settings that the hosted deployment must use:

```sh
PRESSJET_CACHE_TTL_MS=60000
PRESSJET_ACCESS_LOG=true
PRESSJET_LOG_FAILURES=false
```

On AWS:

- CloudWatch log groups have 30-day (access) and 7-day (diagnostics) retention.
- ALB access logs are disabled.
- Containers run with a read-only root filesystem and no persistent volumes for the renderer.
