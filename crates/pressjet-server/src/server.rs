//! The HTTP surface: authentication, rate limits, CORS, admission and the answers.
//!
//! Every failure answers with an RFC 9457 problem document: a stable `code` the SDKs switch on, a
//! human `title`, and for refused documents a `detail` that names the failing place. Details come
//! from the engine and never quote document content.

mod admin_preview;
mod admitted;
mod artifacts;
mod batches;
mod documents;
mod jobs;
mod mcp_http;
mod resources;
mod ticket_http;
use std::collections::HashMap;
use std::future::poll_fn;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::header::{
    ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_METHODS, ACCESS_CONTROL_ALLOW_ORIGIN,
    ACCESS_CONTROL_EXPOSE_HEADERS, ACCESS_CONTROL_MAX_AGE, ALLOW, AUTHORIZATION, CACHE_CONTROL,
    CONTENT_LENGTH, CONTENT_TYPE, EXPECT, ORIGIN, RETRY_AFTER, VARY, WWW_AUTHENTICATE,
};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Version};
use axum::response::Response;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use http_body_util::{BodyExt, Limited};
use hyper::body::Body as HttpBody;
use pressjet_engine::{Operation, PAGE_SIZES, PROTOCOL_VERSION, font_families};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use serde_json::value::RawValue;

use crate::config::{Authentication, Config};
use crate::keys::{Key, KeyRing, KeySource, Kind, RateLimit, operation_name};
use crate::limiter::{Decision, Limiter};
use crate::metrics::Metrics;
use crate::pool::{Failure, Payload, Pool};
use crate::tickets::{self, Claims, Refusal, TicketKeys};
use admitted::{Admitted, ByteBudget, Slices};

const JSON: &str = "application/json";
const PROBLEM: &str = "application/problem+json";
const REQUEST_ID: HeaderName = HeaderName::from_static("x-request-id");
const RATE_LIMIT_LIMIT: HeaderName = HeaderName::from_static("ratelimit-limit");
const RATE_LIMIT_REMAINING: HeaderName = HeaderName::from_static("ratelimit-remaining");
const RATE_LIMIT_RESET: HeaderName = HeaderName::from_static("ratelimit-reset");
const ERRORS_URL: &str = "https://github.com/tonysantana1492/pressjet/blob/main/docs/errors.md";
const EXPOSED: &str = "x-request-id, ratelimit-limit, ratelimit-remaining, ratelimit-reset, retry-after, x-pressjet-layout";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const REFUSAL_DRAIN_TIMEOUT: Duration = Duration::from_secs(1);
const OVERSIZED_DRAIN_BYTES: usize = 2 * 1024 * 1024;

pub struct App {
    resources: Arc<resources::Registry>,
    pub config: Arc<Config>,
    pub pool: Pool,
    pub keys: KeySource,
    pub limiter: Limiter,
    pub metrics: Metrics,
    /// Answers the listener closed because their clients took them too slowly.
    cuts: Arc<crate::listener::Cuts>,
    artifacts: Mutex<artifacts::Store>,
    templates: Option<crate::template_registry::Registry>,
    /// The database of keys, plans, usage and stored templates under `PRESSJET_AUTH=postgres`.
    tenancy: Option<Arc<crate::tenancy::Tenancy>>,
    /// The token that opens `/admin/v1`.
    admin_token: Option<Arc<zeroize::Zeroizing<String>>>,
    jobs: Option<jobs::Jobs>,
    /// Saved documents, in the jobs database; `None` answers `store` with 409.
    documents: Option<documents::Documents>,
    batches: Option<batches::Batches>,
    admitted: Arc<AtomicUsize>,
    /// Bytes of rendered answers waiting for their clients.
    response_bytes: ByteBudget,
    resource_slots: tokio::sync::Semaphore,
    multipart_slots: Arc<tokio::sync::Semaphore>,
    /// Requests admitted per key id, so one key cannot take every slot.
    admitted_per_key: Arc<Mutex<HashMap<String, usize>>>,
    /// The key every request uses when authentication is disabled.
    anonymous: Option<Arc<Key>>,
    /// The keys that sign and check render tickets; `None` makes `/v1/tickets` answer 501.
    tickets: Option<TicketKeys>,
    /// Spent single-use tickets, kept in memory when the operator allows it for one replica and
    /// no jobs database keeps them for all.
    ticket_uses: Option<tickets::MemoryUses>,
    /// Where large `/v1/generate` bodies are written while they arrive; `None` keeps them in
    /// memory (no spool directory, or it could not be made).
    spool: Option<crate::spool::Spool>,
}

/// Releases the admission slot when the request ends, however it ends.
struct Admission(Arc<AtomicUsize>);

impl Drop for Admission {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Releases a key's admission slot when the request ends.
struct KeyAdmission {
    counts: Arc<Mutex<HashMap<String, usize>>>,
    key: String,
}

impl Drop for KeyAdmission {
    fn drop(&mut self) {
        let mut counts = self.counts.lock().expect("admissions per key");

        if let Some(count) = counts.get_mut(&self.key) {
            *count -= 1;

            if *count == 0 {
                counts.remove(&self.key);
            }
        }
    }
}

/// What the response needs to carry, gathered while the request is handled.
struct Exchange {
    request_id: String,
    started: Instant,
    operation: Option<Operation>,
    /// The signing operation (`view`, `seal`, ...) of a `/v1/signing/*` request. It is logged,
    /// never a metrics label.
    signing_operation: Option<&'static str>,
    key: Option<Arc<Key>>,
    /// The origin to echo in CORS headers, once a key allows it.
    cors_origin: Option<HeaderValue>,
    /// The render ticket the request presented, in place of a key.
    ticket: Option<Claims>,
    rate: Option<Decision>,
    bytes_in: usize,
    head: bool,
    /// The methods a 405 answer names.
    allow: &'static str,
    /// Whether the refusal is one that waiting does not cure (a used-up quota), so a 429 carries
    /// no default `Retry-After`.
    final_refusal: bool,
}

fn title(code: &str) -> &'static str {
    match code {
        "unauthorized" => "Missing or unknown API key",
        "forbidden" => "This API key may not call this operation",
        "origin_not_allowed" => "This API key may not be used from this origin",
        "ticket_expired" => "The render ticket has expired",
        "ticket_mismatch" => "The render ticket does not allow this request",
        "tickets_not_configured" => "This server has no render ticket keys",
        "ticket_used" => "This single-use render ticket was already used",
        "not_found" => "No such endpoint",
        "method_not_allowed" => "Method not allowed",
        "unsupported_media_type" => "Use a supported request content type",
        "payload_too_large" => "The request body is too large",
        "request_timeout" => "The request body took too long to arrive",
        "rate_limited" => "Too many requests for this API key",
        "server_busy" => "The server is at capacity; retry shortly",
        "shutting_down" => "The server is shutting down; retry shortly",
        "html_not_configured" => "This server has no HTML layout service",
        "signing_not_configured" => "This server has no signing certificate",
        "invalid_idempotency_key" => "Supply an Idempotency-Key header",
        "idempotency_conflict" => "This idempotency key already identifies a different request",
        "job_quota" => "This project has reached its asynchronous rendering quota",
        "quota_exceeded" => "This organization has used its monthly operations",
        "invalid_template" => "The template is not valid",
        "storage_unavailable" => "This server has no database to keep documents in",
        "invalid_request" => "The request is malformed",
        "invalid_json" => "The request body is not JSON",
        "invalid_document" => "The document cannot be rendered",
        "pdf_already_signed" => "The PDF is already signed",
        "pdf_has_form_fields" => "The PDF has form fields",
        "limit_exceeded" => "The document exceeds a server limit",
        "render_timeout" => "Rendering took longer than the server allows",
        "render_failed" => "The renderer stopped unexpectedly",
        "signing_keys_not_configured" => "The envelope key ring is missing or lacks a needed key",
        "signer_count_invalid" => "An envelope needs 1 to 32 signers",
        "distinct_recipients_required" => "Every signer needs a distinct recipient",
        "recipient_count_mismatch" => "The recipients do not match the signing roles",
        "revision_hash_mismatch" => "The PDF is not the one of this envelope",
        "envelope_closed" => "The envelope is no longer open",
        "envelope_expired" => "The envelope has expired",
        "decision_already_recorded" => "This signer already decided",
        "waiting_for_previous_signer" => "An earlier signer has not decided yet",
        "prior_acceptance_changed" => "An earlier acceptance no longer matches",
        "signature_name_invalid" => "The signature name is not valid",
        "signature_initials_invalid" => "The initials are not valid",
        "consent_required" => "Consent to sign electronically is required",
        "decline_has_signature_values" => "A declined decision carries no signature values",
        "template_changed" => "The template changed since it was read",
        "incompatible_template" => "The template cannot be used for signing",
        "missing_resource" => "A document resource could not be loaded",
        "layout_invalid" => "The document has layout errors",
        "prepared_pdf_too_large" => "The prepared PDF is too large",
        "invalid_template_sha256" => "The template hash is not valid",
        "envelope_seal_invalid" => "The envelope was changed outside PressJet",
        "envelope_version_unsupported" => "The envelope version is not supported",
        "invitation_invalid" => "The invitation is not valid",
        "signing_field_invalid" => "A signing field is not valid",
        "signature_image_invalid" => "The signature image is not a PNG within the limits",
        "signature_image_missing" => "A drawn signature image is missing",
        "expiry_invalid" => "The expiry is not within the allowed range",
        "void_reason_invalid" => "The void reason is not valid",
        "event_chain_broken" => "The event chain does not verify",
        "clock_behind" => "The instant is earlier than one the envelope already records",
        "signing_failed" => "Certifying the PDF or signing the evidence failed",
        _ => "Internal error",
    }
}

