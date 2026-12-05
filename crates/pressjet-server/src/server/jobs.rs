//! Durable asynchronous rendering. A job row owns its result and its completion notification;
//! the PDF itself goes to the [`ArtifactStore`] under a key the row records.

mod webhook;

use std::sync::Arc;
use std::time::Duration;

use axum::body::{Bytes, to_bytes};
use axum::extract::Request;
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::Response;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use deadpool_postgres::{Manager, Pool as Database, Runtime};
use pressjet_engine::Operation;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::Notify;
use tokio_postgres::{NoTls, Row};

use crate::artifact::{self, ArtifactStore, StoreError};
use crate::config::Authentication;
use crate::keys::Kind;
use crate::pool::{Failure, Format, Payload, Pool};

use super::documents::Documents;
use super::{App, CONTENT_TYPE, Exchange, JSON, with_body};

const ROOT: &str = "/v1/jobs";
const MAX_ACTIVE: i64 = 32;
const MAX_DAILY: i64 = 1_000;
const MAX_ATTEMPTS: i32 = 4;
const MAX_PDF: usize = 8 * 1024 * 1024;
/// Expired artifacts removed per batch, and batches per cleanup.
pub(super) const CLEANUP_BATCH: i64 = 100;
pub(super) const CLEANUP_BATCHES: usize = 10;
/// What a claim's lease adds to the render timeout. The lease is renewed for as long again before
/// the upload, which may take up to the render timeout, so a stopped worker's job is claimed again
/// as soon as it was before.
const LEASE_MARGIN: Duration = Duration::from_secs(5);

type Error = Box<dyn std::error::Error + Send + Sync>;

pub(super) struct Jobs {
    database: Database,
    store: Arc<dyn ArtifactStore>,
    /// Whether a PDF asked for with an API key is answered with a redirect to the store.
    redirect: bool,
    /// Days a PDF is kept; zero keeps it as long as its job or document.
    retention_days: u32,
    webhooks: webhook::Targets,
    queue: Arc<Notify>,
}

/// Creates or completes the jobs schema, once at a time across replicas.
async fn migrate(database: &Database) -> std::io::Result<()> {
    let mut client = database.get().await.map_err(std::io::Error::other)?;
    let tx = client.transaction().await.map_err(std::io::Error::other)?;
    tx.query_one("SELECT pg_advisory_xact_lock(7531858892743146002)", &[])
        .await
        .map_err(std::io::Error::other)?;
    tx.batch_execute(include_str!("jobs/schema.sql")).await.map_err(std::io::Error::other)?;
    tx.batch_execute(include_str!("documents/schema.sql")).await.map_err(std::io::Error::other)?;
    tx.commit().await.map_err(std::io::Error::other)
}

pub(crate) async fn configure(
    auth: &Authentication,
    pool: Pool,
    render_timeout: Duration,
    artifacts: &artifact::Settings,
) -> std::io::Result<Option<Jobs>> {
    let Some(dsn) = std::env::var_os("PRESSJET_JOBS_DATABASE_URL") else { return Ok(None) };
    if matches!(auth, Authentication::Disabled { .. }) {
        return Err(std::io::Error::other("Durable jobs require API authentication"));
    }
    let mut config: tokio_postgres::Config = dsn
        .to_str()
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| std::io::Error::other("Invalid PRESSJET_JOBS_DATABASE_URL"))?;
    if config.get_hosts().is_empty()
        || config.get_hosts().iter().any(|host| match host {
            tokio_postgres::config::Host::Tcp(host) => {
                !matches!(host.as_str(), "127.0.0.1" | "::1")
            }
            tokio_postgres::config::Host::Unix(_) => false,
        })
        || config.get_hostaddrs().iter().any(|address| !address.is_loopback())
    {
        return Err(std::io::Error::other(
            "The jobs pilot uses PostgreSQL over a Unix socket or loopback",
        ));
    }
    config.connect_timeout(Duration::from_secs(5));
    let database = Database::builder(Manager::new(config, NoTls))
        .max_size(12)
        .runtime(Runtime::Tokio1)
        .build()
        .map_err(std::io::Error::other)?;
    migrate(&database).await?;
    let store: Arc<dyn ArtifactStore> = match &artifacts.backend {
        artifact::Backend::Postgres => Arc::new(artifact::PostgresStore::new(database.clone())),
        artifact::Backend::File(directory) => {
            Arc::new(artifact::FileStore::open(directory.clone()).map_err(|error| {
                std::io::Error::other(format!("PRESSJET_ARTIFACT_DIR is not usable ({error})"))
            })?)
        }
        artifact::Backend::S3(settings) => Arc::new(artifact::S3Store::new(settings)),
    };
    let webhooks = webhook::Targets::read()?;
    let queue = Arc::new(Notify::new());
    let outbox = Arc::new(Notify::new());
    let worker = Worker {
        database: database.clone(),
        store: store.clone(),
        retention_days: artifacts.retention_days,
        lease: render_timeout + LEASE_MARGIN,
    };
    tokio::spawn(render_loop(worker, pool, queue.clone(), outbox.clone()));
    if !webhooks.is_empty() {
        tokio::spawn(webhook::deliver(database.clone(), webhooks.clone(), outbox));
    }
    Ok(Some(Jobs {
        database,
        store,
        redirect: artifacts.redirect,
        retention_days: artifacts.retention_days,
        webhooks,
        queue,
    }))
}

pub(super) fn unavailable(error: impl std::fmt::Display) -> Failure {
    eprintln!("PressJet jobs database: {}", error);
    Failure::new(503, "server_busy")
}

pub(super) fn store_unavailable(error: impl std::fmt::Display) -> Failure {
    eprintln!("PressJet artifact store: {}", error);
    Failure::new(503, "server_busy")
}

fn valid_token(value: &str, max: usize) -> bool {
    !value.is_empty()
        && value.len() <= max
        && value.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

fn endpoint(path: &str) -> Option<Endpoint<'_>> {
    if path == ROOT {
        return Some(Endpoint::Enqueue(None));
    }
    if let Some(suffix) = path.strip_prefix("/v1/jobs/") {
        if suffix == "usage" {
            return Some(Endpoint::Usage);
        }
        let (id, pdf) = suffix.strip_suffix("/pdf").map_or((suffix, false), |id| (id, true));
        if valid_token(id, 32) {
            return Some(Endpoint::Job(id, pdf));
        }
    }
    let id = path.strip_prefix("/v1/templates/")?.strip_suffix("/jobs")?;
    valid_token(id, 64).then_some(Endpoint::Enqueue(Some(id)))
}

