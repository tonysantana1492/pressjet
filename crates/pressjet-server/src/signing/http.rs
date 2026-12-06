mod agreement_policy;
pub(super) mod assurance;
mod audit;
mod cloud;
mod cloud_access;
mod cloud_billing;
pub(super) mod cloud_commands;
mod cloud_drafts;
mod cloud_team;
mod cloud_templates;
mod cloud_webhooks;
mod cloud_workflows;
mod csc_authorization;
pub(super) mod eid_identity;
mod email_access;
pub(super) mod embed;
mod envelopes;
pub(super) mod hosted_signature;
mod integration_keys;
mod mfa;
mod oidc;
mod personal;
pub(super) mod privacy;
mod public_forms;
mod registration;
mod regulated;
mod release_status;
mod revisions;
mod sessions;
mod team_invites;
mod usage_invoices;
mod workspace_settings;

use std::borrow::Cow;
use std::net::SocketAddr;
use std::sync::Arc;

use axum::body::{Body, Bytes, to_bytes};
use axum::extract::{ConnectInfo, DefaultBodyLimit, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{
    Json, Router,
    middleware::{self, Next},
};
use pressjet_engine::envelope::EnvelopeError;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::keys::{Kind, RateLimit};

use super::{App, Project};
use cloud_team::{Member, Role};

const MAX_BODY: usize = 512 * 1024;

pub(super) struct Failure(StatusCode, &'static str, Value);

type Result<T> = std::result::Result<T, Failure>;

impl Failure {
    fn new(status: StatusCode, code: &'static str) -> Self {
        Self(status, code, Value::Null)
    }
    fn bad(code: &'static str) -> Self {
        Self::new(StatusCode::BAD_REQUEST, code)
    }
    fn missing() -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found")
    }
    fn conflict(code: &'static str) -> Self {
        Self::new(StatusCode::CONFLICT, code)
    }
    fn internal() -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error")
    }
    fn invalid(code: &'static str, details: Value) -> Self {
        Self(StatusCode::UNPROCESSABLE_ENTITY, code, details)
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        let mut response =
            (self.0, Json(json!({"error": {"code": self.1, "details": self.2}}))).into_response();

        if self.0 == StatusCode::SERVICE_UNAVAILABLE {
            response.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
        }

        response
    }
}

/// A refusal of the shared checks (`check_recipients`, `check_decision`), answered with the
/// module's code, status and details.
fn shared(error: EnvelopeError) -> Failure {
    let status =
        StatusCode::from_u16(error.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    Failure(status, error.code(), error.details().unwrap_or(Value::Null))
}

impl From<tokio_postgres::Error> for Failure {
    fn from(_: tokio_postgres::Error) -> Self {
        Self::internal()
    }
}

impl From<deadpool_postgres::PoolError> for Failure {
    fn from(_: deadpool_postgres::PoolError) -> Self {
        Self::new(StatusCode::SERVICE_UNAVAILABLE, "database_unavailable")
    }
}

impl From<getrandom::Error> for Failure {
    fn from(_: getrandom::Error) -> Self {
        Self::internal()
    }
}

fn bearer(headers: &HeaderMap) -> Result<&str> {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .filter(|value| !value.is_empty())
        .ok_or_else(|| Failure::new(StatusCode::UNAUTHORIZED, "credential_required"))
}

fn grant<'a>(app: &'a App, key: &crate::keys::Key) -> Result<&'a Project> {
    app.projects
        .get(&key.id)
        .filter(|_| key.kind == Kind::Secret)
        .ok_or_else(|| Failure::new(StatusCode::FORBIDDEN, "signing_permission_required"))
}

async fn project<'a>(app: &'a App, headers: &HeaderMap) -> Result<Cow<'a, Project>> {
    editing_actor(app, headers).await.map(|actor| actor.workspace)
}

struct Actor<'a> {
    workspace: Cow<'a, Project>,
    organization_name: Option<String>,
    email_identity: Option<String>,
    key_id: String,
    verification_codes: bool,
    member: Option<Member>,
}

impl Actor<'_> {
    fn can_edit(&self) -> bool {
        self.member.as_ref().is_none_or(|member| member.role != Role::Viewer)
    }

    fn team_admin(&self) -> bool {
        self.member
            .as_ref()
            .map_or(self.workspace.team_admin || self.workspace.organization_admin, |member| {
                member.role == Role::Admin
            })
    }

    fn organization_admin(&self) -> bool {
        self.workspace.organization_admin
            && (self.member.is_none() || self.organization_name.is_some())
    }

    fn owner(&self) -> Option<&str> {
        self.member.as_ref().map(|member| member.id.as_str())
    }

    fn namespace(&self, operation: &str) -> String {
        self.owner().map_or_else(|| operation.to_owned(), |id| format!("member:{id}:{operation}"))
    }

    fn service(&self) -> Result<()> {
        if self.member.is_some() {
            return Err(Failure::new(StatusCode::FORBIDDEN, "service_key_required"));
        }
        Ok(())
    }
}

async fn actor<'a>(app: &'a App, headers: &HeaderMap) -> Result<Actor<'a>> {
    if let Some(token) = integration_keys::supplied(headers) {
        return integration_keys::authenticate(app, token).await;
    }
    if headers.contains_key(header::AUTHORIZATION) {
        let key = sessions::service_key(app, headers)?;
        Ok(Actor {
            workspace: Cow::Borrowed(grant(app, &key)?),
            organization_name: None,
            email_identity: None,
            key_id: key.id.clone(),
            verification_codes: key.sign_verification_codes,
            member: None,
        })
    } else {
        sessions::current_actor(app, headers).await
    }
}

