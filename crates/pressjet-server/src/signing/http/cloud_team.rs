use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::super::{App, new_id};
use super::{Actor, Failure, Result, actor, read_body};

#[derive(Clone, Copy, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Role {
    Admin,
    Sender,
    Viewer,
}

impl Role {
    fn as_str(self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::Sender => "sender",
            Self::Viewer => "viewer",
        }
    }

    pub(super) fn stored(role: &str) -> Result<Self> {
        match role {
            "admin" => Ok(Self::Admin),
            "sender" => Ok(Self::Sender),
            "viewer" => Ok(Self::Viewer),
            _ => Err(Failure::internal()),
        }
    }
}

pub(super) struct Member {
    pub id: String,
    pub display_name: String,
    pub role: Role,
    pub access_version: i64,
}

async fn admin<'a>(app: &'a App, headers: &HeaderMap) -> Result<Actor<'a>> {
    let actor = actor(app, headers).await?;
    if !actor.team_admin() {
        return Err(Failure::new(StatusCode::FORBIDDEN, "team_admin_required"));
    }
    Ok(actor)
}

fn member(row: &tokio_postgres::Row) -> Value {
    json!({
        "id": row.get::<_, &str>(0), "externalId": row.get::<_, &str>(1),
        "displayName": row.get::<_, &str>(2), "role": row.get::<_, &str>(3),
        "active": row.get::<_, bool>(4), "version": row.get::<_, i64>(5),
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MemberPage {
    after: Option<String>,
    external_id: Option<String>,
}

pub async fn list(
    State(app): State<Arc<App>>,
    Query(page): Query<MemberPage>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let actor = admin(&app, &headers).await?;
    if page.external_id.as_deref().is_some_and(|value| !valid_external_id(value)) {
        return Err(Failure::bad("invalid_member_external_id"));
    }
    let rows = app
        .db
        .get()
        .await?
        .query(
            "SELECT id, external_id, display_name, role, active, version
         FROM signing_cloud_members WHERE workspace_id = $1 AND ($2::text IS NULL OR id > $2)
           AND ($3::text IS NULL OR external_id = $3)
         ORDER BY id LIMIT 101",
            &[&actor.workspace.project, &page.after, &page.external_id],
        )
        .await?;
    let after = (rows.len() > 100).then(|| rows[99].get::<_, &str>(0));
    let members: Vec<_> = rows.iter().take(100).map(member).collect();
    Ok(Json(json!({"members": members, "after": after})))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Create {
    external_id: String,
    display_name: String,
    role: Role,
}

fn display_name(value: &str) -> Result<&str> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > 120 || value.chars().any(char::is_control) {
        return Err(Failure::bad("invalid_member_name"));
    }
    Ok(value)
}

fn valid_external_id(value: &str) -> bool {
    (1..=255).contains(&value.len()) && value.bytes().all(|byte| byte.is_ascii_graphic())
}

async fn record(
    tx: &deadpool_postgres::Transaction<'_>,
    actor: &Actor<'_>,
    row: &tokio_postgres::Row,
    kind: &str,
) -> Result<()> {
    let principal = if let Some(id) = actor.owner() {
        format!("member:{id}")
    } else {
        format!("key:{}", actor.key_id)
    };
    tx.execute(
        "INSERT INTO signing_cloud_member_events (workspace_id, member_id, actor, kind, role, active)
         VALUES ($1,$2,$3,$4,$5,$6)",
        &[&actor.workspace.project, &row.get::<_, &str>(0), &principal, &kind,
          &row.get::<_, &str>(3), &row.get::<_, bool>(4)],
    ).await?;
    Ok(())
}

pub async fn create(
    State(app): State<Arc<App>>,
    request: Request,
) -> Result<(StatusCode, Json<Value>)> {
    let actor = admin(&app, request.headers()).await?;
    let (_, input): (_, Create) = read_body(&app, request).await?;
    let name = display_name(&input.display_name)?;
    if !valid_external_id(&input.external_id) {
        return Err(Failure::bad("invalid_member_external_id"));
    }
    let id = new_id()?;
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    let row = tx
        .query_opt(
            "INSERT INTO signing_cloud_members (workspace_id, id, external_id, display_name, role)
         VALUES ($1,$2,$3,$4,$5) ON CONFLICT (workspace_id, external_id) DO NOTHING
         RETURNING id, external_id, display_name, role, active, version",
            &[&actor.workspace.project, &id, &input.external_id, &name, &input.role.as_str()],
        )
        .await?
        .ok_or_else(|| Failure::conflict("member_already_exists"))?;
    record(&tx, &actor, &row, "created").await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(member(&row))))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Edit {
    version: i64,
    display_name: String,
    role: Role,
    active: bool,
}

pub async fn edit(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Json<Value>> {
    let actor = admin(&app, request.headers()).await?;
    let (_, input): (_, Edit) = read_body(&app, request).await?;
    let name = display_name(&input.display_name)?;
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    let previous = tx.query_opt(
        "SELECT version FROM signing_cloud_members WHERE workspace_id = $1 AND id = $2 FOR UPDATE",
        &[&actor.workspace.project, &id],
    ).await?.ok_or_else(Failure::missing)?;
    if previous.get::<_, i64>(0) != input.version {
        return Err(Failure::conflict("member_changed"));
    }
    let row = tx
        .query_one(
            "UPDATE signing_cloud_members
         SET display_name = $3, role = $4, active = $5, version = version + 1,
             access_version = access_version + (role <> $4 OR active <> $5)::int
         WHERE workspace_id = $1 AND id = $2
         RETURNING id, external_id, display_name, role, active, version",
            &[&actor.workspace.project, &id, &name, &input.role.as_str(), &input.active],
        )
        .await?;
    record(&tx, &actor, &row, "updated").await?;
    tx.commit().await?;
    Ok(Json(member(&row)))
}

#[derive(Deserialize)]
pub(super) struct EventPage {
    after: Option<i64>,
}

pub async fn events(
    State(app): State<Arc<App>>,
    Query(page): Query<EventPage>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let actor = admin(&app, &headers).await?;
    let after = page.after.unwrap_or(0);
    if after < 0 {
        return Err(Failure::bad("invalid_cursor"));
    }
    let rows = app
        .db
        .get()
        .await?
        .query(
            "SELECT cursor, member_id, actor, kind, role, active,
                to_char(occurred_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
         FROM signing_cloud_member_events WHERE workspace_id = $1 AND cursor > $2
         ORDER BY cursor LIMIT 101",
            &[&actor.workspace.project, &after],
        )
        .await?;
    let after = (rows.len() > 100).then(|| rows[99].get::<_, i64>(0));
    let events: Vec<_> = rows
        .iter()
        .take(100)
        .map(|row| {
            json!({
                "cursor": row.get::<_, i64>(0), "memberId": row.get::<_, &str>(1),
                "actor": row.get::<_, &str>(2), "type": row.get::<_, &str>(3),
                "role": row.get::<_, &str>(4), "active": row.get::<_, bool>(5),
                "occurredAt": row.get::<_, &str>(6),
            })
        })
        .collect();
    Ok(Json(json!({"events": events, "after": after})))
}