/// The envelope operations that certify a PDF, and so need the signing certificate.
const CERTIFYING_SIGNING_OPERATIONS: [&str; 2] = ["seal", "void-copy"];

/// One envelope signing job, as `pressjet_engine::run_signing` reads it. The client's JSON goes
/// under `input` byte for byte.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SigningJob<'a> {
    operation: &'a str,
    now: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    revision_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    template: Option<SigningTemplate<'a>>,
    input: &'a RawValue,
}

/// A registry template for `prepare`: its id and its file text exactly as read, so the hash the
/// worker computes equals the registry digest.
#[derive(Serialize)]
struct SigningTemplate<'a> {
    id: &'a str,
    bytes: &'a str,
}

/// What a signing worker answers: `{"ok": result}` or `{"error": {code, status, details?}}`.
#[derive(Deserialize)]
struct SigningOutcome<'a> {
    #[serde(borrow)]
    ok: Option<&'a RawValue>,
    error: Option<SigningRefusal>,
}

#[derive(Deserialize)]
struct SigningRefusal {
    code: String,
    status: u16,
    details: Option<Value>,
}

fn now_ms() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_millis())
}

/// The caller's request id when it is safe to echo, or a new random one.
fn request_id(headers: &HeaderMap) -> String {
    let given = headers.get(&REQUEST_ID).and_then(|value| value.to_str().ok()).filter(|id| {
        (1..=128).contains(&id.len())
            && id
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || "-_.:".contains(character))
    });

    if let Some(id) = given {
        return id.to_owned();
    }

    let mut random = [0u8; 12];
    let _ = getrandom::fill(&mut random);

    std::str::from_utf8(&hex_lower(&random)).expect("ASCII hex").to_owned()
}

/// Twelve bytes as 24 lowercase hex digits, in a fixed buffer.
fn hex_lower(bytes: &[u8; 12]) -> [u8; 24] {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = [0u8; 24];

    for (index, byte) in bytes.iter().enumerate() {
        out[2 * index] = DIGITS[usize::from(byte >> 4)];
        out[2 * index + 1] = DIGITS[usize::from(byte & 0xf)];
    }

    out
}

fn plain(status: StatusCode) -> Response {
    let mut response = Response::new(Body::empty());

    *response.status_mut() = status;
    response.headers_mut().insert(CACHE_CONTROL, HeaderValue::from_static("private, no-store"));

    response
}

fn with_body(status: StatusCode, content_type: &'static str, body: impl Into<Body>) -> Response {
    let mut response = plain(status);

    response.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
    *response.body_mut() = body.into();

    response
}

fn problem_body(status: u16, code: &str, request_id: &str) -> Value {
    serde_json::json!({
        "type": format!("{ERRORS_URL}#{}", code.replace('_', "-")),
        "title": title(code),
        "status": status,
        "code": code,
        "requestId": request_id,
    })
}

fn problem(failure: &Failure, request_id: &str) -> Response {
    let status = StatusCode::from_u16(failure.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut body = problem_body(failure.status, failure.code, request_id);

    if let Some(detail) = &failure.detail {
        body["detail"] = detail.as_ref().into();
    }

    if let Some(quota) = failure.quota.as_deref() {
        body["limit"] = quota.limit.into();
        body["used"] = quota.used.into();
        body["resetsAt"] = quota.resets_at.clone().into();
    }

    with_body(status, PROBLEM, body.to_string())
}

/// A signing refusal as a problem document. A text `details` becomes `detail`, an object's
/// members become extension members, and a list of layout diagnostics becomes `diagnostics`.
fn signing_problem(refusal: SigningRefusal, request_id: &str) -> (StatusCode, Value) {
    let status = StatusCode::from_u16(refusal.status)
        .ok()
        .filter(|status| status.is_client_error() || status.is_server_error())
        .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut body = problem_body(status.as_u16(), &refusal.code, request_id);

    match refusal.details {
        None => {}
        Some(Value::String(detail)) => body["detail"] = detail.into(),
        Some(diagnostics) if refusal.code == "layout_invalid" => body["diagnostics"] = diagnostics,
        Some(Value::Object(members)) => {
            let document = body.as_object_mut().expect("a problem document is an object");
            for (name, value) in members {
                document.entry(name).or_insert(value);
            }
        }
        Some(diagnostics @ Value::Array(_)) => body["diagnostics"] = diagnostics,
        Some(other) => body["detail"] = other.to_string().into(),
    }

    (status, body)
}

/// The answer to a signing request from its worker's JSON: the result with 200, or a problem,
/// as its status, content type and body.
fn signing_answer(bytes: &[u8], request_id: &str) -> (StatusCode, &'static str, axum::body::Bytes) {
    match serde_json::from_slice::<SigningOutcome<'_>>(bytes) {
        Ok(SigningOutcome { ok: Some(result), error: None }) => {
            (StatusCode::OK, JSON, result.get().to_owned().into())
        }
        Ok(SigningOutcome { ok: None, error: Some(refusal) }) => {
            let (status, body) = signing_problem(refusal, request_id);
            (status, PROBLEM, body.to_string().into())
        }
        _ => {
            let body = problem_body(500, "internal_error", request_id);
            (StatusCode::INTERNAL_SERVER_ERROR, PROBLEM, body.to_string().into())
        }
    }
}

/// The answer to a signing request as a response, outside the admitted path.
#[cfg(test)]
fn signing_response(bytes: &[u8], request_id: &str) -> Response {
    let (status, content_type, body) = signing_answer(bytes, request_id);
    with_body(status, content_type, body)
}

fn header_number(value: u64) -> HeaderValue {
    HeaderValue::from(value)
}

impl App {
    pub fn new(
        config: Arc<Config>,
        pool: Pool,
        keys: KeyRing,
        templates: Option<crate::template_registry::Registry>,
        cuts: Arc<crate::listener::Cuts>,
    ) -> App {
        // Without keys every caller is this one key. It may sign only when a certificate is
        // configured, which `config::read` refuses unless the operator allowed it explicitly.
        // Its verification codes are signed for the anonymous key scope (all zeros).
        let anonymous = match &config.authentication {
            Authentication::Disabled { rate_limit } => Some(Arc::new(Key {
                id: "anonymous".into(),
                cache_scope: [0; 32],
                kind: Kind::Secret,
                operations: Operation::ALL.to_vec(),
                allowed_origins: Vec::new(),
                rate_limit: *rate_limit,
                maximum_concurrent: None,
                sign_verification_codes: true,
                rate_scope: None,
                tenant: None,
            })),
            _ => None,
        };

        let spool = config.spool_dir.as_deref().and_then(|directory| {
            crate::spool::Spool::create(directory, config.spool_bytes)
                .inspect_err(|error| {
                    eprintln!(
                        "pressjet: large bodies stay in memory: {}: {error}",
                        directory.display()
                    );
                })
                .ok()
        });

        App {
            resources: Arc::default(),
            spool,
            resource_slots: tokio::sync::Semaphore::new(config.workers.saturating_add(1)),
            multipart_slots: Arc::new(tokio::sync::Semaphore::new(config.workers)),
            response_bytes: ByteBudget::new(config.maximum_inflight_response_bytes),
            config,
            artifacts: Mutex::default(),
            templates,
            tenancy: None,
            admin_token: None,
            jobs: None,
            documents: None,
            batches: None,
            pool,
            keys: KeySource::file(keys),
            limiter: Limiter::default(),
            metrics: Metrics::default(),
            cuts,
            admitted: Arc::default(),
            admitted_per_key: Arc::default(),
            anonymous,
            tickets: None,
            ticket_uses: None,
        }
    }