async fn editing_actor<'a>(app: &'a App, headers: &HeaderMap) -> Result<Actor<'a>> {
    let actor = actor(app, headers).await?;
    if !actor.can_edit() {
        return Err(Failure::new(StatusCode::FORBIDDEN, "workspace_read_only"));
    }
    Ok(actor)
}

async fn tracking_project<'a>(app: &'a App, headers: &HeaderMap) -> Result<Cow<'a, Project>> {
    actor(app, headers).await.map(|actor| actor.workspace)
}

async fn service_project<'a>(app: &'a App, headers: &HeaderMap) -> Result<&'a Project> {
    service_sender(app, headers).await.map(|(project, _)| project)
}

async fn service_sender<'a>(app: &'a App, headers: &HeaderMap) -> Result<(&'a Project, bool)> {
    let actor = actor(app, headers).await?;
    actor.service()?;
    let Cow::Borrowed(workspace) = actor.workspace else { return Err(Failure::internal()) };
    Ok((workspace, actor.verification_codes))
}

async fn managing_actor<'a>(app: &'a App, headers: &HeaderMap) -> Result<Actor<'a>> {
    let actor = editing_actor(app, headers).await?;
    if actor.member.is_some() && !actor.team_admin() {
        return Err(Failure::new(StatusCode::FORBIDDEN, "team_admin_required"));
    }
    Ok(actor)
}

async fn runtime_project<'a>(
    app: &'a App,
    db: &impl deadpool_postgres::GenericClient,
    project: &str,
    template: Option<&str>,
) -> Result<Cow<'a, Project>> {
    if let Some(grant) = app.projects.values().find(|grant| {
        grant.project == project
            && template.is_none_or(|key| grant.templates.iter().any(|t| t == key))
    }) {
        return Ok(Cow::Borrowed(grant));
    }
    if template.is_none()
        && db
            .query_opt(
                "SELECT 1 FROM signing_cloud_registrations WHERE workspace_id = $1",
                &[&project],
            )
            .await?
            .is_some()
    {
        return Ok(Cow::Owned(Project::registered(project.to_owned())));
    }
    Err(Failure::missing())
}

async fn sender_origin(State(app): State<Arc<App>>, request: Request, next: Next) -> Response {
    // Bearer authentication continues to be a server-to-server credential. Browser
    // mutations using the cookie are scoped to the configured panel origin.
    if !request.method().is_safe()
        && !request.headers().contains_key(header::AUTHORIZATION)
        && let Err(failure) = sessions::require_panel_origin(&app, request.headers())
    {
        return failure.into_response();
    }
    next.run(request).await
}

/// How many times one address's allowance the requests with no client address share.
const SHARED_ALLOWANCE: u32 = 10;

/// Spends one request from the client address's allowance and one from the credential's, so
/// neither many credentials from one address nor one credential from many addresses reach the
/// database without bound. Requests without an authenticated client address (any loopback peer
/// other than the trusted proxy, and a forwarded request without the proxy's secret) share one
/// larger allowance instead, and so do requests whose address is the machine's own. A request
/// refused for its address spends nothing from its credential's allowance. A CORS preflight is
/// answered without the database and spends nothing.
async fn rate_limit(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    if request.method() == Method::OPTIONS {
        return next.run(request).await;
    }

    let address = envelopes::client_ip(peer.ip(), app.trusted_proxy.as_ref(), request.headers())
        .map(|(address, _)| address)
        .filter(|&address| !crate::listener::is_local(address));
    let by_address = match address {
        Some(address) => {
            (format!("address {}", crate::listener::address_group(address)), app.request_limit)
        }
        None => {
            let limit = app.request_limit;
            let shared = RateLimit {
                per_minute: limit.per_minute.saturating_mul(SHARED_ALLOWANCE),
                burst: limit.burst.saturating_mul(SHARED_ALLOWANCE),
            };

            ("without an address".to_owned(), shared)
        }
    };
    // A credential's allowance is named by the first four hex digits of its digest: the secret is
    // never kept, and made-up credentials cannot grow the table past 65 536 allowances. The rare
    // credentials that share a prefix share an allowance.
    let by_credential = request.headers().get(header::AUTHORIZATION).map(|value| {
        (format!("credential {}", &super::digest(value.as_bytes())[..4]), app.request_limit)
    });

    for (bucket, limit) in std::iter::once(by_address).chain(by_credential) {
        let decision = app.limiter.check(&bucket, limit);

        if !decision.allowed {
            let mut response =
                Failure::new(StatusCode::TOO_MANY_REQUESTS, "rate_limited").into_response();

            response.headers_mut().insert(header::RETRY_AFTER, decision.retry_after.max(1).into());
            return response;
        }
    }

    next.run(request).await
}

fn token_sha(headers: &HeaderMap) -> Result<String> {
    let token = bearer(headers)?;
    let raw = token
        .strip_prefix("v4_")
        .or_else(|| token.strip_prefix("v3_"))
        .or_else(|| token.strip_prefix("v2_"))
        .filter(|_| token.len() == 46)
        .unwrap_or(token);
    if raw.len() != 43 || !raw.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
    {
        return Err(Failure::missing());
    }
    Ok(super::digest(token.as_bytes()))
}

async fn read_body<T: DeserializeOwned>(app: &App, request: Request) -> Result<(Bytes, T)> {
    read_body_limited(app, request, MAX_BODY).await
}

