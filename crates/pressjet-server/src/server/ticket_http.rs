//! `POST /v1/tickets`: a backend, with its secret key, obtains a render ticket for a browser.
//! `GET /v1/tickets/{ticket}`: a link ticket, which carries its own body, opened by the browser
//! as a plain URL (an `<iframe>`, a link, a download).

use axum::body::{Body, to_bytes};
use axum::extract::Request;
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::Response;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};

use super::{App, Exchange, JSON, link_headers, now_seconds, with_body};
use crate::keys::{Kind, operation_from_name, operation_name, valid_origin};
use crate::pool::Failure;
use crate::tickets::{self, Claims, Refusal};
use pressjet_engine::Operation;

/// Where link tickets are opened: `GET /v1/tickets/{ticket}`.
pub(super) const LINKS: &str = "/v1/tickets/";

/// The operations a link may carry: the ones whose answer is a PDF.
const LINK_OPERATIONS: [Operation; 3] =
    [Operation::Generate, Operation::Html, Operation::TemplateRender];

/// Ticket requests are small: the pinned body is the largest part.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct TicketRequest {
    version: u8,
    operation: String,
    #[serde(default)]
    template: Option<String>,
    /// The exact request the browser will send; the ticket then accepts that body only.
    #[serde(default)]
    body: Option<Box<RawValue>>,
    #[serde(default)]
    origin: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
    /// Spent by its first successful answer.
    #[serde(default)]
    single_use: bool,
    /// The ticket carries its body and opens as a plain URL.
    #[serde(default)]
    link: bool,
    /// The durable job a `job-pdf` ticket opens.
    #[serde(default)]
    job: Option<String>,
    /// The file name a link's answer suggests.
    #[serde(default)]
    filename: Option<String>,
}