    /// Installs the keys that sign and check render tickets, and whether spent single-use
    /// tickets may be remembered in this process's memory.
    pub fn set_tickets(&mut self, tickets: Option<TicketKeys>, memory_uses: bool) {
        self.tickets = tickets;
        self.ticket_uses = memory_uses.then(tickets::MemoryUses::default);
    }

    /// Whether single-use tickets can be honored: the jobs database or this process remembers
    /// the spent ones.
    fn single_use_available(&self) -> bool {
        self.jobs.is_some() || self.ticket_uses.is_some()
    }

    /// Spends the request's single-use ticket, if it presented one; returns its id so a request
    /// that does not get its answer can give it back.
    async fn spend_ticket(&self, exchange: &Exchange) -> Result<Option<String>, Failure> {
        let Some((id, expires)) =
            exchange.ticket.as_ref().and_then(|claims| Some((claims.jti.clone()?, claims.exp)))
        else {
            return Ok(None);
        };
        let spent = if let Some(jobs) = &self.jobs {
            jobs.claim_ticket(&id, expires).await?
        } else if let Some(uses) = &self.ticket_uses {
            uses.claim(&id, expires, now_seconds())
        } else {
            return Err(Failure::new(501, "tickets_not_configured"));
        };

        if spent { Ok(Some(id)) } else { Err(Failure::new(409, "ticket_used")) }
    }

    async fn give_back_ticket(&self, id: Option<&str>) {
        let Some(id) = id else { return };

        if let Some(jobs) = &self.jobs {
            jobs.release_ticket(id).await;
        } else if let Some(uses) = &self.ticket_uses {
            uses.release(id);
        }
    }

    pub async fn start_jobs(&mut self) -> std::io::Result<()> {
        self.jobs = jobs::configure(
            &self.config.authentication,
            self.pool.clone(),
            self.config.timeout,
            &self.config.artifacts,
            self.config.role,
            self.metrics.queue.clone(),
            self.config.metrics_token.is_some(),
            self.tenancy.clone(),
        )
        .await?;
        self.documents = self.jobs.as_ref().map(jobs::Jobs::documents);
        self.batches = self.jobs.as_ref().map(jobs::Jobs::batches);
        Ok(())
    }

    /// Serves keys and templates from the tenancy database instead of a key file and a template
    /// directory.
    pub fn use_tenancy(&mut self, tenancy: Arc<crate::tenancy::Tenancy>) {
        self.keys = KeySource::Database(tenancy.clone());
        self.tenancy = Some(tenancy);

        if let Authentication::Tenancy { admin_token } = &self.config.authentication {
            self.admin_token = admin_token.clone();
        }
    }

    /// The template `id` for the key's project: a stored one under tenancy, a file otherwise.
    async fn template_for(
        &self,
        key: &Key,
        id: &str,
    ) -> Result<Option<Arc<crate::template_registry::Entry>>, Failure> {
        match &self.tenancy {
            Some(tenancy) => tenancy.template(&key.id, id).await,
            None => Ok(self.templates.as_ref().and_then(|registry| registry.get(id).cloned())),
        }
    }

    /// The most bytes a request body may have: the server's limit, or the smaller one of the plan
    /// of a key of the database.
    fn plan_request_bytes(&self, key: &Key, limit: usize) -> usize {
        key.tenant.as_ref().map_or(limit, |tenant| limit.min(tenant.max_request_bytes))
    }

    /// Takes one operation of the month's quota, for a request that renders.
    fn reserve_quota(&self, key: &Key) -> Result<Option<crate::tenancy::Quota>, Failure> {
        match &self.tenancy {
            Some(tenancy) => tenancy.reserve(key),
            None => Ok(None),
        }
    }

