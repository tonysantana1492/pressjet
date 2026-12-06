//! Batch rendering. One request renders one stored template for up to 10,000 records: each record
//! is a durable job of its own, queued with the batch in one transaction, so a record that fails
//! fails alone and a worker that stops leaves the others to be claimed again. A batch keeps each
//! record's PDF as a saved document, or joins them into one document with a bookmark for each
//! record once the last one has finished.

use std::sync::Arc;

use axum::body::to_bytes;
use axum::extract::Request;
use axum::http::{Method, StatusCode};
use axum::response::Response;
use deadpool_postgres::Pool as Database;
use pressjet_engine::Operation;
use serde::Deserialize;
use serde::de::{Deserializer, SeqAccess, Visitor};
use serde_json::value::RawValue;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::Notify;

use crate::keys::Kind;
use crate::pool::Failure;

use super::documents::new_id as new_document_id;
use super::jobs::unavailable;
use super::{App, CONTENT_TYPE, Exchange, JSON, with_body};

const PREFIX: &str = "bat_";
/// Random bytes in a batch id or a job id, written as twice as many hexadecimal digits.
const ID_BYTES: usize = 16;
/// The most records one request may hold.
pub(super) const MAX_RECORDS: usize = 10_000;
/// The most records of a project that may be waiting or running at once, and the most it may
/// queue in a UTC day; a request over either is refused with `job_quota`.
const MAX_ACTIVE_RECORDS: i64 = 20_000;
const MAX_DAILY_RECORDS: i64 = 100_000;
/// The most failed records a batch lists with their reasons; `failed` counts all of them.
const MAX_LISTED_ERRORS: i64 = 1_000;
/// The longest `idempotencyKey`, as for durable jobs.
const MAX_IDEMPOTENCY_KEY: usize = 128;
/// The longest reason a failed record keeps.
pub(super) const MAX_DETAIL_CHARACTERS: usize = 512;
/// Days a finished batch is kept, as the jobs that belong to it.
const RETENTION_DAYS: i32 = 30;

type Error = Box<dyn std::error::Error + Send + Sync>;

/// Batches in the durable jobs database.
pub(super) struct Batches {
    database: Database,
    /// Woken when records are queued, so this process renders them without waiting for its poll.
    queue: Arc<Notify>,
    /// Whether a project has a completion webhook configured.
    receives_notices: Box<dyn Fn(&str) -> bool + Send + Sync>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Output {
    #[default]
    Files,
    Merged,
}

impl Output {
    fn name(self) -> &'static str {
        match self {
            Output::Files => "files",
            Output::Merged => "merged",
        }
    }
}

/// The records of a request, at most [`MAX_RECORDS`]: a longer list is refused while it is read,
/// before the rest of it is held in memory.
struct Records(Vec<Box<RawValue>>);

impl<'de> Deserialize<'de> for Records {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Records, D::Error> {
        struct Read;

        impl<'de> Visitor<'de> for Read {
            type Value = Records;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a list of records")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<Records, A::Error> {
                let mut records = Vec::new();

                while let Some(record) = list.next_element::<Box<RawValue>>()? {
                    if records.len() == MAX_RECORDS {
                        return Err(serde::de::Error::custom("too many records"));
                    }

                    records.push(record);
                }

                Ok(Records(records))
            }
        }

