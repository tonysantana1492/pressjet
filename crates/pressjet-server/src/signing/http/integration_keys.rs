use std::borrow::Cow;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Value, json};

use super::super::{App, digest, new_id};
use super::{Actor, Failure, Result, bearer, cloud_team, mfa, read_body_limited, runtime_project};

const READ: &str = "pj_ws_read_";
const SEND: &str = "pj_ws_send_";

pub(super) fn supplied(headers: &HeaderMap) -> Option<&str> {
    bearer(headers).ok().filter(|value| value.starts_with(READ) || value.starts_with(SEND))
}

pub(super) fn read_only(headers: &HeaderMap) -> bool {
    supplied(headers).is_some_and(|key| key.starts_with(READ))
}

/// Tenant-issued credentials never enter administrative, legacy, invitation, or login routes.
pub(super) async fn restrict(request: Request, next: Next) -> Response {
    if let Some(key) = supplied(request.headers()) {
        let mut path = request.uri().path().split('/');
        let parts: Vec<_> = path.by_ref().take(12).collect();
        let (read, write) = match parts.as_slice() {
            ["", "cloud", "v1", "envelopes"] => (true, true),
            [
                "",
                "cloud",
                "v1",
                "envelopes:generate-and-send" | "documents:render" | "documents",
            ] => (false, true),
            ["", "cloud", "v1", "envelopes", _] => (true, false),
            ["", "cloud", "v1", "operations", _] => (key.starts_with(SEND), false),
            ["", "cloud", "v1", "envelopes", _, "events", "stream"] => (true, false),
            ["", "cloud", "v1", "documents", _, "fields"] => (false, true),
            ["", "cloud", "v1", "documents", _, "pages", _] => (true, false),
            [
                "",
                "cloud",
                "v1",
                "envelopes",
                _,
                "events" | "thumbnail" | "pdf" | "certificate" | "evidence",
            ] => (true, false),
            ["", "cloud", "v1", "envelopes", _, "deadline"] => (false, true),
            ["", "cloud", "v1", "envelopes", _, "documents", _, "pdf" | "original"] => {
                (true, false)
            }
            ["", "cloud", "v1", "documents", _, "pdf"] => (true, false),
            ["", "cloud", "v1", "templates" | "envelope-templates"] => (true, false),
            ["", "cloud", "v1", "reports", "envelopes"] => (true, false),
            _ => (false, false),
        };
        let allowed = match *request.method() {
            Method::GET | Method::HEAD => read,
            Method::POST | Method::PATCH => write && key.starts_with(SEND),
            _ => false,
        };
        if !allowed {
            return Failure::new(StatusCode::FORBIDDEN, "integration_key_scope_required")
                .into_response();
        }
    }
    next.run(request).await
}

pub(super) async fn authenticate<'a>(app: &'a App, token: &str) -> Result<Actor<'a>> {
    let secret = token.strip_prefix(READ).or_else(|| token.strip_prefix(SEND));
    if !secret.is_some_and(|secret| {
        secret.len() == 64
            && secret.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    }) {
        return Err(Failure::new(StatusCode::UNAUTHORIZED, "invalid_integration_key"));
    }
    let db = app.db.get().await?;
    let row = db.query_opt(
        "SELECT k.project,k.id FROM signing_cloud_integration_keys k JOIN signing_cloud_members m
           ON m.workspace_id=k.project AND m.id=k.issued_by
         WHERE k.secret_sha=$1 AND k.scope=$2 AND k.revoked_at IS NULL AND k.expires_at>clock_timestamp()
           AND m.active AND m.role='admin' AND m.access_version=k.issuer_version",
        &[&digest(token.as_bytes()), &if token.starts_with(SEND) {"send"} else {"read"}],
    ).await?.ok_or_else(|| Failure::new(StatusCode::UNAUTHORIZED, "invalid_integration_key"))?;
    let mut workspace = runtime_project(app, &db, row.get(0), None).await?.into_owned();
    workspace.team_admin = false;
    workspace.organization_admin = false;
    Ok(Actor {
        workspace: Cow::Owned(workspace),
        organization_name: None,
        email_identity: None,
        key_id: row.get(1),
        verification_codes: false,
        member: None,
    })
}

