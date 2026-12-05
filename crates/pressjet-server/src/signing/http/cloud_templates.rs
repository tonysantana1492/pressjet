use std::collections::HashSet;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use pressjet_engine::Operation;
use pressjet_engine::envelope::cloud_fields::CloudField;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::super::{App, Project, digest, unbundle, worker_job};
use super::cloud::{
    Document, Kind, RecipientAuth, identifier, lock_intent, omit_false, valid_delegation,
    valid_routes, validate_schedule,
};
use super::{Failure, Result, editing_actor, managing_actor, project, read_body_limited};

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
    #[serde(default)]
    pub template_id: String,
    #[serde(default)]
    pub template_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document: Option<WorkspaceDocument>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_document: Option<Document>,
    pub roles: Vec<Role>,
    #[serde(default)]
    pub additional_documents: Vec<Document>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reminder_after_minutes: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reminder_every_minutes: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_in_days: Option<i32>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WorkspaceDocument {
    title: String,
    body: String,
}

impl WorkspaceDocument {
    fn paragraphs(&self) -> Result<(Vec<Value>, HashSet<&str>)> {
        let invalid = || Failure::bad("invalid_template_document");
        if self.title.trim().is_empty()
            || self.title.chars().count() > 120
            || self.title.chars().any(char::is_control)
            || self.body.trim().is_empty()
            || self.body.len() > 24 * 1024
            || self.body.lines().count() > 160
            || self.body.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        {
            return Err(invalid());
        }
        let mut keys = HashSet::new();
        let mut nodes = Vec::new();
        for line in self.body.lines().map(str::trim).filter(|line| !line.is_empty()) {
            let mut node = vec![json!("text"), json!({"style":{"marginBottom":8}})];
            let mut remainder = line;
            while let Some((before, binding)) = remainder.split_once("{{") {
                let (key, after) = binding.split_once("}}").ok_or_else(invalid)?;
                let key = key.trim();
                if !identifier(key) || before.contains("}}") {
                    return Err(invalid());
                }
                keys.insert(key);
                if !before.is_empty() {
                    node.push(json!(before));
                }
                node.push(json!(["field", key]));
                remainder = after;
            }
            if remainder.contains("}}") {
                return Err(invalid());
            }
            if !remainder.is_empty() {
                node.push(json!(remainder));
            }
            nodes.push(Value::Array(node));
        }
        if keys.len() > 32
            || !nodes.iter().all(|node| node.as_array().is_some_and(|node| node.len() <= 96))
        {
            return Err(invalid());
        }
        Ok((nodes, keys))
    }

    fn source(&self, roles: &[Role]) -> Result<String> {
        let (paragraphs, _) = self.paragraphs()?;
        let mut page = vec![
            json!("page"),
            json!({"size":"A4","style":{"display":"block","padding":45,"fontSize":12}}),
            json!(["text",{"style":{"fontSize":22,"fontWeight":"bold","marginBottom":16}},self.title]),
        ];
        page.extend(paragraphs);
        for (index, role) in roles.iter().filter(|role| role.kind.stamps()).enumerate() {
            page.push(json!(["view",{"wrap":false,"style":{"marginTop":12}},
                ["text",{"style":{"fontWeight":"bold"}},role.role],
                ["view",{"id":format!("sig:{}",index + 1),"style":{"width":330,"height":30,"borderBottomWidth":1}}]
            ]));
        }
        Ok(json!({"v":1,"root":["document",{"title":self.title},page]}).to_string())
    }

    pub fn render_data(&self, input: &serde_json::Map<String, Value>) -> Result<Value> {
        let (_, keys) = self.paragraphs()?;
        let mut values = serde_json::Map::new();
        for key in keys {
            let absent = Value::Null;
            let value = input.get(key).unwrap_or(&absent);
            let formatted = match value {
                Value::Null => String::new(),
                Value::String(text) if text.chars().count() <= 4096 && !text.contains('\0') => {
                    text.clone()
                }
                Value::Bool(_) | Value::Number(_) => value.to_string(),
                _ => {
                    return Err(Failure::invalid(
                        "invalid_template_variable",
                        json!({"field":key}),
                    ));
                }
            };
            values.insert(key.to_owned(), json!(formatted));
        }
        Ok(json!({"data":values}))
    }
}

impl Definition {
    pub fn visible_to(&self, project: &Project) -> bool {
        self.document.is_some()
            || self.primary_document.is_some()
            || project.templates.contains(&self.template_id)
    }
}