        deserializer.deserialize_seq(Read)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Submission {
    /// The protocol version, as every request carries it; optional here, and 1 when sent.
    version: Option<f64>,
    records: Records,
    #[serde(default)]
    output: Output,
    idempotency_key: Option<String>,
    #[serde(default)]
    webhook: bool,
}

fn invalid(detail: &str) -> Failure {
    Failure { detail: Some(detail.into()), ..Failure::new(400, "invalid_request") }
}

fn valid_key(value: &str) -> bool {
    (1..=MAX_IDEMPOTENCY_KEY).contains(&value.len())
        && value.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

/// Whether `id` has the shape of a batch id: `bat_` and 32 lowercase hexadecimal digits.
fn valid_id(id: &str) -> bool {
    id.strip_prefix(PREFIX).is_some_and(|digits| {
        digits.len() == 2 * ID_BYTES
            && digits.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

enum Endpoint<'a> {
    Submit(&'a str),
    Status(&'a str),
}

fn endpoint(path: &str) -> Option<Endpoint<'_>> {
    if let Some(id) = path.strip_prefix("/v1/batches/") {
        return valid_id(id).then_some(Endpoint::Status(id));
    }
    let id = path.strip_prefix("/v1/templates/")?.strip_suffix("/batch")?;
    (!id.is_empty() && id.len() <= 64).then_some(Endpoint::Submit(id))
}

/// Whether `path` is one of the batch routes' shapes; others under them answer 404.
pub(super) fn matches(path: &str) -> bool {
    path.starts_with("/v1/batches/")
        || (path.starts_with("/v1/templates/") && path.ends_with("/batch"))
}

fn json_response(status: StatusCode, data: &Value) -> Response {
    with_body(status, JSON, data.to_string())
}

/// A batch as a submission answers it.
fn accepted(id: &str, state: &str, total: i32, output: &str) -> Value {
    json!({
        "id": id, "state": state, "total": total, "output": output,
        "url": format!("/v1/batches/{id}"),
    })
}

impl App {
    pub(super) async fn batches_response(
        &self,
        request: Request,
        exchange: &mut Exchange,
    ) -> Result<Response, Failure> {
        let path = request.uri().path().to_owned();
        let target = endpoint(&path).ok_or(Failure::new(404, "not_found"))?;
        let key = self.authenticate(request.headers(), exchange).await?;
        if key.kind != Kind::Secret {
            return Err(Failure::new(403, "forbidden"));
        }
        self.rate_limit(&key, exchange)?;
        let batches = self.batches.as_ref().ok_or(Failure::new(409, "storage_unavailable"))?;

        match target {
            Endpoint::Status(id) => {
                exchange.allow = "GET";
                if request.method() != Method::GET {
                    return Err(Failure::new(405, "method_not_allowed"));
                }
                batches.status(&key.id, id).await
            }
            Endpoint::Submit(template_id) => {
                exchange.allow = "POST";
                if request.method() != Method::POST {
                    return Err(Failure::new(405, "method_not_allowed"));
                }
                exchange.operation = Some(Operation::TemplateRender);
                if !key.allows(Operation::TemplateRender) {
                    return Err(Failure::new(403, "forbidden"));
                }
                let is_json = request
                    .headers()
                    .get(CONTENT_TYPE)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.split(';').next())
                    .is_some_and(|value| value.trim().eq_ignore_ascii_case(JSON));
                if !is_json {
                    return Err(Failure::new(415, "unsupported_media_type"));
                }
                let template = self
                    .template_for(&key, template_id)
                    .await?
                    .ok_or(Failure::new(404, "not_found"))?;
                let header_key = request
                    .headers()
                    .get("idempotency-key")
                    .map(|value| value.to_str().ok().map(str::to_owned));
                let admission = self.admit(&key)?;
                let limit = self.plan_request_bytes(
                    &key,
                    self.config.maximum_request_bytes.min(crate::html::MAX_REQUEST_BYTES),
                );
                let body = tokio::time::timeout(
                    self.config.body_timeout,
                    to_bytes(request.into_body(), limit),
                )
                .await
                .map_err(|_| Failure::new(408, "request_timeout"))?
                .map_err(|_| Failure::new(413, "payload_too_large"))?;
                exchange.bytes_in = body.len();

                let submission: Submission = serde_json::from_slice(&body).map_err(|error| {
                    if error.to_string().contains("too many records") {
                        invalid("A batch holds at most 10,000 records")
                    } else {
                        invalid("The body must be an object with a list of `records`")
                    }
                })?;
                if submission.version.is_some_and(|version| version != 1.0) {
                    return Err(invalid("Unsupported protocol version: send \"version\": 1"));
                }
                if submission.records.0.is_empty() {
                    return Err(invalid("A batch holds at least one record"));
                }
                // Each record counts when it succeeds; a batch that cannot fit in what is left
                // of the month is refused before it is queued.
                if let (Some(tenancy), Some(tenant)) = (&self.tenancy, &key.tenant) {
                    let projects = tenancy.projects_with(&tenant.org, &key.id).await?;
                    let waiting = batches.outstanding(&projects).await?;

                    tenancy.check_room(&key, submission.records.0.len() as u64, waiting)?;
                }
                // Each record makes at least a page, and the merge may not make more than a
                // document may have: a batch that cannot be merged is refused before it renders.
                if submission.output == Output::Merged
                    && submission.records.0.len() > self.pool.maximum_pages()
                {
                    return Err(Failure {
                        detail: Some(format!(
                            "A merged batch of {} records would have more than the {} pages a document may",
                            submission.records.0.len(),
                            self.pool.maximum_pages()
                        ).into()),
                        ..Failure::new(422, "limit_exceeded")
                    });
                }
                // The key is in the body, or in the header jobs take it from; two that differ
                // name no request.
                let token = match (submission.idempotency_key, header_key) {
                    (Some(body_key), Some(Some(header))) if body_key != header => None,
                    (Some(token), _) | (None, Some(Some(token))) => Some(token),
                    _ => None,
                };
                let token = token
                    .filter(|token| valid_key(token))
                    .ok_or(Failure::new(400, "invalid_idempotency_key"))?;
                let mut records = Vec::with_capacity(submission.records.0.len());
                for record in &submission.records.0 {
                    if !record.get().starts_with('{') {
                        return Err(invalid("Each record must be a JSON object"));
                    }
                    let mut job = Vec::with_capacity(record.get().len() + 24);
                    job.extend_from_slice(br#"{"version":1,"data":"#);
                    job.extend_from_slice(record.get().as_bytes());
                    job.push(b'}');
                    records.push(job);
                }
                let mut hash = Sha256::new();
                hash.update(path.as_bytes());
                hash.update([0]);
                hash.update(&body);

                let saved = batches
                    .submit(Queued {
                        project: &key.id,
                        verification: key.verification_scope(),
                        template_id,
                        template_digest: template.digest.to_str().unwrap_or_default(),
                        template: template.text().as_bytes(),
                        token: &token,
                        hash: hash.finalize().into(),
                        output: submission.output,
                        notify: submission.webhook && (batches.receives_notices)(&key.id),
                        records,
                    })
                    .await?;
                drop(admission);

                let status = if saved.created { StatusCode::ACCEPTED } else { StatusCode::OK };
                Ok(json_response(status, &saved.json))
            }
        }
    }
}

/// A batch to queue.
pub(super) struct Queued<'a> {
    pub(super) project: &'a str,
    pub(super) verification: Option<[u8; 8]>,
    pub(super) template_id: &'a str,
    pub(super) template_digest: &'a str,
    pub(super) template: &'a [u8],
    pub(super) token: &'a str,
    pub(super) hash: [u8; 32],
    pub(super) output: Output,
    pub(super) notify: bool,
    /// Each record's job request, `{"version":1,"data":{...}}`.
    pub(super) records: Vec<Vec<u8>>,
}

pub(super) struct Saved {
    pub(super) created: bool,
    pub(super) json: Value,
}

/// The jobs of these projects still to render, plain jobs and batch records alike: what will
/// count against the month's quota if it succeeds. The merge of a batch's PDFs is not one.
pub(super) async fn outstanding(database: &Database, projects: &[String]) -> Result<u64, Failure> {
    let client = database.get().await.map_err(unavailable)?;
    let count: i64 = client
        .query_one(
            "SELECT count(*) FROM pressjet_jobs
             WHERE project = ANY($1) AND state IN ('queued', 'running') AND operation <> 'merge'",
            &[&projects],
        )
        .await
        .map_err(unavailable)?
        .get(0);

    Ok(count.max(0) as u64)
}

impl Batches {
    /// See [`outstanding`].
    pub(super) async fn outstanding(&self, projects: &[String]) -> Result<u64, Failure> {
        outstanding(&self.database, projects).await
    }

    pub(super) fn new(
        database: Database,
        queue: Arc<Notify>,
        receives_notices: impl Fn(&str) -> bool + Send + Sync + 'static,
    ) -> Batches {
        Batches { database, queue, receives_notices: Box::new(receives_notices) }
    }

    /// Queues the batch and every record's job in one transaction, so a batch is never left with
    /// some of its records. The same `idempotencyKey` with the same request answers the batch
    /// already queued.
    pub(super) async fn submit(&self, batch: Queued<'_>) -> Result<Saved, Failure> {
        let total = batch.records.len();
        let mut random = [0_u8; ID_BYTES];
        getrandom::fill(&mut random).map_err(unavailable)?;
        let id = format!("{PREFIX}{}", hex(&random));
        let mut job_ids = Vec::with_capacity(total);
        let mut documents: Vec<Option<String>> = Vec::with_capacity(total);
        let mut randoms = vec![0_u8; total * ID_BYTES];
        getrandom::fill(&mut randoms).map_err(unavailable)?;
        for random in randoms.as_chunks::<ID_BYTES>().0 {
            job_ids.push(hex(random));
            // The document is chosen now, so every attempt at a record keeps its PDF under the same
            // id and a retry cannot make two.
            documents.push(match batch.output {
                Output::Files => Some(new_document_id()?),
                Output::Merged => None,
            });
        }
        let indexes: Vec<i32> = (0..total as i32).collect();
        let verification = batch.verification.as_ref().map(<[u8; 8]>::as_slice);

        let mut client = self.database.get().await.map_err(unavailable)?;
        let tx = client.transaction().await.map_err(unavailable)?;
        // The lock that serializes a project's durable jobs, so their counts are exact.
        tx.query_one(
            "SELECT pg_advisory_xact_lock(hashtextextended($1, 9285141))",
            &[&batch.project],
        )
        .await
        .map_err(unavailable)?;
        if let Some(row) = tx
            .query_opt(
                "SELECT id, state, total, output, request_hash FROM pressjet_batches
                 WHERE project = $1 AND idempotency_key = $2",
                &[&batch.project, &batch.token],
            )
            .await
            .map_err(unavailable)?
        {
            if row.get::<_, &[u8]>("request_hash") != batch.hash.as_slice() {
                return Err(Failure {
                    detail: Some(
                        "This idempotency key already identifies a different request".into(),
                    ),
                    ..Failure::new(409, "idempotency_conflict")
                });
            }
            let json =
                accepted(row.get("id"), row.get("state"), row.get("total"), row.get("output"));
            return Ok(Saved { created: false, json });
        }
        // Two counts, each by its own index range, as for plain jobs.
        let active = tx
            .query_one(
                "SELECT count(*) FROM pressjet_jobs
                 WHERE project = $1 AND state IN ('queued','running') AND batch_index IS NOT NULL",
                &[&batch.project],
            )
            .await
            .map_err(unavailable)?
            .get::<_, i64>(0);
        let daily = tx
            .query_one(
                "SELECT count(*) FROM pressjet_jobs WHERE project = $1 AND batch_index IS NOT NULL
                   AND created_at >= (date_trunc('day', now() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC')",
                &[&batch.project],
            )
            .await
            .map_err(unavailable)?
            .get::<_, i64>(0);
        if active + total as i64 > MAX_ACTIVE_RECORDS || daily + total as i64 > MAX_DAILY_RECORDS {
            return Err(Failure::new(429, "job_quota"));
        }
        tx.execute(
            "INSERT INTO pressjet_batches
             (id, project, idempotency_key, request_hash, template_id, template_digest, template,
              output, total, notify)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
            &[
                &id,
                &batch.project,
                &batch.token,
                &batch.hash.as_slice(),
                &batch.template_id,
                &batch.template_digest,
                &batch.template,
                &batch.output.name(),
                &(total as i32),
                &batch.notify,
            ],
        )
        .await
        .map_err(unavailable)?;
        // One statement for every record: the columns arrive as arrays and become rows here.
        tx.execute(
            "INSERT INTO pressjet_jobs
             (id, project, idempotency_key, request_hash, operation, template_digest, request,
              verification_scope, batch_id, batch_index, document_id)
             SELECT r.id, $1::text, $2::text || ':' || r.position, $3, 'template', $4, r.request, $5::bytea,
                    $2::text,
                    r.position, r.document
             FROM unnest($6::text[], $7::int4[], $8::bytea[], $9::text[])
                  AS r(id, position, request, document)",
            &[
                &batch.project, &id, &batch.hash.as_slice(), &batch.template_digest, &verification,
                &job_ids, &indexes, &batch.records, &documents,
            ],
        )
        .await
        .map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)?;
        self.queue.notify_one();

        Ok(Saved {
            created: true,
            json: accepted(&id, "running", total as i32, batch.output.name()),
        })
    }

    pub(super) async fn status(&self, project: &str, id: &str) -> Result<Response, Failure> {
        let client = self.database.get().await.map_err(unavailable)?;
        let batch = client
            .query_opt(
                "SELECT state, total, output, merged_document,
                    to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS created,
                    to_char(finished_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS finished
                 FROM pressjet_batches WHERE project = $1 AND id = $2",
                &[&project, &id],
            )
            .await
            .map_err(unavailable)?
            .ok_or(Failure::new(404, "not_found"))?;
        let counts = client
            .query_one(
                "SELECT count(*) FILTER (WHERE state = 'succeeded'),
                        count(*) FILTER (WHERE state = 'failed')
                 FROM pressjet_jobs WHERE batch_id = $1 AND batch_index IS NOT NULL",
                &[&id],
            )
            .await
            .map_err(unavailable)?;
        // Each failed record, with the reason it failed. The merge's own failure has no index and comes
        // first, so the cap on listed errors never cuts it off.
        let failures = client
            .query(
                "SELECT batch_index, error, error_detail FROM pressjet_jobs
                 WHERE batch_id = $1 AND state = 'failed'
                 ORDER BY batch_index NULLS FIRST LIMIT $2",
                &[&id, &MAX_LISTED_ERRORS],
            )
            .await
            .map_err(unavailable)?;
        let errors: Vec<Value> = failures
            .iter()
            .map(|row| {
                json!({
                    "index": row.get::<_, Option<i32>>("batch_index"),
                    "code": row.get::<_, Option<&str>>("error"),
                    "detail": row.get::<_, Option<&str>>("error_detail"),
                })
            })
            .collect();
        let output: &str = batch.get("output");
        let mut answer = json!({
            "id": id, "state": batch.get::<_, &str>("state"), "output": output,
            "total": batch.get::<_, i32>("total"),
            "succeeded": counts.get::<_, i64>(0), "failed": counts.get::<_, i64>(1),
            "errors": errors, "url": format!("/v1/batches/{id}"),
            "createdAt": batch.get::<_, &str>("created"),
            "finishedAt": batch.get::<_, Option<&str>>("finished"),
        });
        if output == "merged" {
            if let Some(merged) = batch.get::<_, Option<&str>>("merged_document") {
                answer["merged"] = json!(merged);
            }
        } else {
            // The documents of the records that succeeded, in the order of the request; each one's
            // metadata names its index.
            let rows = client
                .query(
                    "SELECT document_id FROM pressjet_jobs
                     WHERE batch_id = $1 AND batch_index IS NOT NULL AND state = 'succeeded'
                       AND document_id IS NOT NULL
                     ORDER BY batch_index",
                    &[&id],
                )
                .await
                .map_err(unavailable)?;
            let documents: Vec<&str> = rows.iter().map(|row| row.get(0)).collect();
            answer["documents"] = json!(documents);
        }
        Ok(json_response(StatusCode::OK, &answer))
    }
}

/// What a settled batch left waiting: a merge job in the queue, a completion notice in the outbox.
/// The caller wakes them, so they do not wait for the next poll.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Wake {
    pub(super) queue: bool,
    pub(super) outbox: bool,
}

/// Looks at a batch after one of its jobs finished, and does what the batch is waiting for. When
/// the last record of a merged batch has finished, queues the job that joins the PDFs; when
/// nothing is left to run, records the batch's outcome and queues its completion notice. Serialized
/// by the batch's row, and each finishing job calls it after its own commit, so whichever job
/// finishes last is the one that sees all of them finished.
pub(super) async fn settle(database: &Database, id: &str) -> Result<Wake, Error> {
    let mut client = database.get().await?;
    // Every finished record calls this, so while records are still queued or running it must cost
    // one index probe, not a lock and a count of all the batch's jobs (quadratic over a batch).
    // This is safe because each job settles after its own state commit: the last record to commit
    // always sees no pending sibling and takes the locked path below. Two final records racing
    // both take it, and the second finds the batch no longer 'running' or the merge job already
    // queued (`ON CONFLICT DO NOTHING`). `settle_stalled` remains the safety net. The merge job has
    // `batch_index IS NULL`, so it is not counted here and settles through the locked path.
    let pending = client
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM pressjet_jobs
                            WHERE batch_id = $1 AND batch_index IS NOT NULL
                              AND state IN ('queued', 'running'))",
            &[&id],
        )
        .await?
        .get::<_, bool>(0);
    if pending {
        return Ok(Wake::default());
    }
    let tx = client.transaction().await?;
    let Some(batch) = tx
        .query_opt(
            "SELECT project, output, request_hash, notify FROM pressjet_batches
             WHERE id = $1 AND state = 'running' FOR UPDATE",
            &[&id],
        )
        .await?
    else {
        return Ok(Wake::default());
    };
    let counts = tx
        .query_one(
            "SELECT count(*) FILTER (WHERE batch_index IS NOT NULL AND state IN ('queued','running')),
                    count(*) FILTER (WHERE batch_index IS NOT NULL AND state = 'succeeded'),
                    count(*) FILTER (WHERE batch_index IS NOT NULL AND state = 'failed'),
                    count(*) FILTER (WHERE batch_index IS NULL),
                    max(state) FILTER (WHERE batch_index IS NULL)
             FROM pressjet_jobs WHERE batch_id = $1",
            &[&id],
        )
        .await?;
    let (pending, succeeded, failed) =
        (counts.get::<_, i64>(0), counts.get::<_, i64>(1), counts.get::<_, i64>(2));
    let (merges, merge_state) = (counts.get::<_, i64>(3), counts.get::<_, Option<&str>>(4));
    if pending > 0 {
        return Ok(Wake::default());
    }

    let merged = batch.get::<_, &str>("output") == "merged";
    if merged && merges == 0 && succeeded > 0 {
        // Every record has finished: the PDFs are joined by a job of their own.
        let mut random = [0_u8; ID_BYTES];
        getrandom::fill(&mut random)?;
        let job = hex(&random);
        let document = new_document_id().map_err(|failure| failure.code)?;
        tx.execute(
            "INSERT INTO pressjet_jobs
             (id, project, idempotency_key, request_hash, operation, batch_id, document_id)
             VALUES ($1, $2, 'merge:' || $3::text, $4, 'merge', $3, $5)
             ON CONFLICT (project, idempotency_key) DO NOTHING",
            &[
                &job,
                &batch.get::<_, &str>("project"),
                &id,
                &batch.get::<_, &[u8]>("request_hash"),
                &document,
            ],
        )
        .await?;
        tx.commit().await?;
        return Ok(Wake { queue: true, outbox: false });
    }
    if merged && merges > 0 && matches!(merge_state, Some("queued" | "running")) {
        return Ok(Wake::default());
    }

    let state = if merged && merge_state != Some("succeeded") && succeeded > 0 {
        // The records are done and the PDF they were to make is not.
        "failed"
    } else if failed == 0 && succeeded > 0 {
        "succeeded"
    } else if succeeded == 0 {
        "failed"
    } else {
        "partial"
    };
    tx.execute(
        "UPDATE pressjet_batches SET state = $2, finished_at = clock_timestamp(),
             webhook_state = (CASE WHEN notify THEN 'queued' END),
             webhook_ready_at = (CASE WHEN notify THEN clock_timestamp() END)
         WHERE id = $1",
        &[&id, &state],
    )
    .await?;
    if merged {
        // The records' PDFs were parts of the merged one: the cleanup removes them.
        tx.execute(
            "UPDATE pressjet_jobs SET expires_at = clock_timestamp()
             WHERE batch_id = $1 AND batch_index IS NOT NULL AND artifact_key IS NOT NULL",
            &[&id],
        )
        .await?;
    }
    let notice = batch.get::<_, bool>("notify");
    tx.commit().await?;

    Ok(Wake { queue: false, outbox: notice })
}

/// Settles the batches that are running but have nothing left to run: a worker that stopped after
/// its job committed and before it settled the batch leaves one.
pub(super) async fn settle_stalled(database: &Database) -> Result<Wake, Error> {
    let client = database.get().await?;
    let stalled = client
        .query(
            "SELECT id FROM pressjet_batches b WHERE state = 'running'
               AND NOT EXISTS (SELECT 1 FROM pressjet_jobs j WHERE j.batch_id = b.id
                               AND j.state IN ('queued','running'))
             LIMIT 100",
            &[],
        )
        .await?;
    drop(client);
    let mut wake = Wake::default();
    for row in stalled {
        // One batch that cannot be settled holds up none of the others; the next sweep tries it
        // again.
        match settle(database, row.get("id")).await {
            Ok(next) => {
                wake.queue |= next.queue;
                wake.outbox |= next.outbox;
            }
            Err(error) => {
                eprintln!("PressJet batch {}: {}", row.get::<_, &str>("id"), error);
            }
        }
    }

    Ok(wake)
}

/// Removes the batches that finished long ago and no longer have a job.
pub(super) async fn remove_old(database: &Database) -> Result<(), Error> {
    let client = database.get().await?;
    client
        .execute(
            "DELETE FROM pressjet_batches b
             WHERE created_at < now() - make_interval(days => $1) AND state <> 'running'
               AND NOT EXISTS (SELECT 1 FROM pressjet_jobs j WHERE j.batch_id = b.id)",
            &[&RETENTION_DAYS],
        )
        .await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_are_a_batch_and_a_template_batch() {
        let id = format!("bat_{}", "0123456789abcdef".repeat(2));

        assert!(
            matches!(endpoint(&format!("/v1/batches/{id}")), Some(Endpoint::Status(found)) if found == id)
        );
        assert!(matches!(
            endpoint("/v1/templates/invoice/batch"),
            Some(Endpoint::Submit("invoice"))
        ));
        for path in [
            "/v1/batches/",
            "/v1/batches/bat_short",
            "/v1/batches/BAT_0123456789abcdef0123456789abcdef",
            "/v1/batches/job_0123456789abcdef0123456789abcdef",
            "/v1/templates//batch",
            "/v1/templates/invoice/batches",
        ] {
            assert!(endpoint(path).is_none(), "{path}");
        }
        assert!(matches("/v1/batches/anything") && matches("/v1/templates/x/batch"));
        assert!(!matches("/v1/templates/x/jobs") && !matches("/v1/documents/x"));
    }

    fn parse(body: &str) -> Result<Submission, serde_json::Error> {
        serde_json::from_str(body)
    }

    #[test]
    fn a_submission_names_its_records_output_key_and_webhook_and_nothing_else() {
        let found = parse(r#"{"records":[{"a":1},{"b":[2]}],"output":"merged","idempotencyKey":"k","webhook":true}"#)
            .expect("a submission");
        assert_eq!(found.records.0.len(), 2);
        assert_eq!(found.records.0[1].get(), r#"{"b":[2]}"#, "each record exactly as sent");
        assert_eq!(
            (found.output, found.idempotency_key.as_deref(), found.webhook),
            (Output::Merged, Some("k"), true)
        );

        let versioned = parse(r#"{"version":1,"records":[{}]}"#).expect("the protocol version");
        assert_eq!(versioned.version, Some(1.0));
        let defaults = parse(r#"{"records":[{}]}"#).expect("defaults");
        assert_eq!(defaults.version, None);
        assert_eq!(
            (defaults.output, defaults.idempotency_key, defaults.webhook),
            (Output::Files, None, false)
        );

        for refused in [
            r#"{"records":[{}],"output":"zip"}"#,
            r#"{"records":[{}],"extra":1}"#,
            r#"{"records":{}}"#,
            r#"{"output":"files"}"#,
            r#"[]"#,
        ] {
            assert!(parse(refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn a_list_of_records_is_refused_past_ten_thousand_while_it_is_read() {
        let records = |count: usize| format!(r#"{{"records":[{}]}}"#, vec!["{}"; count].join(","));

        assert_eq!(parse(&records(MAX_RECORDS)).expect("the most").records.0.len(), MAX_RECORDS);
        let refused = parse(&records(MAX_RECORDS + 1)).err().expect("one too many");
        assert!(refused.to_string().contains("too many records"));
    }

    #[test]
    fn batch_ids_and_idempotency_keys_have_a_fixed_shape() {
        assert!(valid_id(&format!("bat_{}", "a1".repeat(16))));
        assert!(!valid_id(&format!("bat_{}", "A1".repeat(16))));
        assert!(!valid_id(&format!("bat_{}", "a1".repeat(15))));
        assert!(valid_key("invoices-2026.12_01") && valid_key(&"k".repeat(128)));
        assert!(
            !valid_key("")
                && !valid_key(&"k".repeat(129))
                && !valid_key("a b")
                && !valid_key("a:b")
        );
    }
}
