use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Value, json};

use super::super::{App, assigned_invitation, digest, new_id};
use super::{Failure, Result, bearer, editing_actor, read_body_limited, sessions};

const PREFIX: &str = "pje_";
const SECONDS: i32 = 600;

pub(in crate::signing) fn origin(value: &str) -> Option<String> {
    let url = crate::webhook_transport::target(value)?;
    let origin = url.origin().ascii_serialization();
    let local = matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"));
    (origin == value && (url.scheme() == "https" || local)).then_some(origin)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Create {
    role: String,
    origin: String,
}

pub(super) async fn issue(
    State(app): State<Arc<App>>,
    Path(envelope): Path<String>,
    request: Request,
) -> Result<(StatusCode, Json<Value>)> {
    let actor = editing_actor(&app, request.headers()).await?;
    let (_, input): (_, Create) = read_body_limited(&app, request, 4096).await?;
    let connection = app.db.get().await?;
    if !actor.workspace.embed_origins.contains(&input.origin) && connection.query_opt(
        "SELECT 1 FROM signing_cloud_workspace_settings WHERE project = $1 AND $2 = ANY(embed_origins)",
        &[&actor.workspace.project, &input.origin],
    ).await?.is_none() {
        return Err(Failure::new(StatusCode::FORBIDDEN, "embed_origin_forbidden"));
    }
    let id = new_id()?;
    let token = format!("{PREFIX}{}", new_id()?);
    connection
        .execute(
            "DELETE FROM signing_cloud_embed_sessions WHERE expires_at <= clock_timestamp()",
            &[],
        )
        .await?;
    let inserted = connection.query_opt(
        "INSERT INTO signing_cloud_embed_sessions (id, token_sha, participant_id, invitation_sha, origin, expires_at)
         SELECT $1,$2,p.id,p.token_sha,$3,LEAST(e.expires_at,clock_timestamp() + make_interval(secs => $7::int))
         FROM signing_participants p JOIN signing_envelopes e ON e.id = p.envelope_id
         JOIN signing_participant_turns turn ON turn.id = p.id
         WHERE e.id = $4 AND e.project = $5 AND p.signing_role = $6 AND e.review_sha IS NOT NULL
           AND NOT e.regulated_records AND p.recipient_auth<>'eid_easy'
           AND p.decision IS NULL AND turn.unblocked AND p.participant_kind IN ('signer','witness','approver')
           AND e.status = 'open' AND e.expires_at > clock_timestamp()
         RETURNING GREATEST(0, floor(extract(epoch FROM expires_at - statement_timestamp())))::integer",
        &[&id, &digest(token.as_bytes()), &input.origin, &envelope, &actor.workspace.project,
          &input.role, &SECONDS],
    ).await?.ok_or_else(Failure::missing)?;
    let expires_in: i32 = inserted.get(0);
    Ok((
        StatusCode::CREATED,
        Json(json!({"id": id, "url": format!("{}/embed/sign/{id}#{token}", app.panel_origin),
                                        "expiresIn": expires_in, "origin": input.origin})),
    ))
}

pub(super) async fn revoke(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<StatusCode> {
    let actor = editing_actor(&app, &headers).await?;
    let removed = app.db.get().await?.execute(
        "DELETE FROM signing_cloud_embed_sessions s USING signing_participants p, signing_envelopes e
         WHERE s.id = $1 AND s.participant_id = p.id AND p.envelope_id = e.id AND e.project = $2",
        &[&id, &actor.workspace.project],
    ).await?;
    if removed == 0 {
        return Err(Failure::missing());
    }
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn page(State(app): State<Arc<App>>, Path(id): Path<String>) -> Result<Response> {
    let row = app
        .db
        .get()
        .await?
        .query_opt(
            "SELECT s.origin,s.expires_at > clock_timestamp(),e.project,
                   COALESCE(s.origin = ANY(config.embed_origins),false)
         FROM signing_cloud_embed_sessions s JOIN signing_participants p ON p.id = s.participant_id
         JOIN signing_envelopes e ON e.id = p.envelope_id
         LEFT JOIN signing_cloud_workspace_settings config ON config.project = e.project
         WHERE s.id = $1 AND p.token_sha = s.invitation_sha",
            &[&id],
        )
        .await?
        .ok_or_else(Failure::missing)?;
    if !row.get::<_, bool>(1) {
        return Err(Failure::missing());
    }
    let origin: &str = row.get(0);
    if !row.get::<_, bool>(3) && !managed_origin(&app, row.get(2), origin) {
        return Err(Failure::missing());
    }
    if self::origin(origin).is_none() {
        return Err(Failure::internal());
    }
    Ok(super::signing_view(&app, Some(origin)))
}

pub(super) async fn authorize(
    State(app): State<Arc<App>>,
    mut request: Request,
    next: Next,
) -> Response {
    let Some(token) = bearer(request.headers()).ok().filter(|token| token.starts_with(PREFIX))
    else {
        return next.run(request).await;
    };
    match invitation(&app, token, request.headers()).await {
        Ok(token) => {
            request.headers_mut().insert(header::AUTHORIZATION, token);
            next.run(request).await
        }
        Err(error) => error.into_response(),
    }
}

async fn invitation(app: &App, token: &str, headers: &HeaderMap) -> Result<HeaderValue> {
    if !sessions::token_is_well_formed(&token[PREFIX.len()..])
        || headers.get(header::ORIGIN).is_some_and(|origin| origin != app.panel_origin.as_str())
    {
        return Err(Failure::missing());
    }
    let row = app.db.get().await?.query_opt(
        "SELECT p.id,p.invitation_nonce,p.token_sha,e.project,s.origin,
                COALESCE(s.origin = ANY(config.embed_origins),false),
                signing_cloud_invitation_version(e.regulated_records,e.certificate_policy,e.require_verified_decisions,p.recipient_auth) AS invitation_version
         FROM signing_cloud_embed_sessions s
         JOIN signing_participants p ON p.id = s.participant_id
         JOIN signing_envelopes e ON e.id = p.envelope_id
         LEFT JOIN signing_cloud_workspace_settings config ON config.project = e.project
         WHERE s.token_sha = $1 AND s.expires_at > clock_timestamp() AND p.token_sha = s.invitation_sha",
        &[&digest(token.as_bytes())],
    ).await?.ok_or_else(Failure::missing)?;
    if !row.get::<_, bool>(5) && !managed_origin(app, row.get(3), row.get(4)) {
        return Err(Failure::missing());
    }
    let raw = assigned_invitation(
        &app.link_secret,
        row.get(0),
        row.get(1),
        row.get("invitation_version"),
    );
    if digest(raw.as_bytes()) != row.get::<_, &str>(2) {
        return Err(Failure::missing());
    }
    HeaderValue::from_str(&format!("Bearer {raw}")).map_err(|_| Failure::internal())
}

fn managed_origin(app: &App, project: &str, origin: &str) -> bool {
    app.projects.values().any(|grant| {
        grant.project == project && grant.embed_origins.iter().any(|allowed| allowed == origin)
    })
}
