//! Single-use access links issued by the customer's backend and browser-only panel sessions.

use std::borrow::Cow;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::keys::{Digest32, Key};

use super::super::{App, Project, digest, new_id, oidc::Scope};
use super::cloud_team::{Member, Role};
use super::{Actor, Failure, Result, bearer, grant, read_body};

const TICKET_SECONDS: i32 = 300;
pub(super) const SESSION_SECONDS: i32 = 8 * 3600;
const LOGIN_NEEDED: &str = "panel_session_required";

fn unauthorized(code: &'static str) -> Failure {
    Failure::new(StatusCode::UNAUTHORIZED, code)
}

pub(super) fn service_key(app: &App, headers: &HeaderMap) -> Result<Arc<Key>> {
    let key = app.keys.find(bearer(headers)?).ok_or_else(|| unauthorized("credential_invalid"))?;
    grant(app, &key)?;
    Ok(key)
}

pub(super) fn token_is_well_formed(token: &str) -> bool {
    token.len() == 32
        && token.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn cookie_name(secure: bool) -> &'static str {
    if secure { "__Host-pressjet-panel" } else { "pressjet-panel" }
}

pub(super) fn named_cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|part| part.trim().split_once('='))
        .find_map(|(cookie, token)| {
            (cookie == name && token_is_well_formed(token)).then_some(token)
        })
}

pub(super) fn cookie_token(headers: &HeaderMap, secure: bool) -> Option<&str> {
    named_cookie(headers, cookie_name(secure))
}

pub(super) fn cookie(secure: bool, token: &str, seconds: i32) -> HeaderValue {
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

fn stored_actor<'a>(app: &'a App, row: &tokio_postgres::Row) -> Result<(Actor<'a>, Digest32)> {
    let bytes: &[u8] = row.get(0);
    let digest = bytes.try_into().map_err(|_| Failure::internal())?;
    let key_digest = if let Some(binding) = row.get::<_, Option<&str>>(6) {
        let provider = app
            .oidc
            .values()
            .find(|provider| provider.binding == binding && provider.session_key() == digest)
            .ok_or_else(|| unauthorized(LOGIN_NEEDED))?;
        match provider.scope {
            Scope::Workspace { key, .. } => key,
            Scope::Public { .. } => return public_actor(row).map(|actor| (actor, digest)),
        }
    } else {
        digest
    };
    let key = app.keys.find_digest(&key_digest).ok_or_else(|| unauthorized(LOGIN_NEEDED))?;
    let workspace = grant(app, key)?;
    if workspace.project != row.get::<_, &str>(1) {
        return Err(unauthorized(LOGIN_NEEDED));
    }
    let member = if let Some(id) = row.get::<_, Option<String>>(2) {
        if !(workspace.team_admin || workspace.organization_admin) {
            return Err(unauthorized(LOGIN_NEEDED));
        }
        let role = row.get::<_, Option<&str>>(5).ok_or_else(|| unauthorized(LOGIN_NEEDED))?;
        Some(Member {
            id,
            role: Role::stored(role)?,
            access_version: row.get(3),
            display_name: row.get(4),
        })
    } else {
        None
    };
    Ok((
        Actor {
            workspace: Cow::Borrowed(workspace),
            organization_name: None,
            email_identity: None,
            key_id: key.id.clone(),
            verification_codes: member.is_none() && key.sign_verification_codes,
            member,
        },
        digest,
    ))
}

fn public_actor(row: &tokio_postgres::Row) -> Result<Actor<'static>> {
    let name: String = row.get::<_, Option<_>>(7).ok_or_else(|| unauthorized(LOGIN_NEEDED))?;
    let id: String = row.get(2);
    let project: String = row.get(1);
    let role = Role::stored(row.get(5))?;
    let is_owner: bool = row.get(9);
    let email_identity = row.get::<_, bool>(8).then(|| row.get(10));
    Ok(Actor {
        workspace: Cow::Owned(Project {
            organization_admin: is_owner,
            ..Project::registered(project)
        }),
        organization_name: Some(name),
        email_identity,
        key_id: id.clone(),
        verification_codes: false,
        member: Some(Member { id, display_name: row.get(4), role, access_version: row.get(3) }),
    })
}

fn profile(actor: &Actor<'_>) -> Value {
    let mut profile = json!({"project": actor.workspace.project});
    if let Some(name) = &actor.organization_name {
        profile["organizationName"] = json!(name);
    }
    if let Some(member) = &actor.member {
        profile["member"] =
            json!({"id": member.id, "displayName": member.display_name, "role": member.role});
    }
    profile
}

pub(super) struct FactorState {
    pub enrolled: bool,
    pub required: bool,
    pub verified: bool,
}

