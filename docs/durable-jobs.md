---
badge: Pilot
---

# Durable render API pilot

Enable jobs alongside the regular PressJet API by setting `PRESSJET_JOBS_DATABASE_URL` to a
PostgreSQL DSN on a Unix socket or loopback. The API applies the existing renderer and worker
limits. Each secret key ID is a project. Use a stable ID for key rotation so the replacement can
read that project's jobs. Provision keys with `pressjet keys new --id my-project` and put the
printed key record in the existing keys file. Keep the bearer key in the calling service.

The [Compose pilot](../deploy/jobs.compose.yml) uses a PostgreSQL socket shared by the API
and the database. Set `PRESSJET_JOBS_POSTGRES_PASSWORD` to a random hexadecimal string and
`PRESSJET_PILOT_KEYS_FILE` to the absolute path of a JSON key file. Start with
`docker compose -f deploy/jobs.compose.yml up --build`. The host port is 8092 by default.
Use a TLS ingress for remote access.

## Get a PDF

```sh
curl --fail-with-body http://127.0.0.1:8092/v1/jobs \
  -H "Authorization: Bearer $PRESSJET_API_KEY" \
  -H "Idempotency-Key: invoice-604-v1" \
  -H 'Content-Type: application/json' \
  -d '{"version":1,"html":"<h1>Invoice 604</h1>"}'
```

The API returns `202` with an ID and status URL. Poll that URL with the same project key.
When the job succeeds, fetch the `pdf` URL with the same key. Duplicate submissions with the
same path, idempotency key and original body bytes return the existing job. Changing the path or
body returns `409`. For a stored template, POST the usual `{"version":1,"data":{...}}` to
`/v1/templates/{id}/jobs`. Each job captures the template bytes and digest when it is enqueued,
so the next deployment can activate a new revision while those jobs finish.

`GET /v1/jobs/usage` returns UTC daily submission, success and failure counts. The pilot accepts
up to 32 active and 1,000 daily jobs per project. Outputs up to 8 MiB are kept for
`PRESSJET_ARTIFACT_RETENTION_DAYS` (seven days by default). Job metadata and idempotency records
expire 30 days after completion, or when the PDF does if it is kept longer, so `0` keeps both the
PDFs and their jobs for ever. A job's expiry is fixed when it succeeds; changing the setting
applies to jobs that succeed afterwards.
An in-flight job resumes after the claim expires if the rendering process stops. Only the current
claim can commit a result. A render interrupted before commit can run again. Completion and
webhook enqueue use one database update, and metering counts the submitted job once. The local
worker wakes immediately after enqueue. A short poll recovers ready work from other replicas and
expired leases. Projects take turns: the next job comes from a project that has not been served
yet, or else from the one served longest ago, so one project's backlog does not hold up the
others' jobs.

## Batches

`POST /v1/templates/{id}/batch` renders one stored template for many records. It needs the jobs
database and a template in `PRESSJET_TEMPLATE_DIR`.

```sh
curl --fail-with-body http://127.0.0.1:8092/v1/templates/invoice/batch \
  -H "Authorization: Bearer $PRESSJET_API_KEY" \
  -H 'Content-Type: application/json' \
  -d '{"idempotencyKey":"invoices-2026-12","output":"files","records":[{"number":"INV-1"},{"number":"INV-2"}]}'
```

The answer is `202` with `{"id":"bat_…","state":"running","total":2,"output":"files","url":"/v1/batches/bat_…"}`.
`records` holds 1 to 10,000 objects, each the `data` of a template render, and the request is
limited to 4 MiB (`html::MAX_REQUEST_BYTES`, applied with `min()`, so `PRESSJET_MAX_REQUEST_BYTES` cannot raise it). The same `idempotencyKey` with the same request returns `200`
and the batch already queued, and with another request `409 idempotency_conflict`; the key may also
come in the `Idempotency-Key` header.

`GET /v1/batches/{id}` reports `state` (`running`, then `succeeded` when every record rendered,
`partial` when some did, `failed` when none did), the `total`, `succeeded` and `failed` counts, and
`errors`: for each failed record (up to 1,000) its `index` in `records`, counted from zero, its
`code` and `detail`. The other records are not affected. With `"output": "files"` (the default)
`documents` lists the ids of the records that succeeded, in order; each is a saved document whose
metadata names the `batch` and the record's `index`, kept for `PRESSJET_ARTIFACT_RETENTION_DAYS`
like any saved document. With `"output": "merged"` the batch queues one more job when
the last record has finished: it joins the records' PDFs, in order, into one document with a
bookmark titled `Record 1`, `Record 2` and so on for each, and `merged` holds that document's id.
Records that failed are left out of it. The merged PDF may have at most `PRESSJET_MAX_PAGES` pages
and `PRESSJET_MAX_RESPONSE_BYTES` bytes; a batch that goes beyond them ends `failed` with the
reason in `errors` (with an `index` of `null`), and its records' PDFs are removed by the next
cleanup after the merge, whichever way it ends. A merged batch of more records than
`PRESSJET_MAX_PAGES` is refused when it is submitted with `422 limit_exceeded`, since every record
is at least a page. A batch and its job rows, and so the counts in its status, are kept for 30 days
after they finish; the documents of a `files` batch follow `PRESSJET_ARTIFACT_RETENTION_DAYS`
instead, so they may go earlier or last longer than the status that lists them.

