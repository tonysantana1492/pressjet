use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::super::{App, new_id, oidc};
use super::{Actor, Failure, Result, actor, read_body};

#[derive(Clone, Copy, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Role {
    Admin,
    Sender,
    Viewer,
}

impl Role {
    pub(super) fn as_str(self) -> &'static str {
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

pub(super) async fn admin<'a>(app: &'a App, headers: &HeaderMap) -> Result<Actor<'a>> {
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
        "oidcLinked": row.get::<_, bool>(6),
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
            "SELECT m.id, m.external_id, m.display_name, m.role, m.active, m.version,
                    COALESCE(m.oidc_identity LIKE 'oidc:%',false), COALESCE(r.owner_id = m.id,false)
         FROM signing_cloud_members m LEFT JOIN signing_cloud_registrations r ON r.workspace_id = m.workspace_id
         WHERE m.workspace_id = $1 AND ($2::text IS NULL OR m.id > $2)
           AND ($3::text IS NULL OR m.external_id = $3)
         ORDER BY m.id LIMIT 101",
            &[&actor.workspace.project, &page.after, &page.external_id],
        )
        .await?;
    let after = (rows.len() > 100).then(|| rows[99].get::<_, &str>(0));
    let members: Vec<_> = rows
        .iter()
        .take(100)
        .map(|row| {
            let mut result = member(row);
            if row.get::<_, bool>(7) {
                result["workspaceOwner"] = json!(true);
            }
            result
        })
        .collect();
    Ok(Json(json!({"members": members, "after": after})))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Create {
    external_id: Option<String>,
    display_name: String,
    role: Role,
    oidc: Option<OidcAccount>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OidcAccount {
    provider: String,
    subject: String,
}

fn oidc_identity(app: &App, workspace: &str, account: OidcAccount) -> Result<String> {
    let provider = app
        .oidc
        .get(&account.provider)
        .filter(|provider| provider.workspace() == Some(workspace))
        .ok_or_else(|| Failure::bad("invalid_oidc_provider"))?;
    if !oidc::valid_subject(&account.subject) {
        return Err(Failure::bad("invalid_oidc_subject"));
    }
    Ok(provider.external_id(&account.subject))
}

fn member_write_error(error: tokio_postgres::Error) -> Failure {
    match error.as_db_error().and_then(|error| error.constraint()) {
        Some("signing_cloud_member_oidc_scope") => Failure::conflict("oidc_account_already_linked"),
        Some("signing_cloud_members_workspace_id_external_id_key") => {
            Failure::conflict("member_already_exists")
        }
        _ => error.into(),
    }
}

pub(super) fn display_name(value: &str) -> Result<&str> {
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
    oidc_changed: bool,
) -> Result<()> {
    let principal = if let Some(id) = actor.owner() {
        format!("member:{id}")
    } else {
        format!("key:{}", actor.key_id)
    };
    tx.execute(
        "INSERT INTO signing_cloud_member_events (workspace_id, member_id, actor, kind, role, active, oidc_changed)
         VALUES ($1,$2,$3,$4,$5,$6,$7)",
        &[&actor.workspace.project, &row.get::<_, &str>(0), &principal, &kind,
          &row.get::<_, &str>(3), &row.get::<_, bool>(4), &oidc_changed],
    ).await?;
    Ok(())
}

pub async fn create(
    State(app): State<Arc<App>>,
    request: Request,
) -> Result<(StatusCode, Json<Value>)> {
    let actor = admin(&app, request.headers()).await?;
    if actor.organization_name.is_some() {
        return Err(Failure::new(StatusCode::FORBIDDEN, "team_invitation_required"));
    }
    let (_, input): (_, Create) = read_body(&app, request).await?;
    let name = display_name(&input.display_name)?;
    let project = &actor.workspace.project;
    let binding = input.oidc.map(|account| oidc_identity(&app, project, account)).transpose()?;
    let external_id = input
        .external_id
        .as_deref()
        .or(binding.as_deref())
        .filter(|id| valid_external_id(id))
        .ok_or_else(|| Failure::bad("invalid_member_external_id"))?;
    let id = new_id()?;
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    let row = tx
        .query_one(
            "INSERT INTO signing_cloud_members (workspace_id, id, external_id, display_name, role, oidc_identity)
         VALUES ($1,$2,$3,$4,$5,$6)
         RETURNING id, external_id, display_name, role, active, version, COALESCE(oidc_identity LIKE 'oidc:%',false)",
            &[project, &id, &external_id, &name, &input.role.as_str(), &binding],
        )
        .await.map_err(member_write_error)?;
    record(&tx, &actor, &row, "created", binding.is_some()).await?;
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
    #[serde(default, deserialize_with = "read_oidc_edit")]
    oidc: Option<Option<OidcAccount>>,
}

fn read_oidc_edit<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<Option<OidcAccount>>, D::Error> {
    Option::deserialize(deserializer).map(Some)
}

pub async fn edit(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Json<Value>> {
    let actor = admin(&app, request.headers()).await?;
    let (_, input): (_, Edit) = read_body(&app, request).await?;
    if actor.organization_name.is_some() && input.oidc.is_some() {
        return Err(Failure::bad("invalid_oidc_provider"));
    }
    let name = display_name(&input.display_name)?;
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    let previous = tx.query_opt(
        "SELECT m.version, m.oidc_identity, COALESCE(r.owner_id = m.id,false)
         FROM signing_cloud_members m LEFT JOIN signing_cloud_registrations r ON r.workspace_id = m.workspace_id
         WHERE m.workspace_id = $1 AND m.id = $2 FOR UPDATE OF m",
        &[&actor.workspace.project, &id],
    ).await?.ok_or_else(Failure::missing)?;
    if previous.get::<_, i64>(0) != input.version {
        return Err(Failure::conflict("member_changed"));
    }
    if previous.get::<_, bool>(2)
        && (!input.active || input.role != Role::Admin || input.oidc.is_some())
    {
        return Err(Failure::conflict("workspace_owner_protected"));
    }
    let old_binding: Option<&str> = previous.get(1);
    let binding: Option<String> = match input.oidc {
        Some(account) => account
            .map(|account| oidc_identity(&app, &actor.workspace.project, account))
            .transpose()?,
        None => old_binding.map(str::to_owned),
    };
    let row = tx
        .query_one(
            "UPDATE signing_cloud_members
         SET display_name = $3, role = $4, active = $5, oidc_identity = $6, version = version + 1,
             access_version = access_version + (role <> $4 OR active <> $5 OR oidc_identity IS DISTINCT FROM $6)::int
         WHERE workspace_id = $1 AND id = $2
         RETURNING id, external_id, display_name, role, active, version, COALESCE(oidc_identity LIKE 'oidc:%',false)",
            &[&actor.workspace.project, &id, &name, &input.role.as_str(), &input.active, &binding],
        )
        .await.map_err(member_write_error)?;
    record(&tx, &actor, &row, "updated", binding.as_deref() != old_binding).await?;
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
                to_char(occurred_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'), oidc_changed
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
                "oidcChanged": row.get::<_, bool>(7),
            })
        })
        .collect();
    Ok(Json(json!({"events": events, "after": after})))
}