enum Endpoint<'a> {
    Enqueue(Option<&'a str>),
    Job(&'a str, bool),
    Usage,
}

/// Whether `id` has the shape of a job id.
pub(super) fn valid_job_id(id: &str) -> bool {
    valid_token(id, 32)
}

pub(super) fn matches(path: &str) -> bool {
    endpoint(path).is_some()
}

fn json_response(status: StatusCode, data: Value) -> Response {
    with_body(status, JSON, data.to_string())
}

fn status(row: &Row) -> Value {
    let id: &str = row.get("id");
    let state: &str = row.get("state");
    json!({
        "id": id, "status": state, "attempts": row.get::<_, i32>("attempts"),
        "templateDigest": row.get::<_, Option<&str>>("template_digest"),
        "error": row.get::<_, Option<&str>>("error"),
        "webhook": row.get::<_, Option<&str>>("webhook_state"),
        "url": format!("{ROOT}/{id}"),
        "pdf": (state == "succeeded").then(|| format!("{ROOT}/{id}/pdf")),
    })
}

impl App {
    pub(super) async fn jobs_response(
        &self,
        request: Request,
        exchange: &mut Exchange,
    ) -> Result<Response, Failure> {
        let jobs = self.jobs.as_ref().ok_or(Failure::new(404, "not_found"))?;
        let path = request.uri().path().to_owned();
        let target = endpoint(&path).ok_or(Failure::new(404, "not_found"))?;
        // A job's PDF also opens with a `job-pdf` ticket for that job, in the query (a link) or
        // the header; every other job route takes a key.
        let ticket = match target {
            Endpoint::Job(_, true) => super::presented_ticket(&request),
            _ => None,
        };
        let key = match (&ticket, &target) {
            (Some(ticket), Endpoint::Job(id, _)) => {
                let key = self.authenticate_ticket(ticket, request.headers(), exchange)?;
                let opens = exchange.ticket.as_ref().is_some_and(|claims| {
                    claims.op == crate::tickets::JOB_PDF && claims.job.as_deref() == Some(*id)
                });
                if !opens {
                    return Err(Failure::new(403, "ticket_mismatch"));
                }
                key
            }
            _ => self.authenticate(request.headers(), exchange)?,
        };
        if key.kind != Kind::Secret {
            return Err(Failure::new(403, "forbidden"));
        }
        self.rate_limit(&key, exchange)?;

        match target {
            Endpoint::Enqueue(template_id) => {
                exchange.allow = "POST";
                if request.method() != Method::POST {
                    return Err(Failure::new(405, "method_not_allowed"));
                }
                let operation =
                    if template_id.is_some() { Operation::TemplateRender } else { Operation::Html };
                exchange.operation = Some(operation);
                if !key.allows(operation) {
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
                let token = request
                    .headers()
                    .get("idempotency-key")
                    .and_then(|value| value.to_str().ok())
                    .filter(|value| valid_token(value, 128))
                    .ok_or(Failure::new(400, "invalid_idempotency_key"))?
                    .to_owned();
                let template = template_id
                    .and_then(|id| self.templates.as_ref().and_then(|registry| registry.get(id)));
                exchange.operation = Some(operation);
                let admission = self.admit(&key)?;
                let limit = self.config.maximum_request_bytes.min(crate::html::MAX_REQUEST_BYTES);
                let body = tokio::time::timeout(
                    self.config.body_timeout,
                    to_bytes(request.into_body(), limit),
                )
                .await
                .map_err(|_| Failure::new(408, "request_timeout"))?
                .map_err(|_| Failure::new(413, "payload_too_large"))?;
                exchange.bytes_in = body.len();
                let value: Value = serde_json::from_slice(&body)
                    .map_err(|_| Failure::new(400, "invalid_request"))?;
                if !value.is_object()
                    || (template_id.is_none()
                        && value.get("engine").and_then(Value::as_str) == Some("reference"))
                {
                    return Err(Failure::new(400, "invalid_request"));
                }
                let mut hash = Sha256::new();
                hash.update(path.as_bytes());
                hash.update([0]);
                hash.update(&body);
                let hash: [u8; 32] = hash.finalize().into();
                let template_digest = template.and_then(|entry| entry.digest.to_str().ok());
                let payload = template.map_or_else(|| body.clone(), |entry| entry.job(&body));
                let spec = Submission {
                    project: &key.id,
                    verification: key.verification_scope(),
                    token: &token,
                    hash: &hash,
                    operation: if template_id.is_some() { "template" } else { "html" },
                    template_available: template_id.is_none() || template.is_some(),
                    payload: &payload,
                    template_digest,
                    notify: jobs.webhooks.contains(&key.id),
                };
                let (row, created) = jobs.enqueue(spec).await?;
                drop(admission);
                let status_code = if created { StatusCode::ACCEPTED } else { StatusCode::OK };
                Ok(json_response(status_code, status(&row)))
            }
            Endpoint::Job(id, pdf) => {
                exchange.allow = "GET";
                if request.method() != Method::GET {
                    return Err(Failure::new(405, "method_not_allowed"));
                }
                if !pdf {
                    return jobs.status(&key.id, id).await;
                }

                // With an API key, a store with direct links can send the client there. A
                // ticket is always answered here: a link to the store would outlive a single-use
                // ticket and lose its filename.
                if jobs.redirect
                    && exchange.ticket.is_none()
                    && let Some(location) = jobs.download_url(&key.id, id).await?
                {
                    return Ok(redirect(location));
                }

                // A stored PDF is held for its client like a rendered answer: the request stays
                // admitted, and its bytes counted, until the client has taken it.
                let admission = Arc::new(self.admit(&key)?);
                let deadline = tokio::time::Instant::now() + self.config.timeout;
                let spent = self.spend_ticket(exchange).await?;
                let pdf = match jobs.pdf(&key.id, id).await {
                    Ok(pdf) => pdf,
                    Err(failure) => {
                        self.give_back_ticket(spent.as_deref()).await;
                        return Err(failure);
                    }
                };

                exchange.bytes_out = Some(pdf.len());

                let body = self.admitted_answer(&key, admission, pdf, deadline).await?;
                let mut response = with_body(StatusCode::OK, "application/pdf", body);

                if let Some(claims) = &exchange.ticket {
                    super::link_headers(&mut response, claims.filename.as_deref());
                }

                Ok(response)
            }
            Endpoint::Usage => {
                exchange.allow = "GET";
                if request.method() != Method::GET {
                    return Err(Failure::new(405, "method_not_allowed"));
                }
                jobs.usage(&key.id).await
            }
        }
    }
}

struct Submission<'a> {
    project: &'a str,
    verification: Option<[u8; 8]>,
    token: &'a str,
    hash: &'a [u8],
    operation: &'a str,
    template_digest: Option<&'a str>,
    template_available: bool,
    payload: &'a Bytes,
    notify: bool,
}

impl Jobs {
    /// Saved documents, kept in the same database and artifact store as job PDFs.
    pub(super) fn documents(&self) -> Documents {
        Documents::new(
            self.database.clone(),
            self.store.clone(),
            self.redirect,
            self.retention_days,
        )
    }

    async fn enqueue(&self, job: Submission<'_>) -> Result<(Row, bool), Failure> {
        let mut client = self.database.get().await.map_err(unavailable)?;
        let tx = client.transaction().await.map_err(unavailable)?;
        tx.query_one(
            "SELECT pg_advisory_xact_lock(hashtextextended($1, 9285141))",
            &[&job.project],
        )
        .await
        .map_err(unavailable)?;
        if let Some(row) = tx.query_opt(
            "SELECT id, state, attempts, template_digest, error, webhook_state, request_hash FROM pressjet_jobs
             WHERE project = $1 AND idempotency_key = $2", &[&job.project, &job.token],
        ).await.map_err(unavailable)? {
            if row.get::<_, &[u8]>("request_hash") != job.hash {
                return Err(Failure::new(409, "idempotency_conflict"));
            }
            return Ok((row, false));
        }
        if !job.template_available {
            return Err(Failure::new(404, "not_found"));
        }
        let row = tx.query_one(
            "SELECT count(*) FILTER (WHERE state IN ('queued','running')), count(*) FILTER
                 (WHERE created_at >= (date_trunc('day', now() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC'))
             FROM pressjet_jobs WHERE project = $1", &[&job.project],
        ).await.map_err(unavailable)?;
        if row.get::<_, i64>(0) >= MAX_ACTIVE || row.get::<_, i64>(1) >= MAX_DAILY {
            return Err(Failure::new(429, "job_quota"));
        }
        let mut random = [0_u8; 24];
        getrandom::fill(&mut random).map_err(unavailable)?;
        let id = URL_SAFE_NO_PAD.encode(random);
        let verification = job.verification.as_ref().map(<[u8; 8]>::as_slice);
        let row = tx.query_one(
            "INSERT INTO pressjet_jobs
             (id, project, idempotency_key, request_hash, operation, template_digest, request, notify,
              verification_scope)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)
             RETURNING id, state, attempts, template_digest, error, webhook_state",
            &[&id, &job.project, &job.token, &job.hash, &job.operation, &job.template_digest,
              &job.payload.as_ref(), &job.notify, &verification],
        ).await.map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)?;
        self.queue.notify_one();
        Ok((row, true))
    }

    async fn pdf(&self, project: &str, id: &str) -> Result<Bytes, Failure> {
        read_pdf(&self.database, self.store.as_ref(), project, id).await
    }

    /// A presigned link to a succeeded job's PDF, valid for an hour; `None` when the PDF is kept
    /// in the job's row, from before the artifact store, and must be served from here.
    async fn download_url(&self, project: &str, id: &str) -> Result<Option<HeaderValue>, Failure> {
        let Some(key) = committed_key(&self.database, project, id).await? else { return Ok(None) };
        let expires_in = Duration::from_secs(artifact::REDIRECT_SECONDS);
        Ok(self
            .store
            .download_url(&key, expires_in)
            .and_then(|url| HeaderValue::from_str(&url).ok()))
    }

    /// Whether the project has a job with this id.
    pub(super) async fn exists(&self, project: &str, id: &str) -> Result<bool, Failure> {
        let client = self.database.get().await.map_err(unavailable)?;
        let row = client
            .query_opt(
                "SELECT 1 FROM pressjet_jobs WHERE project = $1 AND id = $2",
                &[&project, &id],
            )
            .await
            .map_err(unavailable)?;
        Ok(row.is_some())
    }

    /// Records a single-use ticket as spent for every replica; false when it already was.
    pub(super) async fn claim_ticket(&self, id: &str, expires: u64) -> Result<bool, Failure> {
        let client = self.database.get().await.map_err(unavailable)?;
        let inserted = client
            .execute(
                "INSERT INTO pressjet_ticket_uses (jti, expires_at) VALUES ($1, to_timestamp($2))
                 ON CONFLICT (jti) DO NOTHING",
                &[&id, &(expires as f64)],
            )
            .await
            .map_err(unavailable)?;
        Ok(inserted == 1)
    }

    /// Gives a single-use ticket back after a request that did not get its answer.
    pub(super) async fn release_ticket(&self, id: &str) {
        if let Ok(client) = self.database.get().await {
            let _ = client.execute("DELETE FROM pressjet_ticket_uses WHERE jti = $1", &[&id]).await;
        }
    }

    async fn status(&self, project: &str, id: &str) -> Result<Response, Failure> {
        let client = self.database.get().await.map_err(unavailable)?;
        let row = client.query_opt(
            "SELECT id, state, attempts, template_digest, error, webhook_state FROM pressjet_jobs
             WHERE project = $1 AND id = $2",
            &[&project, &id],
        ).await.map_err(unavailable)?.ok_or(Failure::new(404, "not_found"))?;
        Ok(json_response(StatusCode::OK, status(&row)))
    }

    async fn usage(&self, project: &str) -> Result<Response, Failure> {
        let client = self.database.get().await.map_err(unavailable)?;
        let row = client
            .query_one(
                "SELECT count(*), count(*) FILTER (WHERE state = 'succeeded'),
                  count(*) FILTER (WHERE state = 'failed')
             FROM pressjet_jobs WHERE project = $1
               AND created_at >= (date_trunc('day', now() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC')",
                &[&project],
            )
            .await
            .map_err(unavailable)?;
        Ok(json_response(
            StatusCode::OK,
            json!({
                "period": "today-utc", "submitted": row.get::<_, i64>(0),
                "succeeded": row.get::<_, i64>(1), "failed": row.get::<_, i64>(2),
                "submissionLimit": MAX_DAILY, "activeLimit": MAX_ACTIVE,
            }),
        ))
    }
}

/// The key a succeeded, unexpired job's commit recorded, or `None` when its PDF is in its row.
async fn committed_key(
    database: &Database,
    project: &str,
    id: &str,
) -> Result<Option<String>, Failure> {
    let client = database.get().await.map_err(unavailable)?;
    let row = client
        .query_opt(
            "SELECT pdf IS NOT NULL AS legacy, artifact_key FROM pressjet_jobs
             WHERE project = $1 AND id = $2 AND state = 'succeeded'
               AND (expires_at IS NULL OR expires_at > clock_timestamp())",
            &[&project, &id],
        )
        .await
        .map_err(unavailable)?
        .ok_or(Failure::new(404, "not_found"))?;
    if row.get::<_, bool>("legacy") {
        return Ok(None);
    }
    row.get::<_, Option<String>>("artifact_key").map(Some).ok_or(Failure::new(404, "not_found"))
}

/// A `302` to `location`, which holds a signature: it is not cached or passed on as a referrer.
pub(super) fn redirect(location: HeaderValue) -> Response {
    let mut response = super::plain(StatusCode::FOUND);
    let headers = response.headers_mut();
    headers.insert(header::LOCATION, location);
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    response
}

/// A succeeded job's PDF: from the row when it was written before the artifact store, else from
/// the store under the key its commit recorded. A key that no commit recorded is never read, so an
/// attempt interrupted after its upload serves nothing.
async fn read_pdf(
    database: &Database,
    store: &dyn ArtifactStore,
    project: &str,
    id: &str,
) -> Result<Bytes, Failure> {
    let client = database.get().await.map_err(unavailable)?;
    let row = client
        .query_opt(
            "SELECT pdf, artifact_key FROM pressjet_jobs WHERE project = $1 AND id = $2
               AND state = 'succeeded' AND (expires_at IS NULL OR expires_at > clock_timestamp())",
            &[&project, &id],
        )
        .await
        .map_err(unavailable)?
        .ok_or(Failure::new(404, "not_found"))?;
    drop(client);
    if let Some(pdf) = row.get::<_, Option<Vec<u8>>>("pdf") {
        return Ok(Bytes::from(pdf));
    }
    let key: &str =
        row.get::<_, Option<&str>>("artifact_key").ok_or(Failure::new(404, "not_found"))?;
    store
        .get(key)
        .await
        .map_err(store_unavailable)?
        .map(Bytes::from)
        .ok_or(Failure::new(404, "not_found"))
}

/// Projects remembered by [`Rotation`]; one forgotten goes back to the front of the order.
const REMEMBERED_PROJECTS: usize = 4096;

/// The order in which projects take turns at the durable-job loop: a project not yet served goes
/// first, then the one served longest ago, so a project with many jobs queued alternates with the
/// others instead of running them all first.
#[derive(Default)]
struct Rotation {
    /// Projects by their last turn, the longest ago first.
    served: std::collections::VecDeque<String>,
}

impl Rotation {
    fn served(&mut self, project: &str) {
        self.served.retain(|served| served != project);
        self.served.push_back(project.to_owned());

        if self.served.len() > REMEMBERED_PROJECTS {
            self.served.pop_front();
        }
    }

    /// The claim query's order: a project's position in this list, or none when it has not
    /// been served, which goes first.
    fn order(&self) -> Vec<&str> {
        self.served.iter().map(String::as_str).collect()
    }

    /// Where `project` stands in the claim order: lower goes first, after those with none.
    #[cfg(test)]
    fn rank(&self, project: &str) -> Option<usize> {
        self.order().iter().position(|served| *served == project)
    }
}

/// What the render loop writes to: the jobs database and the artifact store.
struct Worker {
    database: Database,
    store: Arc<dyn ArtifactStore>,
    /// Days a PDF is kept after its job succeeds; zero keeps it as long as the job.
    retention_days: u32,
    /// How long a claim holds its job: the render timeout and [`LEASE_MARGIN`].
    lease: Duration,
}

async fn render_loop(worker: Worker, pool: Pool, queue: Arc<Notify>, outbox: Arc<Notify>) {
    let mut last_cleanup = None;
    let mut rotation = Rotation::default();
    loop {
        if last_cleanup
            .is_none_or(|last: tokio::time::Instant| last.elapsed() >= Duration::from_secs(60))
        {
            if let Err(error) = cleanup(&worker).await {
                let _ = unavailable(error);
            }
            last_cleanup = Some(tokio::time::Instant::now());
        }
        match render_one(&worker, &pool, &outbox, &mut rotation).await {
            Ok(true) => {}
            Ok(false) => {
                tokio::select! {
                    _ = queue.notified() => {}
                    _ = tokio::time::sleep(Duration::from_millis(250)) => {}
                }
            }
            Err(error) => {
                if error.is::<StoreError>() {
                    let _ = store_unavailable(error);
                } else {
                    let _ = unavailable(error);
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        }
    }
}

/// Removes expired artifacts, then the rows that no longer hold one. A row whose PDF is kept for
/// longer than 30 days (or for good) stays until its PDF goes. Rows written before the artifact
/// store keep their PDF in the row for seven days, as they did. The rows expire even when the
/// artifacts could not all be removed, so one key the store keeps refusing holds up nothing else.
/// Expired saved documents go the same way.
async fn cleanup(worker: &Worker) -> Result<(), Error> {
    let artifacts = remove_expired_artifacts(worker).await;
    let documents = super::documents::remove_expired(&worker.database, worker.store.as_ref()).await;
    let client = worker.database.get().await?;
    client
        .batch_execute(
            "UPDATE pressjet_jobs SET pdf = NULL
         WHERE pdf IS NOT NULL AND finished_at < now() - interval '7 days';
         DELETE FROM pressjet_jobs WHERE finished_at < now() - interval '30 days'
           AND artifact_key IS NULL;
         DELETE FROM pressjet_ticket_uses WHERE expires_at < now();",
        )
        .await?;
    artifacts.and(documents)
}

/// Deletes the artifacts past their `expires_at`, then forgets their keys. A key the store does
/// not delete is logged and stays recorded, to be tried at the next cleanup; it is skipped for
/// the rest of this one. A batch in which every deletion failed ends the pass: the store is
/// likely down.
async fn remove_expired_artifacts(worker: &Worker) -> Result<(), Error> {
    let mut failed: Vec<String> = Vec::new();
    for _ in 0..CLEANUP_BATCHES {
        let mut client = worker.database.get().await?;
        let tx = client.transaction().await?;
        // Claimed so that replicas cleaning at once take different rows.
        let expired = tx
            .query(
                "SELECT id, artifact_key FROM pressjet_jobs
                 WHERE artifact_key IS NOT NULL AND expires_at < clock_timestamp()
                   AND NOT (id = ANY($2))
                 ORDER BY expires_at LIMIT $1 FOR UPDATE SKIP LOCKED",
                &[&CLEANUP_BATCH, &failed],
            )
            .await?;
        let mut removed = Vec::with_capacity(expired.len());
        for row in &expired {
            let id: &str = row.get("id");
            let key: &str = row.get("artifact_key");
            match worker.store.delete(key).await {
                Ok(()) => removed.push(id),
                Err(error) => {
                    eprintln!("PressJet artifact store: expired key {key} not deleted: {error}");
                    failed.push(id.to_owned());
                }
            }
        }
        tx.execute("UPDATE pressjet_jobs SET artifact_key = NULL WHERE id = ANY($1)", &[&removed])
            .await?;
        tx.commit().await?;
        if (expired.len() as i64) < CLEANUP_BATCH || (removed.is_empty() && !expired.is_empty()) {
            break;
        }
    }
    Ok(())
}

/// A job this replica claimed: its row's attempt, and the month its key is filed under.
struct Claimed {
    id: String,
    project: String,
    attempts: i32,
    /// `yyyy/mm` of the day the job was queued, the same for every attempt.
    month: String,
    /// Seconds since the job was queued.
    age: f64,
}

impl Claimed {
    fn read(row: &Row) -> Claimed {
        Claimed {
            id: row.get("id"),
            project: row.get("project"),
            attempts: row.get("attempts"),
            month: row.get("month"),
            age: row.get("age"),
        }
    }

    /// Seconds to the next attempt: up to a second of jitter from the id, so retries spread.
    fn jitter(&self) -> f64 {
        f64::from(self.id.as_bytes()[0] % 10) / 10.0
    }
}

async fn render_one(
    worker: &Worker,
    pool: &Pool,
    outbox: &Notify,
    rotation: &mut Rotation,
) -> Result<bool, Error> {
    let client = worker.database.get().await?;
    let lease = worker.lease.as_secs_f64();
    let order = rotation.order();
    let Some(job) = client
        .query_opt(
            "WITH next AS (
             SELECT id FROM pressjet_jobs WHERE state IN ('queued','running')
               AND ready_at <= clock_timestamp()
             ORDER BY array_position($2::text[], project) NULLS FIRST, ready_at, id
             LIMIT 1 FOR UPDATE SKIP LOCKED
         )
         UPDATE pressjet_jobs j SET state = 'running', attempts = attempts + 1,
             ready_at = clock_timestamp() + make_interval(secs => $1)
         FROM next WHERE j.id = next.id
         RETURNING j.id, j.project, j.operation, j.request, j.attempts, j.verification_scope,
             to_char(j.created_at AT TIME ZONE 'UTC', 'YYYY/MM') AS month,
             extract(epoch FROM clock_timestamp() - j.created_at)::float8 AS age",
            &[&lease, &order],
        )
        .await?
    else {
        return Ok(false);
    };
    let claimed = Claimed::read(&job);
    rotation.served(&claimed.project);
    let kind: &str = job.get("operation");
    let operation = if kind == "template" { Operation::TemplateRender } else { Operation::Html };
    let body: Vec<u8> = job.get("request");
    // Signed for the scope of the key that queued the job; jobs queued without one stay unsigned.
    let verification = job
        .get::<_, Option<&[u8]>>("verification_scope")
        .and_then(|scope| <[u8; 8]>::try_from(scope).ok());
    drop(client);

    let result = if claimed.attempts > MAX_ATTEMPTS {
        Err(Failure::new(500, "render_failed"))
    } else {
        let scope = Sha256::digest(claimed.project.as_bytes()).into();
        let engine =
            if operation == Operation::Html { crate::pool::requested_engine(&body) } else { None };
        let payload = Payload {
            body: body.into(),
            images: Default::default(),
            format: Format::Json,
            certify: false,
            engine,
        };
        // The loop runs one job at a time, so it never waits for the project's interactive jobs,
        // but its job counts toward the project's share of the workers.
        let tenant = crate::pool::Tenant::counted(&claimed.project);
        let submitted = pool.submit_served(operation, &scope, verification, tenant, payload, ());

        submitted.await.and_then(|(pdf, _)| {
            if pdf.len() <= MAX_PDF { Ok(pdf) } else { Err(Failure::new(422, "limit_exceeded")) }
        })
    };
    finish(worker, &claimed, result).await?;
    outbox.notify_one();
    Ok(true)
}

/// Stores a rendered job's PDF, then records the outcome, both only for the claim that rendered
/// it. The row is marked succeeded in the same statement that records its artifact, and only
/// after the store kept it. A store that cannot be reached puts the job back in the queue without
/// spending its attempt and answers the error, so the loop waits before claiming again; a job
/// stays queued for as long as the store is down. Every attempt writes the job's one key, so an
/// attempt stopped between its upload and its commit is overwritten by the next.
async fn finish(
    worker: &Worker,
    job: &Claimed,
    result: Result<Bytes, Failure>,
) -> Result<(), Error> {
    let result =
        match result {
            Ok(pdf) => {
                // The claim is extended for the upload, so a slow store does not let the lease
                // run out and another replica render the job again; a claim already taken over
                // stores nothing.
                let client = worker.database.get().await?;
                let held = client
                    .execute(
                        "UPDATE pressjet_jobs
                         SET ready_at = clock_timestamp() + make_interval(secs => $3)
                         WHERE id = $1 AND attempts = $2 AND state = 'running'",
                        &[&job.id, &job.attempts, &worker.lease.as_secs_f64()],
                    )
                    .await?;
                drop(client);
                if held == 0 {
                    return Ok(());
                }
                let key = artifact::job_key(&job.project, &job.month, &job.id);
                let upload = worker.store.put(&key, &pdf);
                let allowance = worker.lease.saturating_sub(LEASE_MARGIN);
                let stored = tokio::time::timeout(allowance, upload).await.unwrap_or_else(|_| {
                    Err(StoreError::Unavailable("the upload did not finish in time".into()))
                });
                match stored {
                    Ok(stored) => Ok(stored),
                    Err(StoreError::Unavailable(reason)) => {
                        let delay = (job.age / 2.0).clamp(2.0, 60.0) + job.jitter();
                        let client = worker.database.get().await?;
                        client.execute(
                        "UPDATE pressjet_jobs SET state = 'queued', attempts = attempts - 1,
                             ready_at = clock_timestamp() + make_interval(secs => $3)
                         WHERE id = $1 AND attempts = $2 AND state = 'running'",
                        &[&job.id, &job.attempts, &delay],
                    ).await?;
                        return Err(StoreError::Unavailable(reason).into());
                    }
                    Err(refused) => {
                        let _ = store_unavailable(&refused);
                        Err(Failure::new(500, "internal_error"))
                    }
                }
            }
            Err(failure) => Err(failure),
        };
    let client = worker.database.get().await?;
    if let Err(error) = &result
        && matches!(error.status, 429 | 500 | 502 | 503 | 504)
        && job.attempts < MAX_ATTEMPTS
    {
        let delay = f64::from(2_i32.pow(job.attempts as u32)) + job.jitter();
        client.execute(
            "UPDATE pressjet_jobs SET state = 'queued', ready_at = clock_timestamp() + make_interval(secs => $3)
             WHERE id = $1 AND attempts = $2 AND state = 'running'",
            &[&job.id, &job.attempts, &delay],
        ).await?;
        return Ok(());
    }
    let (state, stored, error) = match &result {
        Ok(stored) => ("succeeded", Some(stored), None),
        Err(error) => ("failed", None, Some(error.code)),
    };
    let key = stored.map(|stored| stored.key.as_str());
    let bytes = stored.map(|stored| stored.bytes as i64);
    let sha256 = stored.map(|stored| stored.sha256.as_slice());
    let retention = i32::try_from(worker.retention_days).unwrap_or(i32::MAX);
    client
        .execute(
            "UPDATE pressjet_jobs SET state = $3, error = $4, request = NULL,
             artifact_key = $5, artifact_bytes = $6, artifact_sha256 = $7,
             expires_at = (CASE WHEN $5::text IS NOT NULL AND $8::int4 > 0
                 THEN clock_timestamp() + make_interval(days => $8) END),
             finished_at = clock_timestamp(),
             webhook_state = (CASE WHEN notify THEN 'queued' END),
             webhook_ready_at = (CASE WHEN notify THEN clock_timestamp() END)
         WHERE id = $1 AND attempts = $2 AND state = 'running'",
            &[&job.id, &job.attempts, &state, &error, &key, &bytes, &sha256, &retention],
        )
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durable_jobs_alternate_between_projects() {
        // Ready jobs as (project, ready order, id): one project queued four before another's two.
        let mut ready: Vec<(&str, u32, &str)> = vec![
            ("busy", 1, "b1"),
            ("busy", 2, "b2"),
            ("busy", 3, "b3"),
            ("busy", 4, "b4"),
            ("quiet", 5, "q1"),
            ("quiet", 6, "q2"),
        ];
        let mut rotation = Rotation::default();
        let mut served = Vec::new();

        // The claim query's order: projects never served first, then the least recently served,
        // then the job that was ready first.
        while let Some(next) = ready.iter().copied().min_by_key(|(project, at, id)| {
            let rank = rotation.rank(project);
            (rank.is_some(), rank, *at, *id)
        }) {
            ready.retain(|job| job != &next);
            rotation.served(next.0);
            served.push(next.2);
        }

        assert_eq!(served, ["b1", "q1", "b2", "q2", "b3", "b4"]);
    }

    /// Job storage against PostgreSQL from `PRESSJET_TEST_DATABASE_URL`; skipped when it is unset.
    mod database {
        use super::*;
        use crate::artifact::{PostgresStore, StoreFuture, Stored};

        /// A store that cannot be reached, or that refuses every write.
        struct Broken(StoreError);

        impl ArtifactStore for Broken {
            fn put<'a>(&'a self, _key: &'a str, _pdf: &'a [u8]) -> StoreFuture<'a, Stored> {
                Box::pin(async { Err(self.0.clone()) })
            }

            fn get<'a>(&'a self, _key: &'a str) -> StoreFuture<'a, Option<Vec<u8>>> {
                Box::pin(async { Err(self.0.clone()) })
            }

            fn delete<'a>(&'a self, _key: &'a str) -> StoreFuture<'a, ()> {
                Box::pin(async { Err(self.0.clone()) })
            }

            fn download_url(&self, _key: &str, _expires_in: Duration) -> Option<String> {
                None
            }
        }

        /// A store that fails to delete one key and passes everything else to another store.
        struct KeepsKey {
            inner: Arc<dyn ArtifactStore>,
            key: String,
        }

        impl ArtifactStore for KeepsKey {
            fn put<'a>(&'a self, key: &'a str, pdf: &'a [u8]) -> StoreFuture<'a, Stored> {
                self.inner.put(key, pdf)
            }

            fn get<'a>(&'a self, key: &'a str) -> StoreFuture<'a, Option<Vec<u8>>> {
                self.inner.get(key)
            }

            fn delete<'a>(&'a self, key: &'a str) -> StoreFuture<'a, ()> {
                if key == self.key {
                    return Box::pin(async { Err(StoreError::Refused("access denied".into())) });
                }
                self.inner.delete(key)
            }

            fn download_url(&self, _key: &str, _expires_in: Duration) -> Option<String> {
                None
            }
        }

        /// Cleanup acts on every expired row, so the tests that run it take turns.
        static CLEANUP: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

        async fn database() -> Option<Database> {
            let url = std::env::var("PRESSJET_TEST_DATABASE_URL").ok()?;
            let config: tokio_postgres::Config = url.parse().expect("PRESSJET_TEST_DATABASE_URL");
            let database = Database::builder(Manager::new(config, NoTls))
                .max_size(4)
                .runtime(Runtime::Tokio1)
                .build()
                .expect("database pool");
            migrate(&database).await.expect("jobs schema");
            Some(database)
        }

        fn random() -> String {
            let mut random = [0_u8; 12];
            getrandom::fill(&mut random).expect("random");
            URL_SAFE_NO_PAD.encode(random)
        }

        fn worker(database: &Database, store: Arc<dyn ArtifactStore>, days: u32) -> Worker {
            Worker {
                database: database.clone(),
                store,
                retention_days: days,
                lease: Duration::from_secs(30) + LEASE_MARGIN,
            }
        }

        /// A job of its own project as a claim leaves it: running, on its first attempt.
        async fn running_job(database: &Database) -> Claimed {
            let client = database.get().await.expect("client");
            let row = client
                .query_one(
                    "INSERT INTO pressjet_jobs
                     (id, project, idempotency_key, request_hash, operation, request, state, attempts,
                      ready_at)
                     VALUES ($1, $2, $1, $3, 'html', $3, 'running', 1,
                      clock_timestamp() + interval '1 hour')
                     RETURNING id, project, attempts,
                         to_char(created_at AT TIME ZONE 'UTC', 'YYYY/MM') AS month,
                         extract(epoch FROM clock_timestamp() - created_at)::float8 AS age",
                    &[&random(), &format!("test-{}", random()), &b"{}".as_slice()],
                )
                .await
                .expect("job");
            Claimed::read(&row)
        }

        async fn row(database: &Database, id: &str) -> Option<Row> {
            let client = database.get().await.expect("client");
            client
                .query_opt(
                    "SELECT state, attempts, error, artifact_key, artifact_bytes, artifact_sha256,
                         expires_at IS NOT NULL AS expires, ready_at > clock_timestamp() AS later
                     FROM pressjet_jobs WHERE id = $1",
                    &[&id],
                )
                .await
                .expect("row")
        }

        #[tokio::test]
        async fn an_unavailable_store_requeues_the_job_without_its_artifact() {
            let Some(database) = database().await else { return };
            let down = Arc::new(Broken(StoreError::Unavailable("connection refused".into())));
            let worker = worker(&database, down.clone(), 30);
            let job = running_job(&database).await;

            let outcome = finish(&worker, &job, Ok(Bytes::from_static(b"%PDF-1.7"))).await;

            assert!(outcome.is_err(), "the loop waits before its next claim");
            let row = row(&database, &job.id).await.expect("job row");
            assert_eq!(row.get::<_, &str>("state"), "queued");
            // The attempt is given back, so an outage of any length never fails the job.
            assert_eq!(row.get::<_, i32>("attempts"), 0);
            assert!(row.get::<_, bool>("later"), "retried after a backoff");
            assert_eq!(row.get::<_, Option<&str>>("artifact_key"), None);
            let read = read_pdf(&database, down.as_ref(), &job.project, &job.id).await;
            assert_eq!(read.err().map(|failure| failure.status), Some(404));
        }

        #[tokio::test]
        async fn a_refusing_store_fails_the_job_after_its_last_attempt() {
            let Some(database) = database().await else { return };
            let refusing = Arc::new(Broken(StoreError::Refused("access denied".into())));
            let worker = worker(&database, refusing, 30);
            let mut job = running_job(&database).await;

            finish(&worker, &job, Ok(Bytes::from_static(b"%PDF-1.7"))).await.expect("finish");
            let first = row(&database, &job.id).await.expect("job row");
            assert_eq!(first.get::<_, &str>("state"), "queued");
            assert_eq!(first.get::<_, i32>("attempts"), 1, "a refusal spends the attempt");

            let client = database.get().await.expect("client");
            client
                .execute(
                    "UPDATE pressjet_jobs SET state = 'running', attempts = $2 WHERE id = $1",
                    &[&job.id, &MAX_ATTEMPTS],
                )
                .await
                .expect("last attempt");
            job.attempts = MAX_ATTEMPTS;
            finish(&worker, &job, Ok(Bytes::from_static(b"%PDF-1.7"))).await.expect("finish");
            let last = row(&database, &job.id).await.expect("job row");
            assert_eq!(last.get::<_, &str>("state"), "failed");
            assert_eq!(last.get::<_, Option<&str>>("error"), Some("internal_error"));
            assert_eq!(last.get::<_, Option<&str>>("artifact_key"), None);
        }

        #[tokio::test]
        async fn a_retry_overwrites_the_key_of_an_attempt_stopped_before_its_commit() {
            let Some(database) = database().await else { return };
            let store: Arc<dyn ArtifactStore> = Arc::new(PostgresStore::new(database.clone()));
            let worker = worker(&database, store.clone(), 30);
            let job = running_job(&database).await;
            let key = artifact::job_key(&job.project, &job.month, &job.id);

            // An earlier attempt uploaded, then its worker stopped before the commit.
            store.put(&key, b"%PDF-1.7 earlier attempt").await.expect("upload");
            let read = read_pdf(&database, store.as_ref(), &job.project, &job.id).await;
            assert_eq!(read.err().map(|failure| failure.status), Some(404), "nothing is served");

            let pdf = Bytes::from_static(b"%PDF-1.7 the retry");
            finish(&worker, &job, Ok(pdf.clone())).await.expect("finish");

            let row = row(&database, &job.id).await.expect("job row");
            assert_eq!(row.get::<_, &str>("state"), "succeeded");
            assert_eq!(row.get::<_, Option<&str>>("artifact_key"), Some(key.as_str()));
            assert_eq!(row.get::<_, Option<i64>>("artifact_bytes"), Some(pdf.len() as i64));
            assert_eq!(
                row.get::<_, Option<&[u8]>>("artifact_sha256"),
                Some(Sha256::digest(&pdf).as_slice())
            );
            assert!(row.get::<_, bool>("expires"));
            assert_eq!(store.get(&key).await.expect("get"), Some(pdf.to_vec()));
            let read = read_pdf(&database, store.as_ref(), &job.project, &job.id).await;
            assert_eq!(read.ok(), Some(pdf));
        }

        #[tokio::test]
        async fn a_row_written_before_the_store_is_read_from_its_pdf_column() {
            let Some(database) = database().await else { return };
            let down = Arc::new(Broken(StoreError::Unavailable("not used".into())));
            let job = running_job(&database).await;
            let client = database.get().await.expect("client");
            client
                .execute(
                    "UPDATE pressjet_jobs SET state = 'succeeded', pdf = $2 WHERE id = $1",
                    &[&job.id, &b"%PDF-1.7 legacy".as_slice()],
                )
                .await
                .expect("legacy row");

            let read = read_pdf(&database, down.as_ref(), &job.project, &job.id).await;

            assert_eq!(read.ok(), Some(Bytes::from_static(b"%PDF-1.7 legacy")));
        }

        #[tokio::test]
        async fn a_claim_taken_over_before_its_upload_stores_nothing() {
            let Some(database) = database().await else { return };
            let store: Arc<dyn ArtifactStore> = Arc::new(PostgresStore::new(database.clone()));
            let worker = worker(&database, store.clone(), 7);
            let job = running_job(&database).await;
            // Its lease ran out while it rendered, and another replica claimed the job.
            let client = database.get().await.expect("client");
            client
                .execute("UPDATE pressjet_jobs SET attempts = 2 WHERE id = $1", &[&job.id])
                .await
                .expect("second claim");

            finish(&worker, &job, Ok(Bytes::from_static(b"%PDF-1.7"))).await.expect("finish");

            let key = artifact::job_key(&job.project, &job.month, &job.id);
            assert_eq!(store.get(&key).await.expect("get"), None);
            let row = row(&database, &job.id).await.expect("job row");
            assert_eq!(row.get::<_, &str>("state"), "running");
            assert_eq!(row.get::<_, i32>("attempts"), 2);
        }

        #[tokio::test]
        async fn the_upload_extends_the_lease_of_its_claim() {
            let Some(database) = database().await else { return };
            let job = running_job(&database).await;
            let client = database.get().await.expect("client");
            // The render took the whole lease.
            client
                .execute(
                    "UPDATE pressjet_jobs SET ready_at = clock_timestamp() WHERE id = $1",
                    &[&job.id],
                )
                .await
                .expect("lease spent");
            struct Watching {
                database: Database,
                id: String,
                lease: std::sync::Mutex<Option<f64>>,
            }
            impl ArtifactStore for Watching {
                fn put<'a>(&'a self, _key: &'a str, _pdf: &'a [u8]) -> StoreFuture<'a, Stored> {
                    Box::pin(async move {
                        let client = self.database.get().await.expect("client");
                        let row = client
                            .query_one(
                                "SELECT extract(epoch FROM ready_at - clock_timestamp())::float8
                                 FROM pressjet_jobs WHERE id = $1",
                                &[&self.id],
                            )
                            .await
                            .expect("lease");
                        *self.lease.lock().expect("lease") = Some(row.get(0));
                        Err(StoreError::Unavailable("watched".into()))
                    })
                }

                fn get<'a>(&'a self, _key: &'a str) -> StoreFuture<'a, Option<Vec<u8>>> {
                    Box::pin(async { Ok(None) })
                }

                fn delete<'a>(&'a self, _key: &'a str) -> StoreFuture<'a, ()> {
                    Box::pin(async { Ok(()) })
                }

                fn download_url(&self, _key: &str, _expires_in: Duration) -> Option<String> {
                    None
                }
            }
            let watching = Arc::new(Watching {
                database: database.clone(),
                id: job.id.clone(),
                lease: std::sync::Mutex::new(None),
            });

            let outcome = finish(
                &worker(&database, watching.clone(), 7),
                &job,
                Ok(Bytes::from_static(b"%PDF")),
            )
            .await;

            assert!(outcome.is_err());
            let lease = watching.lease.lock().expect("lease").expect("the upload ran");
            assert!(lease > 30.0, "lease left: {lease}");
        }

        #[tokio::test]
        async fn a_key_the_store_will_not_delete_holds_up_no_other_cleanup() {
            let Some(database) = database().await else { return };
            let _turn = CLEANUP.lock().await;
            let store: Arc<dyn ArtifactStore> = Arc::new(PostgresStore::new(database.clone()));
            let stuck = running_job(&database).await;
            let other = running_job(&database).await;
            for job in [&stuck, &other] {
                finish(&worker(&database, store.clone(), 7), job, Ok(Bytes::from_static(b"%PDF")))
                    .await
                    .expect("finish");
            }
            let stuck_key = artifact::job_key(&stuck.project, &stuck.month, &stuck.id);
            let other_key = artifact::job_key(&other.project, &other.month, &other.id);
            let ticket = random();
            let client = database.get().await.expect("client");
            // The stuck key expired first, so it leads every batch.
            client
                .execute(
                    "UPDATE pressjet_jobs SET finished_at = now() - interval '31 days',
                         expires_at = now() - (CASE WHEN id = $1 THEN interval '2 days'
                             ELSE interval '1 day' END)
                     WHERE id = ANY($2)",
                    &[&stuck.id, &vec![stuck.id.as_str(), other.id.as_str()]],
                )
                .await
                .expect("age the jobs");
            client
                .execute(
                    "INSERT INTO pressjet_ticket_uses (jti, expires_at)
                     VALUES ($1, now() - interval '1 second')",
                    &[&ticket],
                )
                .await
                .expect("spent ticket");
            let keeps = Arc::new(KeepsKey { inner: store.clone(), key: stuck_key.clone() });

            cleanup(&worker(&database, keeps, 7)).await.expect("cleanup");

            // The stuck key stays recorded and stored, to be tried again.
            let stuck_row = row(&database, &stuck.id).await.expect("stuck row");
            assert_eq!(stuck_row.get::<_, Option<&str>>("artifact_key"), Some(stuck_key.as_str()));
            assert!(store.get(&stuck_key).await.expect("get").is_some());
            // Everything after it went on.
            assert_eq!(store.get(&other_key).await.expect("get"), None);
            assert!(row(&database, &other.id).await.is_none());
            let tickets = client
                .query_one("SELECT count(*) FROM pressjet_ticket_uses WHERE jti = $1", &[&ticket])
                .await
                .expect("tickets");
            assert_eq!(tickets.get::<_, i64>(0), 0);
        }

        #[tokio::test]
        async fn expired_documents_go_past_one_the_store_will_not_delete() {
            let Some(database) = database().await else { return };
            let _turn = CLEANUP.lock().await;
            let store: Arc<dyn ArtifactStore> = Arc::new(PostgresStore::new(database.clone()));
            let project = format!("test-{}", random());
            let client = database.get().await.expect("client");
            let mut documents = Vec::new();
            // The stuck one expired first, so it leads every batch; the last one has not expired.
            for (name, expired) in [("stuck", Some(2)), ("expired", Some(1)), ("live", None)] {
                let id = format!("doc_{name}_{}", random());
                let key = artifact::job_key(&project, "2026/12", &id);
                store.put(&key, b"%PDF").await.expect("upload");
                client
                    .execute(
                        "INSERT INTO pressjet_documents
                         (id, project, artifact_key, bytes, sha256, pages, expires_at)
                         VALUES ($1, $2, $3, 4, $4, 1, CASE WHEN $5::int4 IS NULL
                             THEN now() + interval '1 day' ELSE now() - make_interval(days => $5) END)",
                        &[&id, &project, &key, &Sha256::digest(b"%PDF").as_slice(), &expired],
                    )
                    .await
                    .expect("document");
                documents.push((id, key));
            }
            let [(stuck, stuck_key), (expired, expired_key), (live, live_key)] =
                <[(String, String); 3]>::try_from(documents).expect("three documents");
            let keeps = Arc::new(KeepsKey { inner: store.clone(), key: stuck_key.clone() });

            cleanup(&worker(&database, keeps, 7)).await.expect("cleanup");

            let remaining = |id: String| {
                let client = &client;
                async move {
                    client
                        .query_one("SELECT count(*) FROM pressjet_documents WHERE id = $1", &[&id])
                        .await
                        .expect("count")
                        .get::<_, i64>(0)
                }
            };
            // The stuck document stays recorded and stored, to be tried again.
            assert_eq!(remaining(stuck).await, 1);
            assert!(store.get(&stuck_key).await.expect("get").is_some());
            // The one after it went, PDF first; the live one is untouched.
            assert_eq!(remaining(expired).await, 0);
            assert_eq!(store.get(&expired_key).await.expect("get"), None);
            assert_eq!(remaining(live).await, 1);
            assert!(store.get(&live_key).await.expect("get").is_some());
        }

        #[tokio::test]
        async fn cleanup_deletes_expired_artifacts_before_their_rows() {
            let Some(database) = database().await else { return };
            let _turn = CLEANUP.lock().await;
            let store: Arc<dyn ArtifactStore> = Arc::new(PostgresStore::new(database.clone()));
            let expiring = running_job(&database).await;
            let kept = running_job(&database).await;
            finish(
                &worker(&database, store.clone(), 1),
                &expiring,
                Ok(Bytes::from_static(b"%PDF-a")),
            )
            .await
            .expect("finish");
            finish(&worker(&database, store.clone(), 0), &kept, Ok(Bytes::from_static(b"%PDF-b")))
                .await
                .expect("finish");
            let client = database.get().await.expect("client");
            // Both finished 31 days ago; the first one's PDF is past its retention.
            client
                .execute(
                    "UPDATE pressjet_jobs SET finished_at = now() - interval '31 days',
                         expires_at = CASE WHEN expires_at IS NOT NULL
                             THEN now() - interval '1 second' END
                     WHERE id = ANY($1)",
                    &[&vec![expiring.id.as_str(), kept.id.as_str()]],
                )
                .await
                .expect("age the jobs");

            cleanup(&worker(&database, store.clone(), 30)).await.expect("cleanup");

            let expired_key = artifact::job_key(&expiring.project, &expiring.month, &expiring.id);
            assert_eq!(store.get(&expired_key).await.expect("get"), None);
            assert!(row(&database, &expiring.id).await.is_none(), "its row goes after the PDF");
            // A PDF kept for good keeps its row past the 30 days.
            let kept_key = artifact::job_key(&kept.project, &kept.month, &kept.id);
            assert_eq!(store.get(&kept_key).await.expect("get"), Some(b"%PDF-b".to_vec()));
            assert!(row(&database, &kept.id).await.is_some());
        }
    }
}