pub(super) fn session_token<'a>(app: &App, headers: &'a HeaderMap) -> Result<&'a str> {
    cookie_token(headers, true)
        .filter(|_| app.allow_panel_preview || app.panel_origin.starts_with("https://"))
        .or_else(|| {
            (!app.panel_origin.starts_with("https://"))
                .then(|| cookie_token(headers, false))
                .flatten()
        })
        .ok_or_else(|| unauthorized(LOGIN_NEEDED))
}

pub(super) async fn current_actor<'a>(app: &'a App, headers: &HeaderMap) -> Result<Actor<'a>> {
    let (actor, factor) = account(app, session_token(app, headers)?).await?;
    if (factor.enrolled || factor.required) && !factor.verified {
        return Err(Failure::new(StatusCode::FORBIDDEN, super::mfa::REQUIRED));
    }
    Ok(actor)
}

pub(super) async fn account<'a>(app: &'a App, token: &str) -> Result<(Actor<'a>, FactorState)> {
    let row = app
        .db
        .get()
        .await?
        .query_opt(
            "SELECT g.key_digest, g.project, g.member_id, g.member_access_version, g.display_name,
                    g.role, t.oidc_binding, o.display_name, t.email_access,
                    COALESCE(r.owner_id = g.member_id,false), m.oidc_identity,
                    COALESCE(f.enrolled,false), COALESCE(p.require_mfa,false), t.mfa_verified_at IS NOT NULL
         FROM signing_panel_scoped_grants g JOIN signing_panel_tokens t USING (token_sha)
         LEFT JOIN signing_cloud_registrations r ON r.workspace_id = g.project
         LEFT JOIN signing_cloud_workspaces w ON w.id = r.workspace_id
         LEFT JOIN signing_cloud_organizations o ON o.id = w.organization_id AND g.role IS NOT NULL
         LEFT JOIN signing_cloud_members m ON m.workspace_id = g.project AND m.id = g.member_id
         LEFT JOIN signing_cloud_authenticators f ON f.project=g.project AND f.member_id=g.member_id
         LEFT JOIN signing_cloud_security_policies p ON p.project=g.project AND g.member_id IS NOT NULL
         WHERE g.token_sha = $1 AND g.kind = 'session' AND g.expires_at > clock_timestamp()",
            &[&digest(token.as_bytes())],
        )
        .await?
        .ok_or_else(|| unauthorized(LOGIN_NEEDED))?;
    let factor =
        FactorState { enrolled: row.get(11), required: row.get(12), verified: row.get(13) };
    let actor = if row.get::<_, bool>(8) {
        if !app.email_access.enabled() {
            return Err(unauthorized(LOGIN_NEEDED));
        }
        public_actor(&row)?
    } else {
        stored_actor(app, &row)?.0
    };
    Ok((actor, factor))
}