async fn read_body_limited<T: DeserializeOwned>(
    app: &App,
    request: Request,
    limit: usize,
) -> Result<(Bytes, T)> {
    let content_type = request.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok());
    if !content_type.is_some_and(|value| value.split(';').next() == Some("application/json")) {
        return Err(Failure::new(StatusCode::UNSUPPORTED_MEDIA_TYPE, "json_required"));
    }
    let body = tokio::time::timeout(app.body_timeout, to_bytes(request.into_body(), limit))
        .await
        .map_err(|_| Failure::new(StatusCode::REQUEST_TIMEOUT, "body_timeout"))?
        .map_err(|_| Failure::new(StatusCode::PAYLOAD_TOO_LARGE, "body_limit"))?;
    let value = serde_json::from_slice(&body).map_err(|_| Failure::bad("invalid_json"))?;
    Ok((body, value))
}

fn idempotency_key(headers: &HeaderMap) -> Result<String> {
    headers
        .get("idempotency-key")
        .and_then(|value| value.to_str().ok())
        .filter(|key| {
            !key.is_empty() && key.len() <= 128 && key.bytes().all(|c| c.is_ascii_graphic())
        })
        .map(str::to_owned)
        .ok_or_else(|| Failure::bad("idempotency_key_required"))
}

fn attachment(
    bytes: Vec<u8>,
    expected: &str,
    name: &'static str,
    media: &'static str,
) -> Result<Response> {
    if bytes.is_empty() {
        return Err(Failure::new(StatusCode::GONE, "artifact_retention_elapsed"));
    }
    if super::digest(&bytes) != expected {
        return Err(Failure::internal());
    }
    Ok(([(header::CONTENT_TYPE, media), (header::CONTENT_DISPOSITION, name)], Body::from(bytes))
        .into_response())
}

/// Scope browser-issued invitations to the UI origin stored with the envelope.
#[derive(Clone)]
struct InvitationOrigin(Option<String>);

async fn invitation_cors(
    State(app): State<Arc<App>>,
    mut request: Request,
    next: Next,
) -> Response {
    let allowed = request
        .headers()
        .get(header::ORIGIN)
        .filter(|value| value.to_str().is_ok_and(|origin| app.signer_origins.contains(origin)))
        .cloned();
    let preflight = request.method() == Method::OPTIONS;
    let cloud = request.uri().path().starts_with("/cloud/v1/");
    let can_post = matches!(
        request.uri().path(),
        "/v1/signing/invitation"
            | "/cloud/v1/invitation"
            | "/cloud/v1/invitation/challenge"
            | "/cloud/v1/invitation/challenge/verify"
            | "/cloud/v1/invitation/delegate"
            | "/cloud/v1/invitation/certificate/prepare"
            | "/cloud/v1/invitation/certificate/csc"
            | "/cloud/v1/invitation/certificate/csc/authorize"
    );
    let mut response = if preflight {
        let requested_method = request
            .headers()
            .get(header::ACCESS_CONTROL_REQUEST_METHOD)
            .and_then(|value| value.to_str().ok());
        let requested_headers =
            request.headers().get(header::ACCESS_CONTROL_REQUEST_HEADERS).is_none_or(|value| {
                value.to_str().is_ok_and(|headers| {
                    headers.split(',').all(|name| {
                        let name = name.trim();
                        (cloud && name.eq_ignore_ascii_case("x-pressjet-access"))
                            || ["authorization", "content-type"]
                                .iter()
                                .any(|allowed| name.eq_ignore_ascii_case(allowed))
                    })
                })
            });
        let method_allowed =
            requested_method == Some("GET") || (requested_method == Some("POST") && can_post);
        if allowed.is_none() || !method_allowed || !requested_headers {
            return (
                StatusCode::FORBIDDEN,
                [(
                    header::VARY,
                    "Origin, Access-Control-Request-Method, Access-Control-Request-Headers",
                )],
            )
                .into_response();
        }
        StatusCode::NO_CONTENT.into_response()
    } else {
        let cross_origin =
            request.headers().get("sec-fetch-site").is_none_or(|value| value != "same-origin");
        let scope = allowed
            .as_ref()
            .filter(|_| cross_origin)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        request.extensions_mut().insert(InvitationOrigin(scope));
        next.run(request).await
    };
    let headers = response.headers_mut();
    headers.append(
        header::VARY,
        HeaderValue::from_static(
            "Origin, Access-Control-Request-Method, Access-Control-Request-Headers",
        ),
    );
    if let Some(origin) = allowed {
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
        if preflight {
            let method = if can_post { "GET, POST" } else { "GET" };
            headers.insert(header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static(method));
            headers.insert(
                header::ACCESS_CONTROL_ALLOW_HEADERS,
                HeaderValue::from_static(if cloud {
                    "Authorization, Content-Type, X-PressJet-Access"
                } else {
                    "Authorization, Content-Type"
                }),
            );
        } else {
            headers.insert(
                header::ACCESS_CONTROL_EXPOSE_HEADERS,
                HeaderValue::from_static("Content-Disposition"),
            );
        }
    }
    response
}