fn invalid(detail: impl Into<String>) -> Failure {
    Failure { detail: Some(detail.into().into()), ..Failure::new(400, "invalid_request") }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// What a ticket opens: its claims' operation, template and job, the route, and its method.
struct Target {
    op: String,
    template: Option<String>,
    job: Option<String>,
    method: &'static str,
    path: String,
}

impl App {
    pub(super) async fn issue_ticket(
        &self,
        request: Request,
        exchange: &mut Exchange,
    ) -> Result<Response, Failure> {
        if request.method() != Method::POST {
            return Err(Failure::new(405, "method_not_allowed"));
        }

        let (head, body) = request.into_parts();
        // A ticket is not a key, so it cannot issue another ticket.
        let key = self.authenticate(&head.headers, exchange)?;

        if key.kind != Kind::Secret {
            return Err(Failure::new(403, "forbidden"));
        }

        let tickets = self.tickets.as_ref().ok_or(Failure::new(501, "tickets_not_configured"))?;

        self.rate_limit(&key, exchange)?;

        let media = head
            .headers
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .unwrap_or("")
            .trim();

        if !media.eq_ignore_ascii_case(JSON) {
            return Err(Failure::new(415, "unsupported_media_type"));
        }

        let bytes = tokio::time::timeout(
            self.config.body_timeout,
            to_bytes(body, self.config.maximum_request_bytes),
        )
        .await
        .map_err(|_| Failure::new(408, "request_timeout"))?
        .map_err(|_| Failure::new(413, "payload_too_large"))?;

        exchange.bytes_in = bytes.len();

        let request: TicketRequest = serde_json::from_slice(&bytes)
            .map_err(|error| invalid(format!("The ticket request is not valid: {error}")))?;

        if request.version != 1 {
            return Err(invalid("Unsupported protocol version: send \"version\": 1"));
        }

        let pinned = request.body.as_deref().map(RawValue::get);
        let target = if request.operation == tickets::JOB_PDF {
            self.job_target(&request, &key.id).await?
        } else {
            self.render_target(&request, &key)?
        };

        if let Some(origin) = request.origin.as_deref().filter(|origin| !valid_origin(origin)) {
            return Err(invalid(format!(
                "\"{origin}\" is not an origin like https://app.example.com"
            )));
        }

        if let Some(name) = request.filename.as_deref() {
            if !(request.link || target.job.is_some()) {
                return Err(invalid("Only a link or job-pdf ticket names a file"));
            }
            if !tickets::valid_filename(name) {
                return Err(invalid("filename is 1 to 100 letters, digits, spaces, '.', '-', '_'"));
            }
        }

        if request.single_use && !self.single_use_available() {
            return Err(Failure {
                detail: Some(
                    "Single-use tickets need the durable jobs database, or \
                     PRESSJET_TICKET_SINGLE_USE=memory on a single replica"
                        .into(),
                ),
                ..Failure::new(501, "tickets_not_configured")
            });
        }

        let lifetime = request.expires_in.unwrap_or(tickets::DEFAULT_LIFETIME_SECONDS);

        if !(1..=tickets::MAXIMUM_LIFETIME_SECONDS).contains(&lifetime) {
            return Err(invalid(format!(
                "expiresIn is 1 to {} seconds",
                tickets::MAXIMUM_LIFETIME_SECONDS
            )));
        }

        let expires_at = now_seconds() + lifetime;
        let jti = if request.single_use {
            Some(tickets::new_ticket_id().map_err(|_| Failure::new(500, "internal_error"))?)
        } else {
            None
        };
        let claims = Claims {
            v: 1,
            kid: tickets.current_id().to_owned(),
            key: URL_SAFE_NO_PAD.encode(key.cache_scope),
            op: target.op,
            template: target.template,
            sha256: pinned.map(|body| hex(&Sha256::digest(body.as_bytes()))),
            origin: request.origin.clone(),
            exp: expires_at,
            jti,
            body: request.link.then(|| pinned.map(str::to_owned)).flatten(),
            job: target.job.clone(),
            filename: request.filename.clone(),
        };
        let ticket = tickets.issue(&claims);
        let mut answer = serde_json::json!({
            "ticket": ticket,
            "expiresAt": expires_at,
            "method": target.method,
            "path": target.path,
        });

        if let Some(body) = pinned.filter(|_| !request.link) {
            answer["body"] = body.into();
        }
        if request.link {
            answer["url"] = format!("{LINKS}{ticket}").into();
        }
        if target.job.is_some() {
            answer["url"] = format!("{}?ticket={ticket}", target.path).into();
        }
        if request.single_use {
            answer["singleUse"] = true.into();
        }

        let mut response = with_body(StatusCode::CREATED, JSON, answer.to_string());

        // The answer is a credential: no cache may keep it.
        response.headers_mut().insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));

        Ok(response)
    }

    /// A ticket for a rendering operation, optionally a template, a pinned body and a link.
    fn render_target(
        &self,
        request: &TicketRequest,
        key: &crate::keys::Key,
    ) -> Result<Target, Failure> {
        let mut names: Vec<&str> = tickets::OPERATIONS.map(operation_name).to_vec();
        names.push(tickets::JOB_PDF);
        let operation = operation_from_name(&request.operation)
            .filter(|operation| tickets::OPERATIONS.contains(operation))
            .ok_or_else(|| invalid(format!("A ticket carries one of {}", names.join(", "))))?;

        if !key.allows(operation) {
            return Err(Failure::new(403, "forbidden"));
        }
        if request.job.is_some() {
            return Err(invalid("Only a job-pdf ticket names a job"));
        }

        match (operation, request.template.as_deref()) {
            (Operation::TemplateRender, Some(id)) => {
                if self.templates.as_ref().is_none_or(|registry| !registry.contains_key(id)) {
                    return Err(Failure::new(404, "not_found"));
                }
            }
            (Operation::TemplateRender, None) => {
                return Err(invalid("A template-render ticket names its template"));
            }
            (_, Some(_)) => return Err(invalid("Only a template-render ticket names a template")),
            (_, None) => {}
        }

        if request.link {
            let Some(body) = request.body.as_deref() else {
                return Err(invalid("A link carries its body: give the request in body"));
            };
            if !LINK_OPERATIONS.contains(&operation) {
                return Err(invalid("A link opens generate, html or template-render"));
            }
            if body.get().len() > tickets::MAXIMUM_LINK_BODY_BYTES {
                return Err(invalid(format!(
                    "A link carries at most {} bytes of body; issue a ticket without link, or \
                     a job-pdf ticket",
                    tickets::MAXIMUM_LINK_BODY_BYTES
                )));
            }
            if request.origin.is_some() {
                return Err(invalid(
                    "A link is opened by navigation, which names no origin: leave origin out",
                ));
            }
        }

        Ok(Target {
            op: operation_name(operation).to_owned(),
            template: request.template.clone(),
            job: None,
            method: "POST",
            path: tickets::path(operation, request.template.as_deref()),
        })
    }

    /// A ticket for one of the issuing project's durable jobs.
    async fn job_target(&self, request: &TicketRequest, project: &str) -> Result<Target, Failure> {
        let jobs = self.jobs.as_ref().ok_or(Failure::new(404, "not_found"))?;
        let Some(id) = request.job.as_deref() else {
            return Err(invalid("A job-pdf ticket names its job"));
        };

        if request.template.is_some() || request.body.is_some() || request.link {
            return Err(invalid("A job-pdf ticket names only its job"));
        }
        if !super::jobs::valid_job_id(id) || !jobs.exists(project, id).await? {
            return Err(Failure::new(404, "not_found"));
        }

        Ok(Target {
            op: tickets::JOB_PDF.to_owned(),
            template: None,
            job: Some(id.to_owned()),
            method: "GET",
            path: format!("/v1/jobs/{id}/pdf"),
        })
    }

    /// Opens a link ticket: the request it carries runs as if the browser had sent it.
    pub(super) async fn open_ticket_link(
        &self,
        request: Request,
        exchange: &mut Exchange,
    ) -> Result<Response, Failure> {
        if request.method() != Method::GET {
            return Err(Failure::new(405, "method_not_allowed"));
        }

        let ticket = request.uri().path().strip_prefix(LINKS).unwrap_or_default().to_owned();
        let keys = self.tickets.as_ref().ok_or(Failure::new(404, "not_found"))?;
        let claims = match keys.check(&ticket, now_seconds()) {
            Ok(claims) => claims,
            Err(Refusal::Expired(_)) => return Err(Failure::new(401, "ticket_expired")),
            Err(Refusal::Invalid) => return Err(Failure::new(401, "unauthorized")),
        };
        let (Some(body), Some(operation)) = (claims.body.clone(), operation_from_name(&claims.op))
        else {
            return Err(Failure::new(403, "ticket_mismatch"));
        };
        let inner = Request::builder()
            .method(Method::POST)
            .uri(tickets::path(operation, claims.template.as_deref()))
            .header(AUTHORIZATION, format!("Bearer {ticket}"))
            .header(CONTENT_TYPE, JSON)
            .body(Body::from(body))
            .map_err(|_| Failure::new(400, "invalid_request"))?;
        let mut response = self.render(inner, exchange).await?;

        link_headers(&mut response, claims.filename.as_deref());

        Ok(response)
    }
}