    fn operations(&self) -> Vec<&'static str> {
        Operation::ALL
            .into_iter()
            .filter(|operation| *operation != Operation::Sign || self.config.signer.is_some())
            .filter(|operation| {
                *operation != Operation::TemplateRender
                    || self.templates.is_some()
                    || self.tenancy.is_some()
            })
            .filter(|operation| {
                *operation != Operation::Signing || self.config.signing_keys.is_some()
            })
            .map(operation_name)
            .collect()
    }

    fn info(&self) -> Response {
        let config = &self.config;
        let body = serde_json::json!({
            "name": "pressjet",
            "version": VERSION,
            "protocolVersion": PROTOCOL_VERSION,
            "operations": self.operations(),
            "fonts": font_families(),
            "verificationKey": pressjet_engine::verification_public_key(),
            "pageSizes": PAGE_SIZES,
            "limits": {
                "maxPages": config.limits.maximum_pages,
                "maxNodes": config.limits.maximum_nodes,
                "maxPixels": config.limits.maximum_pixels,
                "maxRequestBytes": config.maximum_request_bytes,
                "maxResponseBytes": config.limits.maximum_response_bytes,
                "timeoutMs": config.timeout.as_millis() as u64,
            },
        });

        with_body(StatusCode::OK, JSON, body.to_string())
    }

    fn metrics_response(&self, headers: &HeaderMap) -> Response {
        let Some(token) = &self.config.metrics_token else { return plain(StatusCode::NOT_FOUND) };
        let presented = headers.get(AUTHORIZATION).map_or(&[][..], HeaderValue::as_bytes);
        let expected = format!("Bearer {token}");

        if !same_bytes(presented, expected.as_bytes()) {
            return plain(StatusCode::UNAUTHORIZED);
        }

        let admitted = self.admitted.load(Ordering::Relaxed);
        let text = self.metrics.render(&self.pool.status(), admitted, &self.cuts);

        with_body(StatusCode::OK, "text/plain; version=0.0.4", text)
    }

    /// Answers every CORS preflight the same way, so it reveals nothing about which origins
    /// have keys. That is safe: the real answer carries `Access-Control-Allow-Origin` only when
    /// the key presented lists the origin, and no cookies are ever involved.
    fn preflight(&self, headers: &HeaderMap) -> Response {
        let mut response = plain(StatusCode::NO_CONTENT);
        let origin = headers.get(ORIGIN).cloned();
        let headers = response.headers_mut();

        if let Some(origin) = origin {
            headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, origin);
        }

        headers.insert(ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("POST, GET"));
        headers.insert(
            ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static(
                "authorization, content-type, x-request-id, x-pressjet-strict",
            ),
        );
        headers.insert(ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static("600"));
        headers.insert(VARY, HeaderValue::from_static("Origin"));

        response
    }

    /// The admin API: the tenancy database's organizations, projects, keys, plans, templates and
    /// usage, opened only by the admin token. A key is not a token, so no API key reaches it.
    async fn admin_response(
        &self,
        request: Request,
        exchange: &mut Exchange,
    ) -> Result<Response, Failure> {
        let (Some(tenancy), Some(token)) = (&self.tenancy, &self.admin_token) else {
            return Err(Failure::new(404, "not_found"));
        };
        let presented = request
            .headers()
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split_once(' '))
            .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
            .map_or("", |(_, secret)| secret.trim());

        if !same_bytes(presented.as_bytes(), token.as_bytes()) {
            return Err(Failure {
                detail: Some("The admin token is missing or wrong".into()),
                ..Failure::new(401, "unauthorized")
            });
        }

        if let Some(project) = Self::admin_preview_project(&request) {
            let project = project.to_owned();

            return self.admin_preview(tenancy, request, &project, exchange).await;
        }

        let limits = crate::tenancy::admin::Limits {
            body_timeout: self.config.body_timeout,
            maximum_bytes: self.config.maximum_request_bytes,
        };
        let (status, body, bytes_in) = tenancy.admin(request, &limits).await?;

        exchange.bytes_in = bytes_in;

        Ok(match body {
            Some(body) => with_body(status, JSON, body.to_string()),
            None => plain(status),
        })
    }

    /// Finds the key the request presents, and checks what it may do from where.
    async fn authenticate(
        &self,
        headers: &HeaderMap,
        exchange: &mut Exchange,
    ) -> Result<Arc<Key>, Failure> {
        let key = match &self.anonymous {
            Some(anonymous) => anonymous.clone(),
            None => match bearer(headers) {
                Some(secret) => self.keys.find(secret).await?,
                None => None,
            }
            .ok_or(Failure::new(401, "unauthorized"))?,
        };

        exchange.key = Some(key.clone());

        let origin = headers.get(ORIGIN);
        let allowed_origin =
            origin.and_then(|value| value.to_str().ok()).filter(|origin| key.allows_origin(origin));

        if allowed_origin.is_some() {
            exchange.cors_origin = origin.cloned();
        }

        if key.kind == Kind::Publishable && allowed_origin.is_none() {
            return Err(Failure::new(403, "origin_not_allowed"));
        }

        Ok(key)
    }

    /// Like [`App::authenticate`], and also accepts a render ticket: the request then runs as the
    /// ticket's issuer, narrowed to the one operation, template, body and origin it names.
    async fn authenticate_render(
        &self,
        headers: &HeaderMap,
        exchange: &mut Exchange,
    ) -> Result<Arc<Key>, Failure> {
        match bearer(headers).filter(|secret| secret.starts_with(tickets::PREFIX)) {
            Some(ticket) if self.anonymous.is_none() => {
                self.authenticate_ticket(ticket, headers, exchange).await
            }
            _ => self.authenticate(headers, exchange).await,
        }
    }

    async fn authenticate_ticket(
        &self,
        ticket: &str,
        headers: &HeaderMap,
        exchange: &mut Exchange,
    ) -> Result<Arc<Key>, Failure> {
        let unauthorized = || Failure::new(401, "unauthorized");
        let keys = self.tickets.as_ref().ok_or_else(unauthorized)?;
        let origin = headers.get(ORIGIN);
        // An authentic ticket's own origin may read every refusal, so a page learns that its
        // ticket expired or was revoked; a forged one gets no CORS headers.
        let mut allow_origin = |claims: &Claims| {
            let matches = claims
                .origin
                .as_deref()
                .map(|expected| origin.and_then(|value| value.to_str().ok()) == Some(expected));
            if matches == Some(true) {
                exchange.cors_origin = origin.cloned();
            }
            matches
        };
        let claims = match keys.check(ticket, now_seconds()) {
            Ok(claims) => claims,
            Err(Refusal::Expired(claims)) => {
                allow_origin(claims.as_ref());
                return Err(Failure::new(401, "ticket_expired"));
            }
            Err(Refusal::Invalid) => return Err(unauthorized()),
        };
        let matches = allow_origin(&claims);
        // The issuer must still be in the key ring: disabling or rotating it revokes its tickets.
        let issuer = match claims.issuer() {
            Some(digest) => self.keys.find_digest(&digest).await?,
            None => None,
        }
        .filter(|issuer| issuer.kind == Kind::Secret)
        .ok_or_else(unauthorized)?;
        // A `job-pdf` ticket runs no operation: it opens one stored job's PDF, which the jobs
        // route checks.
        let operation = if claims.op == tickets::JOB_PDF {
            None
        } else {
            Some(
                crate::keys::operation_from_name(&claims.op)
                    .filter(|operation| tickets::OPERATIONS.contains(operation))
                    .ok_or_else(unauthorized)?,
            )
        };

        if operation.is_some_and(|operation| !issuer.allows(operation)) {
            return Err(Failure::new(403, "forbidden"));
        }

        let key = Arc::new(Key {
            cache_scope: issuer.cache_scope,
            id: issuer.id.clone(),
            kind: Kind::Secret,
            operations: operation.into_iter().collect(),
            allowed_origins: claims.origin.iter().cloned().collect(),
            rate_limit: issuer.rate_limit,
            maximum_concurrent: issuer.maximum_concurrent,
            // Only a pinned body is content the backend approved, so only then are its codes
            // signed for the issuer.
            sign_verification_codes: issuer.sign_verification_codes && claims.sha256.is_some(),
            rate_scope: issuer.rate_scope.clone(),
            tenant: issuer.tenant.clone(),
        });

        exchange.key = Some(key.clone());
        exchange.ticket = Some(claims);

        if matches == Some(false) {
            return Err(Failure::new(403, "origin_not_allowed"));
        }

        Ok(key)
    }

    fn rate_limit(&self, key: &Key, exchange: &mut Exchange) -> Result<(), Failure> {
        let Some(limit): Option<RateLimit> = key.rate_limit else { return Ok(()) };
        let decision = self.limiter.check(key.rate_bucket(), limit);

        exchange.rate = Some(decision);

        if decision.allowed { Ok(()) } else { Err(Failure::new(429, "rate_limited")) }
    }

    async fn render(&self, request: Request, exchange: &mut Exchange) -> Result<Response, Failure> {
        let (head, mut body) = request.into_parts();
        let mut waiting_for_continue = expects_continue(&head);
        let result =
            self.render_request(&head, &mut body, &mut waiting_for_continue, exchange).await;

        // Drain after admission is released so a client can finish sending and read the refusal.
        if let Err(failure) = &result
            && matches!(failure.status, 413 | 429 | 503)
            && !body.is_end_stream()
            // Polling would make Hyper send 100 Continue and invite an unnecessary upload.
            && !waiting_for_continue
        {
            let limit = if failure.status == 413 {
                OVERSIZED_DRAIN_BYTES
            } else {
                exchange.key.as_ref().map_or(self.config.maximum_request_bytes, |key| {
                    self.plan_request_bytes(key, self.config.maximum_request_bytes)
                })
            };
            discard_refused_body(&mut body, limit, self.config.body_timeout).await;
        }

        result
    }

    async fn render_request(
        &self,
        head: &Parts,
        body: &mut Body,
        waiting_for_continue: &mut bool,
        exchange: &mut Exchange,
    ) -> Result<Response, Failure> {
        let path = head.uri.path();
        let method = &head.method;
        let headers = &head.headers;

        let template_id = crate::template_registry::id_from_path(path);
        let Some(operation) = template_id.map(|_| Operation::TemplateRender).or_else(|| {
            if path == "/v1/assets" { Some(Operation::Html) } else { Operation::from_path(path) }
        }) else {
            return Err(Failure::new(404, "not_found"));
        };

        exchange.operation = Some(operation);

        // The one place that names the envelope operation: every signing check, the job body and
        // the answer follow from it.
        let signing = match operation {
            Operation::Signing => {
                Some(Operation::signing_operation(path).ok_or(Failure::new(404, "not_found"))?)
            }
            _ => None,
        };
        exchange.signing_operation = signing;

        if *method != Method::POST {
            return Err(Failure::new(405, "method_not_allowed"));
        }

        let key = self.authenticate_render(headers, exchange).await?;
        if !key.allows(operation) {
            let code = if exchange.ticket.is_some() { "ticket_mismatch" } else { "forbidden" };
            return Err(Failure::new(403, code));
        }
        if exchange.ticket.as_ref().is_some_and(|claims| claims.template.as_deref() != template_id)
        {
            return Err(Failure::new(403, "ticket_mismatch"));
        }

        self.rate_limit(&key, exchange)?;
        let template = match template_id {
            Some(id) => {
                Some(self.template_for(&key, id).await?.ok_or(Failure::new(404, "not_found"))?)
            }
            None => None,
        };

        // One operation of the month's quota is held while the request renders, and counted when
        // it succeeds.
        let quota = self.reserve_quota(&key)?;

        if signing.is_some() && self.config.signing_keys.is_none() {
            return Err(Failure::new(501, "signing_keys_not_configured"));
        }

        let certifies = signing.is_some_and(|name| CERTIFYING_SIGNING_OPERATIONS.contains(&name));
        if (operation == Operation::Sign || certifies) && self.config.signer.is_none() {
            return Err(Failure::new(501, "signing_not_configured"));
        }

        let content_type =
            headers.get(CONTENT_TYPE).and_then(|value| value.to_str().ok()).unwrap_or("");
        let media = content_type.split(';').next().unwrap_or("").trim();
        let is_json = media.eq_ignore_ascii_case(JSON);
        let multipart =
            operation == Operation::Html && media.eq_ignore_ascii_case("multipart/form-data");

        if !is_json && !multipart {
            return Err(Failure::new(415, "unsupported_media_type"));
        }

        let config = &self.config;
        // Shared by the job and the answer: whichever is dropped last releases it.
        let admission = Arc::new(self.admit(&key)?);

        // A binary upload can be larger than a JSON HTML request. Reserve a worker-sized
        // admission slot through upload and rendering, independently of the regular queue.
        let multipart_slot = if multipart {
            Some(
                self.multipart_slots
                    .clone()
                    .try_acquire_owned()
                    .map_err(|_| Failure::new(503, "server_busy"))?,
            )
        } else {
            None
        };
        let body_limit = self.plan_request_bytes(&key, config.maximum_request_bytes);
        let body_too_large = |measured: String| {
            let mut error = Failure::new(413, "payload_too_large");
            error.detail = Some(format!("Request body: measured {measured} bytes, effective limit {body_limit} bytes (PRESSJET_MAX_REQUEST_BYTES; tenant plans may lower it)").into());
            error
        };
        if *waiting_for_continue && body.size_hint().lower() > body_limit as u64 {
            return Err(body_too_large(body.size_hint().lower().to_string()));
        }
        *waiting_for_continue = false;
        // A large `/v1/generate` body goes to a file as it arrives, hashed on the way: the worker
        // maps it, and this process never holds it.
        let declared = headers
            .get(CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<usize>().ok());
        let spool = self.spool.as_ref().filter(|spool| {
            operation == Operation::Generate
                && template.is_none()
                && declared.is_some_and(|length| length >= spool.threshold)
        });
        let mut payload = tokio::time::timeout(config.body_timeout, async {
            if let Some(spool) = spool {
                let spooled = spool.receive(&mut *body, body_limit, path).await?;
                Ok(Payload {
                    body: axum::body::Bytes::new(),
                    images: Default::default(),
                    format: crate::pool::Format::Json,
                    certify: certifies,
                    engine: None,
                    spool: Some(Arc::new(spooled)),
                    strip_storage: false,
                })
            } else if multipart {
                crate::html::binary_request(&mut *body, content_type, body_limit).await
            } else {
                let body = Limited::new(&mut *body, body_limit)
                    .collect()
                    .await
                    .map_err(|_| {
                        body_too_large(declared.map_or_else(
                            || format!("more than {body_limit}"),
                            |length| length.to_string(),
                        ))
                    })?
                    .to_bytes();
                Ok(Payload {
                    body,
                    images: Default::default(),
                    format: crate::pool::Format::Json,
                    certify: certifies,
                    engine: None,
                    spool: None,
                    strip_storage: false,
                })
            }
        })
        .await
        .map_err(|_| Failure::new(408, "request_timeout"))??;

        exchange.bytes_in = if multipart {
            headers
                .get(CONTENT_LENGTH)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse().ok())
                .unwrap_or_else(|| {
                    payload.body.len()
                        + payload.images.values().map(|bytes| bytes.len()).sum::<usize>()
                })
        } else if let Some(spooled) = &payload.spool {
            spooled.length
        } else {
            payload.body.len()
        };

        // A pinned ticket opens only the exact bytes the backend approved.
        if let Some(claims) = &exchange.ticket {
            let accepted = match &payload.spool {
                Some(spooled) => claims.accepts_digest(&spooled.sha256),
                None => {
                    !(multipart && claims.sha256.is_some()) && claims.accepts_body(&payload.body)
                }
            };
            if !accepted {
                return Err(Failure::new(403, "ticket_mismatch"));
            }
        }

        let permitted =
            key.kind == Kind::Secret && exchange.ticket.is_none() && self.anonymous.is_none();
        if path == "/v1/assets" {
            if !permitted || multipart {
                return Err(Failure::new(403, "forbidden"));
            }
            let answer = self.resources.upload(key.cache_scope, &payload.body)?;
            return Ok(with_body(StatusCode::CREATED, JSON, answer));
        }
        // `store` keeps the PDF as a document of the key's project instead of answering it.
        let (storage, idempotency) = if let Some(spooled) = payload.spool.clone() {
            // A spooled body is read in place; the worker drops the members `store` asks for.
            let map = spooled.map().map_err(|_| Failure::new(503, "server_busy"))?;
            let requested = documents::read_storage(&map)?;
            drop(map);
            payload.strip_storage = requested.is_some();
            let storage = requested.flatten();
            let idempotency = match storage {
                Some(_) => documents::idempotency_with(headers, || spooled.idempotency)?,
                None => None,
            };
            (storage, idempotency)
        } else {
            let sent = payload.body.clone();
            let storage = if matches!(
                operation,
                Operation::Generate | Operation::Html | Operation::TemplateRender
            ) {
                documents::take_storage(&mut payload.body)?
            } else {
                None
            };
            let idempotency = match storage {
                Some(_) => documents::idempotency(headers, path, &sent)?,
                None => None,
            };
            (storage, idempotency)
        };
        let documents = match storage {
            Some(_) => Some(self.documents_for(&key, exchange)?),
            None => None,
        };
        // A repeated request answers the document its first attempt made, without rendering.
        if let (Some(documents), Some(idempotency)) = (documents, &idempotency)
            && let Some(saved) = documents.replay(&key.id, idempotency).await?
        {
            let deadline = tokio::time::Instant::now() + config.timeout;
            let body = self.admitted_answer(&key, admission, saved.json(), deadline).await?;
            return Ok(saved.response(body));
        }

        if let Some(template) = &template {
            payload.body = template.job(&payload.body);
        }

        if let Some(name) = signing {
            payload.body = self.signing_job(&key, name, &payload.body).await?;
        }

        // Levels above B-B are finished here, after the worker signed: the worker never reaches
        // the network, and the time-stamp authority must be known before the key is used.
        let level = if operation == Operation::Sign {
            sign_level(&payload.body)
        } else {
            pressjet_pades::Level::BB
        };
        if level > pressjet_pades::Level::BB && config.signatures.timestamp_url.is_none() {
            return Err(Failure::new(501, "timestamp_authority_not_configured"));
        }
        if operation == Operation::ValidateSignatures
            && let Some(anchors) = &config.signatures.trust_anchors
        {
            payload.body = with_trust_anchors(&payload.body, anchors)?;
        }

        if operation == Operation::Html && !multipart {
            payload.engine = crate::pool::requested_engine(&payload.body);
        }
        let reference = payload.engine == Some(crate::pool::EngineKind::Reference);
        if reference && self.config.html_socket.is_none() {
            return Err(Failure::new(501, "html_not_configured"));
        }

        // Queue compact requests. Only expand resources for active workers
        // and one waiting job. Retain the permit until dispatch completes.
        let resource_slot = if !reference
            && matches!(operation, Operation::Html | Operation::Check)
            && resources::needs_resolution(&payload.body)
        {
            Some(
                tokio::time::timeout(config.body_timeout, self.resource_slots.acquire())
                    .await
                    .map_err(|_| Failure::new(503, "server_busy"))?
                    .map_err(|_| Failure::new(503, "server_busy"))?,
            )
        } else {
            None
        };
        let mut hits = 0;
        if resource_slot.is_some() {
            let attachments;
            (payload.body, hits, attachments) = self
                .resources
                .prepare(
                    payload.body,
                    key.cache_scope,
                    permitted,
                    body_limit,
                    payload.images.keys().cloned().collect(),
                )
                .await?;
            if attachments.keys().any(|name| payload.images.contains_key(name)) {
                return Err(Failure::new(400, "invalid_request"));
            }
            if payload.images.len().saturating_add(attachments.len()) > crate::html::MAX_ATTACHMENTS
            {
                return Err(Failure::new(422, "limit_exceeded"));
            }
            payload.images.extend(attachments);
        }
        let engine = (operation == Operation::Html).then_some(if reference {
            "reference"
        } else {
            "native"
        });
        let strict = match headers.get("x-pressjet-strict").filter(|_| operation == Operation::Html)
        {
            None => false,
            Some(value) if value == "false" => false,
            Some(value) if value == "true" && !reference => true,
            _ => return Err(Failure::new(400, "invalid_request")),
        };
        let queued = tokio::time::Instant::now();
        let tenant = crate::pool::Tenant::new(&key.id, self.running_share());
        let spent = self.spend_ticket(exchange).await?;
        let submitted = self
            .pool
            .submit_checked(
                operation,
                &key.cache_scope,
                key.verification_scope(),
                tenant,
                payload,
                (admission.clone(), multipart_slot),
            )
            .await;
        drop(resource_slot);
        if submitted.is_err() {
            self.give_back_ticket(spent.as_deref()).await;
        }
        let (answer, served) = submitted?;
        let bytes = answer.bytes;
        let native_html = engine == Some("native");
        if native_html && answer.layout_error && strict {
            let mut response = problem(&Failure::new(422, "layout_invalid"), &exchange.request_id);
            response.headers_mut().insert("x-pressjet-layout", HeaderValue::from_static("error"));
            return Ok(response);
        }

        // The render is done and paid for: it counts now, before anything that waits, so a client
        // that goes away from here on has still used the operation.
        let counted = quota.map(|quota| quota.commit(operation, 0, bytes.len() as u64));

        let bytes = if level > pressjet_pades::Level::BB {
            complete_signature(
                bytes,
                level,
                config.signatures.clone(),
                Completion::Signature,
                config.log_failures.then_some(exchange.request_id.as_str()),
            )
            .await?
        } else {
            bytes
        };

        if let Some(counted) = counted
            && signing.is_none()
            && operation.content_type() == "application/pdf"
            && let Ok(pages) = self.pages_of(&key, &bytes).await
        {
            counted.pages(pages.max(0) as u64);
        }

        // A signing answer is the worker's JSON unwrapped, or a problem document; either way it
        // counts against the byte budget and keeps the request admitted until it is written.
        let deadline = queued + config.timeout;
        let mut response = if let (Some(documents), Some(storage)) = (documents, storage) {
            // Room for the answer first: once the document is recorded, nothing refuses it.
            let reserved = self.reserve_answer(&key, documents::MAX_ANSWER_BYTES, deadline).await?;
            let saved =
                self.store_render(documents, &key, bytes, storage, idempotency.as_ref()).await?;
            saved.response(Body::new(Admitted::new(Slices::new(saved.json()), admission, reserved)))
        } else {
            let (status, content_type, bytes) = if signing.is_some() {
                signing_answer(&bytes, &exchange.request_id)
            } else {
                (StatusCode::OK, operation.content_type(), bytes)
            };
            let body = self.admitted_answer(&key, admission, bytes, deadline).await?;
            with_body(status, content_type, body)
        };
        if native_html {
            let status = if answer.layout_error { "error" } else { "ok" };
            response.headers_mut().insert("x-pressjet-layout", HeaderValue::from_static(status));
        }
        if let Some(template) = &template {
            response.headers_mut().insert("pressjet-template-digest", template.digest.clone());
        }

        // Whether this answer was rendered for the request, shared with an identical request in
        // flight, or cached: benchmarks must send distinct documents to measure rendering.
        response.headers_mut().insert("x-pressjet-served", HeaderValue::from_static(served.name()));

        // Queue wait reflects the whole server's load, so the header is opt-in.
        if let (true, crate::pool::Served::Rendered(timing)) = (config.server_timing, served) {
            let mut header = format!(
                "queue;dur={:.3}, render;dur={:.3}",
                timing.queue.as_secs_f64() * 1000.0,
                timing.render.as_secs_f64() * 1000.0,
            );
            if hits > 0 {
                header.push_str(&format!(", resource-cache;desc=\"{hits} hits\""));
            }
            response
                .headers_mut()
                .insert("server-timing", header.parse().expect("numeric timings"));
        }

        if let Some(engine) = engine {
            // Which layout engine printed an HTML document: the native compiler or the reference
            // service.
            response.headers_mut().insert("x-pressjet-engine", HeaderValue::from_static(engine));
        }

        Ok(response)
    }

    /// An answer that counts against the in-flight byte budget and the key's share of it,
    /// waiting for room until `deadline`, and keeps the request admitted until the client has
    /// taken it.
    async fn admitted_answer(
        &self,
        key: &Key,
        admission: Arc<admitted::Slots>,
        bytes: axum::body::Bytes,
        deadline: tokio::time::Instant,
    ) -> Result<Body, Failure> {
        let reserved = self.reserve_answer(key, bytes.len(), deadline).await?;

        Ok(Body::new(Admitted::new(Slices::new(bytes), admission, reserved)))
    }

    /// Room for `size` bytes of the key's answer in the in-flight byte budget.
    async fn reserve_answer(
        &self,
        key: &Key,
        size: usize,
        deadline: tokio::time::Instant,
    ) -> Result<admitted::ByteBudgetGuard, Failure> {
        let share = self.config.response_byte_share(self.keys.count());
        self.response_bytes.reserve(&key.id, share, size, deadline).await
    }

    /// Wraps a client's signing request as a worker job: the operation, the server's clock and,
    /// for `prepare`, a fresh revision id and the registry template the input names.
    async fn signing_job(
        &self,
        key: &Key,
        operation: &str,
        body: &[u8],
    ) -> Result<axum::body::Bytes, Failure> {
        let internal = || Failure::new(500, "internal_error");
        let input: &RawValue = serde_json::from_slice(body).map_err(|error| Failure {
            detail: Some(format!("The request body is not JSON: {error}").into()),
            ..Failure::new(400, "invalid_request")
        })?;

        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok());
        let now = millis
            .and_then(pressjet_engine::envelope::Instant::from_unix_millis)
            .ok_or_else(internal)?;

        let (revision_id, named) = if operation == "prepare" {
            let mut random = [0u8; 24];
            getrandom::fill(&mut random).map_err(|_| internal())?;

            // A body with a PDF is never a template preparation: the worker refuses one that has
            // both, so the registry is not asked (and cannot answer 404) in that case.
            let named =
                serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(input.get())
                    .ok()
                    .filter(|members| !members.contains_key("pdf"))
                    .and_then(|members| members.get("templateId")?.as_str().map(str::to_owned));
            let template = match named {
                Some(id) => {
                    let entry =
                        self.template_for(key, &id).await?.ok_or(Failure::new(404, "not_found"))?;
                    Some((id, entry))
                }
                None => None,
            };

            (Some(URL_SAFE_NO_PAD.encode(random)), template)
        } else {
            (None, None)
        };

        let template = named
            .as_ref()
            .map(|(id, entry)| SigningTemplate { id: id.as_str(), bytes: entry.text() });
        let job = SigningJob { operation, now: now.to_string(), revision_id, template, input };

        serde_json::to_vec(&job).map(Into::into).map_err(|_| internal())
    }

    fn admit(&self, key: &Key) -> Result<admitted::Slots, Failure> {
        let per_key = self.admit_for_key(key)?;
        let previous = self.admitted.fetch_add(1, Ordering::Relaxed);
        let admission = Admission(self.admitted.clone());
        if previous >= self.config.workers + self.config.maximum_queue {
            return Err(Failure::new(503, "server_busy"));
        }
        Ok((admission, per_key))
    }

    /// Jobs one key may have on workers at once.
    fn running_share(&self) -> usize {
        self.config.running_share(self.keys.count())
    }

    /// Takes one of the key's admission slots, or refuses when it has all its share in use.
    fn admit_for_key(&self, key: &Key) -> Result<KeyAdmission, Failure> {
        let limit =
            key.maximum_concurrent.unwrap_or(self.config.admission_share(self.keys.count()));
        let mut counts = self.admitted_per_key.lock().expect("admissions per key");
        let count = counts.entry(key.id.clone()).or_default();

        if *count >= limit {
            let detail = format!("This API key already has {limit} requests in progress");

            return Err(Failure {
                detail: Some(detail.into()),
                ..Failure::new(429, "rate_limited")
            });
        }

        *count += 1;

        Ok(KeyAdmission { counts: self.admitted_per_key.clone(), key: key.id.clone() })
    }

    /// Adds the headers every answer carries and records the request.
    fn finish(&self, mut response: Response, exchange: &Exchange) -> Response {
        let status = response.status().as_u16();
        let headers = response.headers_mut();

        if let Ok(value) = HeaderValue::from_str(&exchange.request_id) {
            headers.insert(REQUEST_ID, value);
        }

        if let Some(origin) = &exchange.cors_origin {
            headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, origin.clone());
            headers.insert(ACCESS_CONTROL_EXPOSE_HEADERS, HeaderValue::from_static(EXPOSED));
            headers.insert(VARY, HeaderValue::from_static("Origin"));
        }

        if let Some(rate) = exchange.rate {
            headers.insert(RATE_LIMIT_LIMIT, header_number(u64::from(rate.limit)));
            headers.insert(RATE_LIMIT_REMAINING, header_number(u64::from(rate.remaining)));
            headers.insert(RATE_LIMIT_RESET, header_number(rate.reset));

            if !rate.allowed {
                headers.insert(RETRY_AFTER, header_number(rate.retry_after.max(1)));
            }
        }

        if status == 503
            || headers.get(RETRY_AFTER).is_none() && status == 429 && !exchange.final_refusal
        {
            headers.insert(RETRY_AFTER, HeaderValue::from_static("1"));
        }

        if status == 401 {
            headers.insert(WWW_AUTHENTICATE, HeaderValue::from_static("Bearer realm=\"pressjet\""));
        }

        if status == 405 {
            headers.insert(ALLOW, HeaderValue::from_static(exchange.allow));
        }

        let elapsed = exchange.started.elapsed();

        if let Some(operation) = exchange.operation {
            self.metrics.record(operation, status, elapsed);
        }

        if self.config.access_log {
            // Log the selected HTTP body, including problem documents, after all admission
            // decisions. A HEAD response has no body even when it advertises a length.
            let bytes_out =
                if exchange.head {
                    Some(0)
                } else {
                    response.body().size_hint().exact().or_else(|| {
                        response.headers().get(CONTENT_LENGTH)?.to_str().ok()?.parse().ok()
                    })
                };
            let line = serde_json::json!({
                "ts": now_ms() as u64,
                "requestId": exchange.request_id,
                "key": exchange.key.as_ref().map(|key| key.id.as_str()),
                "operation": exchange.operation.map(operation_name),
                "signingOperation": exchange.signing_operation,
                "status": status,
                "ms": (elapsed.as_secs_f64() * 1000.0 * 10.0).round() / 10.0,
                "bytesIn": exchange.bytes_in,
                "bytesOut": bytes_out,
                "ticket": exchange.ticket.is_some(),
            });

            println!("{line}");
        }

        response
    }
}

