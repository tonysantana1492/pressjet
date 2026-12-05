use std::collections::HashSet;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::super::{App, digest, new_id};
use super::cloud::{Kind, RecipientAuth, identifier};
use super::cloud_commands::{self, Assignment};
use super::cloud_templates::{self, Definition};
use super::{
    Failure, Result, idempotency_key, managing_actor, read_body_limited, runtime_project, sessions,
};

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Form {
    title: String,
    template_id: String,
    template_version: i32,
    fields: Vec<Field>,
    #[serde(default)]
    defaults: Map<String, Value>,
    visitor_role: String,
    email_field: String,
    #[serde(default)]
    recipients: Vec<Assignment>,
    expires_in_hours: i32,
    max_submissions: i32,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Field {
    key: String,
    label: String,
    kind: FieldKind,
    required: bool,
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum FieldKind {
    Text,
    Email,
    Number,
    Checkbox,
}

fn label(value: &str) -> bool {
    !value.trim().is_empty() && value.chars().count() <= 120 && !value.chars().any(char::is_control)
}

fn public(form: &Form) -> Value {
    json!({"title": form.title, "fields": form.fields})
}

fn valid_addresses(emails: &[String]) -> bool {
    let mut distinct = std::collections::HashSet::new();
    emails.len() <= super::cloud::MAX_RECIPIENTS
        && emails.iter().all(|email| {
            distinct.insert(email.to_ascii_lowercase())
                && pressjet_engine::envelope::check_recipients(std::slice::from_ref(email), 1)
                    .is_ok()
        })
}

pub(super) async fn publish(
    State(app): State<Arc<App>>,
    request: Request,
) -> Result<(StatusCode, Json<Value>)> {
    let actor = managing_actor(&app, request.headers()).await?;
    let sender = &actor.workspace;
    let verification = actor.verification_codes;
    if !app.mail_mode.enabled() {
        return Err(Failure::conflict("email_delivery_disabled"));
    }
    let (_, form): (_, Form) = read_body_limited(&app, request, 96 * 1024).await?;
    let mut names = HashSet::new();
    if !label(&form.title)
        || !identifier(&form.template_id)
        || form.template_version < 1
        || !(1..=32).contains(&form.fields.len())
        || !(1..=720).contains(&form.expires_in_hours)
        || !(1..=1000).contains(&form.max_submissions)
        || form.fields.iter().any(|field| {
            !identifier(&field.key)
                || !label(&field.label)
                || form.defaults.contains_key(&field.key)
                || !names.insert(&field.key)
        })
        || !form.fields.iter().any(|field| {
            field.key == form.email_field && field.kind == FieldKind::Email && field.required
        })
    {
        return Err(Failure::bad("invalid_public_form"));
    }
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    let (definition, _) =
        cloud_templates::load(&tx, &sender.project, &form.template_id, form.template_version)
            .await?;
    let definition: Definition =
        serde_json::from_value(definition).map_err(|_| Failure::internal())?;
    if !definition.visible_to(sender) {
        return Err(Failure::missing());
    }
    let mut fixed = HashSet::new();
    let emails: Vec<_> = form.recipients.iter().map(|item| item.email.clone()).collect();
    if !definition.roles.iter().any(|role| {
        role.role == form.visitor_role
            && role.kind == Kind::Signer
            && role.auth == RecipientAuth::EmailOtp
    }) || definition
        .roles
        .iter()
        .any(|role| matches!(role.auth, RecipientAuth::ExternalCode | RecipientAuth::EidEasy))
        || form.recipients.iter().any(|person| person.access_code_sha256.is_some())
        || form.recipients.len() + 1 != definition.roles.len()
        || form.recipients.iter().any(|item| {
            item.role == form.visitor_role
                || !fixed.insert(&item.role)
                || !definition.roles.iter().any(|role| role.role == item.role)
                || app.mail_mode.check(&item.email).is_err()
        })
        || (!emails.is_empty() && !valid_addresses(&emails))
    {
        return Err(Failure::bad("invalid_public_form_recipients"));
    }
    let id = new_id()?;
    let wire = serde_json::to_value(&form).map_err(|_| Failure::internal())?;
    tx.execute(
        "INSERT INTO signing_cloud_public_forms (id,project,definition,verification_codes,expires_at,max_submissions)
         VALUES ($1,$2,$3,$4,clock_timestamp() + make_interval(hours => $5::int),$6)",
        &[&id, &sender.project, &wire, &verification, &form.expires_in_hours, &form.max_submissions],
    ).await?;
    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({"id":id,"url":format!("{}/forms/{id}", app.panel_origin)})),
    ))
}

