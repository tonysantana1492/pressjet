//! `POST /v1/tickets`: a backend, with its secret key, obtains a render ticket for a browser.

use axum::body::to_bytes;
use axum::extract::Request;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::Response;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};

use super::{App, Exchange, JSON, now_seconds, with_body};
use crate::keys::{Kind, operation_from_name, operation_name, valid_origin};
use crate::pool::Failure;
use crate::tickets::{self, Claims};
use pressjet_engine::Operation;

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
}

fn invalid(detail: String) -> Failure {
    Failure { detail: Some(detail.into()), ..Failure::new(400, "invalid_request") }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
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
            return Err(invalid("Unsupported protocol version: send \"version\": 1".into()));
        }

        let operation = operation_from_name(&request.operation)
            .filter(|operation| tickets::OPERATIONS.contains(operation))
            .ok_or_else(|| {
                invalid(format!(
                    "A ticket carries one of {}",
                    tickets::OPERATIONS.map(operation_name).join(", ")
                ))
            })?;

        if !key.allows(operation) {
            return Err(Failure::new(403, "forbidden"));
        }

        let path = match (operation, request.template.as_deref()) {
            (Operation::TemplateRender, Some(id)) => {
                if self.templates.as_ref().is_none_or(|registry| !registry.contains_key(id)) {
                    return Err(Failure::new(404, "not_found"));
                }
                format!("/v1/templates/{id}/render")
            }
            (Operation::TemplateRender, None) => {
                return Err(invalid("A template-render ticket names its template".into()));
            }
            (_, Some(_)) => {
                return Err(invalid("Only a template-render ticket names a template".into()));
            }
            (operation, None) => operation.path().to_owned(),
        };

        if let Some(origin) = request.origin.as_deref().filter(|origin| !valid_origin(origin)) {
            return Err(invalid(format!(
                "\"{origin}\" is not an origin like https://app.example.com"
            )));
        }

        let lifetime = request.expires_in.unwrap_or(tickets::DEFAULT_LIFETIME_SECONDS);

        if !(1..=tickets::MAXIMUM_LIFETIME_SECONDS).contains(&lifetime) {
            return Err(invalid(format!(
                "expiresIn is 1 to {} seconds",
                tickets::MAXIMUM_LIFETIME_SECONDS
            )));
        }

        let expires_at = now_seconds() + lifetime;
        let pinned = request.body.as_deref().map(RawValue::get);
        let claims = Claims {
            v: 1,
            kid: tickets.current_id().to_owned(),
            key: URL_SAFE_NO_PAD.encode(key.cache_scope),
            op: operation_name(operation).to_owned(),
            template: request.template.clone(),
            sha256: pinned.map(|body| hex(&Sha256::digest(body.as_bytes()))),
            origin: request.origin.clone(),
            exp: expires_at,
        };
        let mut answer = serde_json::json!({
            "ticket": tickets.issue(&claims),
            "expiresAt": expires_at,
            "method": "POST",
            "path": path,
        });

        if let Some(body) = pinned {
            answer["body"] = body.into();
        }

        let mut response = with_body(StatusCode::CREATED, JSON, answer.to_string());

        // The answer is a credential: no cache may keep it.
        response.headers_mut().insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));

        Ok(response)
    }
}