fn expects_continue(head: &Parts) -> bool {
    head.version == Version::HTTP_11
        && head
            .headers
            .get(EXPECT)
            .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"100-continue"))
}

/// Discard an unread upload without collecting its frames or reserving a render slot.
async fn discard_refused_body(body: &mut Body, mut remaining: usize, body_timeout: Duration) {
    if body.size_hint().lower() > remaining as u64 {
        return;
    }

    let _ = tokio::time::timeout(body_timeout.min(REFUSAL_DRAIN_TIMEOUT), async {
        while remaining > 0 {
            let Some(Ok(frame)) = poll_fn(|cx| Pin::new(&mut *body).poll_frame(cx)).await else {
                break;
            };
            if let Some(data) = frame.data_ref() {
                let Some(bytes) = remaining.checked_sub(data.len()) else { break };
                remaining = bytes;
            }
        }
    })
    .await;
}

/// The render ticket a request presents, in the `ticket` query parameter (a link) or as its
/// bearer credential.
fn presented_ticket(request: &Request) -> Option<String> {
    let from_query = request.uri().query().and_then(|query| {
        query.split('&').find_map(|pair| pair.strip_prefix("ticket=")).map(str::to_owned)
    });

    from_query.or_else(|| {
        bearer(request.headers())
            .filter(|secret| secret.starts_with(tickets::PREFIX))
            .map(str::to_owned)
    })
}