Run this version on every replica before the first batch is queued: a replica of an older version
claims a batch's records and its merge job and fails them, because it does not know them. The
upgrade adds columns and indexes without taking a lock on existing jobs, so replicas of both
versions can run while the rolling update goes on, as long as no batch is submitted.

`CREATE INDEX` without `CONCURRENTLY` blocks writes to `pressjet_jobs` while it builds. The upgrade
creates its indexes that way, only when they are missing, which is quick on a small table. On a
large existing table create them first, out of band, and the upgrade then skips them (run each
statement on its own, outside a transaction):

```sql
CREATE INDEX CONCURRENTLY IF NOT EXISTS pressjet_jobs_claim ON pressjet_jobs (project, ready_at, id)
    WHERE state IN ('queued', 'running');
CREATE INDEX CONCURRENTLY IF NOT EXISTS pressjet_jobs_running ON pressjet_jobs (project)
    WHERE state = 'running';
CREATE INDEX CONCURRENTLY IF NOT EXISTS pressjet_jobs_ready_operation ON pressjet_jobs (operation, ready_at)
    WHERE state IN ('queued', 'running');
CREATE INDEX CONCURRENTLY IF NOT EXISTS pressjet_jobs_batch_pending ON pressjet_jobs (batch_id)
    WHERE batch_id IS NOT NULL AND state IN ('queued', 'running');
CREATE INDEX CONCURRENTLY IF NOT EXISTS pressjet_jobs_active_plain ON pressjet_jobs (project)
    WHERE state IN ('queued', 'running') AND batch_id IS NULL;
CREATE INDEX CONCURRENTLY IF NOT EXISTS pressjet_jobs_active_batch ON pressjet_jobs (project)
    WHERE state IN ('queued', 'running') AND batch_index IS NOT NULL;
CREATE INDEX CONCURRENTLY IF NOT EXISTS pressjet_jobs_daily_batch ON pressjet_jobs (project, created_at)
    WHERE batch_index IS NOT NULL;
```

An index that failed halfway is left invalid; drop it and run its statement again.

A batch is queued with all its records in one transaction: the batch row, and one row of
`pressjet_jobs` for each record, written by one multi-row `INSERT … SELECT FROM unnest(…)`, so a
batch is never left with some of its records. Each record is a job like any other: it is claimed
with `FOR UPDATE SKIP LOCKED`, retried with a backoff, and runs again after the claim expires when
the server stops, and the project's jobs take turns with those of other projects. A record's
document id is chosen when the batch is queued, so a retry writes the same PDF key and
makes no second document. The template is stored once with the batch, not in every record. Batch
records do not count toward the 32 active and 1,000 daily jobs a project may queue by hand; a
project may have 20,000 records waiting or running and queue 100,000 a day, beyond which a batch is
refused with `429 job_quota`. With `"webhook": true`, and a receiver configured for the project
below, one `batch.<state>` notice (`batch.succeeded`, `batch.partial` or `batch.failed`) is sent
when the batch finishes, signed as the job notices are; without a receiver the flag is ignored.

A worker renders one record at a time, so a batch of 1,000 invoices of two pages takes about half a
minute on one process; start more replicas to share a larger one.

Every worker keeps up to 64 parsed templates, counted at ten times their text since that is about
what they take once parsed (so about 1.6 MiB of template text at most), the least recently
used dropped first, so the template of a batch is parsed once by each worker instead of once for
each record.

