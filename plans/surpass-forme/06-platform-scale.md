# Platform and Scale Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Stateless render nodes with pluggable output storage, saved documents, batch rendering, a fair and observable job queue, and tenancy with quotas — in the open server.

**Architecture:** Job output leaves the `pressjet_jobs.pdf` column for an `ArtifactStore` trait (PostgreSQL, filesystem, S3-compatible). The server gains a role switch so API nodes and job workers scale separately on one PostgreSQL. Tenancy (organizations, projects, keys, usage, quotas, stored templates) is a second auth backend beside today's key file, driven by an admin API that the console uses.

**Tech Stack:** Rust 1.100, axum 0.8, tokio-postgres 0.7, ureq 3 with rustls (already a dependency; used for S3), PostgreSQL 17, MinIO for tests.

**Spec:** `plans/surpass-forme/00-design.md` (gaps G15–G16).

## Global Constraints

- Defaults do not change: without the new variables the server behaves as on `bdad1e4` (key file auth, PDFs in PostgreSQL, one role).
- No new cloud SDK dependency: S3 requests are signed with SigV4 in `artifact/s3.rs` using the `hmac` and `sha2` crates already in the tree.
- Secrets come from files (`*_FILE` variables), never from logs, metrics labels or error bodies.
- Every query that claims work uses `FOR UPDATE SKIP LOCKED`, as `server/jobs.rs:471` does.
- Schema changes are additive and idempotent, in the style of `server/jobs/schema.sql` (no table lock on restart).
- `$CARGO`, `$BIN` and the gates are defined in `00-design.md` §6–§7.

## Review Focus

- The object store is down when a job finishes: the job is retried with backoff and never marked `succeeded` without its artifact.
- A worker is killed between upload and commit: the retry overwrites the same key; no orphan is served.
- A batch of 10,000 records where record 4,317 fails validation: the others complete, the batch reports that record's index and error.
- Two projects, one sending 5,000 jobs and one sending 5: the small one is not starved.
- A project at its quota: `429 quota_exceeded` with `limit`, `used`, `resetsAt`; nothing is rendered or counted.

---

### Task 1: `ArtifactStore` with PostgreSQL and filesystem backends

**Files:**
- Create: `crates/pressjet-server/src/artifact/mod.rs`, `artifact/postgres.rs`, `artifact/file.rs`
- Modify: `crates/pressjet-server/src/server/jobs.rs` (write and read through the store), `server/jobs/schema.sql` (columns `artifact_key text`, `artifact_bytes bigint`, `artifact_sha256 bytea`, `expires_at timestamptz`), `crates/pressjet-server/src/config.rs`, `docs/guides/server-configuration.md`, `docs/durable-jobs.md`

**Interfaces:**
- Produces:

```rust
pub struct Stored { pub key: String, pub bytes: u64, pub sha256: [u8; 32] }
#[async_trait::async_trait]            // or boxed futures, matching the crate's existing style
pub trait ArtifactStore: Send + Sync {
    async fn put(&self, key: &str, pdf: &[u8]) -> Result<Stored, StoreError>;
    async fn get(&self, key: &str) -> Result<Option<Vec<u8>>, StoreError>;
    async fn delete(&self, key: &str) -> Result<(), StoreError>;
    /// A time-limited URL the client can download from directly, when the backend has one.
    fn download_url(&self, key: &str, expires_in: Duration) -> Option<String>;
}
pub enum StoreError { Unavailable(String), Refused(String) }
```

Keys are `<project>/<yyyy>/<mm>/<job id>.pdf`. Variables: `PRESSJET_ARTIFACT_STORE=postgres|file|s3` (default `postgres`), `PRESSJET_ARTIFACT_DIR`, `PRESSJET_ARTIFACT_RETENTION_DAYS` (default 30, 0 keeps forever).

- [ ] **Step 1: Write the failing tests** in `artifact/file.rs`: `put_then_get_returns_the_same_bytes_and_hash`; `get_of_a_missing_key_is_none`; `keys_cannot_escape_the_directory` (`put("../x.pdf", …)` is `Refused`); `put_is_atomic` (a reader never sees a partial file: written to a temporary name, then renamed).
- [ ] **Step 2: Run** `$CARGO test -p pressjet-server artifact`. Expected: FAIL.
- [ ] **Step 3: Implement both backends.** `postgres` stores in a new table `pressjet_artifacts (key text primary key, pdf bytea, created_at)`. Rows that still hold `pressjet_jobs.pdf` are read from there, so no data migration is needed.
- [ ] **Step 4: Route jobs through the store.** `render_one` uploads, then commits `state = 'succeeded'` with the artifact columns in one statement; an upload failure reschedules the job (`ready_at` backoff) and keeps `state = 'queued'`. `cleanup` deletes artifacts past `expires_at` before deleting rows.
- [ ] **Step 5: Run** `python3 scripts/check-durable-jobs.py` with `postgres` and with `file`. Expected: PASS in both.
- [ ] **Step 6: Commit.** `feat(server): artifact store trait with PostgreSQL and filesystem backends`

