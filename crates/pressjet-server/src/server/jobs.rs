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
use crate::config::{Authentication, Role};
use crate::keys::Kind;
use crate::pool::{Failure, Format, Payload, Pool};

use super::batches::{self, Batches};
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
pub(super) async fn migrate(database: &Database) -> std::io::Result<()> {
    let mut client = database.get().await.map_err(std::io::Error::other)?;
    let tx = client.transaction().await.map_err(std::io::Error::other)?;
    tx.query_one("SELECT pg_advisory_xact_lock(7531858892743146002)", &[])
        .await
        .map_err(std::io::Error::other)?;
    tx.batch_execute(include_str!("jobs/schema.sql")).await.map_err(std::io::Error::other)?;
    tx.batch_execute(include_str!("documents/schema.sql")).await.map_err(std::io::Error::other)?;
    tx.batch_execute(include_str!("batches/schema.sql")).await.map_err(std::io::Error::other)?;
    tx.commit().await.map_err(std::io::Error::other)
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn configure(
    auth: &Authentication,
    pool: Pool,
    render_timeout: Duration,
    artifacts: &artifact::Settings,
    role: Role,
    stats: Arc<crate::metrics::Queue>,
    watch_queue: bool,
    usage: Option<Arc<crate::tenancy::Tenancy>>,
) -> std::io::Result<Option<Jobs>> {
    let Some(dsn) = std::env::var_os("PRESSJET_JOBS_DATABASE_URL") else {
        if role == Role::Worker {
            return Err(std::io::Error::other(
                "PRESSJET_ROLE=worker needs PRESSJET_JOBS_DATABASE_URL: it only claims durable jobs",
            ));
        }
        return Ok(None);
    };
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
        queue: queue.clone(),
        outbox: outbox.clone(),
        queue_stats: stats.clone(),
        fair: Fair::default(),
        usage,
    };
    // The queue's size is read by every process that serves `/metrics`, so it stays visible
    // while no worker runs. An `api` process only queues and reads jobs: claiming, cleanup and
    // notices are the workers'. Without a role it does all of it.
    if watch_queue {
        stats.watch();
        tokio::spawn(watch_queue_size(database.clone(), stats));
    }
    if role.claims() {
        tokio::spawn(render_loop(worker, pool, queue.clone(), outbox.clone()));
        if !webhooks.is_empty() {
            tokio::spawn(webhook::deliver(database.clone(), webhooks.clone(), outbox));
        }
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
    if path == ROOT || path == "/v1/generate/jobs" {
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
                let key = self.authenticate_ticket(ticket, request.headers(), exchange).await?;
                let opens = exchange.ticket.as_ref().is_some_and(|claims| {
                    claims.op == crate::tickets::JOB_PDF && claims.job.as_deref() == Some(*id)
                });
                if !opens {
                    return Err(Failure::new(403, "ticket_mismatch"));
                }
                key
            }
            _ => self.authenticate(request.headers(), exchange).await?,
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
                let (operation, kind) = if template_id.is_some() {
                    (Operation::TemplateRender, "template")
                } else if path == ROOT {
                    (Operation::Html, "html")
                } else {
                    (Operation::Generate, "generate")
                };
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
                let template = match template_id {
                    Some(id) => self.template_for(&key, id).await?,
                    None => None,
                };
                exchange.operation = Some(operation);
                // A job counts when it succeeds; one is refused while the month is used up.
                if let (Some(tenancy), Some(tenant)) = (&self.tenancy, &key.tenant) {
                    let projects = tenancy.projects_with(&tenant.org, &key.id).await?;
                    let waiting = jobs.outstanding(&projects).await?;

                    tenancy.check_room(&key, 1, waiting)?;
                }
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
                let template_digest =
                    template.as_ref().and_then(|entry| entry.digest.to_str().ok());
                let payload =
                    template.as_ref().map_or_else(|| body.clone(), |entry| entry.job(&body));
                let spec = Submission {
                    project: &key.id,
                    verification: key.verification_scope(),
                    token: &token,
                    hash: &hash,
                    operation: kind,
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

    /// Batches of records, queued in the same database.
    pub(super) fn batches(&self) -> Batches {
        let webhooks = self.webhooks.clone();

        Batches::new(self.database.clone(), self.queue.clone(), move |project| {
            webhooks.contains(project)
        })
    }

    /// Jobs and batch records of these projects queued or running.
    async fn outstanding(&self, projects: &[String]) -> Result<u64, Failure> {
        batches::outstanding(&self.database, projects).await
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
        // Two counts, each by its own index range: the jobs still active, and today's.
        let active = tx
            .query_one(
                "SELECT count(*) FROM pressjet_jobs
             WHERE project = $1 AND state IN ('queued','running') AND batch_id IS NULL",
                &[&job.project],
            )
            .await
            .map_err(unavailable)?;
        let daily = tx
            .query_one(
                "SELECT count(*) FROM pressjet_jobs WHERE project = $1 AND batch_id IS NULL
               AND created_at >= (date_trunc('day', now() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC')",
                &[&job.project],
            )
            .await
            .map_err(unavailable)?;
        if active.get::<_, i64>(0) >= MAX_ACTIVE || daily.get::<_, i64>(0) >= MAX_DAILY {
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
             FROM pressjet_jobs WHERE project = $1 AND batch_id IS NULL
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

/// What the render loop writes to: the jobs database and the artifact store.
struct Worker {
    database: Database,
    store: Arc<dyn ArtifactStore>,
    /// Days a PDF is kept after its job succeeds; zero keeps it as long as the job.
    retention_days: u32,
    /// How long a claim holds its job: the render timeout and [`LEASE_MARGIN`].
    lease: Duration,
    /// Woken when a settled batch queues a merge, and when it queues a completion notice.
    queue: Arc<Notify>,
    outbox: Arc<Notify>,
    /// Where claims and the queue's size are counted for `/metrics`.
    queue_stats: Arc<crate::metrics::Queue>,
    /// The projects to claim from, in turn, refreshed at most once a second.
    fair: Fair,
    /// Where a job that succeeds is counted against its project, under `PRESSJET_AUTH=postgres`.
    /// A job is counted once, by the replica that finished it, whether it was queued singly or as
    /// a record of a batch; the job that merges a batch's records is not counted.
    usage: Option<Arc<crate::tenancy::Tenancy>>,
}

/// Settles a batch after one of its jobs finished, and wakes what that queued.
async fn settle(worker: &Worker, batch: &str) -> Result<(), Error> {
    worker_wake(worker, batches::settle(&worker.database, batch).await?);
    Ok(())
}

fn worker_wake(worker: &Worker, wake: batches::Wake) {
    if wake.queue {
        worker.queue.notify_one();
    }
    if wake.outbox {
        worker.outbox.notify_one();
    }
}

/// Jobs counted per operation by the queue's metrics, at most: a count stops here, so a backlog of
/// millions costs the same to read as one of ten thousand. KEDA needs about twenty per replica.
const QUEUE_DEPTH_CAP: i64 = 10_000;

/// Reads how many jobs wait (up to [`QUEUE_DEPTH_CAP`] for each operation), and for how long the
/// oldest has, every five seconds. Each is a bounded read of the `pressjet_jobs_ready_operation` index. A
/// failed read clears the gauges and is counted, so a database that cannot be read never leaves
/// a stale queue on `/metrics`.
async fn watch_queue_size(database: Database, stats: Arc<crate::metrics::Queue>) {
    let mut ticks = tokio::time::interval(Duration::from_secs(5));
    loop {
        ticks.tick().await;
        let rows = async {
            let client = database.get().await.map_err(|error| error.to_string())?;
            client.query(QUEUE_SIZE, &[&(QUEUE_DEPTH_CAP + 1)]).await.map_err(|e| e.to_string())
        }
        .await;
        let Ok(rows) = rows else {
            stats.failed();
            continue;
        };
        let oldest =
            rows.iter().filter_map(|row| row.get::<_, Option<f64>>("oldest")).fold(0.0, f64::max);
        stats.set(
            rows.iter()
                .map(|row| (row.get("operation"), row.get::<_, i64>("jobs").min(QUEUE_DEPTH_CAP)))
                .collect(),
            oldest,
        );
    }
}

const QUEUE_SIZE: &str = "SELECT o.operation,
        (SELECT count(*) FROM (SELECT 1 FROM pressjet_jobs j
                               WHERE j.operation = o.operation AND j.state IN ('queued','running')
                                 AND j.ready_at <= clock_timestamp() LIMIT $1) c) AS jobs,
        (SELECT extract(epoch FROM clock_timestamp() - j.ready_at)::float8 FROM pressjet_jobs j
         WHERE j.operation = o.operation AND j.state IN ('queued','running')
           AND j.ready_at <= clock_timestamp() ORDER BY j.ready_at LIMIT 1) AS oldest
     FROM unnest(ARRAY['html','template','merge','generate']) AS o(operation)";

async fn render_loop(worker: Worker, pool: Pool, queue: Arc<Notify>, outbox: Arc<Notify>) {
    let mut last_cleanup = None;
    loop {
        if last_cleanup
            .is_none_or(|last: tokio::time::Instant| last.elapsed() >= Duration::from_secs(60))
        {
            if let Err(error) = cleanup(&worker).await {
                let _ = unavailable(error);
            }
            last_cleanup = Some(tokio::time::Instant::now());
        }
        match render_one(&worker, &pool, &outbox).await {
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
    // The batches whose last job finished without settling them, and those that are over.
    let stalled =
        batches::settle_stalled(&worker.database).await.map(|wake| worker_wake(worker, wake));
    let removed = batches::remove_old(&worker.database).await;
    artifacts.and(documents).and(stalled).and(removed)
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
    /// The batch the job belongs to.
    batch: Option<String>,
    /// A record's position in its batch; the job that merges a batch has none.
    index: Option<i32>,
    /// The saved document that keeps this job's PDF, for the records of a batch of files and for
    /// the merge of a merged one. Every other job keeps its PDF under its own key.
    document: Option<String>,
    /// The pages of the PDF, counted for a job that keeps a document.
    pages: Option<i32>,
    /// Whether this is the job that merges a batch.
    merge: bool,
    /// What the job renders, once known.
    operation: Option<Operation>,
}

impl Claimed {
    fn read(row: &Row) -> Claimed {
        Claimed {
            id: row.get("id"),
            project: row.get("project"),
            attempts: row.get("attempts"),
            month: row.get("month"),
            age: row.get("age"),
            batch: None,
            index: None,
            document: None,
            pages: None,
            merge: false,
            operation: None,
        }
    }

    /// The batch a claimed row belongs to, if any.
    fn in_batch(mut self, row: &Row) -> Claimed {
        self.batch = row.get("batch_id");
        self.index = row.get("batch_index");
        self.document = row.get("document_id");
        self.merge = row.get::<_, &str>("operation") == "merge";
        self
    }

    /// Seconds to the next attempt: up to a second of jitter from the id, so retries spread.
    fn jitter(&self) -> f64 {
        f64::from(self.id.as_bytes()[0] % 10) / 10.0
    }
}

/// The PDFs of a merged batch's records, in order, joined into one with a bookmark for each.
async fn merged(worker: &Worker, pool: &Pool, job: &Claimed) -> Result<Bytes, Failure> {
    let batch = job.batch.as_deref().ok_or(Failure::new(500, "internal_error"))?;
    let client = worker.database.get().await.map_err(unavailable)?;
    let rows = client
        .query(
            "SELECT batch_index, artifact_key, artifact_bytes FROM pressjet_jobs
             WHERE batch_id = $1 AND batch_index IS NOT NULL AND state = 'succeeded'
               AND artifact_key IS NOT NULL
             ORDER BY batch_index",
            &[&batch],
        )
        .await
        .map_err(unavailable)?;
    drop(client);
    // The merged PDF is about as large as its parts, and may be no larger than any answer.
    let total: i64 =
        rows.iter().map(|row| row.get::<_, Option<i64>>("artifact_bytes").unwrap_or(0)).sum();
    if total > pool.maximum_response_bytes() as i64 {
        return Err(Failure {
            detail: Some("The PDFs of the batch are larger than the response limit".into()),
            ..Failure::new(422, "limit_exceeded")
        });
    }
    let mut parts = Vec::with_capacity(rows.len());
    // Up to 10,000 parts are fetched one by one, which may take longer than the claim lasts: the
    // lease is renewed a few times within it, and the merge stops when it was lost.
    let mut renewed = tokio::time::Instant::now();
    for row in &rows {
        if renewed.elapsed() >= worker.lease / 4 {
            hold_lease(worker, job).await?;
            renewed = tokio::time::Instant::now();
        }
        let key: &str = row.get("artifact_key");
        let pdf = worker
            .store
            .get(key)
            .await
            .map_err(store_unavailable)?
            .ok_or(Failure::new(500, "internal_error"))?;
        // A bookmark is titled by the record's position, counted from one.
        parts.push((format!("Record {}", row.get::<_, i32>("batch_index") + 1), pdf));
    }
    // The merge itself may take up to the render timeout, which a lease renewed now covers.
    hold_lease(worker, job).await?;
    let body = crate::protocol::encode_merge_body(&parts);
    drop(parts);
    let scope = Sha256::digest(job.project.as_bytes()).into();
    let payload = Payload {
        body: body.into(),
        images: Default::default(),
        format: Format::BatchMerge,
        certify: false,
        engine: None,
        spool: None,
        strip_storage: false,
    };
    let tenant = crate::pool::Tenant::counted(&job.project);

    pool.submit_served(Operation::Merge, &scope, None, tenant, payload, ())
        .await
        .map(|(pdf, _)| pdf)
}

/// Extends the claim of a job that is still being worked on for another lease. A claim another
/// replica has taken over, or that was finished, is not extended, and the work stops.
async fn hold_lease(worker: &Worker, job: &Claimed) -> Result<(), Failure> {
    let client = worker.database.get().await.map_err(unavailable)?;
    let held = client
        .execute(
            "UPDATE pressjet_jobs SET ready_at = clock_timestamp() + make_interval(secs => $3)
             WHERE id = $1 AND attempts = $2 AND state = 'running'",
            &[&job.id, &job.attempts, &worker.lease.as_secs_f64()],
        )
        .await
        .map_err(unavailable)?;
    if held == 1 { Ok(()) } else { Err(Failure::new(503, "server_busy")) }
}

/// The pages of a rendered PDF, counted by a worker so this process never parses it.
async fn count_pages(pool: &Pool, project: &str, pdf: &Bytes) -> Result<i32, Failure> {
    let scope = Sha256::digest(project.as_bytes()).into();
    let payload = Payload {
        body: pdf.clone(),
        images: Default::default(),
        format: Format::PageCount,
        certify: false,
        engine: None,
        spool: None,
        strip_storage: false,
    };
    let (count, _) = pool
        .submit_served(
            Operation::Generate,
            &scope,
            None,
            crate::pool::Tenant::counted(project),
            payload,
            (),
        )
        .await?;

    <[u8; 4]>::try_from(count.as_ref())
        .ok()
        .and_then(|count| i32::try_from(u32::from_le_bytes(count)).ok())
        .ok_or(Failure::new(500, "internal_error"))
}

/// Waiting jobs in a project beyond which its claims count as `large` in the metrics.
const LARGE_PROJECT_JOBS: i64 = 100;

/// Projects a process keeps in turn: the ones with the fewest jobs running, and a window of the
/// others that moves on at every refresh, so a project is never left out for long.
const FAIR_HEAD: i64 = 32;
const FAIR_ROTATING: i64 = 32;
const FAIR_REFRESH: Duration = Duration::from_secs(1);

/// The projects a process claims from, fewest jobs running first. One query lists them, at most
/// once a second; every claim after that reads only these few projects, so its cost follows the
/// size of this list and not the number of projects or of queued jobs. The process counts its own
/// claims in the list meanwhile, so a project it has just served moves back.
#[derive(Default)]
struct Fair {
    state: std::sync::Mutex<FairState>,
}

#[derive(Default)]
struct FairState {
    /// `(project, jobs running)`, in the order claims visit them.
    projects: Vec<(String, i64)>,
    refreshed: Option<tokio::time::Instant>,
    rotation: i64,
}

impl Fair {
    async fn projects(
        &self,
        client: &deadpool_postgres::Client,
    ) -> Result<Vec<String>, tokio_postgres::Error> {
        let rotation = {
            let state = self.state.lock().expect("fair");
            if state.refreshed.is_some_and(|at| at.elapsed() < FAIR_REFRESH) {
                return Ok(state.projects.iter().map(|(project, _)| project.clone()).collect());
            }
            state.rotation
        };
        let rows = client.query(ACTIVE_PROJECTS, &[&FAIR_HEAD, &rotation, &FAIR_ROTATING]).await?;
        let mut state = self.state.lock().expect("fair");
        state.projects = rows.iter().map(|row| (row.get("project"), row.get("running"))).collect();
        state.refreshed = Some(tokio::time::Instant::now());
        state.rotation = rotation.wrapping_add(FAIR_ROTATING);
        Ok(state.projects.iter().map(|(project, _)| project.clone()).collect())
    }

    fn took(&self, project: &str) {
        let mut state = self.state.lock().expect("fair");
        if let Some(entry) = state.projects.iter_mut().find(|(name, _)| name == project) {
            entry.1 += 1;
        }
        state.projects.sort_by(|a, b| (a.1, &a.0).cmp(&(b.1, &b.0)));
    }
}

/// Claims the job to run next, or none. The projects with jobs ready are those of [`Fair`], the
/// fewest running first; each offers its few oldest ready jobs, and the winner is the first of
/// them that no other claimer holds. A project with ten thousand records queued so runs beside
/// another's single job, not before it, and the cost of a claim is bounded by the list. Should
/// that find nothing (a claimer on the same project took the candidates just now, or a job became
/// ready since the list), the oldest ready job of any project is taken, so a claim comes back
/// empty only when no job is ready that no one else holds. A job whose lease ran out is claimable
/// again. `FOR UPDATE SKIP LOCKED` keeps two claimers apart.
async fn claim_next(
    client: &deadpool_postgres::Client,
    lease: Duration,
    fair: &Fair,
) -> Result<Option<Row>, tokio_postgres::Error> {
    let lease = lease.as_secs_f64();
    let projects = fair.projects(client).await?;
    if !projects.is_empty()
        && let Some(row) =
            client.query_opt(CLAIM, &[&lease, &LARGE_PROJECT_JOBS, &projects]).await?
    {
        fair.took(row.get("project"));
        return Ok(Some(row));
    }
    client.query_opt(CLAIM_OLDEST, &[&lease, &LARGE_PROJECT_JOBS]).await
}

/// Projects with a job ready, with the jobs each has running, the fewest running first: the
/// first $1, and $3 of the rest from a window that starts $2 places on, wrapping. The projects
/// are walked through the index, once a second per process.
const ACTIVE_PROJECTS: &str = "WITH RECURSIVE projects(project) AS (
        (SELECT project FROM pressjet_jobs WHERE state IN ('queued','running')
         ORDER BY project LIMIT 1)
        UNION ALL
        SELECT (SELECT j.project FROM pressjet_jobs j
                WHERE j.state IN ('queued','running') AND j.project > p.project
                ORDER BY j.project LIMIT 1)
        FROM projects p WHERE p.project IS NOT NULL
     ), counted AS (
        SELECT p.project, r.running
        FROM projects p
        CROSS JOIN LATERAL (SELECT count(*) AS running FROM pressjet_jobs
                            WHERE project = p.project AND state = 'running') r
        WHERE p.project IS NOT NULL
          AND EXISTS (SELECT 1 FROM pressjet_jobs
                      WHERE project = p.project AND state IN ('queued','running')
                        AND ready_at <= clock_timestamp())
     ), ranked AS (
        SELECT project, running, row_number() OVER (ORDER BY running, project) AS n,
               count(*) OVER () AS total
        FROM counted
     )
     SELECT project, running FROM ranked
     WHERE CASE WHEN n <= $1::bigint THEN true
                ELSE ((n - $1::bigint - 1 - $2::bigint) % (total - $1::bigint)
                      + (total - $1::bigint)) % (total - $1::bigint) < $3::bigint END
     ORDER BY running, project";

macro_rules! claim_statement {
    ($next:literal) => {
        concat!(
            "WITH next AS (",
            $next,
            ")
     UPDATE pressjet_jobs j SET state = 'running', attempts = attempts + 1,
         ready_at = clock_timestamp() + make_interval(secs => $1)
     FROM next WHERE j.id = next.id
     RETURNING j.id, j.project, j.operation, j.request, j.attempts, j.verification_scope,
         j.batch_id, j.batch_index, j.document_id,
         (SELECT b.template FROM pressjet_batches b
          WHERE b.id = j.batch_id AND j.batch_index IS NOT NULL) AS template,
         to_char(j.created_at AT TIME ZONE 'UTC', 'YYYY/MM') AS month,
         extract(epoch FROM clock_timestamp() - j.created_at)::float8 AS age,
         (SELECT count(*) FROM (SELECT 1 FROM pressjet_jobs w
                                WHERE w.project = j.project AND w.state IN ('queued','running')
                                ORDER BY w.ready_at LIMIT $2::bigint + 1) w) > $2::bigint AS large"
        )
    };
}

/// $3 is the projects to visit, in order: each one's four oldest ready jobs, read without a lock,
/// then the first that is free is locked.
const CLAIM: &str = claim_statement!(
    "SELECT j.id FROM unnest($3::text[]) WITH ORDINALITY AS p(project, ord)
        CROSS JOIN LATERAL (SELECT id FROM pressjet_jobs
                            WHERE project = p.project AND state IN ('queued','running')
                              AND ready_at <= clock_timestamp()
                            ORDER BY ready_at, id LIMIT 4) c
        JOIN pressjet_jobs j ON j.id = c.id
        WHERE j.state IN ('queued','running') AND j.ready_at <= clock_timestamp()
        ORDER BY p.ord, j.ready_at, j.id
        LIMIT 1 FOR UPDATE OF j SKIP LOCKED"
);

/// The oldest ready job of any project that no one holds, read from `pressjet_jobs_ready`.
const CLAIM_OLDEST: &str = claim_statement!(
    "SELECT id FROM pressjet_jobs WHERE state IN ('queued','running')
        AND ready_at <= clock_timestamp()
        ORDER BY ready_at, id LIMIT 1 FOR UPDATE SKIP LOCKED"
);

async fn render_one(worker: &Worker, pool: &Pool, outbox: &Notify) -> Result<bool, Error> {
    let client = worker.database.get().await?;
    let Some(job) = claim_next(&client, worker.lease, &worker.fair).await? else {
        return Ok(false);
    };
    worker.queue_stats.claimed(job.get("large"));
    let mut claimed = Claimed::read(&job).in_batch(&job);
    let kind: &str = job.get("operation");
    let operation = match kind {
        "template" => Operation::TemplateRender,
        "generate" => Operation::Generate,
        _ => Operation::Html,
    };
    claimed.operation = Some(operation);
    let mut body: Vec<u8> = job.get::<_, Option<Vec<u8>>>("request").unwrap_or_default();
    // A record of a batch holds its data only; the template is the batch's, kept once.
    if let Some(template) = job.get::<_, Option<Vec<u8>>>("template") {
        body = crate::template_registry::join(&template, &body);
    }
    // Signed for the scope of the key that queued the job; jobs queued without one stay unsigned.
    let verification = job
        .get::<_, Option<&[u8]>>("verification_scope")
        .and_then(|scope| <[u8; 8]>::try_from(scope).ok());
    drop(client);

    let mut result = if claimed.attempts > MAX_ATTEMPTS {
        Err(Failure::new(500, "render_failed"))
    } else if claimed.merge {
        merged(worker, pool, &claimed).await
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
            spool: None,
            strip_storage: false,
        };
        // The loop runs one job at a time, so it never waits for the project's interactive jobs,
        // but its job counts toward the project's share of the workers.
        let tenant = crate::pool::Tenant::counted(&claimed.project);
        let submitted = pool.submit_served(operation, &scope, verification, tenant, payload, ());

        submitted.await.and_then(|(pdf, _)| {
            if pdf.len() <= MAX_PDF { Ok(pdf) } else { Err(Failure::new(422, "limit_exceeded")) }
        })
    };
    // A PDF that is kept as a document, or counted as usage, is recorded with its pages.
    if (claimed.document.is_some() || worker.usage.is_some())
        && let Ok(pdf) = &result
    {
        match count_pages(pool, &claimed.project, pdf).await {
            Ok(pages) => claimed.pages = Some(pages),
            Err(failure) => result = Err(failure),
        }
    }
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
                // A document's key is its own, chosen when the job was queued, so a retry writes
                // the same one as the attempt before it.
                let key = artifact::job_key(
                    &job.project,
                    &job.month,
                    job.document.as_ref().unwrap_or(&job.id),
                );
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
    if let (Ok(stored), Some(document)) = (&result, &job.document) {
        return keep_document(worker, job, document, stored).await;
    }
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
    // Why a record failed is part of its batch's answer; it names the engine's reason, as the
    // response of the same render would.
    let detail = result
        .as_ref()
        .err()
        .and_then(|error| error.detail.as_deref())
        .map(|detail| detail.chars().take(batches::MAX_DETAIL_CHARACTERS).collect::<String>());
    let key = stored.map(|stored| stored.key.as_str());
    let bytes = stored.map(|stored| stored.bytes as i64);
    let sha256 = stored.map(|stored| stored.sha256.as_slice());
    let retention = i32::try_from(worker.retention_days).unwrap_or(i32::MAX);
    let finished = client
        .execute(
            "UPDATE pressjet_jobs SET state = $3, error = $4, request = NULL,
             artifact_key = $5, artifact_bytes = $6, artifact_sha256 = $7,
             expires_at = (CASE WHEN $5::text IS NOT NULL AND $8::int4 > 0
                 THEN clock_timestamp() + make_interval(days => $8) END),
             finished_at = clock_timestamp(),
             webhook_state = (CASE WHEN notify THEN 'queued' END),
             webhook_ready_at = (CASE WHEN notify THEN clock_timestamp() END),
             error_detail = $9
         WHERE id = $1 AND attempts = $2 AND state = 'running'",
            &[&job.id, &job.attempts, &state, &error, &key, &bytes, &sha256, &retention, &detail],
        )
        .await?;
    drop(client);
    if finished == 1
        && let (Ok(stored), Some(usage), Some(operation)) = (&result, &worker.usage, job.operation)
        && !job.merge
    {
        usage.record_job(&job.project, operation, job.pages.unwrap_or(0) as u64, stored.bytes);
    }
    if finished == 1
        && let Some(batch) = &job.batch
    {
        settle(worker, batch).await?;
    }
    Ok(())
}

/// Records a succeeded job whose PDF is kept as a saved document: the document and the job's
/// success are written in one transaction, only for the claim that rendered it, so a document is
/// never listed without its job having succeeded and a retry makes no second one. A merge also
/// records its document as the batch's.
async fn keep_document(
    worker: &Worker,
    job: &Claimed,
    document: &str,
    stored: &artifact::Stored,
) -> Result<(), Error> {
    let mut client = worker.database.get().await?;
    let tx = client.transaction().await?;
    let finished = tx
        .execute(
            "UPDATE pressjet_jobs SET state = 'succeeded', error = NULL, request = NULL,
                 finished_at = clock_timestamp()
             WHERE id = $1 AND attempts = $2 AND state = 'running'",
            &[&job.id, &job.attempts],
        )
        .await?;
    if finished == 0 {
        // Another replica claimed the job meanwhile; the transaction is dropped unwritten.
        return Ok(());
    }
    let retention = i32::try_from(worker.retention_days).unwrap_or(i32::MAX);
    let mut metadata = serde_json::Map::new();
    if let Some(batch) = &job.batch {
        metadata.insert("batch".into(), json!(batch));
    }
    if let Some(index) = job.index {
        metadata.insert("index".into(), json!(index.to_string()));
    }
    tx.execute(
        "INSERT INTO pressjet_documents
         (id, project, artifact_key, bytes, sha256, pages, metadata, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, CASE WHEN $8::int4 > 0
             THEN clock_timestamp() + make_interval(days => $8) END)
         ON CONFLICT (id) DO NOTHING",
        &[
            &document,
            &job.project,
            &stored.key,
            &(stored.bytes as i64),
            &stored.sha256.as_slice(),
            &job.pages.unwrap_or(0),
            &Value::Object(metadata),
            &retention,
        ],
    )
    .await?;
    if job.merge {
        tx.execute(
            "UPDATE pressjet_batches SET merged_document = $2 WHERE id = $1",
            &[&job.batch, &document],
        )
        .await?;
    }
    tx.commit().await?;
    if let (Some(usage), Some(operation)) = (&worker.usage, job.operation)
        && !job.merge
    {
        usage.record_job(&job.project, operation, job.pages.unwrap_or(0) as u64, stored.bytes);
    }
    if let Some(batch) = &job.batch {
        settle(worker, batch).await?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Job storage against PostgreSQL from `PRESSJET_TEST_DATABASE_URL`; skipped when it is unset.
    mod database {
        use super::*;
        use crate::artifact::{PostgresStore, StoreFuture, Stored};
        use crate::test_schema::Isolated;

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

        /// A database of its own: a schema that goes with the pool, so tests that run at once
        /// never see one another's jobs.
        async fn database() -> Option<Isolated> {
            let database = Isolated::new(4).await?;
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
                queue: Arc::new(Notify::new()),
                outbox: Arc::new(Notify::new()),
                queue_stats: Arc::default(),
                fair: Fair::default(),
                usage: None,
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

        /// A batch of `records` records of project `project`, queued as a request would.
        async fn queue_batch(
            database: &Database,
            project: &str,
            output: batches::Output,
            records: usize,
        ) -> (batches::Batches, Value) {
            let batches =
                batches::Batches::new(database.clone(), Arc::new(Notify::new()), |_| false);
            let saved = batches
                .submit(batches::Queued {
                    project,
                    verification: None,
                    template_id: "invoice",
                    template_digest: "digest",
                    template: br#"{"v":1}"#,
                    token: &format!("key-{}", random()),
                    hash: [7; 32],
                    output,
                    notify: false,
                    records: (0..records)
                        .map(|number| {
                            format!(r#"{{"version":1,"data":{{"n":{number}}}}}"#).into_bytes()
                        })
                        .collect(),
                })
                .await
                .map_err(|failure| failure.code)
                .expect("a batch");
            assert!(saved.created);
            (batches, saved.json)
        }

        /// A job of a batch as a claim leaves it: running on its first attempt.
        async fn claim_batch_job(database: &Database, batch: &str, index: Option<i32>) -> Claimed {
            let client = database.get().await.expect("client");
            let row = client
                .query_one(
                    "UPDATE pressjet_jobs SET state = 'running', attempts = attempts + 1,
                         ready_at = clock_timestamp() + interval '1 hour'
                     WHERE batch_id = $1 AND batch_index IS NOT DISTINCT FROM $2
                     RETURNING id, project, attempts, operation, batch_id, batch_index, document_id,
                         to_char(created_at AT TIME ZONE 'UTC', 'YYYY/MM') AS month,
                         extract(epoch FROM clock_timestamp() - created_at)::float8 AS age",
                    &[&batch, &index],
                )
                .await
                .expect("the job");
            Claimed::read(&row).in_batch(&row)
        }

        async fn batch_row(database: &Database, id: &str) -> Row {
            let client = database.get().await.expect("client");
            client
                .query_one(
                    "SELECT state, merged_document, finished_at IS NOT NULL AS finished
                     FROM pressjet_batches WHERE id = $1",
                    &[&id],
                )
                .await
                .expect("batch")
        }

        async fn count(database: &Database, query: &str, id: &str) -> i64 {
            let client = database.get().await.expect("client");
            client.query_one(query, &[&id]).await.expect("count").get(0)
        }

        #[tokio::test]
        async fn a_batch_queues_with_all_its_records_and_answers_a_repeat_with_the_same_batch() {
            let Some(database) = database().await else { return };
            let project = format!("test-{}", random());
            let (batches, queued) =
                queue_batch(&database, &project, batches::Output::Files, 25).await;
            let id = queued["id"].as_str().expect("id").to_owned();

            assert_eq!(
                (queued["state"].as_str(), queued["total"].as_i64()),
                (Some("running"), Some(25))
            );
            let jobs = "SELECT count(*) FROM pressjet_jobs WHERE batch_id = $1 AND state = 'queued'
                        AND operation = 'template' AND document_id IS NOT NULL";
            assert_eq!(count(&database, jobs, &id).await, 25);
            // The records are numbered from zero in the order sent, and the template is kept once.
            let first = count(
                &database,
                "SELECT count(*) FROM pressjet_jobs WHERE batch_id = $1 AND batch_index = 0
                 AND convert_from(request, 'UTF8') = '{\"version\":1,\"data\":{\"n\":0}}'",
                &id,
            )
            .await;
            assert_eq!(first, 1);
            assert_eq!(
                count(&database, "SELECT count(*) FROM pressjet_batches WHERE id = $1", &id).await,
                1
            );
            // The batch's jobs do not count toward the 32 active jobs a project may queue by hand.
            let client = database.get().await.expect("client");
            let manual = client
                .query_one(
                    "SELECT count(*) FROM pressjet_jobs WHERE project = $1 AND batch_id IS NULL",
                    &[&project],
                )
                .await
                .expect("count");
            assert_eq!(manual.get::<_, i64>(0), 0);
            drop(batches);
        }

        #[tokio::test]
        async fn the_same_idempotency_key_answers_the_same_batch_and_another_request_is_refused() {
            let Some(database) = database().await else { return };
            let project = format!("test-{}", random());
            let batches =
                batches::Batches::new(database.clone(), Arc::new(Notify::new()), |_| false);
            let queue = |hash: u8, output| batches::Queued {
                project: &project,
                verification: None,
                template_id: "invoice",
                template_digest: "digest",
                template: b"{}",
                token: "repeated",
                hash: [hash; 32],
                output,
                notify: false,
                records: vec![br#"{"version":1,"data":{}}"#.to_vec(); 3],
            };

            let first = batches.submit(queue(1, batches::Output::Files)).await.expect("first");
            let again = batches.submit(queue(1, batches::Output::Files)).await.expect("again");
            let other = batches.submit(queue(2, batches::Output::Merged)).await;

            assert!(first.created && !again.created);
            assert_eq!(first.json["id"], again.json["id"]);
            assert_eq!(
                other.err().map(|failure| (failure.status, failure.code)),
                Some((409, "idempotency_conflict"))
            );
            let id = first.json["id"].as_str().expect("id");
            assert_eq!(
                count(&database, "SELECT count(*) FROM pressjet_jobs WHERE batch_id = $1", id)
                    .await,
                3,
                "the repeat queued nothing"
            );
        }

        #[tokio::test]
        async fn a_failed_record_leaves_a_partial_batch_with_its_index_and_reason() {
            let Some(database) = database().await else { return };
            let store: Arc<dyn ArtifactStore> = Arc::new(PostgresStore::new(database.clone()));
            let worker = worker(&database, store.clone(), 30);
            let project = format!("test-{}", random());
            let (batches, queued) =
                queue_batch(&database, &project, batches::Output::Files, 3).await;
            let id = queued["id"].as_str().expect("id");

            for index in 0..3 {
                let mut job = claim_batch_job(&database, id, Some(index)).await;
                let result = if index == 1 {
                    Err(Failure {
                        detail: Some("The template cannot be filled with this data".into()),
                        ..Failure::new(422, "invalid_document")
                    })
                } else {
                    job.pages = Some(2);
                    Ok(Bytes::from(format!("%PDF-1.7 record {index}")))
                };
                // The batch is running until its last record has finished.
                assert_eq!(batch_row(&database, id).await.get::<_, &str>("state"), "running");
                finish(&worker, &job, result).await.expect("finish");
            }

            let row = batch_row(&database, id).await;
            assert_eq!(row.get::<_, &str>("state"), "partial");
            assert!(row.get::<_, bool>("finished"));
            let response = batches.status(&project, id).await.expect("status");
            let body = to_bytes(response.into_body(), 1 << 20).await.expect("body");
            let status: Value = serde_json::from_slice(&body).expect("JSON");
            assert_eq!(
                (status["succeeded"].as_i64(), status["failed"].as_i64()),
                (Some(2), Some(1))
            );
            assert_eq!(status["errors"][0]["index"], 1);
            assert_eq!(status["errors"][0]["code"], "invalid_document");
            assert_eq!(
                status["errors"][0]["detail"],
                "The template cannot be filled with this data"
            );
            let documents = status["documents"].as_array().expect("documents");
            assert_eq!(documents.len(), 2);
            // A document is the PDF of its record, labelled with the batch and the index.
            let client = database.get().await.expect("client");
            let document = client
                .query_one(
                    "SELECT pages, metadata->>'batch', metadata->>'index', artifact_key
                     FROM pressjet_documents WHERE id = $1",
                    &[&documents[1].as_str().expect("id")],
                )
                .await
                .expect("document");
            assert_eq!(document.get::<_, i32>(0), 2);
            assert_eq!(document.get::<_, &str>(1), id);
            assert_eq!(document.get::<_, &str>(2), "2");
            let pdf = store.get(document.get::<_, &str>(3)).await.expect("get");
            assert_eq!(pdf, Some(b"%PDF-1.7 record 2".to_vec()));
            // Another project sees no such batch.
            let other = batches.status("another-project", id).await;
            assert_eq!(other.err().map(|failure| failure.status), Some(404));
        }

        #[tokio::test]
        async fn a_batch_whose_records_all_fail_is_failed() {
            let Some(database) = database().await else { return };
            let store: Arc<dyn ArtifactStore> = Arc::new(PostgresStore::new(database.clone()));
            let worker = worker(&database, store, 30);
            let project = format!("test-{}", random());
            let (_, queued) = queue_batch(&database, &project, batches::Output::Merged, 2).await;
            let id = queued["id"].as_str().expect("id");

            for index in 0..2 {
                let job = claim_batch_job(&database, id, Some(index)).await;
                finish(&worker, &job, Err(Failure::new(422, "invalid_document")))
                    .await
                    .expect("finish");
            }

            assert_eq!(batch_row(&database, id).await.get::<_, &str>("state"), "failed");
            // No record to join: no merge was queued.
            assert_eq!(
                count(&database, "SELECT count(*) FROM pressjet_jobs WHERE batch_id = $1 AND operation = 'merge'", id)
                    .await,
                0
            );
        }

        #[tokio::test]
        async fn a_record_retried_after_a_stopped_attempt_keeps_one_document() {
            let Some(database) = database().await else { return };
            let store: Arc<dyn ArtifactStore> = Arc::new(PostgresStore::new(database.clone()));
            let worker = worker(&database, store.clone(), 30);
            let project = format!("test-{}", random());
            let (_, queued) = queue_batch(&database, &project, batches::Output::Files, 1).await;
            let id = queued["id"].as_str().expect("id");
            let mut job = claim_batch_job(&database, id, Some(0)).await;
            let document = job.document.clone().expect("a document chosen when queued");
            // The first attempt stored the PDF and stopped before it committed.
            let key = artifact::job_key(&job.project, &job.month, &document);
            store.put(&key, b"%PDF-1.7 first attempt").await.expect("upload");
            let client = database.get().await.expect("client");
            client
                .execute(
                    "UPDATE pressjet_jobs SET ready_at = clock_timestamp() - interval '1 second'
                     WHERE batch_id = $1",
                    &[&id],
                )
                .await
                .expect("lease spent");
            let retry = claim_batch_job(&database, id, Some(0)).await;
            assert_eq!((retry.attempts, retry.document.as_deref()), (2, Some(document.as_str())));

            job = retry;
            job.pages = Some(1);
            finish(&worker, &job, Ok(Bytes::from_static(b"%PDF-1.7 retry"))).await.expect("finish");

            assert_eq!(store.get(&key).await.expect("get"), Some(b"%PDF-1.7 retry".to_vec()));
            let documents = "SELECT count(*) FROM pressjet_documents WHERE metadata->>'batch' = $1";
            assert_eq!(count(&database, documents, id).await, 1);
            assert_eq!(batch_row(&database, id).await.get::<_, &str>("state"), "succeeded");
        }

        #[tokio::test]
        async fn the_last_record_of_a_merged_batch_queues_one_merge_whose_document_ends_the_batch()
        {
            let Some(database) = database().await else { return };
            let store: Arc<dyn ArtifactStore> = Arc::new(PostgresStore::new(database.clone()));
            let worker = worker(&database, store.clone(), 30);
            let project = format!("test-{}", random());
            let (batches, queued) =
                queue_batch(&database, &project, batches::Output::Merged, 3).await;
            let id = queued["id"].as_str().expect("id");
            let merges =
                "SELECT count(*) FROM pressjet_jobs WHERE batch_id = $1 AND operation = 'merge'";

            for index in 0..3 {
                assert_eq!(count(&database, merges, id).await, 0, "not before the last record");
                let job = claim_batch_job(&database, id, Some(index)).await;
                assert!(job.document.is_none(), "the records of a merged batch keep no document");
                finish(&worker, &job, Ok(Bytes::from(format!("%PDF-1.7 part {index}"))))
                    .await
                    .expect("finish");
            }
            // The records are done; the batch waits for its merge, which is queued exactly once.
            assert_eq!(batch_row(&database, id).await.get::<_, &str>("state"), "running");
            batches::settle(&worker.database, id).await.expect("settled again");
            assert_eq!(count(&database, merges, id).await, 1);

            let mut merge = claim_batch_job(&database, id, None).await;
            assert!(merge.merge && merge.index.is_none());
            merge.pages = Some(6);
            finish(&worker, &merge, Ok(Bytes::from_static(b"%PDF-1.7 merged")))
                .await
                .expect("finish");

            let row = batch_row(&database, id).await;
            assert_eq!(row.get::<_, &str>("state"), "succeeded");
            let merged: &str =
                row.get::<_, Option<&str>>("merged_document").expect("merged document");
            assert_eq!(Some(merged), merge.document.as_deref());
            let pages = count(
                &database,
                "SELECT pages::bigint FROM pressjet_documents WHERE id = $1",
                merged,
            )
            .await;
            assert_eq!(pages, 6);
            // The parts are no longer needed: they expire with the next cleanup.
            let expiring = "SELECT count(*) FROM pressjet_jobs WHERE batch_id = $1
                            AND batch_index IS NOT NULL AND expires_at <= clock_timestamp()";
            assert_eq!(count(&database, expiring, id).await, 3);
            let response = batches.status(&project, id).await.expect("status");
            let body = to_bytes(response.into_body(), 1 << 20).await.expect("body");
            let status: Value = serde_json::from_slice(&body).expect("JSON");
            assert_eq!(status["merged"], merged);
            assert!(status.get("documents").is_none());
        }

        #[tokio::test]
        async fn a_batch_left_with_nothing_to_run_is_settled_by_the_cleanup() {
            let Some(database) = database().await else { return };
            let _turn = CLEANUP.lock().await;
            let store: Arc<dyn ArtifactStore> = Arc::new(PostgresStore::new(database.clone()));
            let worker = worker(&database, store, 30);
            let project = format!("test-{}", random());
            let (_, queued) = queue_batch(&database, &project, batches::Output::Merged, 1).await;
            let id = queued["id"].as_str().expect("id");
            let client = database.get().await.expect("client");
            // The last record committed and its worker stopped before it settled the batch.
            client
                .execute(
                    "UPDATE pressjet_jobs SET state = 'succeeded', request = NULL, finished_at = now()
                     WHERE batch_id = $1",
                    &[&id],
                )
                .await
                .expect("a finished record");

            cleanup(&worker).await.expect("cleanup");

            let merges =
                "SELECT count(*) FROM pressjet_jobs WHERE batch_id = $1 AND operation = 'merge'";
            assert_eq!(count(&database, merges, id).await, 1);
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

        #[tokio::test]
        async fn the_batch_migration_runs_over_a_table_with_rows_and_keeps_checking_new_ones() {
            // The schema is the whole database of this test: it holds the table as it was.
            let Some(schema) = crate::test_schema::Schema::new().await else { return };
            let scoped = schema.pool(2);

            // The table as it was before batches, holding a row.
            let old = scoped.get().await.expect("client");
            old.batch_execute(include_str!("jobs/schema.sql")).await.expect("old schema");
            old.execute(
                "INSERT INTO pressjet_jobs (id, project, idempotency_key, request_hash, operation)
                 VALUES ('old', 'p', 'k', '\\x00', 'html')",
                &[],
            )
            .await
            .expect("an old row");
            drop(old);

            migrate(&scoped).await.expect("the migration");
            migrate(&scoped).await.expect("and again");

            let client = scoped.get().await.expect("client");
            let insert = |id: &'static str, operation: &'static str| {
                let client = &client;
                async move {
                    client
                        .execute(
                            "INSERT INTO pressjet_jobs (id, project, idempotency_key, request_hash, operation)
                             VALUES ($1, 'p', $1, '\\x00', $2)",
                            &[&id, &operation],
                        )
                        .await
                }
            };
            insert("merging", "merge").await.expect("a merge job");
            insert("native", "generate").await.expect("a native render job");
            let refused = insert("other", "pdf").await.expect_err("a new row is still checked");
            assert_eq!(refused.code(), Some(&tokio_postgres::error::SqlState::CHECK_VIOLATION));
            let rows = client
                .query_one("SELECT count(*) FROM pressjet_jobs WHERE id = 'old'", &[])
                .await
                .expect("count");
            assert_eq!(rows.get::<_, i64>(0), 1);
            // The constraint is not validated, so the migration scans nothing under its lock.
            let validated = client
                .query_one(
                    "SELECT convalidated FROM pg_constraint
                     WHERE conrelid = 'pressjet_jobs'::regclass AND conname = 'pressjet_jobs_operation_check'",
                    &[],
                )
                .await
                .expect("constraint");
            assert!(!validated.get::<_, bool>(0));
            drop(client);
            drop(scoped);
        }

        #[tokio::test]
        async fn a_merge_holds_its_lease_while_it_works_and_stops_when_the_claim_was_lost() {
            let Some(database) = database().await else { return };
            let job = running_job(&database).await;
            let worker = worker(&database, Arc::new(PostgresStore::new(database.clone())), 7);
            let client = database.get().await.expect("client");
            client
                .execute(
                    "UPDATE pressjet_jobs SET ready_at = clock_timestamp() WHERE id = $1",
                    &[&job.id],
                )
                .await
                .expect("lease spent");

            hold_lease(&worker, &job).await.expect("held");
            let left = client
                .query_one(
                    "SELECT extract(epoch FROM ready_at - clock_timestamp())::float8
                     FROM pressjet_jobs WHERE id = $1",
                    &[&job.id],
                )
                .await
                .expect("lease")
                .get::<_, f64>(0);
            assert!(left > 30.0, "lease left: {left}");
            // Another replica claimed the job again.
            client
                .execute(
                    "UPDATE pressjet_jobs SET attempts = attempts + 1 WHERE id = $1",
                    &[&job.id],
                )
                .await
                .expect("claimed again");
            let lost = hold_lease(&worker, &job).await.expect_err("lost");
            assert_eq!(lost.status, 503);
        }

        #[tokio::test]
        async fn settling_wakes_the_queue_for_a_merge_and_the_outbox_for_a_notice() {
            let Some(database) = database().await else { return };
            let worker = worker(&database, Arc::new(PostgresStore::new(database.clone())), 30);
            let project = format!("test-{}", random());
            let (_, queued) = queue_batch(&database, &project, batches::Output::Merged, 1).await;
            let id = queued["id"].as_str().expect("id");
            let client = database.get().await.expect("client");
            client
                .execute(
                    "UPDATE pressjet_jobs SET state = 'succeeded', request = NULL, finished_at = now()
                     WHERE batch_id = $1",
                    &[&id],
                )
                .await
                .expect("a finished record");
            let woken = |notify: &Arc<Notify>| {
                let notify = notify.clone();
                async move {
                    tokio::time::timeout(Duration::from_millis(200), notify.notified())
                        .await
                        .is_ok()
                }
            };

            settle(&worker, id).await.expect("settled");
            assert!(woken(&worker.queue).await, "the merge job wakes the queue");
            assert!(!woken(&worker.outbox).await);

            // The merge failed: the batch is over, and its notice wakes the outbox.
            client
                .execute(
                    "UPDATE pressjet_jobs SET state = 'failed', finished_at = now()
                     WHERE batch_id = $1 AND operation = 'merge'",
                    &[&id],
                )
                .await
                .expect("a failed merge");
            client
                .execute("UPDATE pressjet_batches SET notify = true WHERE id = $1", &[&id])
                .await
                .expect("notify");
            settle(&worker, id).await.expect("settled");
            assert!(woken(&worker.outbox).await, "the notice wakes the outbox");
            assert!(!woken(&worker.queue).await);
        }

        #[tokio::test]
        async fn a_merge_failure_is_listed_first_whatever_the_number_of_failed_records() {
            let Some(database) = database().await else { return };
            let project = format!("test-{}", random());
            let (batches, queued) =
                queue_batch(&database, &project, batches::Output::Merged, 1_001).await;
            let id = queued["id"].as_str().expect("id");
            let client = database.get().await.expect("client");
            client
                .execute(
                    "UPDATE pressjet_jobs SET state = 'failed', error = 'render_failed', request = NULL,
                         finished_at = now() WHERE batch_id = $1",
                    &[&id],
                )
                .await
                .expect("failed records");
            client
                .execute(
                    "INSERT INTO pressjet_jobs
                     (id, project, idempotency_key, request_hash, operation, batch_id, state, error,
                      finished_at)
                     VALUES ('merge-' || $1::text, $2, 'merge:' || $1::text, '\\x00', 'merge', $1,
                             'failed', 'limit_exceeded', now())",
                    &[&id, &project],
                )
                .await
                .expect("a failed merge");

            let response = batches.status(&project, id).await.expect("status");
            let body = to_bytes(response.into_body(), 1 << 20).await.expect("body");
            let status: Value = serde_json::from_slice(&body).expect("JSON");

            assert_eq!(status["errors"].as_array().map(Vec::len), Some(1_000));
            assert_eq!(status["errors"][0]["index"], Value::Null);
            assert_eq!(status["errors"][0]["code"], "limit_exceeded");
        }

        /// The most rows any one scan of a plan may have read, over all its loops.
        const SCAN_ROWS_BOUND: u64 = 20_000;

        #[derive(Debug)]
        struct ScanNode {
            kind: String,
            index: Option<String>,
            rows: u64,
        }

        /// The scans of the jobs tables in an `EXPLAIN (ANALYZE)` plan: how each reads (index,
        /// sequential, bitmap), by which index, and the rows it returned over all its loops.
        fn scan_nodes(plan: &str) -> Vec<ScanNode> {
            let number = |line: &str, name: &str| -> Option<u64> {
                let after = &line[line.find(&format!("{name}="))? + name.len() + 1..];
                after.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
            };
            plan.lines()
                .filter_map(|line| {
                    let text = line.trim_start_matches([' ', '-', '>']).trim_start();
                    let kind = [
                        "Index Only Scan",
                        "Index Scan",
                        "Bitmap Index Scan",
                        "Bitmap Heap Scan",
                        "Seq Scan",
                    ]
                    .into_iter()
                    .find(|kind| text.starts_with(kind))?;
                    let index = text.split_once(" using ").map(|(_, rest)| {
                        rest.split_whitespace().next().unwrap_or_default().to_owned()
                    });
                    let on = text.contains("pressjet_jobs") || kind == "Bitmap Index Scan";
                    on.then(|| ScanNode {
                        kind: kind.to_owned(),
                        index,
                        rows: number(line, "rows").unwrap_or(0)
                            * number(line, "loops").unwrap_or(1),
                    })
                })
                .collect()
        }

        /// As `database`, with more connections for the tests that claim from many tasks.
        async fn alone() -> Option<Isolated> {
            let database = Isolated::new(12).await?;
            migrate(&database).await.expect("jobs schema");
            Some(database)
        }

        /// `count` queued jobs of `project`, ready in the order of their numbers.
        async fn queue_plain(database: &Database, project: &str, count: i32, first: i32) {
            let client = database.get().await.expect("client");
            client
                .execute(
                    "INSERT INTO pressjet_jobs
                     (id, project, idempotency_key, request_hash, operation, request, created_at,
                      ready_at)
                     SELECT $1 || n, $1, $1 || n, '\\x00', 'html', '{}',
                         clock_timestamp() - make_interval(secs => 100000 - n),
                         clock_timestamp() - make_interval(secs => 100000 - n)
                     FROM generate_series($3::int, $3::int + $2::int - 1) AS n",
                    &[&project, &count, &first],
                )
                .await
                .expect("jobs");
        }

        #[tokio::test]
        async fn a_project_with_many_jobs_queued_does_not_run_them_before_another_projects() {
            let Some(database) = alone().await else { return };
            queue_plain(&database, "big", 50, 0).await;
            queue_plain(&database, "small", 2, 50).await;
            let client = database.get().await.expect("client");
            let fair = Fair::default();
            let mut order = Vec::new();

            for _ in 0..4 {
                let job = claim_next(&client, Duration::from_secs(30), &fair).await.expect("claim");
                order.push(job.expect("a job").get::<_, String>("project"));
            }

            assert_eq!(order.iter().filter(|project| *project == "small").count(), 2, "{order:?}");
            // Each claim is for the project with the fewest jobs running, so the two alternate
            // while both have jobs waiting, and neither runs far ahead.
            assert_eq!(order[..2], ["big", "small"], "{order:?}");
        }

        #[tokio::test]
        async fn a_big_batch_does_not_hold_back_another_projects_single_job() {
            let Some(database) = alone().await else { return };
            queue_batch(&database, "big", batches::Output::Files, 200).await;
            queue_plain(&database, "small", 1, 100_000).await;
            let client = database.get().await.expect("client");
            let fair = Fair::default();
            let lease = Duration::from_secs(30);

            let first = claim_next(&client, lease, &fair).await.expect("claim").expect("a job");
            assert_eq!(first.get::<_, &str>("project"), "big");
            // A batch record joins the template its batch keeps once.
            assert_eq!(
                first.get::<_, Option<Vec<u8>>>("template").as_deref(),
                Some(&br#"{"v":1}"#[..])
            );
            assert!(first.get::<_, Option<i32>>("batch_index").is_some());

            let second = claim_next(&client, lease, &fair).await.expect("claim").expect("a job");
            assert_eq!(second.get::<_, &str>("project"), "small");
            assert!(second.get::<_, Option<String>>("batch_id").is_none());
        }

        #[tokio::test]
        async fn a_merge_is_claimed_as_a_merge_and_a_lapsed_lease_is_claimed_again() {
            let Some(database) = alone().await else { return };
            let store: Arc<dyn ArtifactStore> = Arc::new(PostgresStore::new(database.clone()));
            let worker = worker(&database, store, 30);
            let (_, queued) = queue_batch(&database, "p", batches::Output::Merged, 2).await;
            let id = queued["id"].as_str().expect("id").to_owned();
            let client = database.get().await.expect("client");

            for index in 0..2 {
                let row = claim_next(&client, worker.lease, &worker.fair)
                    .await
                    .expect("claim")
                    .expect("a record");
                let job = Claimed::read(&row).in_batch(&row);
                assert_eq!((job.index, job.merge), (Some(index), false));
                finish(&worker, &job, Ok(Bytes::from_static(b"%PDF-1.7 part")))
                    .await
                    .expect("finish");
            }
            let row = claim_next(&client, worker.lease, &worker.fair)
                .await
                .expect("claim")
                .expect("the merge");
            let merge = Claimed::read(&row).in_batch(&row);
            assert!(merge.merge && merge.batch.as_deref() == Some(id.as_str()));
            assert!(
                claim_next(&client, worker.lease, &worker.fair).await.expect("claim").is_none()
            );

            // The claim's lease lapses: the job is claimable again, on its next attempt.
            client
                .execute(
                    "UPDATE pressjet_jobs SET ready_at = clock_timestamp() - interval '1 second'
                     WHERE id = $1",
                    &[&merge.id],
                )
                .await
                .expect("lapse");
            let again = claim_next(&client, worker.lease, &worker.fair)
                .await
                .expect("claim")
                .expect("again");
            assert_eq!(
                (again.get::<_, String>("id"), again.get::<_, i32>("attempts")),
                (merge.id, 2)
            );
        }

        #[tokio::test]
        async fn many_records_finishing_at_once_settle_a_merged_batch_with_one_merge() {
            let Some(database) = alone().await else { return };
            let project = format!("test-{}", random());
            let (_, queued) = queue_batch(&database, &project, batches::Output::Merged, 50).await;
            let id = queued["id"].as_str().expect("id").to_owned();
            let client = database.get().await.expect("client");
            client
                .execute(
                    "UPDATE pressjet_jobs SET state = 'succeeded', finished_at = now()
                     WHERE batch_id = $1 AND batch_index IS NOT NULL AND batch_index > 0",
                    &[&id],
                )
                .await
                .expect("records finished");
            // One record is still pending: no call settles anything.
            let mut tasks = Vec::new();
            for _ in 0..8 {
                let (database, id) = (database.clone(), id.clone());
                tasks.push(tokio::spawn(async move { batches::settle(&database, &id).await }));
            }
            for task in tasks {
                let wake = task.await.expect("task").expect("settled");
                assert!(!wake.queue && !wake.outbox);
            }
            let merges =
                "SELECT count(*) FROM pressjet_jobs WHERE batch_id = $1 AND operation = 'merge'";
            assert_eq!(count(&database, merges, &id).await, 0);
            client
                .execute(
                    "UPDATE pressjet_jobs SET state = 'succeeded', finished_at = now()
                     WHERE batch_id = $1 AND batch_index = 0",
                    &[&id],
                )
                .await
                .expect("last record finished");
            let mut tasks = Vec::new();
            for _ in 0..8 {
                let (database, id) = (database.clone(), id.clone());
                tasks.push(tokio::spawn(async move { batches::settle(&database, &id).await }));
            }
            let mut woken = 0;
            for task in tasks {
                woken += usize::from(task.await.expect("task").expect("settled").queue);
            }
            assert!(woken >= 1);
            assert_eq!(count(&database, merges, &id).await, 1);
            assert_eq!(batch_row(&database, &id).await.get::<_, &str>("state"), "running");
        }

        #[tokio::test]
        async fn the_pending_check_of_a_batch_reads_the_partial_index() {
            let Some(database) = alone().await else { return };
            let project = format!("test-{}", random());
            let (_, queued) = queue_batch(&database, &project, batches::Output::Files, 500).await;
            let id = queued["id"].as_str().expect("id").to_owned();
            let mut client = database.get().await.expect("client");
            client
                .execute(
                    "INSERT INTO pressjet_jobs
                     (id, project, idempotency_key, request_hash, operation, state, finished_at)
                     SELECT 'done' || n, 'p' || (n % 50), 'done' || n, '\\x00', 'html',
                         'succeeded', now()
                     FROM generate_series(1, 100000) AS n",
                    &[],
                )
                .await
                .expect("finished jobs");
            client
                .execute(
                    "UPDATE pressjet_jobs SET state = 'succeeded', finished_at = now()
                     WHERE batch_id = $1 AND batch_index < 499",
                    &[&id],
                )
                .await
                .expect("most records finished");
            client.batch_execute("VACUUM (ANALYZE) pressjet_jobs").await.expect("vacuum");
            let transaction = client.transaction().await.expect("transaction");
            transaction
                .batch_execute("SET LOCAL max_parallel_workers_per_gather = 0; SET LOCAL jit = off")
                .await
                .expect("settings");
            let rows = transaction
                .query(
                    "EXPLAIN (ANALYZE, COSTS OFF) SELECT EXISTS (SELECT 1 FROM pressjet_jobs
                         WHERE batch_id = $1 AND batch_index IS NOT NULL
                           AND state IN ('queued', 'running'))",
                    &[&id],
                )
                .await
                .expect("plan");
            transaction.rollback().await.expect("rollback");
            let plan =
                rows.iter().map(|row| row.get::<_, String>(0)).collect::<Vec<_>>().join("\n");
            let nodes = scan_nodes(&plan);
            assert!(!nodes.is_empty(), "{plan}");
            for node in &nodes {
                assert!(node.kind.contains("Index"), "{node:?}\n{plan}");
                assert_eq!(node.index.as_deref(), Some("pressjet_jobs_batch_pending"), "{plan}");
                assert!(node.rows < 100, "{node:?}\n{plan}");
            }
        }

        #[tokio::test]
        async fn a_claim_among_a_hundred_thousand_queued_jobs_reads_an_index() {
            let Some(database) = alone().await else { return };
            queue_plain(&database, "alpha", 90_000, 0).await;
            queue_plain(&database, "beta", 9_000, 90_000).await;
            queue_plain(&database, "gamma", 1_000, 99_000).await;
            let mut client = database.get().await.expect("client");
            // A couple of thousand projects with a job each, and the finished jobs that are most
            // of a real table; the claim must read neither.
            client
                .execute(
                    "INSERT INTO pressjet_jobs
                     (id, project, idempotency_key, request_hash, operation, request, ready_at)
                     SELECT 'solo' || n, 'solo' || n, 'solo' || n, '\\x00', 'html', '{}',
                         clock_timestamp() - make_interval(secs => n)
                     FROM generate_series(1, 2000) AS n",
                    &[],
                )
                .await
                .expect("many projects");
            client
                .execute(
                    "INSERT INTO pressjet_jobs
                     (id, project, idempotency_key, request_hash, operation, state, finished_at)
                     SELECT 'done' || n, 'p' || (n % 50), 'done' || n, '\\x00', 'html',
                         'succeeded', now()
                     FROM generate_series(1, 300000) AS n",
                    &[],
                )
                .await
                .expect("finished jobs");
            // Fresh statistics and a settled table, so the planner chooses as it would in service.
            client.batch_execute("VACUUM (ANALYZE) pressjet_jobs").await.expect("vacuum");
            // The list a claim visits is the same size however many projects are active.
            let fair = Fair::default();
            let projects = fair.projects(&client).await.expect("projects");
            assert_eq!(projects.len(), (FAIR_HEAD + FAIR_ROTATING) as usize);
            let lease = 30.0_f64;
            let transaction = client.transaction().await.expect("transaction");
            // One process, no compilation: the plan does not depend on the machine's cores.
            transaction
                .batch_execute("SET LOCAL max_parallel_workers_per_gather = 0; SET LOCAL jit = off")
                .await
                .expect("settings");
            let mut plans = Vec::new();
            for (name, statement) in [("claim", CLAIM), ("oldest", CLAIM_OLDEST)] {
                let explain = format!("EXPLAIN (ANALYZE, COSTS OFF) {statement}");
                let rows = if name == "claim" {
                    transaction.query(&explain, &[&lease, &LARGE_PROJECT_JOBS, &projects]).await
                } else {
                    transaction.query(&explain, &[&lease, &LARGE_PROJECT_JOBS]).await
                };
                let plan: Vec<String> =
                    rows.expect("plan").iter().map(|row| row.get::<_, String>(0)).collect();
                plans.push((name, plan.join("\n")));
            }
            let rows = transaction
                .query(
                    &format!("EXPLAIN (ANALYZE, COSTS OFF) {QUEUE_SIZE}"),
                    &[&(QUEUE_DEPTH_CAP + 1)],
                )
                .await
                .expect("queue plan");
            plans.push((
                "queue size",
                rows.iter().map(|row| row.get::<_, String>(0)).collect::<Vec<_>>().join("\n"),
            ));
            let rows = transaction
                .query(
                    &format!("EXPLAIN (ANALYZE, COSTS OFF) {ACTIVE_PROJECTS}"),
                    &[&FAIR_HEAD, &0_i64, &FAIR_ROTATING],
                )
                .await
                .expect("projects plan");
            let refresh =
                rows.iter().map(|row| row.get::<_, String>(0)).collect::<Vec<_>>().join("\n");
            transaction.rollback().await.expect("rollback");

            for (name, plan) in &plans {
                println!("== {name}\n{plan}");
                let nodes = scan_nodes(plan);
                assert!(!nodes.is_empty(), "{plan}");
                for node in &nodes {
                    // Every read of the jobs table is by an index, and none is of the table's
                    // size: the queue holds a hundred thousand jobs and the table four hundred
                    // thousand rows.
                    assert!(node.kind.contains("Index"), "{name}: {node:?}\n{plan}");
                    assert!(node.rows < SCAN_ROWS_BOUND, "{name}: {node:?}\n{plan}");
                    assert_ne!(
                        node.index.as_deref(),
                        Some("pressjet_jobs_project_created"),
                        "{plan}"
                    );
                }
            }
            println!("== refresh (once a second)\n{refresh}");
            for node in scan_nodes(&refresh) {
                assert!(node.kind.contains("Index"), "{node:?}\n{refresh}");
                assert!(node.rows < SCAN_ROWS_BOUND, "{node:?}\n{refresh}");
            }
            let used = |plan: &str| {
                scan_nodes(plan).into_iter().filter_map(|node| node.index).collect::<Vec<_>>()
            };
            assert!(
                used(&plans[0].1).iter().any(|index| index == "pressjet_jobs_claim"),
                "{}",
                plans[0].1
            );
            assert!(
                used(&plans[1].1).iter().any(|index| index == "pressjet_jobs_ready"),
                "{}",
                plans[1].1
            );
            assert!(
                used(&plans[2].1).iter().any(|index| index == "pressjet_jobs_ready_operation"),
                "{}",
                plans[2].1
            );
        }

        #[tokio::test]
        async fn work_waiting_for_a_worker_is_counted_by_the_projects_that_asked_for_it() {
            let Some(database) = alone().await else { return };
            queue_plain(&database, "a", 3, 0).await;
            queue_plain(&database, "b", 2, 10).await;
            queue_plain(&database, "elsewhere", 7, 20).await;

            let both = ["a".to_owned(), "b".to_owned()];

            assert_eq!(batches::outstanding(&database, &both).await.expect("a count"), 5);
            assert_eq!(batches::outstanding(&database, &[]).await.expect("a count"), 0);

            // A job that settles stops waiting, a running one still waits, and the merge of a
            // batch is not an operation of its own.
            let client = database.get().await.expect("client");

            client
                .batch_execute(
                    "UPDATE pressjet_jobs SET state = 'succeeded', finished_at = now()
                     WHERE id = 'a0';
                     UPDATE pressjet_jobs SET state = 'running' WHERE id = 'a1';
                     UPDATE pressjet_jobs SET state = 'failed', finished_at = now() WHERE id = 'b10';
                     INSERT INTO pressjet_jobs
                         (id, project, idempotency_key, request_hash, operation, request)
                     VALUES ('merging', 'a', 'merging', '\\x00', 'merge', '{}')",
                )
                .await
                .expect("settled");

            assert_eq!(batches::outstanding(&database, &both).await.expect("a count"), 3);
        }

        #[tokio::test]
        async fn claimers_of_one_project_each_get_a_job_in_one_round() {
            let Some(database) = alone().await else { return };
            queue_plain(&database, "only", 40, 0).await;
            let database = Arc::new(database);
            // Each claimer is a process of its own, with a list of its own.
            let claims = (0..8).map(|_| {
                let database = database.clone();
                tokio::spawn(async move {
                    let client = database.get().await.expect("client");
                    let fair = Fair::default();
                    claim_next(&client, Duration::from_secs(30), &fair)
                        .await
                        .expect("claim")
                        .map(|row| row.get::<_, String>("id"))
                })
            });
            let mut ids = Vec::new();
            for claim in claims.collect::<Vec<_>>() {
                ids.push(claim.await.expect("task").expect("a claimer found no job"));
            }
            ids.sort();
            ids.dedup();
            assert_eq!(ids.len(), 8, "{ids:?}");
        }

        #[tokio::test]
        async fn the_quota_counts_a_projects_waiting_records_and_refuses_what_goes_over() {
            let Some(database) = database().await else { return };
            let project = format!("test-{}", random());
            queue_batch(&database, &project, batches::Output::Files, 10_000).await;
            queue_batch(&database, &project, batches::Output::Files, 10_000).await;
            let batches =
                batches::Batches::new(database.clone(), Arc::new(Notify::new()), |_| false);
            let submit = |project: String| {
                let batches = &batches;
                async move {
                    batches
                        .submit(batches::Queued {
                            project: &project,
                            verification: None,
                            template_id: "invoice",
                            template_digest: "digest",
                            template: br#"{"v":1}"#,
                            token: &format!("key-{}", random()),
                            hash: [7; 32],
                            output: batches::Output::Files,
                            notify: false,
                            records: vec![br#"{"version":1,"data":{}}"#.to_vec()],
                        })
                        .await
                }
            };

            let refused = submit(project.clone()).await.err().expect("over the active limit");
            assert_eq!((refused.status, refused.code), (429, "job_quota"));
            // Another project has its own count.
            assert!(submit(format!("other-{}", random())).await.is_ok());
            // Records that finished are no longer waiting; the day's count still holds them.
            let client = database.get().await.expect("client");
            client
                .execute(
                    "UPDATE pressjet_jobs SET state = 'succeeded', request = NULL, finished_at = now()
                     WHERE project = $1",
                    &[&project],
                )
                .await
                .expect("finished");
            assert!(submit(project).await.is_ok(), "the active count fell, the daily one has room");
        }
    }
}
