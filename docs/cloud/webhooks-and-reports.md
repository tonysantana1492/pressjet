# Webhooks, events and reports

Receive signed webhooks when agreements change, follow the event stream, and export agreement reports. Part of [PressJet Cloud](../cloud.md).

## Events and reporting

The agreement list and `GET /cloud/v1/envelopes/{id}/thumbnail` display a small PNG of the first
page of the first document. The preview has the same workspace access rules as the agreement.
After a recipient clears the configured access checks, their first active review records a
`viewed` event. The signing worker records `expired` once for an overdue open agreement and stops
pending reminders. Both events appear in history, SSE replay and configured webhook deliveries.

Read a sender's events at `/cloud/v1/envelopes/{id}/events?after=0`, using the returned
cursor on the next request. The streaming variant accepts `Last-Event-ID` to replay later
events. Events record sending, recipient decisions, revocation and publication.

The signing service can also POST these events to configured webhooks. Set
`PRESSJET_SIGNING_WEBHOOKS_FILE` to a JSON file keyed by workspace and then destination
ID. Each destination has a `url` and a `secret`, which is a random 32-byte key encoded
as base64url without padding. Use HTTPS for deployed destinations. A local test
destination can use HTTP on a literal loopback address.

```json
{
  "demo-workspace": {
    "crm": {
      "url": "https://crm.example.com/webhooks/pressjet",
      "secret": "REPLACE_WITH_A_BASE64URL_ENCODED_32_BYTE_KEY"
    }
  }
}
```

Run `pressjet signing serve` with the same file on each replica. Restart the service to
load destination changes. Events created after a destination is registered get their own
delivery records. Changing a destination's URL disables delivery of records for the
previous URL. To rotate only the key, update the receiving service to accept both keys
temporarily and restart the sending replicas with the new key.

Each body contains `id`, `type`, `envelopeId`, `occurredAt` and the sender API path
`url`. Use `envelope.viewed` to track the first authorized review and `envelope.expired`
to track a missed deadline. `envelope.published` signals the final PDFs and evidence are ready. The receiving service verifies the
`PressJet-Webhook-Signature` header using
HMAC-SHA-256 over the exact bytes of `<timestamp>.<body>`. The timestamp is UNIX seconds
from `PressJet-Webhook-Timestamp`. Compare the signature to `v1=` followed by the
base64url digest without padding and reject stale timestamps. Each attempt refreshes
the timestamp while preserving the event body. Use the event ID to deduplicate and
the sender API to reconcile current state when deliveries arrive out of order.

For a Python receiver, the following example stores each authenticated event in a
durable inbox before acknowledging the request. Provision the inbox table once and
give each configured subscription a stable `source` value. Pass the raw body and the
configured, decoded keys to `enqueue_event`. Process the committed inbox rows
independently of the HTTP request.

```sql
CREATE TABLE pressjet_inbox (
  source TEXT NOT NULL,
  event_id INTEGER NOT NULL,
  body BLOB NOT NULL,
  PRIMARY KEY (source, event_id)
);
```

```python
import base64
import hmac
import json
import time

def enqueue_event(db, source, active_keys, timestamp, signature, raw_body):
    if (not timestamp or len(timestamp) > 20 or not timestamp.isascii()
            or not timestamp.isdecimal() or abs(time.time() - int(timestamp)) > 300):
        return 401
    if not signature or len(signature) != 46 or not signature.isascii():
        return 401
    signed = timestamp.encode("ascii") + b"." + raw_body
    valid = False
    for key in active_keys:
        digest = hmac.digest(key, signed, "sha256")
        encoded = base64.urlsafe_b64encode(digest).rstrip(b"=").decode("ascii")
        valid |= hmac.compare_digest(signature, "v1=" + encoded)
    if not valid:
        return 401
    with db:
        event = json.loads(raw_body)
        db.execute(
            "INSERT INTO pressjet_inbox (source, event_id, body) VALUES (?, ?, ?) "
            "ON CONFLICT (source, event_id) DO NOTHING",
            (source, event["id"], raw_body),
        )
    return 204
```

Return a 2xx response to acknowledge a delivery. The service retries failed requests
with backoff for up to five attempts. The sender's **Webhook deliveries** panel lists
attempts and lets the sender retry failures for an active destination. In the API, use
`GET /cloud/v1/envelopes/{id}/webhook-deliveries` to inspect status and attempt counts.
Pass the returned `after` cursor to read the next page. To retry a failed delivery
to a matching active destination, send
`POST /cloud/v1/envelopes/{id}/webhook-deliveries/{event}/{target}/retry`.
## Exportable agreement reports

Open **Reports** from the workspace and select a date range and, optionally, a primary document
template. Export the displayed figures as CSV or JSON. Organization administrators can export
an aggregate across workspaces or filter it to one workspace. Figures include agreements by
status, documents sent and completed, pending signatures, completion rate and mean completion
time in seconds. The report counts pending signers and witnesses, including later signing stages.

Use `GET /cloud/v1/reports/envelopes` with RFC 3339 `from` and `to` timestamps to filter by send
date. The upper bound is exclusive. Pass `template`, `scope=organization` and `workspace` as
needed, and use `format=csv` to download the CSV response directly.
