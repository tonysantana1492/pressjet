use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use deadpool_postgres::Transaction;
use serde::Deserialize;
use serde_json::{Value, json};

use super::super::{App, digest, email_access as tokens, new_id};
use super::cloud_team::{Role, admin, display_name};
use super::{Actor, Failure, Result, email_access, read_body_limited, sessions};

async fn invite_admin<'a>(app: &'a App, headers: &HeaderMap) -> Result<Actor<'a>> {
    let actor = admin(app, headers).await?;
    if !app.email_access.enabled() || actor.organization_name.is_none() {
        return Err(Failure::missing());
    }
    Ok(actor)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Invite {
    email: String,
    display_name: String,
    role: Role,
}

pub(super) async fn create(
    State(app): State<Arc<App>>,
    request: Request,
) -> Result<(StatusCode, Json<Value>)> {
    let actor = invite_admin(&app, request.headers()).await?;
    let (_, input): (_, Invite) = read_body_limited(&app, request, 4096).await?;
    let name = display_name(&input.display_name)?;
    let email = email_access::address(&app, &input.email)?;
    let identity = email_access::identity(&email);
    let id = new_id()?;
    let admin = actor.member.as_ref().ok_or_else(Failure::internal)?;
    let row = app.db.get().await?.query_opt(
        "INSERT INTO signing_cloud_team_invites
           (id, workspace_id, email, identity, display_name, role, invited_by, inviter_version,
            panel_origin, smtp, expires_at)
         SELECT $1,m.workspace_id,$3,$4,$5,$6,m.id,m.access_version,$9,$10,clock_timestamp() + interval '7 days'
         FROM signing_cloud_members m
         WHERE m.workspace_id = $2 AND m.id = $7 AND m.access_version = $8 AND m.role = 'admin' AND m.active
           AND NOT EXISTS(SELECT 1 FROM signing_cloud_members existing
                          WHERE existing.workspace_id = $2 AND existing.oidc_identity = $4)
         ON CONFLICT (workspace_id, identity) DO UPDATE
         SET id = EXCLUDED.id, email = EXCLUDED.email, display_name = EXCLUDED.display_name, role = EXCLUDED.role,
             invited_by = EXCLUDED.invited_by, inviter_version = EXCLUDED.inviter_version,
             panel_origin = EXCLUDED.panel_origin, smtp = EXCLUDED.smtp, expires_at = EXCLUDED.expires_at,
             claim_until = clock_timestamp(), attempt = 0, delivery_finished = false,
             delivered_at = NULL, revoked_at = NULL
         WHERE signing_cloud_team_invites.accepted_at IS NULL
           AND (signing_cloud_team_invites.revoked_at IS NOT NULL
                OR signing_cloud_team_invites.expires_at <= clock_timestamp()
                OR NOT EXISTS (SELECT 1 FROM signing_cloud_members m
                    WHERE m.workspace_id = signing_cloud_team_invites.workspace_id
                      AND m.id = signing_cloud_team_invites.invited_by
                      AND m.active AND m.role = 'admin'
                      AND m.access_version = signing_cloud_team_invites.inviter_version))
         RETURNING id, email, display_name, role,
           to_char(expires_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"'), delivery_finished, delivered_at IS NOT NULL",
        &[&id, &actor.workspace.project, &email, &identity, &name, &input.role.as_str(),
          &admin.id, &admin.access_version, &app.panel_origin, &app.mail_mode.smtp()],
    ).await?.ok_or_else(|| Failure::conflict("team_invitation_exists"))?;
    Ok((StatusCode::CREATED, Json(view(&row))))
}

fn view(row: &tokio_postgres::Row) -> Value {
    let delivery = if row.get::<_, bool>(6) {
        "accepted"
    } else if row.get::<_, bool>(5) {
        "failed"
    } else {
        "queued"
    };
    json!({"id": row.get::<_, &str>(0), "email": row.get::<_, &str>(1),
        "displayName": row.get::<_, &str>(2), "role": row.get::<_, &str>(3),
        "expiresAt": row.get::<_, &str>(4), "delivery": delivery})
}

#[derive(Deserialize)]
pub(super) struct Page {
    after: Option<String>,
}

pub(super) async fn list(
    State(app): State<Arc<App>>,
    Query(page): Query<Page>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let actor = invite_admin(&app, &headers).await?;
    let rows = app
        .db
        .get()
        .await?
        .query(
            "SELECT i.id, i.email, i.display_name, i.role,
                to_char(i.expires_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"'),
                i.delivery_finished, i.delivered_at IS NOT NULL
         FROM signing_cloud_team_invites i
         JOIN signing_cloud_members m ON m.workspace_id = i.workspace_id AND m.id = i.invited_by
           AND m.active AND m.role = 'admin' AND m.access_version = i.inviter_version
         WHERE i.workspace_id = $1 AND i.revoked_at IS NULL AND i.accepted_at IS NULL
           AND i.expires_at > clock_timestamp() AND ($2::text IS NULL OR i.id > $2)
         ORDER BY i.id LIMIT 101",
            &[&actor.workspace.project, &page.after],
        )
        .await?;
    let after = (rows.len() > 100).then(|| rows[99].get::<_, &str>(0));
    Ok(Json(
        json!({"invitations": rows.iter().take(100).map(view).collect::<Vec<_>>(), "after": after}),
    ))
}

pub(super) async fn revoke(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<StatusCode> {
    let actor = invite_admin(&app, &headers).await?;
    let updated = app
        .db
        .get()
        .await?
        .execute(
            "UPDATE signing_cloud_team_invites SET revoked_at = clock_timestamp()
         WHERE workspace_id = $1 AND id = $2 AND accepted_at IS NULL AND revoked_at IS NULL",
            &[&actor.workspace.project, &id],
        )
        .await?;
    if updated == 0 {
        return Err(Failure::missing());
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InvitationLink {
    token: String,
}

fn invalid() -> Failure {
    Failure::new(StatusCode::UNAUTHORIZED, "invalid_team_invitation")
}

async fn open_invite(tx: &Transaction<'_>, app: &App, id: &str) -> Result<tokio_postgres::Row> {
    tx.query_opt(
        "SELECT i.workspace_id, i.email, i.identity, i.display_name, i.role, i.invited_by
         FROM signing_cloud_team_invites i
         JOIN signing_cloud_members m ON m.workspace_id = i.workspace_id AND m.id = i.invited_by
           AND m.active AND m.role = 'admin' AND m.access_version = i.inviter_version
         WHERE i.id = $1 AND i.panel_origin = $2 AND i.smtp = $3
           AND i.accepted_at IS NULL AND i.revoked_at IS NULL AND i.expires_at > clock_timestamp()
         FOR UPDATE OF i, m",
        &[&id, &app.panel_origin, &app.mail_mode.smtp()],
    )
    .await?
    .ok_or_else(invalid)
}

pub(super) async fn verify(State(app): State<Arc<App>>, request: Request) -> Result<Response> {
    if !app.email_access.enabled() {
        return Err(Failure::missing());
    }
    let secure = sessions::require_panel_origin(&app, request.headers())?;
    let previous =
        sessions::cookie_token(request.headers(), secure).map(|token| digest(token.as_bytes()));
    let (_, input): (_, InvitationLink) = read_body_limited(&app, request, 1024).await?;
    let (id, proof) = input.token.split_once('.').ok_or_else(invalid)?;
    if !sessions::token_is_well_formed(id)
        || !crate::server::same_bytes(
            proof.as_bytes(),
            tokens::invitation_proof(&app.link_secret, id).as_bytes(),
        )
    {
        return Err(invalid());
    }
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    let invite = open_invite(&tx, &app, id).await?;
    let Some(cookie) = email_access::verify_team_invite(
        &app,
        &tx,
        id,
        invite.get(1),
        invite.get(2),
        previous.as_deref(),
    )
    .await?
    else {
        return Err(Failure::new(StatusCode::TOO_MANY_REQUESTS, "team_invitation_cooldown"));
    };
    tx.commit().await?;
    Ok((
        StatusCode::ACCEPTED,
        [(header::SET_COOKIE, cookie)],
        Json(json!({"status":"check_email"})),
    )
        .into_response())
}

pub(super) async fn accept(
    app: &App,
    tx: &Transaction<'_>,
    id: &str,
    identity: &str,
) -> Result<String> {
    let row = open_invite(tx, app, id).await?;
    if row.get::<_, &str>(2) != identity {
        return Err(invalid());
    }
    let workspace: String = row.get(0);
    let email: &str = row.get(1);
    let name: &str = row.get(3);
    let role: &str = row.get(4);
    let invited_by: &str = row.get(5);
    let member = new_id()?;
    let inserted = tx.execute(
        "INSERT INTO signing_cloud_members (workspace_id, id, external_id, display_name, role, oidc_identity)
         VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT DO NOTHING",
        &[&workspace, &member, &email, &name, &role, &identity],
    ).await?;
    if inserted == 0 {
        return Err(Failure::conflict("member_already_exists"));
    }
    tx.execute(
        "UPDATE signing_cloud_team_invites SET accepted_at = clock_timestamp() WHERE id = $1",
        &[&id],
    )
    .await?;
    tx.execute(
        "INSERT INTO signing_cloud_member_events (workspace_id, member_id, actor, kind, role, active)
         VALUES ($1,$2,$3,'created',$4,true)",
        &[&workspace, &member, &format!("member:{invited_by}"), &role],
    ).await?;
    Ok(workspace)
}
