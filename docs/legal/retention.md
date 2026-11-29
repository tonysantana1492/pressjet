# Pressjet Data Retention Policy

> Draft, not in force. See [README.md](README.md).

Effective [[EFFECTIVE_DATE]]

Pressjet keeps documents and rendered output in memory for processing and short-lived buffering.
It does not persist them in files, databases or object storage. The table describes the retention
settings required for the hosted service.

| Data | Where | Kept for | How it is deleted |
| --- | --- | --- | --- |
| Request bodies (documents, data, images, fonts, HTML attachments) | Process memory | Until processing finishes, subject to job deadlines | Released when processing ends, including if the client disconnects. No file, database or object storage copies |
| Rendered output (PDF, PNG, layout reports) | In-memory result cache, partitioned per API key | At most 60 seconds | Evicted on expiry or when the cache is full. Cleared on restart |
| Signing and verification results, including generated PDFs with signed verification codes | Process memory outside the result cache | Until processing and response delivery finish | Released after processing and delivery. Verification codes are stateless, so Pressjet keeps no registry of signed documents |
| API access log (time, request id, key id, operation, status, duration, bytes) | CloudWatch Logs, [[AWS_REGION]] | 30 days | Log group retention set to 30 days |
| Failure diagnostics (fixed operation and error codes) | Off in production (`PRESSJET_LOG_FAILURES=false`). When enabled for an investigation, CloudWatch Logs | 7 days | Log group retention set to 7 days |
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
  Server-stored templates, document archives and webhooks with retries would all count.

## Settings that implement this policy

These are the server settings that the hosted deployment must use:

```sh
PRESSJET_CACHE_TTL_MS=60000
PRESSJET_ISOLATE_JOBS=true
PRESSJET_ACCESS_LOG=true
PRESSJET_LOG_FAILURES=false
```

On AWS:

- CloudWatch log groups have 30-day (access) and 7-day (diagnostics) retention.
- ALB access logs are disabled.
- Containers run with a read-only root filesystem and no persistent volumes for the renderer.
- The renderer runs without swap or core dumps.