/// Headers for a PDF opened from a link: shown in the page (or saved under its name), never
/// stored, and never leaking the link to the next site.
fn link_headers(response: &mut Response, filename: Option<&str>) {
    let headers = response.headers_mut();
    let disposition = match filename {
        Some(name) => format!("inline; filename=\"{name}\""),
        None => "inline".to_owned(),
    };

    if let Ok(value) = HeaderValue::from_str(&disposition) {
        headers.insert(axum::http::header::CONTENT_DISPOSITION, value);
    }
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(axum::http::header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    headers.insert(axum::http::header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
}

/// The secret an `Authorization: Bearer` header presents.
fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, secret)| secret.trim())
        .filter(|secret| !secret.is_empty())
}

fn now_seconds() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_secs())
}

/// Compares both values through their SHA-256 digests, so the time taken does not depend on how
/// much of the presented value matches.
pub(crate) fn same_bytes(actual: &[u8], expected: &[u8]) -> bool {
    use sha2::{Digest, Sha256};

    Sha256::digest(actual)
        .iter()
        .zip(Sha256::digest(expected).iter())
        .fold(0u8, |difference, (left, right)| difference | (left ^ right))
        == 0
}

async fn handle(State(app): State<Arc<App>>, request: Request) -> Response {
    let path = request.uri().path();
    let method = request.method();
    let reads = method == Method::GET || method == Method::HEAD;

    if reads && path == "/health" {
        return with_body(
            StatusCode::OK,
            JSON,
            format!("{{\"status\":\"ok\",\"version\":\"{VERSION}\"}}"),
        );
    }

    if reads && path == "/metrics" {
        return app.metrics_response(request.headers());
    }

    // A worker serves the two probes above and nothing else.
    if app.config.role == crate::config::Role::Worker {
        return plain(StatusCode::NOT_FOUND);
    }

    let mut exchange = Exchange {
        request_id: request_id(request.headers()),
        started: Instant::now(),
        operation: None,
        signing_operation: None,
        key: None,
        cors_origin: None,
        ticket: None,
        rate: None,
        bytes_in: 0,
        head: method == Method::HEAD,
        allow: "POST, OPTIONS",
        final_refusal: false,
    };

    if path == "/mcp" || path.starts_with(artifacts::DOWNLOAD) {
        let result = app.mcp_http(request, &mut exchange).await;
        return app.finish(result.unwrap_or_else(|e| problem(&e, &exchange.request_id)), &exchange);
    }

    if method == Method::OPTIONS {
        let response = app.preflight(request.headers());

        return app.finish(response, &exchange);
    }

    if path == "/v1/info" {
        exchange.allow = "GET, HEAD, OPTIONS";

        let response = if reads {
            app.info()
        } else {
            problem(&Failure::new(405, "method_not_allowed"), &exchange.request_id)
        };

        return app.finish(response, &exchange);
    }

    let result = if path == "/admin/v1" || path.starts_with("/admin/v1/") {
        exchange.allow = "GET, POST, PUT, DELETE";
        app.admin_response(request, &mut exchange).await
    } else if path == "/v1/tickets" {
        exchange.allow = "POST, OPTIONS";
        app.issue_ticket(request, &mut exchange).await
    } else if path.starts_with(ticket_http::LINKS) {
        exchange.allow = "GET";
        app.open_ticket_link(request, &mut exchange).await
    } else if documents::matches(path) {
        app.documents_response(request, &mut exchange).await
    } else if batches::matches(path) {
        exchange.allow = "GET, POST";
        app.batches_response(request, &mut exchange).await
    } else if jobs::matches(path) {
        app.jobs_response(request, &mut exchange).await
    } else {
        app.render(request, &mut exchange).await
    };
    let response = match result {
        Ok(response) => response,
        Err(failure) => {
            exchange.final_refusal = failure.quota.is_some();
            problem(&failure, &exchange.request_id)
        }
    };

    app.finish(response, &exchange)
}

