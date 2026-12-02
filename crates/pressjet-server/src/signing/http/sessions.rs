//! Single-use access links issued by the customer's backend and browser-only panel sessions.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::keys::{Digest32, Key};

use super::super::{App, Project, digest, new_id};
use super::{Failure, Result, bearer, grant, read_body};

const TICKET_SECONDS: i32 = 300;
const SESSION_SECONDS: i32 = 8 * 3600;
const LOGIN_NEEDED: &str = "panel_session_required";

fn unauthorized(code: &'static str) -> Failure {
    Failure::new(StatusCode::UNAUTHORIZED, code)
}

pub(super) fn service_key(app: &App, headers: &HeaderMap) -> Result<Arc<Key>> {
    let key = app.keys.find(bearer(headers)?).ok_or_else(|| unauthorized("credential_invalid"))?;
    grant(app, &key)?;
    Ok(key)
}

fn token_is_well_formed(token: &str) -> bool {
    token.len() == 32
        && token.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn cookie_name(secure: bool) -> &'static str {
    if secure { "__Host-pressjet-panel" } else { "pressjet-panel" }
}

fn cookie_token(headers: &HeaderMap, secure: bool) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|part| part.trim().split_once('='))
        .find_map(|(name, token)| {
            (name == cookie_name(secure) && token_is_well_formed(token)).then_some(token)
        })
}

fn cookie(secure: bool, token: &str, seconds: i32) -> HeaderValue {
    let transport = if secure { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={seconds}{transport}",
        cookie_name(secure),
    ))
    .expect("panel tokens are base64url")
}

pub(super) fn require_panel_origin(app: &App, headers: &HeaderMap) -> Result<bool> {
    let origin = headers.get(header::ORIGIN).and_then(|value| value.to_str().ok());
    if origin == Some(app.panel_origin.as_str()) {
        return Ok(app.panel_origin.starts_with("https://"));
    }
    // Preview proxies can strip browser metadata. The sender UI sets a
    // same-origin request header that cross-origin browsers cannot send because
    // the panel endpoints grant no CORS preflight. Explicit cross-site metadata
    // and opaque origins still fail, and configured production origins stay exact.
    let site = headers.get("sec-fetch-site");
    let panel_header = headers.get("x-pressjet-panel").is_some_and(|value| value == "1");
    let https_origin = origin.is_some_and(|value| {
        url::Url::parse(value)
            .is_ok_and(|url| url.scheme() == "https" && url.origin().ascii_serialization() == value)
    });
    if app.allow_panel_preview
        && (https_origin || (origin.is_none() && panel_header))
        && site.map_or(panel_header, |value| value == "same-origin")
    {
        return Ok(true);
    }
    Err(Failure::new(StatusCode::FORBIDDEN, "panel_origin_required"))
}

fn stored_grant<'a>(app: &'a App, row: &tokio_postgres::Row) -> Result<(&'a Project, Digest32)> {
    stored_key(app, row).map(|(project, digest, _)| (project, digest))
}

/// The project a stored session acts for, its key's digest, and whether that key may obtain
/// signed verification codes.
fn stored_key<'a>(
    app: &'a App,
    row: &tokio_postgres::Row,
) -> Result<(&'a Project, Digest32, bool)> {
    let bytes: &[u8] = row.get(0);
    let digest = bytes.try_into().map_err(|_| Failure::internal())?;
    let key = app.keys.find_digest(&digest).ok_or_else(|| unauthorized(LOGIN_NEEDED))?;
    let project = grant(app, key)?;
    if project.project != row.get::<_, &str>(1) {
        return Err(unauthorized(LOGIN_NEEDED));
    }
    Ok((project, digest, key.sign_verification_codes))
}

pub(super) async fn current_project<'a>(app: &'a App, headers: &HeaderMap) -> Result<&'a Project> {
    current_grant(app, headers).await.map(|(project, _)| project)
}