pub(super) fn router(app: Arc<App>) -> Router {
    // Every route that reaches the database spends from the request allowances; static pages
    // and assets do not. The allowance is checked inside the origin checks, so a refusal still
    // carries the CORS headers a browser needs to read it.
    let limited = middleware::from_fn_with_state(app.clone(), rate_limit);
    let invitation = Router::new()
        .route(
            "/v1/signing/invitation",
            get(envelopes::view)
                .post(envelopes::decide)
                .options(|| async { StatusCode::NO_CONTENT }),
        )
        .route(
            "/v1/signing/invitation/{artifact}",
            get(envelopes::participant_artifact).options(|| async { StatusCode::NO_CONTENT }),
        )
        .route(
            "/cloud/v1/invitation",
            get(envelopes::view)
                .post(envelopes::decide)
                .options(|| async { StatusCode::NO_CONTENT }),
        )
        .route(
            "/cloud/v1/invitation/{artifact}",
            get(envelopes::participant_artifact).options(|| async { StatusCode::NO_CONTENT }),
        )
        .route(
            "/cloud/v1/invitation/documents/{position}/{artifact}",
            get(cloud::participant_artifact).options(|| async { StatusCode::NO_CONTENT }),
        )
        .route(
            "/cloud/v1/invitation/challenge",
            post(cloud_access::challenge).options(|| async { StatusCode::NO_CONTENT }),
        )
        .route(
            "/cloud/v1/invitation/challenge/verify",
            post(cloud_access::verify).options(|| async { StatusCode::NO_CONTENT }),
        )
        .route("/cloud/v1/invitation/decision-authenticator", post(regulated::verify))
        .route("/cloud/v1/invitation/eid", post(eid_identity::start))
        .route("/cloud/v1/invitation/eid/{id}", get(eid_identity::result))
        .route("/cloud/v1/invitation/certificate/hosted", post(hosted_signature::start))
        .route("/cloud/v1/invitation/certificate/hosted/{id}", get(hosted_signature::result))
        .route(
            "/cloud/v1/invitation/delegate",
            post(cloud::delegate).options(|| async { StatusCode::NO_CONTENT }),
        )
        .route(
            "/cloud/v1/invitation/certificate/prepare",
            post(personal::prepare).options(|| async { StatusCode::NO_CONTENT }),
        )
        .route(
            "/cloud/v1/invitation/certificate/csc",
            post(personal::csc_sign).options(|| async { StatusCode::NO_CONTENT }),
        )
        .route(
            "/cloud/v1/invitation/certificate/csc/authorize",
            post(csc_authorization::start).options(|| async { StatusCode::NO_CONTENT }),
        )
        .route(
            "/cloud/v1/invitation/certificate/csc/authorizations/{id}",
            get(csc_authorization::result).options(|| async { StatusCode::NO_CONTENT }),
        )
        .route_layer(middleware::from_fn_with_state(app.clone(), cloud_access::gate))
        .route_layer(middleware::from_fn_with_state(app.clone(), embed::authorize))
        .route_layer(limited.clone())
        .route_layer(middleware::from_fn_with_state(app.clone(), invitation_cors));
    let sender = Router::new()
        .route("/v1/signing/templates", get(revisions::list_templates))
        .route("/v1/signing/revisions", post(revisions::prepare))
        .route("/v1/signing/revisions/{revision_id}/pdf", get(revisions::download))
        .route("/v1/signing/envelopes", post(envelopes::open))
        .route("/v1/signing/envelopes/{envelope_id}", get(envelopes::status))
        .route("/v1/signing/envelopes/{envelope_id}/revoke", post(envelopes::revoke))
        .route("/v1/signing/envelopes/{envelope_id}/{artifact}", get(envelopes::sender_artifact))
        .route("/cloud/v1/templates", get(revisions::list_templates))
        .route("/cloud/v1/envelope-templates", get(cloud_templates::list))
        .route("/cloud/v1/envelope-templates/{id}/versions", post(cloud_templates::publish))
        .route("/cloud/v1/envelope-templates/{id}/versions/{version}", get(cloud_templates::get))
        .route(
            "/cloud/v1/envelope-templates/{id}/versions/{version}/preview",
            post(cloud_templates::preview),
        )
        .route("/cloud/v1/documents", post(cloud::upload))
        .route("/cloud/v1/documents:render", post(revisions::prepare))
        .route("/cloud/v1/documents/{revision_id}/pdf", get(revisions::download))
        .route("/cloud/v1/documents/{revision_id}/fields", post(cloud::fields))
        .route("/cloud/v1/documents/{revision_id}/pages/{page}", get(cloud::page))
        .route("/cloud/v1/envelopes", get(cloud::list).post(cloud::open))
        .route("/cloud/v1/envelopes:generate-and-send", post(cloud_commands::generate))
        .route("/cloud/v1/operations/{id}", get(cloud_commands::status))
        .route("/cloud/v1/batches", post(cloud_commands::batch_start))
        .route("/cloud/v1/batches:preview", post(cloud_commands::batch_preview))
        .route("/cloud/v1/batches/{id}", get(cloud_commands::batch_status))
        .route("/cloud/v1/batches/{id}/rows/{row}/retry", post(cloud_commands::batch_retry))
        .route("/cloud/v1/workflows", get(cloud_workflows::list))
        .route("/cloud/v1/workflows/{id}/versions", post(cloud_workflows::publish))
        .route("/cloud/v1/workflows/{id}/versions/{version}", get(cloud_workflows::get))
        .route("/cloud/v1/workflows/{id}/versions/{version}/runs", post(cloud_workflows::start))
        .route("/cloud/v1/workflow-runs/{id}", get(cloud_workflows::run_status))
        .route("/cloud/v1/drafts", post(cloud_drafts::create))
        .route("/cloud/v1/drafts/{id}", get(cloud_drafts::get).put(cloud_drafts::edit))
        .route("/cloud/v1/drafts/{id}/send", post(cloud_drafts::send))
        .route("/cloud/v1/envelopes/{envelope_id}", get(envelopes::status))
        .route("/cloud/v1/envelopes/{envelope_id}/duplicate", post(cloud_drafts::duplicate))
        .route("/cloud/v1/envelopes/{envelope_id}/thumbnail", get(cloud::thumbnail))
        .route("/cloud/v1/envelopes/{envelope_id}/events", get(cloud::events))
        .route("/cloud/v1/envelopes/{envelope_id}/events/stream", get(cloud::event_stream))
        .route(
            "/cloud/v1/envelopes/{envelope_id}/webhook-deliveries",
            get(cloud_webhooks::deliveries),
        )
        .route(
            "/cloud/v1/envelopes/{envelope_id}/webhook-deliveries/{event}/{target}/retry",
            post(cloud_webhooks::retry),
        )
        .route("/cloud/v1/envelopes/{envelope_id}/revoke", post(envelopes::revoke))
        .route("/cloud/v1/envelopes/{envelope_id}/deadline", axum::routing::patch(cloud::deadline))
        .route(
            "/cloud/v1/envelopes/{envelope_id}/recipients/{role}/reassign",
            post(cloud::reassign),
        )
        .route("/cloud/v1/envelopes/{envelope_id}/recipients/{role}/remind", post(cloud::remind))
        .route("/cloud/v1/envelopes/{envelope_id}/{artifact}", get(envelopes::sender_artifact))
        .route(
            "/cloud/v1/envelopes/{envelope_id}/documents/{position}/{artifact}",
            get(cloud::sender_artifact),
        )
        .route("/cloud/v1/reports/envelopes", get(cloud::report))
        .route("/cloud/v1/forms", get(public_forms::list).post(public_forms::publish))
        .route("/cloud/v1/forms/{id}", axum::routing::delete(public_forms::revoke))
        .route("/cloud/v1/envelopes/{id}/embed-sessions", post(embed::issue))
        .route("/cloud/v1/embed-sessions/{id}", axum::routing::delete(embed::revoke))
        .route("/cloud/v1/organization", get(cloud_billing::get).put(cloud_billing::edit))
        .route("/cloud/v1/organization/usage", get(cloud_billing::usage))
        .route(
            "/cloud/v1/organization/usage/months/{month}",
            get(usage_invoices::preview).post(usage_invoices::draft),
        )
        .route("/cloud/v1/organization/checkout", post(cloud_billing::checkout))
        .route("/cloud/v1/team/members", get(cloud_team::list).post(cloud_team::create))
        .route("/cloud/v1/team/members/{id}", axum::routing::put(cloud_team::edit))
        .route("/cloud/v1/team/events", get(cloud_team::events))
        .route("/cloud/v1/security/policy", post(mfa::policy))
        .route("/cloud/v1/security/events", get(mfa::events))
        .route("/cloud/v1/security/audit", get(audit::list))
        .route(
            "/cloud/v1/security/integration-keys",
            get(integration_keys::list).post(integration_keys::create),
        )
        .route(
            "/cloud/v1/security/integration-keys/{id}",
            axum::routing::delete(integration_keys::revoke),
        )
        .route("/cloud/v1/security/eid", get(eid_identity::availability))
        .route(
            "/cloud/v1/security/agreement-policy",
            get(agreement_policy::get).put(agreement_policy::put),
        )
        .route("/cloud/v1/security/release", get(release_status::get))
        .route("/cloud/v1/certificate-policies", get(assurance::options))
        .route("/cloud/v1/security/regulated-signers", get(regulated::list).put(regulated::confirm))
        .route(
            "/cloud/v1/security/regulated-signers/{id}",
            axum::routing::delete(regulated::revoke),
        )
        .route("/cloud/v1/privacy/subjects:export", post(privacy::export))
        .route("/cloud/v1/privacy/envelopes/{id}/hold", axum::routing::put(privacy::hold))
        .route("/cloud/v1/privacy/requests", get(privacy::list).post(privacy::schedule))
        .route("/cloud/v1/privacy/requests/{id}", axum::routing::delete(privacy::cancel))
        .route("/cloud/v1/team/invitations", get(team_invites::list).post(team_invites::create))
        .route("/cloud/v1/team/invitations/{id}", axum::routing::delete(team_invites::revoke))
        .route(
            "/cloud/v1/workspace/settings",
            get(workspace_settings::get).put(workspace_settings::update),
        )
        .route("/cloud/v1/workspaces", get(sessions::workspaces))
        .route("/cloud/v1/workspaces/switch", post(sessions::switch_workspace))
        .route("/cloud/v1/team/members/{id}/panel-links", post(sessions::issue_member))
        .route_layer(limited.clone())
        .route_layer(middleware::from_fn_with_state(app.clone(), sender_origin));
    let sessions = Router::new()
        .route("/register", get(registration_page))
        .route("/verify", get(|| async { page(include_str!("ui/verify.html")) }))
        .route("/cloud/csc/callback/{provider}", get(csc_authorization::callback))
        .route("/cloud/csc/return", get(|| async { page(include_str!("ui/csc-return.html")) }))
        .route("/cloud/eid/callback", get(eid_identity::callback))
        .route("/cloud/eid-sign/callback", get(hosted_signature::callback))
        .route("/cloud/eid/return", get(|| async { page(include_str!("ui/eid-return.html")) }))
        .route("/cloud/brand/{project}/{hash}", get(workspace_settings::logo))
        .route("/cloud/v1/verify", post(workspace_settings::verify))
        .route("/forms/{id}", get(|| async { page(include_str!("ui/public-form.html")) }))
        .route("/cloud/v1/public-forms/{id}", get(public_forms::get).post(public_forms::submit))
        .route("/cloud/v1/public-forms/{id}/submissions/{submission}", get(public_forms::status))
        .route("/embed/sign/{id}", get(embed::page))
        .route("/email-access", get(email_access_page))
        .route("/team-invitation", get(team_invitation_page))
        .route("/cloud/v1/team/invitations/verify", post(team_invites::verify))
        .route("/cloud/v1/email-access", post(email_access::start))
        .route("/cloud/v1/email-access/confirm", post(email_access::confirm))
        .route("/cloud/v1/registration", post(oidc::register))
        .route("/workspace", get(workspace))
        .route("/workspace/privacy", get(workspace_privacy))
        .route("/workspace/security", get(workspace_security))
        .route("/cloud/v1/security/authenticator", get(mfa::status).post(mfa::start))
        .route("/cloud/v1/security/authenticator/verify", post(mfa::verify))
        .route("/workspace/signing", get(workspace_signing))
        .route("/workspace/workflows", get(workspace_workflows))
        .route("/workspace/templates", get(workspace_templates))
        .route("/workspace/settings", get(workspace_settings_page))
        .route("/workspace/administration", get(workspace_administration))
        .route("/workspace/organization", get(workspace_organization))
        .route("/workspace/team", get(workspace_team))
        .route("/workspace/reports", get(workspace_reports))
        .route("/v1/signing/panel-links", post(sessions::issue))
        .route("/v1/signing/panel-links/inspect", post(sessions::inspect))
        .route("/v1/signing/oidc/{provider}/start", get(oidc::start))
        .route("/v1/signing/oidc/{provider}/callback", get(oidc::callback))
        .route(
            "/v1/signing/panel-session",
            get(sessions::current).post(sessions::open).delete(sessions::logout),
        )
        .route_layer(limited);
    Router::new()
        .route("/cloud/v1/billing/stripe/webhook", post(cloud_billing::webhook))
        .route("/", get(|State(app): State<Arc<App>>| async move { sender_page(&app) }))
        .route(
            "/pressjet-icon.svg",
            get(|| async { asset(include_str!("ui/pressjet-icon.svg"), "image/svg+xml") }),
        )
        .route("/sign", get(signing_page))
        .route("/firmar", get(signing_page))
        .route(
            "/signing.js",
            get(|| async {
                asset(include_str!("ui/signing.js"), "text/javascript; charset=utf-8")
            }),
        )
        .route(
            "/cloud-email-access.js",
            get(|| async {
                asset(include_str!("ui/cloud-email-access.js"), "text/javascript; charset=utf-8")
            }),
        )
        .route(
            "/cloud-team-invitation.js",
            get(|| async {
                asset(include_str!("ui/cloud-team-invitation.js"), "text/javascript; charset=utf-8")
            }),
        )
        .route(
            "/cloud-public-form.js",
            get(|| async {
                asset(include_str!("ui/cloud-public-form.js"), "text/javascript; charset=utf-8")
            }),
        )
        .route(
            "/cloud-workspace-home.js",
            get(|| async {
                asset(include_str!("ui/cloud-workspace-home.js"), "text/javascript; charset=utf-8")
            }),
        )
        .route(
            "/cloud-reports.js",
            get(|| async {
                asset(include_str!("ui/cloud-reports.js"), "text/javascript; charset=utf-8")
            }),
        )
        .route(
            "/cloud-registration.js",
            get(|| async {
                asset(include_str!("ui/cloud-registration.js"), "text/javascript; charset=utf-8")
            }),
        )
        .route(
            "/cloud-verification.js",
            get(|| async {
                asset(include_str!("ui/cloud-verification.js"), "text/javascript; charset=utf-8")
            }),
        )
        .route(
            "/cloud-workspace-privacy.js",
            get(|| async {
                asset(
                    include_str!("ui/cloud-workspace-privacy.js"),
                    "text/javascript; charset=utf-8",
                )
            }),
        )
        .route(
            "/cloud-workspace-security.js",
            get(|| async {
                asset(
                    include_str!("ui/cloud-workspace-security.js"),
                    "text/javascript; charset=utf-8",
                )
            }),
        )
        .route(
            "/cloud-workspace-settings.js",
            get(|| async {
                asset(
                    include_str!("ui/cloud-workspace-settings.js"),
                    "text/javascript; charset=utf-8",
                )
            }),
        )
        .route(
            "/cloud-workspace-templates.js",
            get(|| async {
                asset(
                    include_str!("ui/cloud-workspace-templates.js"),
                    "text/javascript; charset=utf-8",
                )
            }),
        )
        .route(
            "/cloud-workspace-administration.js",
            get(|| async {
                asset(
                    include_str!("ui/cloud-workspace-administration.js"),
                    "text/javascript; charset=utf-8",
                )
            }),
        )
        .route(
            "/cloud-workflows.js",
            get(|| async {
                asset(include_str!("ui/cloud-workflows.js"), "text/javascript; charset=utf-8")
            }),
        )
        .route(
            "/cloud-organization.js",
            get(|| async {
                asset(include_str!("ui/cloud-organization.js"), "text/javascript; charset=utf-8")
            }),
        )
        .route(
            "/signing.css",
            get(|| async { asset(include_str!("ui/signing.css"), "text/css; charset=utf-8") }),
        )
        .merge(sessions)
        .merge(sender)
        .merge(invitation)
        .layer(middleware::from_fn(integration_keys::restrict))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .layer(middleware::map_response(|mut response: Response| async move {
            let headers = response.headers_mut();
            headers.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
            headers.insert(header::REFERRER_POLICY, "no-referrer".parse().unwrap());
            headers.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
            headers
                .entry(header::CONTENT_SECURITY_POLICY)
                .or_insert_with(|| signing_policy("'none'", ""));
            response
        }))
        .with_state(app)
}

