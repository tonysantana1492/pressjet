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