async fn administrator<'a>(app: &'a App, headers: &HeaderMap) -> Result<Actor<'a>> {
    let actor = cloud_team::admin(app, headers).await?;
    if actor.member.is_none() {
        return Err(Failure::new(StatusCode::FORBIDDEN, "workspace_admin_session_required"));
    }
    mfa::require_fresh(app, headers).await?;
    Ok(actor)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Create {
    label: String,
    scope: String,
    expires_in_days: i32,
}

pub(super) async fn create(
    State(app): State<Arc<App>>,
    request: Request,
) -> Result<(StatusCode, Json<Value>)> {
    let actor = administrator(&app, request.headers()).await?;
    let (_, input): (_, Create) = read_body_limited(&app, request, 4096).await?;
    let label = input.label.trim();
    let prefix = match input.scope.as_str() {
        "read" => READ,
        "send" => SEND,
        _ => return Err(Failure::bad("invalid_integration_key")),
    };
    if label.is_empty()
        || label.chars().count() > 80
        || label.chars().any(char::is_control)
        || !(1..=365).contains(&input.expires_in_days)
    {
        return Err(Failure::bad("invalid_integration_key"));
    }
    let member = actor.member.as_ref().ok_or_else(Failure::internal)?;
    let id = new_id()?;
    let token = format!("{prefix}{}{}", new_id()?, new_id()?);
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    let row = tx.query_opt(
        "SELECT id FROM signing_cloud_members WHERE workspace_id=$1 AND id=$2 AND access_version=$3
          AND role='admin' AND active FOR UPDATE",
        &[&actor.workspace.project,&member.id,&member.access_version],
    ).await?.ok_or_else(Failure::missing)?;
    let issuer: &str = row.get(0);
    let row = tx.query_opt(
        "INSERT INTO signing_cloud_integration_keys(id,project,label,scope,secret_sha,issued_by,issuer_version,expires_at)
         SELECT $1,$2,$3,$4,$5,$6,$7,clock_timestamp()+make_interval(days=>$8)
         WHERE (SELECT count(*) FROM signing_cloud_integration_keys WHERE project=$2 AND issued_by=$6
                   AND revoked_at IS NULL AND expires_at>clock_timestamp() AND issuer_version=$7)<20
         RETURNING to_char(expires_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')",
        &[&id,&actor.workspace.project,&label,&input.scope,&digest(token.as_bytes()),&issuer,&member.access_version,&input.expires_in_days],
    ).await?.ok_or_else(|| Failure::conflict("integration_key_limit"))?;
    mfa::record_target(
        &*tx,
        &actor.workspace.project,
        &mfa::principal(&actor),
        Some(&id),
        "integration_key_created",
    )
    .await?;
    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        Json(
            json!({"id":id,"token":token,"label":label,"scope":input.scope,"expiresAt":row.get::<_,&str>(0)}),
        ),
    ))
}

pub(super) async fn list(State(app): State<Arc<App>>, headers: HeaderMap) -> Result<Json<Value>> {
    let actor = administrator(&app, &headers).await?;
    let rows = app.db.get().await?.query(
        "SELECT k.id,k.label,k.scope,to_char(k.expires_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'),
           k.revoked_at IS NULL AND k.expires_at>clock_timestamp() AND m.active AND m.role='admin' AND m.access_version=k.issuer_version
         FROM signing_cloud_integration_keys k JOIN signing_cloud_members m ON m.id=k.issued_by AND m.workspace_id=k.project
         WHERE k.project=$1 ORDER BY k.created_at DESC,k.id DESC LIMIT 200",
        &[&actor.workspace.project],
    ).await?;
    Ok(Json(json!({"keys":rows.iter().map(|row| json!({
        "id":row.get::<_,&str>(0),"label":row.get::<_,&str>(1),"scope":row.get::<_,&str>(2),
        "expiresAt":row.get::<_,&str>(3),"active":row.get::<_,bool>(4),
    })).collect::<Vec<_>>()})))
}

pub(super) async fn revoke(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<StatusCode> {
    let actor = administrator(&app, &headers).await?;
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    let changed = tx.execute(
        "UPDATE signing_cloud_integration_keys SET revoked_at=clock_timestamp() WHERE id=$1 AND project=$2 AND revoked_at IS NULL",
        &[&id,&actor.workspace.project],
    ).await?;
    if changed > 0 {
        mfa::record_target(
            &*tx,
            &actor.workspace.project,
            &mfa::principal(&actor),
            Some(&id),
            "integration_key_revoked",
        )
        .await?;
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