async fn workspace(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    workspace_page(&app, &headers, "/?next=workspace", |actor| {
        let name = html_text(actor.organization_name.as_deref().unwrap_or(&actor.workspace.project));
        let organization = if actor.organization_admin() {
            r#"<a class="button secondary" href="/workspace/organization">Organization and billing</a>"#
        } else {
            ""
        };
        let team = if actor.team_admin() {
            r#"<a class="button secondary" href="/workspace/team">Manage team</a>"#
        } else {
            ""
        };
        let label = if actor.can_edit() { "Send for signature" } else { "View agreements" };
        let workflows = if actor.member.is_none() || actor.team_admin() {
            r#"<a class="button secondary" href="/workspace/templates">Templates and forms</a>
            <a class="button secondary" href="/workspace/workflows">Design a workflow</a>
            <a class="button secondary" href="/workspace/administration">Workspace administration</a>
            <a class="button secondary" href="/workspace/settings">Workspace settings</a>"#
        } else {
            ""
        };
        let html = include_str!("ui/workspace.html")
            .replacen("{{organization_link}}", organization, 1)
            .replacen("{{team_link}}", team, 1)
            .replacen("{{signing_label}}", label, 1)
            .replacen("{{workflows_link}}", workflows, 1)
            .replacen("{{email_workspaces}}", if actor.email_identity.is_some() { "true" } else { "false" }, 1)
            .replacen("{{account_security}}", if actor.member.is_some() {
                r#"<a class="button secondary" href="/workspace/security">Account security</a>"#
            } else { "" }, 1)
            .replacen("{{project}}", &name, 1);
        Html(workspace_nav(&html, Some(actor))).into_response()
    })
    .await
}

