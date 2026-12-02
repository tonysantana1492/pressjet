//! The HTTP surface: authentication, rate limits, CORS, admission and the answers.
//!
//! Every failure answers with an RFC 9457 problem document: a stable `code` the SDKs switch on, a
//! human `title`, and for refused documents a `detail` that names the failing place. Details come
//! from the engine and never quote document content.

mod admitted;
mod artifacts;
mod jobs;
mod mcp_http;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::header::{
    ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_METHODS, ACCESS_CONTROL_ALLOW_ORIGIN,
    ACCESS_CONTROL_EXPOSE_HEADERS, ACCESS_CONTROL_MAX_AGE, ALLOW, AUTHORIZATION, CACHE_CONTROL,
    CONTENT_LENGTH, CONTENT_TYPE, ORIGIN, RETRY_AFTER, VARY, WWW_AUTHENTICATE,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::Response;
use pressjet_engine::{Operation, PAGE_SIZES, PROTOCOL_VERSION, font_families};

use crate::config::{Authentication, Config};
use crate::keys::{Key, KeyRing, Kind, RateLimit, operation_name};
use crate::limiter::{Decision, Limiter};
use crate::metrics::Metrics;
use crate::pool::{Failure, Payload, Pool};
use admitted::{Admitted, ByteBudget, Slices};

const JSON: &str = "application/json";
const PROBLEM: &str = "application/problem+json";
const REQUEST_ID: HeaderName = HeaderName::from_static("x-request-id");
const RATE_LIMIT_LIMIT: HeaderName = HeaderName::from_static("ratelimit-limit");
const RATE_LIMIT_REMAINING: HeaderName = HeaderName::from_static("ratelimit-remaining");
const RATE_LIMIT_RESET: HeaderName = HeaderName::from_static("ratelimit-reset");
const ERRORS_URL: &str = "https://github.com/tonysantana1492/pressjet/blob/main/docs/errors.md";
const EXPOSED: &str =
    "x-request-id, ratelimit-limit, ratelimit-remaining, ratelimit-reset, retry-after";
const VERSION: &str = env!("CARGO_PKG_VERSION");

pub struct App {
    pub config: Arc<Config>,
    pub pool: Pool,
    pub keys: RwLock<Arc<KeyRing>>,
    pub limiter: Limiter,
    pub metrics: Metrics,
    artifacts: Mutex<artifacts::Store>,
    templates: Option<crate::template_registry::Registry>,
    jobs: Option<jobs::Jobs>,
    admitted: Arc<AtomicUsize>,
    /// Bytes of rendered answers waiting for their clients.
    response_bytes: ByteBudget,
    multipart_slots: Arc<tokio::sync::Semaphore>,
    /// Requests admitted per key id, so one key cannot take every slot.
    admitted_per_key: Arc<Mutex<HashMap<String, usize>>>,
    /// The key every request uses when authentication is disabled.
    anonymous: Option<Arc<Key>>,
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
    key: Option<Arc<Key>>,
    /// The origin to echo in CORS headers, once a key allows it.
    cors_origin: Option<HeaderValue>,
    rate: Option<Decision>,
    bytes_in: usize,
    bytes_out: Option<usize>,
    /// The methods a 405 answer names.
    allow: &'static str,
}

fn title(code: &str) -> &'static str {
    match code {
        "unauthorized" => "Missing or unknown API key",
        "forbidden" => "This API key may not call this operation",
        "origin_not_allowed" => "This API key may not be used from this origin",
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
        "invalid_request" => "The request is malformed",
        "invalid_document" => "The document cannot be rendered",
        "limit_exceeded" => "The document exceeds a server limit",
        "render_timeout" => "Rendering took longer than the server allows",
        "render_failed" => "The renderer stopped unexpectedly",
        _ => "Internal error",
    }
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