pub fn router(app: Arc<App>) -> Router {
    Router::new().fallback(handle).with_state(app)
}

/// The PAdES level a `/v1/sign` body asks for; B-B when it names none or cannot be read (the
/// worker then refuses the body itself).
fn sign_level(body: &[u8]) -> pressjet_pades::Level {
    serde_json::from_slice::<Value>(body).ok().map_or(pressjet_pades::Level::BB, |request| {
        pressjet_engine::requested_level(request.get("signature"))
    })
}

/// Adds the configured trust anchors to a validation request that brings none.
fn with_trust_anchors(body: &[u8], anchors: &str) -> Result<axum::body::Bytes, Failure> {
    let mut request: Value =
        serde_json::from_slice(body).map_err(|_| Failure::new(400, "invalid_json"))?;
    if let Some(fields) = request.as_object_mut()
        && !fields.contains_key("trustAnchors")
    {
        fields.insert("trustAnchors".into(), Value::String(anchors.to_owned()));
    }
    Ok(serde_json::to_vec(&request).map_err(|_| Failure::new(500, "internal_error"))?.into())
}

#[derive(Clone, Copy)]
pub(crate) enum Completion {
    Signature,
    CloudSeal,
    PersonalArchive { verify_profile: bool },
}

/// Time-stamps signatures and embeds validation data for the requested PAdES level.
pub(crate) async fn complete_signature(
    bytes: axum::body::Bytes,
    level: pressjet_pades::Level,
    services: crate::config::SignatureServices,
    completion: Completion,
    log_request_id: Option<&str>,
) -> Result<axum::body::Bytes, Failure> {
    use pressjet_pades::revocation::OnlineSource;
    use pressjet_pades::transport::{Destinations, HttpTransport, url_host};
    use pressjet_pades::tsp::HttpTimestampAuthority;

    let finished = tokio::task::spawn_blocking(move || {
        let url = services
            .timestamp_url
            .clone()
            .ok_or(pressjet_pades::Error::Timestamp("not configured".into()))?;
        let (_, host) =
            url_host(&url).ok_or(pressjet_pades::Error::Timestamp("invalid URL".into()))?;
        let timeout = std::time::Duration::from_secs(30);
        let destinations = Destinations { allowed_hosts: Some(vec![host]), https_only: false };
        let mut authority =
            HttpTimestampAuthority::new(url, HttpTransport::new(destinations, timeout));
        if let Some(authorization) = &services.timestamp_authorization {
            authority = authority.with_header("authorization", authorization.as_str());
        }
        let revocation = OnlineSource {
            transport: HttpTransport::new(
                Destinations {
                    allowed_hosts: services.revocation_hosts.clone(),
                    https_only: false,
                },
                timeout,
            ),
        };
        let trust = if level >= pressjet_pades::Level::BLT
            || matches!(completion, Completion::PersonalArchive { verify_profile: true })
        {
            services
                .trust_anchors
                .as_ref()
                .map(|pem| pressjet_pades::TrustStore::from_bytes(pem.as_bytes()))
                .transpose()?
        } else {
            None
        };
        let services = pressjet_pades::Services {
            timestamps: Some(&authority),
            revocation: Some(&revocation),
            trust: trust.as_ref(),
        };
        let policy = pressjet_pades::AlgorithmPolicy::default();
        match completion {
            Completion::PersonalArchive { verify_profile } => {
                let archived =
                    pressjet_pades::sign::archive_signed(&bytes, level, services, &policy)?;
                if verify_profile {
                    use pressjet_pades::pdf::inspect::EntryKind;
                    let trust = trust.ok_or_else(|| {
                        pressjet_pades::Error::Certificate(
                            "approved archive trust is required".into(),
                        )
                    })?;
                    let validation = pressjet_pades::validate(
                        &archived,
                        &pressjet_pades::ValidationPolicy::new(trust),
                        None,
                    )?;
                    if !validation.valid
                        || validation
                            .signatures
                            .iter()
                            .filter(|item| item.kind == EntryKind::Signature)
                            .any(|item| item.level.is_none_or(|actual| actual < level))
                    {
                        return Err(pressjet_pades::Error::Certificate(
                            "the required archive profile did not validate".into(),
                        ));
                    }
                }
                Ok(archived)
            }
            Completion::Signature | Completion::CloudSeal => {
                pressjet_pades::finish(&bytes, level, services, &policy)
            }
        }
    })
    .await
    .map_err(|_| Failure::new(500, "internal_error"))?;
    finished.map(Into::into).map_err(|error| {
        let code = match error {
            pressjet_pades::Error::Timestamp(_) | pressjet_pades::Error::Network(_) => {
                "timestamp_failed"
            }
            pressjet_pades::Error::Revocation(_) => "revocation_failed",
            _ => "signature_completion_failed",
        };
        if let Some(request_id) = log_request_id {
            let details = serde_json::json!({
                "requestId": request_id,
                "operation": "sign",
                "level": level.name(),
                "code": code,
                "reason": error.to_string(),
            });
            eprintln!("{details}");
        }
        Failure::new(502, code)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn refusal_drain_stops_at_its_size_limit() {
        use axum::body::Bytes;
        use futures_util::StreamExt;
        use std::convert::Infallible;

        let chunk = Ok::<_, Infallible>(Bytes::from_static(b"hello"));
        let frames = futures_util::stream::iter([chunk]).chain(futures_util::stream::pending());
        let mut body = Body::from_stream(frames);
        let start = tokio::time::Instant::now();

        discard_refused_body(&mut body, 5, Duration::from_secs(10)).await;
        assert_eq!(tokio::time::Instant::now(), start);

        let mut oversized = Body::from("hello");
        discard_refused_body(&mut oversized, 4, Duration::from_secs(10)).await;
        assert_eq!(oversized.size_hint().exact(), Some(5));
    }

    #[tokio::test(start_paused = true)]
    async fn refusal_drain_has_a_short_deadline() {
        use axum::body::Bytes;
        use std::convert::Infallible;

        for timeout in [Duration::from_millis(125), Duration::from_secs(10)] {
            let frames = futures_util::stream::pending::<Result<Bytes, Infallible>>();
            let mut body = Body::from_stream(frames);
            let start = tokio::time::Instant::now();
            discard_refused_body(&mut body, 10, timeout).await;
            assert_eq!(start.elapsed(), timeout.min(REFUSAL_DRAIN_TIMEOUT));
        }
    }

    #[test]
    fn same_bytes_matches_only_the_whole_value() {
        let expected = b"Bearer 0123456789abcdef0123456789abcdef";
        assert!(same_bytes(expected, expected));
        assert!(!same_bytes(&expected[..expected.len() - 1], expected));
        assert!(!same_bytes(b"Bearer 0123456789abcdef0123456789abcdefX", expected));
        assert!(!same_bytes(b"Bearer 0123456789abcdef0123456789abcdeF", expected));
        assert!(!same_bytes(b"", expected));
    }

    #[test]
    fn request_ids_are_24_lowercase_hex() {
        let id = request_id(&HeaderMap::new());
        assert_eq!(id.len(), 24);
        assert!(id.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')));
        assert_ne!(id, request_id(&HeaderMap::new()));
        assert_eq!(
            &hex_lower(&[0, 1, 0x0a, 0xff, 0x10, 0xab, 0xcd, 0xef, 0x7f, 0x80, 0x55, 0xaa]),
            b"00010aff10abcdef7f8055aa"
        );
    }

    async fn answer(worker: &[u8]) -> (u16, Value) {
        let response = signing_response(worker, "request-1");
        let status = response.status().as_u16();
        let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    #[tokio::test]
    async fn a_signing_result_is_answered_as_is() {
        let (status, body) = answer(br#"{"ok":{"valid":true}}"#).await;
        assert_eq!((status, body), (200, serde_json::json!({"valid": true})));
    }

    #[tokio::test]
    async fn a_broken_worker_reply_is_an_internal_error() {
        for reply in [&b"not json"[..], b"{}", br#"{"ok":1,"error":{"code":"x","status":422}}"#] {
            let (status, body) = answer(reply).await;
            assert_eq!((status, body["code"].as_str()), (500, Some("internal_error")));
        }
    }

    #[tokio::test]
    async fn an_out_of_range_status_is_an_internal_error() {
        for code in [99, 200, 302, 600] {
            let reply = format!(r#"{{"error":{{"code":"envelope_closed","status":{code}}}}}"#);
            let (status, body) = answer(reply.as_bytes()).await;
            assert_eq!((status, body["status"].as_u64()), (500, Some(500)), "{code}");
            assert_eq!(body["code"], "envelope_closed");
        }
    }

    #[tokio::test]
    async fn details_become_members_without_replacing_the_standard_ones() {
        let reply = br#"{"error":{"code":"recipient_count_mismatch","status":422,"details":
            {"expected":2,"status":200,"code":"x","type":"y","title":"z","requestId":"r"}}}"#;
        let (status, body) = answer(reply).await;
        assert_eq!(status, 422);
        assert_eq!(body["expected"], 2);
        assert_eq!(body["status"], 422);
        assert_eq!(body["code"], "recipient_count_mismatch");
        assert_eq!(body["title"], "The recipients do not match the signing roles");
        assert_eq!(body["requestId"], "request-1");
        assert!(body["type"].as_str().unwrap().ends_with("#recipient-count-mismatch"));

        let reply = br#"{"error":{"code":"event_chain_broken","status":422,"details":{"seq":2}}}"#;
        assert_eq!(answer(reply).await.1["seq"], 2);

        let reply = br#"{"error":{"code":"invalid_request","status":400,"details":"Bad"}}"#;
        let (status, body) = answer(reply).await;
        assert_eq!((status, body["detail"].as_str()), (400, Some("Bad")));
    }

    #[tokio::test]
    async fn layout_diagnostics_stay_under_their_own_member() {
        let reply =
            br#"{"error":{"code":"layout_invalid","status":422,"details":[{"code":"overflow"}]}}"#;
        let (status, body) = answer(reply).await;
        assert_eq!(status, 422);
        assert_eq!(body["diagnostics"], serde_json::json!([{"code": "overflow"}]));

        // Whatever shape the details take, they never spill into the document.
        let reply =
            br#"{"error":{"code":"layout_invalid","status":422,"details":{"ok":false,"pages":[]}}}"#;
        let body = answer(reply).await.1;
        assert_eq!(body["diagnostics"], serde_json::json!({"ok": false, "pages": []}));
        assert!(body.get("ok").is_none() && body.get("pages").is_none());
    }
}