async fn workspace_signing(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    workspace_page(&app, &headers, "/?next=signing", |_| sender_page(&app)).await
}

async fn workspace_workflows(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    workspace_page(&app, &headers, "/?next=workspace", |actor| {
        if actor.member.is_none() || actor.team_admin() {
            workspace_html(include_str!("ui/workflows.html"), Some(actor))
        } else {
            StatusCode::FORBIDDEN.into_response()
        }
    })
    .await
}

async fn workspace_templates(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    workspace_page(&app, &headers, "/?next=workspace", |actor| {
        if actor.member.is_none() || actor.team_admin() {
            workspace_html(include_str!("ui/workspace-templates.html"), Some(actor))
        } else {
            StatusCode::FORBIDDEN.into_response()
        }
    })
    .await
}

async fn workspace_settings_page(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    workspace_page(&app, &headers, "/?next=workspace", |actor| {
        if actor.member.is_none() || actor.team_admin() {
            workspace_html(include_str!("ui/workspace-settings.html"), Some(actor))
        } else {
            StatusCode::FORBIDDEN.into_response()
        }
    })
    .await
}

async fn workspace_administration(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    workspace_page(&app, &headers, "/?next=workspace", |actor| {
        if actor.team_admin() {
            workspace_html(include_str!("ui/workspace-administration.html"), Some(actor))
        } else {
            StatusCode::FORBIDDEN.into_response()
        }
    })
    .await
}