### Task 2: S3-compatible backend

**Files:**
- Create: `crates/pressjet-server/src/artifact/s3.rs`, `artifact/sigv4.rs`, `scripts/check-artifact-store.py`, `deploy/storage.compose.yml` (server, PostgreSQL, MinIO)
- Modify: `crates/pressjet-server/src/config.rs`, `.github/workflows/ci.yml` (job `artifact-store`), `docs/self-hosting.md`

**Interfaces:**
- Produces: variables `PRESSJET_S3_ENDPOINT`, `PRESSJET_S3_BUCKET`, `PRESSJET_S3_REGION`, `PRESSJET_S3_ACCESS_KEY_ID`, `PRESSJET_S3_SECRET_ACCESS_KEY_FILE`, `PRESSJET_S3_PATH_STYLE` (default `true`), `PRESSJET_ARTIFACT_REDIRECT` (default `false`; `true` answers `GET /v1/jobs/{id}/pdf` with `302` to a presigned URL valid 3600 s). `sigv4::sign(request: &Request, credentials: &Credentials, region: &str, now: OffsetDateTime) -> Headers` and `sigv4::presign_get(...) -> String`.

- [ ] **Step 1: Write the failing tests** in `sigv4.rs` from the AWS Signature Version 4 published examples (the "GET object" and "presigned URL" examples of the S3 API reference, bucket `examplebucket`, date `20130524T000000Z`): the computed `Authorization` header and the presigned query signature equal the documented values.
- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement** signing and the three operations with `ureq` on the blocking pool. `5xx` and transport errors are `Unavailable`; `4xx` are `Refused`.
- [ ] **Step 4: Write and run** `scripts/check-artifact-store.py`: starts `deploy/storage.compose.yml`, queues 50 jobs, asserts 50 objects exist in MinIO with the recorded SHA-256, downloads one through the API and one through the redirect, stops MinIO, queues a job, asserts it stays `queued`, restarts MinIO, asserts it succeeds. Expected: PASS.
- [ ] **Step 5: Commit.** `feat(server): S3-compatible artifact storage with presigned downloads`

### Task 3: Saved documents

**Files:**
- Create: `crates/pressjet-server/src/server/documents.rs`, `server/documents/schema.sql`
- Modify: `crates/pressjet-server/src/server.rs` (routes), `spec/openapi.yaml`, the four SDKs (`store` option and `documents` methods), `docs/http-api.md`

**Interfaces:**
- Produces: request field `"store": true` on `/v1/generate`, `/v1/html` and `/v1/templates/{id}/render` → `201` with `{ "id": "doc_…", "bytes", "sha256", "pages", "url", "expiresAt", "metadata" }` instead of the PDF; optional `"metadata"` (object, at most 16 string keys of 64 characters, values of 256). `GET /v1/documents/{id}` (the JSON), `GET /v1/documents/{id}/pdf`, `DELETE /v1/documents/{id}`, `GET /v1/documents?after=<id>&limit=<1-100>` scoped to the key's project. Table `pressjet_documents (id, project, artifact_key, bytes, sha256, pages, metadata jsonb, created_at, expires_at)`.

- [ ] **Step 1: Write the failing tests** in `crates/pressjet-server/tests/service.rs`: `a_stored_render_returns_a_document_and_serves_the_same_bytes`; `documents_are_invisible_to_other_projects` (404, not 403); `a_deleted_document_is_gone_from_the_store`; `store_without_a_database_is_a_clear_error` (`409 storage_unavailable`).
- [ ] **Step 2: Run, implement, run.** Expected: FAIL then PASS.
- [ ] **Step 3: SDKs.** One integration case each: render with `store: true`, fetch by id, delete.
- [ ] **Step 4: Commit.** `feat(server): saved documents with metadata, listing and retention`

### Task 4: Batch rendering

**Files:**
- Create: `crates/pressjet-server/src/server/batches.rs`, `server/batches/schema.sql`, `scripts/check-batches.py`
- Modify: `crates/pressjet-server/src/server/jobs.rs` (jobs may belong to a batch), `crates/pressjet-server/src/worker.rs` (compiled-template cache), `spec/openapi.yaml`, SDKs, `docs/durable-jobs.md`