/// As [`current_project`], with whether the session's key may obtain signed verification codes.
pub(super) async fn current_grant<'a>(
    app: &'a App,
    headers: &HeaderMap,
) -> Result<(&'a Project, bool)> {
    let token = cookie_token(headers, true)
        .filter(|_| app.allow_panel_preview || app.panel_origin.starts_with("https://"))
        .or_else(|| {
            (!app.panel_origin.starts_with("https://"))
                .then(|| cookie_token(headers, false))
                .flatten()
        })
        .ok_or_else(|| unauthorized(LOGIN_NEEDED))?;
    let row = app
        .db
        .get()
        .await?
        .query_opt(
            "SELECT key_digest, project FROM signing_panel_tokens
         WHERE token_sha = $1 AND kind = 'session' AND expires_at > clock_timestamp()",
            &[&digest(token.as_bytes())],
        )
        .await?
        .ok_or_else(|| unauthorized(LOGIN_NEEDED))?;
    stored_key(app, &row).map(|(project, _, sign)| (project, sign))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ticket {
    ticket: String,
}

async fn browser_ticket(app: &App, request: Request) -> Result<String> {
    let (_, body): (_, Ticket) = read_body(app, request).await?;
    if !token_is_well_formed(&body.ticket) {
        return Err(unauthorized("panel_link_invalid"));
    }
    Ok(digest(body.ticket.as_bytes()))
}

pub(super) async fn issue(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
) -> Result<(StatusCode, Json<Value>)> {
    let key = service_key(&app, &headers)?;
    let project = grant(&app, &key)?;
    let ticket = new_id()?;
    let connection = app.db.get().await?;
    connection
        .execute("DELETE FROM signing_panel_tokens WHERE expires_at <= clock_timestamp()", &[])
        .await?;
    connection
        .execute(
            "INSERT INTO signing_panel_tokens (token_sha, key_digest, project, kind, expires_at)
         VALUES ($1,$2,$3,'ticket',clock_timestamp() + make_interval(secs => $4::int))",
            &[&digest(ticket.as_bytes()), &&key.cache_scope[..], &project.project, &TICKET_SECONDS],
        )
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "url": format!("{}/#login={ticket}", app.panel_origin),
            "expiresIn": TICKET_SECONDS,
        })),
    ))
}

pub(super) async fn inspect(State(app): State<Arc<App>>, request: Request) -> Result<Json<Value>> {
    require_panel_origin(&app, request.headers())?;
    let ticket = browser_ticket(&app, request).await?;
    let row = app
        .db
        .get()
        .await?
        .query_opt(
            "SELECT key_digest, project FROM signing_panel_tokens
         WHERE token_sha = $1 AND kind = 'ticket' AND expires_at > clock_timestamp()",
            &[&ticket],
        )
        .await?
        .ok_or_else(|| unauthorized("panel_link_invalid"))?;
    let (project, _) = stored_grant(&app, &row)?;
    Ok(Json(json!({"project": project.project})))
}

pub(super) async fn current(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let project = current_project(&app, &headers).await?;
    Ok(Json(json!({"project": project.project})))
}

pub(super) async fn open(State(app): State<Arc<App>>, request: Request) -> Result<Response> {
    let secure = require_panel_origin(&app, request.headers())?;
    let previous = cookie_token(request.headers(), secure).map(|token| digest(token.as_bytes()));
    let key = if request.headers().contains_key(header::AUTHORIZATION) {
        Some(service_key(&app, request.headers())?)
    } else {
        None
    };
    let ticket = if key.is_none() { Some(browser_ticket(&app, request).await?) } else { None };
    let mut connection = app.db.get().await?;
    let tx = connection.transaction().await?;
    let (project, key_digest) = if let Some(key) = key {
        (grant(&app, &key)?, key.cache_scope)
    } else {
        let row = tx
            .query_opt(
                "DELETE FROM signing_panel_tokens
             WHERE token_sha = $1 AND kind = 'ticket' AND expires_at > clock_timestamp()
             RETURNING key_digest, project",
                &[&ticket],
            )
            .await?
            .ok_or_else(|| unauthorized("panel_link_invalid"))?;
        stored_grant(&app, &row)?
    };
    if let Some(previous) = previous {
        tx.execute(
            "DELETE FROM signing_panel_tokens WHERE token_sha = $1 AND kind = 'session'",
            &[&previous],
        )
        .await?;
    }
    let token = new_id()?;
    tx.execute(
        "INSERT INTO signing_panel_tokens (token_sha, key_digest, project, kind, expires_at)
         VALUES ($1,$2,$3,'session',clock_timestamp() + make_interval(secs => $4::int))",
        &[&digest(token.as_bytes()), &&key_digest[..], &project.project, &SESSION_SECONDS],
    )
    .await?;
    tx.commit().await?;
    Ok((
        [(header::SET_COOKIE, cookie(secure, &token, SESSION_SECONDS))],
        Json(json!({"project": project.project})),
    )
        .into_response())
}

pub(super) async fn logout(State(app): State<Arc<App>>, headers: HeaderMap) -> Result<Response> {
    let secure = require_panel_origin(&app, &headers)?;
    if let Some(token) = cookie_token(&headers, secure) {
        app.db
            .get()
            .await?
            .execute(
                "DELETE FROM signing_panel_tokens WHERE token_sha = $1 AND kind = 'session'",
                &[&digest(token.as_bytes())],
            )
            .await?;
    }
    Ok((StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie(secure, "", 0))]).into_response())
}
