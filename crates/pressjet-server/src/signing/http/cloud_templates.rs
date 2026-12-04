use std::collections::HashSet;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::super::App;
use super::cloud::{
    Document, Kind, RecipientAuth, identifier, lock_intent, omit_false, valid_delegation,
    valid_routes, validate_reminder,
};
use super::{Failure, Result, project, read_body, service_project};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Role {
    pub role: String,
    pub kind: Kind,
    #[serde(default)]
    pub stage: i32,
    #[serde(default, skip_serializing_if = "is_link")]
    pub auth: RecipientAuth,
    #[serde(default, rename = "delegationAllowed", skip_serializing_if = "omit_false")]
    pub delegation_allowed: bool,
}

fn is_link(auth: &RecipientAuth) -> bool {
    *auth == RecipientAuth::Link
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Definition {
    pub template_id: String,
    pub template_sha256: String,
    pub roles: Vec<Role>,
    #[serde(default)]
    pub additional_documents: Vec<Document>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reminder_after_minutes: Option<i32>,
}

pub async fn publish(
    State(app): State<Arc<App>>,
    Path(key): Path<String>,
    request: Request,
) -> Result<(StatusCode, Json<Value>)> {
    let sender = service_project(&app, request.headers()).await?;
    let (_, definition): (_, Definition) = read_body(&app, request).await?;
    validate_reminder(definition.reminder_after_minutes)?;
    let mut roles = HashSet::new();
    if !identifier(&key)
        || !(1..=32).contains(&definition.roles.len())
        || definition.additional_documents.len() > 15
        || definition.roles.iter().any(|role| !identifier(&role.role) || !roles.insert(&role.role))
        || !valid_routes(definition.roles.iter().map(|role| (role.kind, role.stage)))
        || definition
            .roles
            .iter()
            .any(|role| !valid_delegation(role.kind, role.auth, role.delegation_allowed))
    {
        return Err(Failure::bad("invalid_envelope_template"));
    }
    let registered = app
        .templates
        .get(&definition.template_id)
        .filter(|_| sender.templates.contains(&definition.template_id))
        .ok_or_else(Failure::missing)?;
    if registered.digest.as_bytes() != definition.template_sha256.as_bytes() {
        return Err(Failure::conflict("template_changed"));
    }
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    let mut documents = HashSet::new();
    for doc in &definition.additional_documents {
        if !documents.insert(&doc.revision_id) {
            return Err(Failure::bad("invalid_envelope_template"));
        }
        let row = tx
            .query_opt(
                "SELECT pdf_sha FROM signing_revisions WHERE project = $1 AND id = $2 AND owner_member_id IS NULL",
                &[&sender.project, &doc.revision_id],
            )
            .await?
            .ok_or_else(Failure::missing)?;
        if row.get::<_, &str>(0) != doc.pdf_sha256 {
            return Err(Failure::conflict("revision_hash_mismatch"));
        }
    }
    lock_intent(&tx, "template", &sender.project, &key).await?;
    let version: i32 = tx.query_one(
        "SELECT COALESCE(max(version), 0) + 1 FROM signing_cloud_templates WHERE project = $1 AND template_key = $2",
        &[&sender.project, &key],
    ).await?.get(0);
    let body = serde_json::to_value(definition).map_err(|_| Failure::internal())?;
    tx.execute(
        "INSERT INTO signing_cloud_templates (project, template_key, version, definition, source)
         VALUES ($1, $2, $3, $4, $5)",
        &[&sender.project, &key, &version, &body, &registered.text()],
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(json!({"id": key, "version": version, "definition": body}))))
}

pub(super) async fn load(
    db: &deadpool_postgres::Transaction<'_>,
    workspace: &str,
    key: &str,
    version: i32,
) -> Result<(Value, String)> {
    let row = db.query_opt(
        "SELECT definition, source FROM signing_cloud_templates WHERE project = $1 AND template_key = $2 AND version = $3",
        &[&workspace, &key, &version],
    ).await?.ok_or_else(Failure::missing)?;
    Ok((row.get(0), row.get(1)))
}

pub async fn get(
    State(app): State<Arc<App>>,
    Path((key, version)): Path<(String, i32)>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let sender = project(&app, &headers).await?;
    let row = app.db.get().await?.query_opt(
        "SELECT definition FROM signing_cloud_templates WHERE project = $1 AND template_key = $2 AND version = $3",
        &[&sender.project, &key, &version],
    ).await?.ok_or_else(Failure::missing)?;
    Ok(Json(json!({"id": key, "version": version, "definition": row.get::<_, Value>(0)})))
}

pub async fn list(State(app): State<Arc<App>>, headers: HeaderMap) -> Result<Json<Value>> {
    let sender = project(&app, &headers).await?;
    let rows = app.db.get().await?.query(
        "SELECT template_key, max(version) FROM signing_cloud_templates WHERE project = $1 GROUP BY template_key
         ORDER BY template_key LIMIT 128",
        &[&sender.project],
    ).await?;
    Ok(Json(json!(
        rows.into_iter()
            .map(|row| json!({"id": row.get::<_, &str>(0),
        "version": row.get::<_, i32>(1)}))
            .collect::<Vec<_>>()
    )))
}