    random.iter().map(|byte| format!("{byte:02x}")).collect()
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

fn problem(failure: &Failure, request_id: &str) -> Response {
    let status = StatusCode::from_u16(failure.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut body = serde_json::json!({
        "type": format!("{ERRORS_URL}#{}", failure.code.replace('_', "-")),
        "title": title(failure.code),
        "status": failure.status,
        "code": failure.code,
        "requestId": request_id,
    });

    if let Some(detail) = &failure.detail {
        body["detail"] = detail.as_ref().into();
    }

    with_body(status, PROBLEM, body.to_string())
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
            })),
            _ => None,
        };

        App {
            multipart_slots: Arc::new(tokio::sync::Semaphore::new(config.workers)),
            response_bytes: ByteBudget::new(config.maximum_inflight_response_bytes),
            config,
            artifacts: Mutex::default(),
            templates,
            jobs: None,
            pool,
            keys: RwLock::new(Arc::new(keys)),
            limiter: Limiter::default(),
            metrics: Metrics::default(),
            admitted: Arc::default(),
            admitted_per_key: Arc::default(),
            anonymous,
        }
    }

    pub async fn start_jobs(&mut self) -> std::io::Result<()> {
        self.jobs =
            jobs::configure(&self.config.authentication, self.pool.clone(), self.config.timeout)
                .await?;
        Ok(())
    }

    fn key_ring(&self) -> Arc<KeyRing> {
        self.keys.read().expect("key ring").clone()
    }

    fn operations(&self) -> Vec<&'static str> {
        Operation::ALL
            .into_iter()
            .filter(|operation| *operation != Operation::Sign || self.config.signer.is_some())
            .filter(|operation| *operation != Operation::TemplateRender || self.templates.is_some())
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

        let text = self.metrics.render(&self.pool.status(), self.admitted.load(Ordering::Relaxed));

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
            HeaderValue::from_static("authorization, content-type, x-request-id"),
        );
        headers.insert(ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static("600"));
        headers.insert(VARY, HeaderValue::from_static("Origin"));

        response
    }

    /// Finds the key the request presents, and checks what it may do from where.
    fn authenticate(
        &self,
        headers: &HeaderMap,
        exchange: &mut Exchange,
    ) -> Result<Arc<Key>, Failure> {
        let key = match &self.anonymous {
            Some(anonymous) => anonymous.clone(),
            None => {
                let secret = headers
                    .get(AUTHORIZATION)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.trim().split_once(' '))
                    .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
                    .map(|(_, secret)| secret.trim())
                    .filter(|secret| !secret.is_empty());

                secret
                    .and_then(|secret| self.key_ring().find(secret))
                    .ok_or(Failure::new(401, "unauthorized"))?
            }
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

    fn rate_limit(&self, key: &Key, exchange: &mut Exchange) -> Result<(), Failure> {
        let Some(limit): Option<RateLimit> = key.rate_limit else { return Ok(()) };
        let decision = self.limiter.check(&key.id, limit);

        exchange.rate = Some(decision);

        if decision.allowed { Ok(()) } else { Err(Failure::new(429, "rate_limited")) }
    }

    async fn render(&self, request: Request, exchange: &mut Exchange) -> Result<Response, Failure> {
        let path = request.uri().path().to_owned();
        let method = request.method().clone();
        let headers = request.headers().clone();

        let template_id = crate::template_registry::id_from_path(&path);
        let Some(operation) =
            template_id.map(|_| Operation::TemplateRender).or_else(|| Operation::from_path(&path))
        else {
            return Err(Failure::new(404, "not_found"));
        };

        exchange.operation = Some(operation);

        if method != Method::POST {
            return Err(Failure::new(405, "method_not_allowed"));
        }

        let key = self.authenticate(&headers, exchange)?;
        if !key.allows(operation) {
            return Err(Failure::new(403, "forbidden"));
        }

        self.rate_limit(&key, exchange)?;
        let template = template_id
            .map(|id| {
                self.templates
                    .as_ref()
                    .and_then(|registry| registry.get(id))
                    .ok_or(Failure::new(404, "not_found"))
            })
            .transpose()?;

        if operation == Operation::Sign && self.config.signer.is_none() {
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
        let body_limit = if operation == Operation::Html && !multipart {
            config.maximum_request_bytes.min(crate::html::MAX_REQUEST_BYTES)
        } else {
            config.maximum_request_bytes
        };
        let mut payload = tokio::time::timeout(config.body_timeout, async {
            let body = request.into_body();
            if multipart {
                crate::html::binary_request(body, content_type, body_limit).await
            } else {
                let body = to_bytes(body, body_limit)
                    .await
                    .map_err(|_| Failure::new(413, "payload_too_large"))?;
                Ok(Payload { body, images: Default::default(), format: crate::pool::Format::Json })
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
        } else {
            payload.body.len()
        };

        if let Some(template) = template {
            payload.body = template.job(&payload.body);
        }

        let reference = operation == Operation::Html
            && !multipart
            && crate::pool::reference_engine(&payload.body);
        if reference && self.config.html_socket.is_none() {
            return Err(Failure::new(501, "html_not_configured"));
        }

        let engine = (operation == Operation::Html).then_some(if reference {
            "reference"
        } else {
            "native"
        });
        let queued = tokio::time::Instant::now();
        let tenant = crate::pool::Tenant::new(&key.id, self.running_share());
        let (bytes, served) = self
            .pool
            .submit_served(
                operation,
                &key.cache_scope,
                key.verification_scope(),
                tenant,
                payload,
                (admission.clone(), multipart_slot),
            )
            .await?;

        exchange.bytes_out = Some(bytes.len());

        let body = self.admitted_answer(&key, admission, bytes, queued + config.timeout).await?;
        let mut response = with_body(StatusCode::OK, operation.content_type(), body);
        if let Some(template) = template {
            response.headers_mut().insert("pressjet-template-digest", template.digest.clone());
        }

        // Whether this answer was rendered for the request, shared with an identical request in
        // flight, or cached: benchmarks must send distinct documents to measure rendering.
        response.headers_mut().insert("x-pressjet-served", HeaderValue::from_static(served.name()));

        // Queue wait reflects the whole server's load, so the header is opt-in.
        if let (true, crate::pool::Served::Rendered(timing)) = (config.server_timing, served) {
            let header = format!(
                "queue;dur={:.3}, render;dur={:.3}",
                timing.queue.as_secs_f64() * 1000.0,
                timing.render.as_secs_f64() * 1000.0,
            );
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
        let share = self.config.response_byte_share(self.key_ring().len());
        let reserved = self.response_bytes.reserve(&key.id, share, bytes.len(), deadline).await?;

        Ok(Body::new(Admitted::new(Slices::new(bytes), admission, reserved)))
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
        self.config.running_share(self.key_ring().len())
    }

    /// Takes one of the key's admission slots, or refuses when it has all its share in use.
    fn admit_for_key(&self, key: &Key) -> Result<KeyAdmission, Failure> {
        let limit =
            key.maximum_concurrent.unwrap_or(self.config.admission_share(self.key_ring().len()));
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

        if status == 503 || headers.get(RETRY_AFTER).is_none() && status == 429 {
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
            let line = serde_json::json!({
                "ts": now_ms() as u64,
                "requestId": exchange.request_id,
                "key": exchange.key.as_ref().map(|key| key.id.as_str()),
                "operation": exchange.operation.map(operation_name),
                "status": status,
                "ms": (elapsed.as_secs_f64() * 1000.0 * 10.0).round() / 10.0,
                "bytesIn": exchange.bytes_in,
                "bytesOut": exchange.bytes_out,
            });

            println!("{line}");
        }

        response
    }
}

/// Compares in time that depends only on the length of the expected value.
pub(crate) fn same_bytes(actual: &[u8], expected: &[u8]) -> bool {
    actual.len() == expected.len()
        && actual
            .iter()
            .zip(expected)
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

    let mut exchange = Exchange {
        request_id: request_id(request.headers()),
        started: Instant::now(),
        operation: None,
        key: None,
        cors_origin: None,
        rate: None,
        bytes_in: 0,
        bytes_out: None,
        allow: "POST, OPTIONS",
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

    let result = if jobs::matches(path) {
        app.jobs_response(request, &mut exchange).await
    } else {
        app.render(request, &mut exchange).await
    };
    let response = match result {
        Ok(response) => response,
        Err(failure) => problem(&failure, &exchange.request_id),
    };

    app.finish(response, &exchange)
}

pub fn router(app: Arc<App>) -> Router {
    Router::new().fallback(handle).with_state(app)
}