The processor time per PDF, measured with `python3 scripts/check-batches.py --measure` on one
Linux host (Docker, cgroup v2; the gallery `invoice`, two pages, 1,000 records one at a time,
median of three rounds, from the containers' cgroup counters):

| 1,000 PDFs | Pressjet container | Pressjet, PostgreSQL and MinIO |
| --- | --- | --- |
| single renders, `POST /v1/templates/invoice/render` | 1.9 ms per PDF | 2.1 ms per PDF |
| single renders that keep the PDF (`"store": true`) | 4.3 ms per PDF | 8.8 ms per PDF |
| one batch of 1,000 records (`"output": "files"`) | 3.9 ms per PDF | 14.5 ms per PDF |

A batch keeps every PDF as a document, so it is compared with the renders that keep theirs: the
Pressjet process spends about the same, 4.3 and 3.9 ms per PDF (a stored PDF is counted for its pages by
a worker and uploaded to the store), but counting PostgreSQL and MinIO the whole stack spends about two thirds
more for a batch (the share of each was not measured separately; the claim query of a worker does not scale with the queue, see [scaling](guides/scaling.md)). Next to renders that keep nothing, a batch is not cheaper: it
spends 2.1 times the CPU of the Pressjet container, and the cost is the persistence a batch gives
(its records survive a restart, and its PDFs are kept) rather than rendering. A batch is chosen
for that, and for its single request, not for a saving of processor time.

## Roles and fairness

A process claims jobs unless `PRESSJET_ROLE=api`; `PRESSJET_ROLE=worker` claims them and serves only
`/health` and `/metrics`. A claim takes the waiting job of the project that has the fewest jobs
running, then the one that has waited longest, so a project with a large batch queued does not
hold back another project's single jobs. See [scaling](guides/scaling.md).

## Where PDFs are kept

A succeeded job's PDF goes to the artifact store chosen with `PRESSJET_ARTIFACT_STORE`: the table
`pressjet_artifacts` in the jobs database (`postgres`, the default), files under
`PRESSJET_ARTIFACT_DIR` (`file`) or an S3-compatible bucket (`s3`). See
[server configuration](guides/server-configuration.md#durable-jobs).
Each job has one key, `<project>/<yyyy>/<mm>/<job id>.pdf`. The worker stores the PDF first, then
marks the job succeeded in the same database update that records the key, size and SHA-256, so a
job is never succeeded without its PDF.

When the store cannot be reached, the job goes back to the queue with a backoff, without spending
an attempt, and stays `queued` until the store is back. Each retry renders the job again before it
reaches the store, so during an outage a job is rendered once per retry: the worker pauses two
seconds after each failed upload, and the job's own wait grows with its age, up to a minute. A
worker stopped between storing and committing leaves a key that nothing serves; the retry writes
the same key again. The claim's lease is renewed before the upload, so a slow store does not let
another replica render the job again; an upload that takes longer than the render timeout counts
as a store that is down. An expired PDF the store will not delete is logged and tried again at the
next cleanup, while the other expired PDFs, rows and tickets are still removed. With `s3`, a
connection that fails or times out and an answer of `5xx`, `408` or `429` mean the store is down;
any other `4xx`, such as a wrong key (`403`) or a missing bucket (`404`), is a refusal and spends
the attempt. With `PRESSJET_ARTIFACT_REDIRECT=true`, an API-key download of an `s3` PDF is a `302`
to a presigned URL that works for one hour. Jobs finished
before the artifact store keep their PDF in their row for seven days, as before, so an upgrade
needs no data migration.

## Completion webhooks

An operator can mount a JSON file at `PRESSJET_JOBS_WEBHOOKS_FILE`. Map each project ID to
`{"url":"https://example.org/pressjet","secret":"..."}`, using 32 random bytes encoded as unpadded
base64url for the secret. Use the receiver's own endpoint. Each completion sends only job metadata.
The HTTP pilot permits loopback receivers for local tests.

Verify `PressJet-Webhook-Signature` against the base64url HMAC-SHA256 of
`<PressJet-Webhook-Timestamp>.<raw body>`. Compare in constant time, apply a short timestamp
window and deduplicate on the job ID and event type. A non-2xx response is retried with bounded
exponential backoff and jitter. A receiver can see the same event again after a lost acknowledgement.
Each instance sends up to eight notifications at once, one at a time to each receiver (the same
scheme, host and port), so a slow receiver delays only its own projects. After five failures in a
row a receiver gets no notifications for 60 seconds; they wait in the outbox meanwhile and their
retry count is not spent.

The integration check runs against a disposable database using the URL in
`PRESSJET_JOBS_DATABASE_URL`, once for each artifact store.

```sh
python3 scripts/check-durable-jobs.py target/release/pressjet
python3 scripts/check-durable-jobs.py target/release/pressjet --store file
```

The `s3` store is checked against MinIO and PostgreSQL from `deploy/storage.compose.yml`, which
the check starts and removes itself (Docker with Compose is needed): 50 jobs, their objects and
SHA-256, an API download, a redirect download and a MinIO outage.

```sh
python3 scripts/check-artifact-store.py target/release/pressjet
```

Batches are checked against the whole stack of `deploy/storage.compose.yml`, which the check builds
from this checkout, starts and removes (Docker with Compose is needed): a batch of 1,000 records,
one with an invalid record, a merged PDF with 1,000 bookmarks, a repeated request, and the server
killed in the middle of a batch and started again.

```sh
python3 scripts/check-batches.py
```
