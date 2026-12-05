//! Durable asynchronous rendering. A job row owns its result and its completion notification.

mod webhook;

use std::sync::Arc;
use std::time::Duration;

use axum::body::{Bytes, to_bytes};
use axum::extract::Request;
use axum::http::{Method, StatusCode};
use axum::response::Response;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use deadpool_postgres::{Manager, Pool as Database, Runtime};
use pressjet_engine::Operation;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::Notify;
use tokio_postgres::{NoTls, Row};

use crate::config::Authentication;
use crate::keys::Kind;
use crate::pool::{Failure, Format, Payload, Pool};

use super::{App, CONTENT_TYPE, Exchange, JSON, with_body};

const ROOT: &str = "/v1/jobs";
const MAX_ACTIVE: i64 = 32;
const MAX_DAILY: i64 = 1_000;
const MAX_ATTEMPTS: i32 = 4;
const MAX_PDF: usize = 8 * 1024 * 1024;

pub(super) struct Jobs {
    database: Database,
    webhooks: webhook::Targets,
    queue: Arc<Notify>,
}

pub(crate) async fn configure(
    auth: &Authentication,
    pool: Pool,
    render_timeout: Duration,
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
    let mut client = database.get().await.map_err(std::io::Error::other)?;
    let tx = client.transaction().await.map_err(std::io::Error::other)?;
    tx.query_one("SELECT pg_advisory_xact_lock(7531858892743146002)", &[])
        .await
        .map_err(std::io::Error::other)?;
    tx.batch_execute(include_str!("jobs/schema.sql")).await.map_err(std::io::Error::other)?;
    tx.commit().await.map_err(std::io::Error::other)?;
    let webhooks = webhook::Targets::read()?;
    let queue = Arc::new(Notify::new());
    let outbox = Arc::new(Notify::new());
    tokio::spawn(render_loop(
        database.clone(),
        pool,
        render_timeout,
        queue.clone(),
        outbox.clone(),
    ));
    if !webhooks.is_empty() {
        tokio::spawn(webhook::deliver(database.clone(), webhooks.clone(), outbox));
    }
    Ok(Some(Jobs { database, webhooks, queue }))
}

fn unavailable(error: impl std::fmt::Display) -> Failure {
    eprintln!("PressJet jobs database: {}", error);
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
        let client = self.database.get().await.map_err(unavailable)?;
        let row = client
            .query_opt(
                "SELECT pdf FROM pressjet_jobs WHERE project = $1 AND id = $2",
                &[&project, &id],
            )
            .await
            .map_err(unavailable)?;
        row.and_then(|row| row.get::<_, Option<Vec<u8>>>(0))
            .map(Bytes::from)
            .ok_or(Failure::new(404, "not_found"))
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

async fn render_loop(
    database: Database,
    pool: Pool,
    timeout: Duration,
    queue: Arc<Notify>,
    outbox: Arc<Notify>,
) {
    let mut last_cleanup = None;
    let mut rotation = Rotation::default();
    loop {
        if last_cleanup
            .is_none_or(|last: tokio::time::Instant| last.elapsed() >= Duration::from_secs(60))
        {
            if let Err(error) = cleanup(&database).await {
                let _ = unavailable(error);
            }
            last_cleanup = Some(tokio::time::Instant::now());
        }
        match render_one(&database, &pool, timeout, &outbox, &mut rotation).await {
            Ok(true) => {}
            Ok(false) => {
                tokio::select! {
                    _ = queue.notified() => {}
                    _ = tokio::time::sleep(Duration::from_millis(250)) => {}
                }
            }
            Err(error) => {
                let _ = unavailable(error);
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        }
    }
}

async fn cleanup(database: &Database) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let client = database.get().await?;
    client
        .batch_execute(
            "UPDATE pressjet_jobs SET pdf = NULL
         WHERE pdf IS NOT NULL AND finished_at < now() - interval '7 days';
         DELETE FROM pressjet_jobs WHERE finished_at < now() - interval '30 days';
         DELETE FROM pressjet_ticket_uses WHERE expires_at < now();",
        )
        .await?;
    Ok(())
}

async fn render_one(
    database: &Database,
    pool: &Pool,
    timeout: Duration,
    outbox: &Notify,
    rotation: &mut Rotation,
) -> Result<bool, Box<dyn std::error::Error + Send + Sync>> {
    let client = database.get().await?;
    let lease = timeout.as_secs_f64() + 5.0;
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
         RETURNING j.id, j.project, j.operation, j.request, j.attempts, j.verification_scope",
            &[&lease, &order],
        )
        .await?
    else {
        return Ok(false);
    };
    let id: &str = job.get("id");
    let project: &str = job.get("project");
    rotation.served(project);
    let attempts: i32 = job.get("attempts");
    let kind: &str = job.get("operation");
    let operation = if kind == "template" { Operation::TemplateRender } else { Operation::Html };
    let body: Vec<u8> = job.get("request");
    // Signed for the scope of the key that queued the job; jobs queued without one stay unsigned.
    let verification = job
        .get::<_, Option<&[u8]>>("verification_scope")
        .and_then(|scope| <[u8; 8]>::try_from(scope).ok());
    drop(client);

    let result = if attempts > MAX_ATTEMPTS {
        Err(Failure::new(500, "render_failed"))
    } else {
        let scope = Sha256::digest(project.as_bytes()).into();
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
        let tenant = crate::pool::Tenant::counted(project);
        let submitted = pool.submit_served(operation, &scope, verification, tenant, payload, ());

        submitted.await.and_then(|(pdf, _)| {
            if pdf.len() <= MAX_PDF { Ok(pdf) } else { Err(Failure::new(422, "limit_exceeded")) }
        })
    };
    let client = database.get().await?;
    if let Err(error) = &result
        && matches!(error.status, 429 | 500 | 502 | 503 | 504)
        && attempts < MAX_ATTEMPTS
    {
        let delay = f64::from(2_i32.pow(attempts as u32)) + f64::from(id.as_bytes()[0] % 10) / 10.0;
        client.execute(
            "UPDATE pressjet_jobs SET state = 'queued', ready_at = clock_timestamp() + make_interval(secs => $3)
             WHERE id = $1 AND attempts = $2 AND state = 'running'",
            &[&id, &attempts, &delay],
        ).await?;
        return Ok(true);
    }
    let (state, pdf, error) = match &result {
        Ok(pdf) => ("succeeded", Some(pdf.as_ref()), None),
        Err(error) => ("failed", None, Some(error.code)),
    };
    client
        .execute(
            "UPDATE pressjet_jobs SET state = $3, pdf = $4, error = $5, request = NULL,
             finished_at = clock_timestamp(),
             webhook_state = (CASE WHEN notify THEN 'queued' END),
             webhook_ready_at = (CASE WHEN notify THEN clock_timestamp() END)
         WHERE id = $1 AND attempts = $2 AND state = 'running'",
            &[&id, &attempts, &state, &pdf, &error],
        )
        .await?;
    outbox.notify_one();
    Ok(true)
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
}