pub async fn publish(
    State(app): State<Arc<App>>,
    Path(key): Path<String>,
    request: Request,
) -> Result<(StatusCode, Json<Value>)> {
    let actor = managing_actor(&app, request.headers()).await?;
    let sender = &actor.workspace;
    let (_, mut definition): (_, Definition) = read_body_limited(&app, request, 64 * 1024).await?;
    validate_schedule(
        definition.reminder_after_minutes,
        definition.reminder_every_minutes,
        definition.expires_in_days,
    )?;
    let mut roles = HashSet::new();
    if !identifier(&key)
        || !(1..=super::cloud::MAX_RECIPIENTS).contains(&definition.roles.len())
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
    let source = if definition.primary_document.is_some() {
        if definition.document.is_some()
            || !definition.template_id.is_empty()
            || !definition.template_sha256.is_empty()
        {
            return Err(Failure::bad("invalid_envelope_template"));
        }
        definition.template_id = key.clone();
        definition.template_sha256 =
            definition.primary_document.as_ref().ok_or_else(Failure::internal)?.pdf_sha256.clone();
        String::new()
    } else if let Some(document) = &definition.document {
        if !definition.template_id.is_empty() || !definition.template_sha256.is_empty() {
            return Err(Failure::bad("invalid_envelope_template"));
        }
        let source = document.source(&definition.roles)?;
        definition.template_id = key.clone();
        definition.template_sha256 = digest(source.as_bytes());
        source
    } else {
        actor.service()?;
        let registered = app
            .templates
            .get(&definition.template_id)
            .filter(|_| definition.visible_to(sender))
            .ok_or_else(Failure::missing)?;
        if registered.digest.as_bytes() != definition.template_sha256.as_bytes() {
            return Err(Failure::conflict("template_changed"));
        }
        registered.text().to_owned()
    };
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    let mut documents = HashSet::new();
    let mut roles_with_fields = HashSet::new();
    let pdf_template = definition.primary_document.is_some();
    let references =
        definition.primary_document.iter_mut().chain(definition.additional_documents.iter_mut());
    for document in references {
        if !documents.insert(document.revision_id.clone()) {
            return Err(Failure::bad("invalid_envelope_template"));
        }
        let row = tx.query_opt(
            "SELECT pdf_sha,fields,owner_member_id FROM signing_revisions WHERE project = $1 AND id = $2
             AND (owner_member_id IS NULL OR owner_member_id = $3)",
            &[&sender.project, &document.revision_id, &actor.owner()],
        ).await?.ok_or_else(Failure::missing)?;
        if row.get::<_, &str>(0) != document.pdf_sha256 {
            return Err(Failure::conflict("revision_hash_mismatch"));
        }
        if pdf_template {
            let fields: Vec<CloudField> =
                serde_json::from_value(row.get(1)).map_err(|_| Failure::internal())?;
            for field in fields {
                if !definition
                    .roles
                    .iter()
                    .any(|role| role.kind.stamps() && role.role == field.role)
                {
                    return Err(Failure::bad("invalid_template_field_roles"));
                }
                if field.mark.signature().is_some() {
                    roles_with_fields.insert(field.role);
                }
            }
        }
        if row.get::<_, Option<&str>>(2).is_some() {
            let snapshot = super::super::new_id()?;
            tx.execute(
                "INSERT INTO signing_revisions (id, project, template_id, template_sha, pdf_sha, pdf, pages, fields)
                 SELECT $1,project,template_id,template_sha,pdf_sha,pdf,pages,fields FROM signing_revisions
                 WHERE project = $2 AND id = $3",
                &[&snapshot, &sender.project, &document.revision_id],
            ).await?;
            document.revision_id = snapshot;
        }
    }
    if pdf_template
        && definition
            .roles
            .iter()
            .any(|role| role.kind.stamps() && !roles_with_fields.contains(&role.role))
    {
        return Err(Failure::bad("invalid_template_field_roles"));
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
        &[&sender.project, &key, &version, &body, &source],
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Preview {
    variables: serde_json::Map<String, Value>,
}

pub(super) async fn preview(
    State(app): State<Arc<App>>,
    Path((key, version)): Path<(String, i32)>,
    request: Request,
) -> Result<Response> {
    let actor = editing_actor(&app, request.headers()).await?;
    let (_, input): (_, Preview) = read_body_limited(&app, request, 128 * 1024).await?;
    let workspace = &actor.workspace.project;
    let row = app.db.get().await?.query_opt(
        "SELECT definition, source FROM signing_cloud_templates WHERE project = $1 AND template_key = $2 AND version = $3",
        &[&workspace, &key, &version],
    ).await?.ok_or_else(Failure::missing)?;
    let definition: Definition =
        serde_json::from_value(row.get(0)).map_err(|_| Failure::internal())?;
    if !definition.visible_to(&actor.workspace) {
        return Err(Failure::missing());
    }
    if let Some(document) = definition.primary_document {
        let row = app
            .db
            .get()
            .await?
            .query_opt(
                "SELECT pdf FROM signing_revisions WHERE project = $1 AND id = $2 AND pdf_sha = $3",
                &[&workspace, &document.revision_id, &document.pdf_sha256],
            )
            .await?
            .ok_or_else(Failure::missing)?;
        let pdf: Vec<u8> = row.get(0);
        return Ok((
            [(header::CONTENT_TYPE, "application/pdf"), (header::CONTENT_DISPOSITION, "inline")],
            pdf,
        )
            .into_response());
    }
    let source: &str = row.get(1);
    let data = if let Some(document) = definition.document {
        document.render_data(&input.variables)?
    } else {
        json!({"data": input.variables})
    };
    let prepared = worker_job(
        &app.renderer,
        Operation::PrepareSigning,
        workspace,
        false,
        format!("[{source},{data}]").into(),
    )
    .await
    .map_err(|failure| {
        if failure.status < 500 && failure.status != 429 {
            Failure::invalid("incompatible_template", json!(failure.detail.as_deref()))
        } else {
            Failure::new(
                StatusCode::from_u16(failure.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                failure.code,
            )
        }
    })?;
    let (metadata, pdf) = unbundle(prepared).ok_or_else(Failure::internal)?;
    if !pdf.starts_with(b"%PDF-") {
        let report: Value = serde_json::from_slice(&metadata).map_err(|_| Failure::internal())?;
        return Err(Failure::invalid("layout_invalid", report["diagnostics"].clone()));
    }
    Ok(([(header::CONTENT_TYPE, "application/pdf"), (header::CONTENT_DISPOSITION, "inline")], pdf)
        .into_response())
}