async fn workspace_privacy(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    workspace_page(&app, &headers, "/?next=workspace", |actor| {
        if actor.team_admin() {
            workspace_html(include_str!("ui/workspace-privacy.html"), Some(actor))
        } else {
            StatusCode::FORBIDDEN.into_response()
        }
    })
    .await
}

async fn workspace_organization(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    workspace_page(&app, &headers, "/?next=workspace", |actor| {
        if actor.organization_admin() {
            workspace_html(include_str!("ui/organization.html"), Some(actor))
        } else {
            StatusCode::FORBIDDEN.into_response()
        }
    })
    .await
}

async fn workspace_reports(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    workspace_page(&app, &headers, "/?next=workspace", |actor| {
        let scope = if actor.organization_admin() {
            "<option value=\"organization\">Organization</option>"
        } else {
            ""
        };
        Html(workspace_nav(
            &include_str!("ui/reports.html").replace("{{organization_scope}}", scope),
            Some(actor),
        ))
        .into_response()
    })
    .await
}

async fn workspace_team(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    workspace_page(&app, &headers, "/?next=workspace", |actor| {
        if actor.team_admin() {
            let choices: String = app
                .oidc
                .iter()
                .filter(|(_, provider)| {
                    provider.workspace() == Some(actor.workspace.project.as_str())
                })
                .map(|(id, provider)| {
                    format!("<option value=\"{id}\">{}</option>", html_text(&provider.label))
                })
                .collect();
            let public = actor.organization_name.is_some();
            let invite = if public && app.email_access.enabled() { "" } else { " hidden" };
            let manual = if public { " hidden" } else { "" };
            Html(workspace_nav(
                &include_str!("ui/team.html")
                    .replace("{{invite_visibility}}", invite)
                    .replace("{{manual_visibility}}", manual)
                    .replace("{{oidc_choices}}", &choices),
                Some(actor),
            ))
            .into_response()
        } else {
            StatusCode::FORBIDDEN.into_response()
        }
    })
    .await
}

async fn workspace_security(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    // This page also opens before a session exists (to finish two-factor setup), so the
    // sidebar keeps only the links every signed-in person can open when no actor is known.
    let actor = sessions::current_actor(&app, &headers).await.ok();
    workspace_html(include_str!("ui/workspace-security.html"), actor.as_ref())
}

fn workspace_html(html: &str, actor: Option<&Actor<'_>>) -> Response {
    Html(workspace_nav(html, actor)).into_response()
}