pub(super) async fn list(State(app): State<Arc<App>>, headers: HeaderMap) -> Result<Json<Value>> {
    let actor = managing_actor(&app, &headers).await?;
    let sender = &actor.workspace;
    let rows = app
        .db
        .get()
        .await?
        .query(
            "SELECT id, definition->>'title', created_at::text, expires_at::text,
                revoked_at IS NULL AND expires_at > clock_timestamp() AND submissions < max_submissions, submissions,max_submissions
         FROM signing_cloud_public_forms WHERE project = $1 ORDER BY created_at DESC,id LIMIT 100",
            &[&sender.project],
        )
        .await?;
    Ok(Json(json!({"forms":rows.iter().map(|r| json!({
        "id":r.get::<_, &str>(0),"title":r.get::<_, &str>(1),"createdAt":r.get::<_, &str>(2),
        "expiresAt":r.get::<_, &str>(3),"active":r.get::<_,bool>(4),
        "submissions":r.get::<_,i32>(5),"maxSubmissions":r.get::<_,i32>(6),
        "url":format!("{}/forms/{}", app.panel_origin,r.get::<_, &str>(0)),
    })).collect::<Vec<_>>()})))
}

pub(super) async fn revoke(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<StatusCode> {
    let actor = managing_actor(&app, &headers).await?;
    let sender = &actor.workspace;
    let touched = app.db.get().await?.execute(
        "UPDATE signing_cloud_public_forms SET revoked_at = COALESCE(revoked_at,clock_timestamp())
         WHERE id = $1 AND project = $2", &[&id,&sender.project],
    ).await?;
    if touched == 0 {
        return Err(Failure::missing());
    }
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn get(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    let row = app
        .db
        .get()
        .await?
        .query_opt(
            "SELECT definition FROM signing_cloud_public_forms WHERE id = $1 AND revoked_at IS NULL
           AND expires_at > clock_timestamp() AND submissions < max_submissions",
            &[&id],
        )
        .await?
        .ok_or_else(Failure::missing)?;
    let form: Form = serde_json::from_value(row.get(0)).map_err(|_| Failure::internal())?;
    Ok(Json(public(&form)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    values: Map<String, Value>,
}

pub(super) async fn submit(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    request: Request,
) -> Result<(StatusCode, Json<Value>)> {
    sessions::require_panel_origin(&app, request.headers())?;
    let intent = digest(idempotency_key(request.headers())?.as_bytes());
    let (bytes, input): (_, Input) = read_body_limited(&app, request, 32 * 1024).await?;
    let body_sha = digest(&bytes);
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    let row = tx.query_opt(
        "SELECT project,definition,verification_codes,revoked_at IS NULL AND expires_at > clock_timestamp(),
                submissions < max_submissions FROM signing_cloud_public_forms WHERE id = $1 FOR UPDATE", &[&id],
    ).await?.ok_or_else(Failure::missing)?;
    if let Some(previous) = tx.query_opt(
        "SELECT id,body_sha FROM signing_cloud_form_submissions WHERE form_id = $1 AND intent = $2",
        &[&id,&intent],
    ).await? {
        if previous.get::<_, &str>(1) != body_sha { return Err(Failure::conflict("idempotency_key_reused")) }
        return Ok(receipt(&id, previous.get(0)));
    }
    if !row.get::<_, bool>(3) {
        return Err(Failure::missing());
    }
    if !row.get::<_, bool>(4) {
        return Err(Failure::conflict("public_form_limit_reached"));
    }
    if !app.mail_mode.enabled() {
        return Err(Failure::conflict("email_delivery_disabled"));
    }
    let form: Form = serde_json::from_value(row.get(1)).map_err(|_| Failure::internal())?;
    let definition: Definition = serde_json::from_value(
        cloud_templates::load(&tx, row.get(0), &form.template_id, form.template_version).await?.0,
    )
    .map_err(|_| Failure::internal())?;
    let sender = runtime_project(
        &app,
        &tx,
        row.get(0),
        (definition.document.is_none() && definition.primary_document.is_none())
            .then_some(definition.template_id.as_str()),
    )
    .await?;
    let mut values = form.defaults;
    let mut input = input.values;
    for field in form.fields {
        let Some(value) = input.remove(&field.key) else {
            if field.required {
                return Err(Failure::invalid(
                    "invalid_public_form_field",
                    json!({"field":field.key}),
                ));
            }
            continue;
        };
        let valid = match field.kind {
            FieldKind::Text => value.as_str().is_some_and(|text| {
                text.chars().count() <= 4096
                    && !text.contains('\0')
                    && (!field.required || !text.trim().is_empty())
            }),
            FieldKind::Email => {
                value.as_str().is_some_and(|address| app.mail_mode.check(address).is_ok())
            }
            FieldKind::Number => value.is_number(),
            FieldKind::Checkbox => {
                value.as_bool().is_some_and(|checked| !field.required || checked)
            }
        };
        if !valid {
            return Err(Failure::invalid("invalid_public_form_field", json!({"field":field.key})));
        }
        values.insert(field.key, value);
    }
    if !input.is_empty() {
        return Err(Failure::bad("unknown_public_form_field"));
    }
    let email = values
        .get(&form.email_field)
        .and_then(Value::as_str)
        .ok_or_else(Failure::internal)?
        .to_owned();
    let mut recipients = form.recipients;
    recipients.push(Assignment {
        role: form.visitor_role,
        email,
        expected_name: None,
        access_code_sha256: None,
    });
    let emails: Vec<_> = recipients.iter().map(|item| item.email.clone()).collect();
    if !valid_addresses(&emails) {
        return Err(Failure::bad("distinct_recipients_required"));
    }
    let submission = new_id()?;
    let operation = cloud_commands::enqueue_template(
        &app,
        &sender,
        &tx,
        &format!("form:{submission}"),
        &body_sha,
        (form.template_id, form.template_version),
        values,
        recipients,
        row.get(2),
    )
    .await?;
    tx.execute(
        "INSERT INTO signing_cloud_form_submissions (id,form_id,intent,body_sha,operation_id)
         VALUES ($1,$2,$3,$4,$5)",
        &[&submission, &id, &intent, &body_sha, &operation],
    )
    .await?;
    tx.execute(
        "UPDATE signing_cloud_public_forms SET submissions = submissions + 1 WHERE id = $1",
        &[&id],
    )
    .await?;
    tx.commit().await?;
    Ok(receipt(&id, &submission))
}

fn receipt(id: &str, submission: &str) -> (StatusCode, Json<Value>) {
    (
        StatusCode::ACCEPTED,
        Json(json!({"submissionId":submission,
        "location":format!("/cloud/v1/public-forms/{id}/submissions/{submission}")})),
    )
}

pub(super) async fn status(
    State(app): State<Arc<App>>,
    Path((id, submission)): Path<(String, String)>,
) -> Result<Json<Value>> {
    let row = app.db.get().await?.query_opt(
        "SELECT o.status FROM signing_cloud_form_submissions s JOIN signing_cloud_operations o ON o.id = s.operation_id
         WHERE s.id = $1 AND s.form_id = $2", &[&submission,&id],
    ).await?.ok_or_else(Failure::missing)?;
    Ok(Json(json!({"status":row.get::<_, &str>(0)})))
}