**Interfaces:**
- Produces: `POST /v1/templates/{id}/batch` with `{ "records": [ … ], "output": "files" | "merged", "idempotencyKey", "webhook": true }` (at most 10,000 records per request) → `202 { "id": "bat_…", "total" }`. `GET /v1/batches/{id}` → `{ "state": "running" | "succeeded" | "partial" | "failed", "total", "succeeded", "failed", "errors": [{ "index", "code", "detail" }], "documents": [ids] | "merged": id }`. `merged` joins the PDFs in record order with one bookmark per record. Table `pressjet_batches`; `pressjet_jobs` gains `batch_id text`, `batch_index integer`. Worker cache: compiled templates keyed by digest, `MAXIMUM_COMPILED_TEMPLATES = 64`, least recently used evicted.

- [ ] **Step 1: Write the failing check** `scripts/check-batches.py` against `deploy/storage.compose.yml`: a 1,000-record batch of the gallery `invoice` returns 1,000 documents; a batch with one invalid record ends `partial` with that index in `errors`; `output: "merged"` yields one PDF with 1,000 bookmarks and the page total of the parts; repeating the request with the same `idempotencyKey` returns the same batch id; killing the worker container mid-batch and restarting it still ends with 1,000 succeeded.
- [ ] **Step 2: Run.** Expected: FAIL, route missing.
- [ ] **Step 3: Implement.** Insert the batch and its jobs in one transaction (`COPY` for the job rows). The merge is itself a job queued when the last record finishes.
- [ ] **Step 4: Run** the check, and compare CPU time per PDF for the 1,000-record batch with 1,000 single template renders (`bench/cgroup_metrics.py`). Expected: PASS; the batch uses no more CPU per PDF. Record both numbers in `docs/durable-jobs.md`.
- [ ] **Step 5: Commit.** `feat(server): batch rendering of one template over many records`

### Task 5: Roles, fairness and autoscaling signals

**Files:**
- Modify: `crates/pressjet-server/src/main.rs`, `config.rs` (`PRESSJET_ROLE=all|api|worker`, default `all`), `server/jobs.rs:455-480` (claim query), `metrics.rs`, `deploy/kubernetes.yaml`, `deploy/jobs.compose.yml`
- Create: `deploy/kubernetes-scaled.yaml` (API Deployment, worker Deployment, KEDA `ScaledObject`, two `PodDisruptionBudget`s), `docs/guides/scaling.md`

**Interfaces:**
- Produces: `api` serves HTTP and never claims jobs; `worker` claims jobs and serves only `/health` and `/metrics`. Claim order: the queued job whose project has the fewest running jobs, then oldest `ready_at`. New metrics: `pressjet_queue_depth{operation}`, `pressjet_queue_oldest_seconds`, `pressjet_queue_claims_total{project_class}` (label values `small|large` only, never project ids).

- [ ] **Step 1: Write the failing test** in `server/jobs.rs` tests (PostgreSQL from `PRESSJET_TEST_DATABASE_URL`, skipped when unset as the existing job tests do): queue 50 jobs for project `big`, then 2 for `small`; claim 4 times; assert both `small` jobs are among the first 4 claims.
- [ ] **Step 2: Run.** Expected: FAIL, strict FIFO claims four `big` jobs.
- [ ] **Step 3: Implement** the claim query with a lateral count of running jobs per project, still `FOR UPDATE SKIP LOCKED LIMIT 1`. Verify with `EXPLAIN` on 100,000 queued rows that it uses `pressjet_jobs_ready`; add an index on `(project) WHERE state = 'running'`.
- [ ] **Step 4: Roles and manifests.** The KEDA trigger scales workers on `pressjet_queue_depth` with a target of 20 jobs per replica. `python3 scripts/check-durable-jobs.py` runs once with `all` and once with one `api` plus two `worker` containers. Expected: PASS in both.
- [ ] **Step 5: Commit.** `feat(server): api and worker roles, per-project fairness and queue metrics`

### Task 6: Tenancy, quotas and usage

**Files:**
- Create: `crates/pressjet-server/src/tenancy/mod.rs`, `tenancy/schema.sql`, `tenancy/admin.rs`, `tenancy/quota.rs`, `scripts/check-tenancy.py`
- Modify: `crates/pressjet-server/src/keys.rs` (key lookup behind a `KeySource` trait: file or database), `limiter.rs`, `template_registry.rs` (database-backed entries per project), `config.rs`, `spec/openapi.yaml` (admin tag), `docs/guides/server-configuration.md`