/// Removes sidebar links the actor cannot open, using the same rules as the page routes.
fn workspace_nav(html: &str, actor: Option<&Actor<'_>>) -> String {
    let team_admin = actor.is_some_and(|actor| actor.team_admin());
    let editor = actor.is_some_and(|actor| actor.member.is_none() || actor.team_admin());
    let organization = actor.is_some_and(|actor| actor.organization_admin());
    let member = actor.is_none_or(|actor| actor.member.is_some());
    let allowed = |path: &str| match path {
        "/workspace/templates" | "/workspace/workflows" | "/workspace/settings" => editor,
        "/workspace/team" | "/workspace/administration" | "/workspace/privacy" => team_admin,
        "/workspace/security" => member,
        "/workspace/organization" => organization,
        _ => true,
    };
    let mut kept: Vec<&str> = Vec::new();
    for line in html.lines() {
        if let Some(rest) = line.strip_prefix("<li><a href=\"")
            && !allowed(rest.split('"').next().unwrap_or_default())
        {
            continue;
        }
        if line == "<p class=\"side-label\">Organization</p>" && !organization {
            continue;
        }
        kept.push(line);
    }
    kept.join("\n")
}

async fn workspace_page(
    app: &App,
    headers: &HeaderMap,
    sign_in: &'static str,
    render: impl FnOnce(&Actor<'_>) -> Response,
) -> Response {
    match sessions::current_actor(app, headers).await {
        Ok(actor) => render(&actor),
        Err(Failure(_, mfa::REQUIRED, _)) => Redirect::to("/workspace/security").into_response(),
        Err(Failure(StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN, ..)) => {
            Redirect::to(sign_in).into_response()
        }
        Err(error) => error.into_response(),
    }
}

async fn signing_page(State(app): State<Arc<App>>) -> Response {
    signing_view(&app, None)
}

fn signing_policy(ancestor: &str, frame_origin: &str) -> HeaderValue {
    HeaderValue::from_str(&format!(
        "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' blob:; connect-src 'self'; frame-src blob: {frame_origin}; base-uri 'none'; frame-ancestors {ancestor}; form-action 'none'"
    )).expect("signing origins are validated")
}

fn signing_view(app: &App, ancestor: Option<&str>) -> Response {
    let widget = app.certificate_providers.eid_widget.as_ref();
    let widget_origin = widget.map(|url| url.origin().ascii_serialization());
    let html = include_str!("ui/sign.html")
        .replace("{{embed_origin}}", ancestor.unwrap_or_default())
        .replace("{{eid_widget}}", widget.map_or("", |url| url.as_str()));
    let mut response = Html(html).into_response();
    response.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        signing_policy(ancestor.unwrap_or("'none'"), widget_origin.as_deref().unwrap_or_default()),
    );
    response
}

fn html_text(value: &str) -> String {
    value.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn sender_page(app: &App) -> Response {
    let mut links = String::new();
    for (id, provider) in &app.oidc {
        links.push_str(&format!(
            "<a class=\"button secondary\" href=\"{}\">Sign in with {}</a>",
            oidc::path(id, "start"),
            html_text(&provider.label),
        ));
    }
    if app.email_access.enabled() {
        links
            .push_str(r#"<a class="button secondary" href="/email-access">Sign in with email</a>"#);
    }
    let options = if links.is_empty() {
        String::new()
    } else {
        format!("<div class=\"actions\">{links}</div>")
    };
    let signup =
        if app.email_access.signup() || super::oidc::signup_providers(&app.oidc).next().is_some() {
            r#"<p>New to PressJet Cloud? <a href="/register">Create a company workspace</a></p>"#
        } else {
            ""
        };
    Html(
        include_str!("ui/sender.html")
            .replace("{{signup_link}}", signup)
            .replace("{{oidc_links}}", &options),
    )
    .into_response()
}

async fn registration_page(State(app): State<Arc<App>>) -> Response {
    let providers: Vec<_> = super::oidc::signup_providers(&app.oidc).collect();
    if !app.email_access.signup() && providers.is_empty() {
        return Failure::missing().into_response();
    }
    let email = if app.email_access.signup()
        || providers.iter().any(|provider| provider.method.is_some())
    {
        r#"<label>Work email <input type="email" autocomplete="email" name="email" maxlength="254"></label>"#
    } else {
        ""
    };
    let mut buttons = String::new();
    for provider in providers {
        buttons.push_str(&format!(
            "<button class=\"secondary\" type=\"submit\" value=\"{}\">Continue with {}</button>",
            provider.method.map_or("oidc", super::oidc::Method::key),
            html_text(&provider.label),
        ));
    }
    if app.email_access.signup() {
        buttons.push_str(
            r#"<button class="secondary" type="submit" value="email">Continue with email</button>"#,
        );
    }
    Html(
        include_str!("ui/register.html")
            .replace("{{email_option}}", email)
            .replace("{{oidc_options}}", &buttons),
    )
    .into_response()
}

async fn email_access_page(State(app): State<Arc<App>>) -> Response {
    if app.email_access.enabled() || email_access::social_enabled(&app) {
        let visibility = if app.email_access.enabled() { "" } else { " hidden" };
        Html(include_str!("ui/email-access.html").replace("{{request_visibility}}", visibility))
            .into_response()
    } else {
        Failure::missing().into_response()
    }
}

async fn team_invitation_page(State(app): State<Arc<App>>) -> Response {
    if app.email_access.enabled() {
        page(include_str!("ui/team-invitation.html"))
    } else {
        Failure::missing().into_response()
    }
}

fn page(html: &'static str) -> Response {
    asset(html, "text/html; charset=utf-8")
}

fn asset(text: &'static str, media: &'static str) -> Response {
    ([(header::CONTENT_TYPE, media)], text).into_response()
}