pub(super) async fn workspaces(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let actor = current_actor(&app, &headers).await?;
    let identity = actor.email_identity.as_deref().ok_or_else(Failure::missing)?;
    let rows = app
        .db
        .get()
        .await?
        .query(
            "SELECT m.workspace_id, o.display_name FROM signing_cloud_members m
         JOIN signing_cloud_registrations r ON r.workspace_id = m.workspace_id
         JOIN signing_cloud_workspaces w ON w.id = r.workspace_id
         JOIN signing_cloud_organizations o ON o.id = w.organization_id
         WHERE m.oidc_identity = $1 AND m.active ORDER BY o.display_name, m.workspace_id",
            &[&identity],
        )
        .await?;
    let workspaces: Vec<_> = rows
        .into_iter()
        .map(|row| json!({"id": row.get::<_, &str>(0), "displayName": row.get::<_, &str>(1)}))
        .collect();
    Ok(Json(json!({"workspaces": workspaces, "current": actor.workspace.project})))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WorkspaceSwitch {
    workspace_id: String,
}

pub(super) async fn switch_workspace(
    State(app): State<Arc<App>>,
    request: Request,
) -> Result<Response> {
    let secure = require_panel_origin(&app, request.headers())?;
    let actor = current_actor(&app, request.headers()).await?;
    let identity = actor.email_identity.as_deref().ok_or_else(Failure::missing)?;
    let token =
        cookie_token(request.headers(), secure).ok_or_else(|| unauthorized(LOGIN_NEEDED))?;
    let token_sha = digest(token.as_bytes());
    let (_, input): (_, WorkspaceSwitch) = super::read_body_limited(&app, request, 1024).await?;
    // Changing workspaces preserves the original session expiry. Recheck both memberships
    // against the session so a concurrent revocation cannot restore access.
    let updated = app.db.get().await?.execute(
        "UPDATE signing_panel_tokens t
         SET project = target.workspace_id, member_id = target.id, member_access_version = target.access_version,
             mfa_verified_at = CASE WHEN t.project=target.workspace_id THEN t.mfa_verified_at END
         FROM signing_cloud_members target
         JOIN signing_cloud_registrations r ON r.workspace_id = target.workspace_id
         WHERE t.token_sha = $1 AND t.kind = 'session' AND t.email_access AND t.expires_at > clock_timestamp()
           AND target.workspace_id = $2 AND target.oidc_identity = $3 AND target.active
           AND EXISTS (SELECT 1 FROM signing_cloud_members source
               WHERE source.workspace_id = t.project AND source.id = t.member_id AND source.active
                 AND source.access_version = t.member_access_version AND source.oidc_identity = $3)",
        &[&token_sha, &input.workspace_id, &identity],
    ).await?;
    if updated == 0 {
        return Err(Failure::missing());
    }
    Ok(StatusCode::NO_CONTENT.into_response())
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
    issue_link(&app, &headers, None).await
}

pub(super) async fn issue_member(
    State(app): State<Arc<App>>,
    Path(member): Path<String>,
    headers: HeaderMap,
) -> Result<(StatusCode, Json<Value>)> {
    issue_link(&app, &headers, Some(&member)).await
}

async fn issue_link(
    app: &App,
    headers: &HeaderMap,
    member: Option<&str>,
) -> Result<(StatusCode, Json<Value>)> {
    let key = service_key(app, headers)?;
    let project = grant(app, &key)?;
    if member.is_some() && !(project.team_admin || project.organization_admin) {
        return Err(Failure::new(StatusCode::FORBIDDEN, "team_admin_required"));
    }
    let ticket = new_id()?;
    let connection = app.db.get().await?;
    connection
        .execute("DELETE FROM signing_panel_tokens WHERE expires_at <= clock_timestamp()", &[])
        .await?;
    let inserted = connection.execute(
        "INSERT INTO signing_panel_tokens (token_sha, key_digest, project, kind, expires_at, member_id, member_access_version)
         SELECT $1,$2,$3,'ticket',clock_timestamp() + make_interval(secs => $4::int),$5,m.access_version
         FROM (SELECT 1) candidate
         LEFT JOIN signing_cloud_members m ON m.workspace_id = $3 AND m.id = $5 AND m.active
         WHERE $5::text IS NULL OR m.id IS NOT NULL",
        &[&digest(ticket.as_bytes()), &&key.cache_scope[..], &project.project, &TICKET_SECONDS, &member],
    ).await?;
    if inserted == 0 {
        return Err(Failure::missing());
    }
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "url": format!("{}/#login={ticket}", app.panel_origin), "expiresIn": TICKET_SECONDS,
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
            "SELECT key_digest, project, member_id, member_access_version, display_name, role, NULL::text FROM signing_panel_grants
         WHERE token_sha = $1 AND kind = 'ticket' AND expires_at > clock_timestamp()",
            &[&ticket],
        )
        .await?
        .ok_or_else(|| unauthorized("panel_link_invalid"))?;
    let (actor, _) = stored_actor(&app, &row)?;
    Ok(Json(profile(&actor)))
}

pub(super) async fn current(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let actor = current_actor(&app, &headers).await?;
    Ok(Json(profile(&actor)))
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
    let (actor, key_digest) = if let Some(key) = key {
        (
            Actor {
                workspace: Cow::Borrowed(grant(&app, &key)?),
                organization_name: None,
                email_identity: None,
                key_id: key.id.clone(),
                verification_codes: key.sign_verification_codes,
                member: None,
            },
            key.cache_scope,
        )
    } else {
        let row = tx
            .query_opt(
                "WITH ticket AS (
                 DELETE FROM signing_panel_tokens WHERE token_sha = $1 AND kind = 'ticket'
                   AND expires_at > clock_timestamp()
                 RETURNING key_digest, project, member_id, member_access_version, oidc_binding
             )
             SELECT t.key_digest, t.project, t.member_id, t.member_access_version, m.display_name, m.role, t.oidc_binding
             FROM ticket t LEFT JOIN signing_cloud_members m ON m.workspace_id = t.project
               AND m.id = t.member_id AND m.active AND m.access_version = t.member_access_version",
                &[&ticket],
            )
            .await?
            .ok_or_else(|| unauthorized("panel_link_invalid"))?;
        stored_actor(&app, &row)?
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
        "INSERT INTO signing_panel_tokens (token_sha, key_digest, project, kind, expires_at, member_id, member_access_version)
         VALUES ($1,$2,$3,'session',clock_timestamp() + make_interval(secs => $4::int),$5,$6)",
        &[&digest(token.as_bytes()), &&key_digest[..], &actor.workspace.project, &SESSION_SECONDS,
          &actor.owner(), &actor.member.as_ref().map(|member| member.access_version)],
    )
    .await?;
    tx.commit().await?;
    Ok(([(header::SET_COOKIE, cookie(secure, &token, SESSION_SECONDS))], Json(profile(&actor)))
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