**Interfaces:**
- Produces: `PRESSJET_AUTH=postgres` with `PRESSJET_TENANCY_DATABASE_URL` and `PRESSJET_ADMIN_TOKEN_FILE`. Tables: `pressjet_orgs (id, name, plan)`, `pressjet_projects (id, org, name)`, `pressjet_api_keys (id, project, hash, kind, operations, allowed_origins, rate_per_minute, revoked_at)`, `pressjet_plans (id, monthly_operations, retention_days, max_templates, max_request_bytes)`, `pressjet_usage (project, day, operation, operations, pages, bytes)`, `pressjet_templates (project, id, revision, kind, source, digest, active)`. Admin API under `/admin/v1`: `POST/GET orgs`, `POST/GET projects`, `POST keys` (returns the secret once), `DELETE keys/{id}`, `PUT projects/{id}/templates/{template}` (new revision, validated before activation), `POST …/templates/{template}/activate`, `GET projects/{id}/usage?from&to`, `PUT orgs/{id}/plan`. Quota error: `429 { "code": "quota_exceeded", "limit", "used", "resetsAt" }`.

- [ ] **Step 1: Write the failing check** `scripts/check-tenancy.py`: create an org on a plan of 5 monthly operations, a project and a key; five renders succeed and the sixth is `429 quota_exceeded` with `used: 5`; a failed render (invalid document) is not counted; usage for today reports 5 operations and the page total; a key revoked through the admin API is refused within 5 s on a second server replica; a key of project A cannot render project B's template (`404`); an invalid template revision is refused and the active one still renders.
- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement.** Keys are cached in memory for 5 s. Usage is incremented in batches every second (`INSERT … ON CONFLICT DO UPDATE`) so the render path does one in-memory add. The quota check reads the month's counter from the same cache; the month resets at 00:00 UTC on the 1st.
- [ ] **Step 4: Run** the check, `$CARGO test -p pressjet-server`, and the existing key-file service tests unchanged. Expected: PASS.
- [ ] **Step 5: Commit.** `feat(server): PostgreSQL tenancy with keys, quotas, usage and stored templates`

### Task 7: Console on the admin API

**Files:**
- Modify: `services/local-console/app.py`, `services/local-console/index.html`, `services/local-console/README.md`, `deploy/console.compose.yml`
- Create: `services/local-console/test_app.py`

**Interfaces:**
- Consumes: the admin API of Task 6, documents of Task 3, batches of Task 4.
- Produces: with `PRESSJET_ADMIN_URL` and `PRESSJET_ADMIN_TOKEN_FILE` set, the console manages organizations, projects, keys, template revisions (editor with live preview through `/v1/preview`), usage per day, the document list and batch status. Without them it keeps today's SQLite mode.

- [ ] **Step 1: Write the failing tests** `test_app.py` against a stub admin API: listing projects, issuing a key shows the secret exactly once, activating an invalid template shows the server's diagnostic, the usage view sums operations per day.
- [ ] **Step 2: Run, implement, run.** Expected: FAIL then PASS.
- [ ] **Step 3: Look at it.** Start `deploy/console.compose.yml` against the tenancy server, create a project, upload the gallery `invoice`, render it, and capture each screen at desktop and phone widths with the pre-installed Chromium. Fix what the captures show before committing.
- [ ] **Step 4: Commit.** `feat(console): organizations, keys, templates, usage and documents over the admin API`

### Task 8: Scale proof

**Files:**
- Create: `bench/scale/README.md`, `bench/scale/compose.yaml` (1 PostgreSQL, 1 MinIO, 2 `api`, N `worker`), `bench/scale/run.py`, `bench/results/scale-<date>.json`
- Modify: `docs/performance.md`, `docs/comparison.md`, `CHANGELOG.md`

- [ ] **Step 1: Write `run.py`:** for N in 1, 2, 4 workers (one CPU each), submit a 10,000-record invoice batch and 2,000 single HTML jobs from 8 clients; record PDFs per second, p50 and p95 time to completion, queue depth over time, PostgreSQL connections, and lost or duplicated jobs. Kill one worker with `SIGKILL` at 30 % progress in the N=4 run.
- [ ] **Step 2: Run it.** Expected: zero lost and zero duplicated documents in every run; throughput at N=4 at least 3.2× the N=1 throughput (80 % scaling efficiency). If efficiency is lower, profile the claim query and the artifact upload before accepting the number.
- [ ] **Step 3: Publish** the result file and a table in `docs/performance.md` with host, versions and date.
- [ ] **Step 4: Run the plan gates** (`00-design.md` §7). Expected: green.
- [ ] **Step 5: Commit.** `bench: horizontal scaling run with worker loss`
