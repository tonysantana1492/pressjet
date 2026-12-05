use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use pressjet_engine::MAX_CLOUD_PDF_BYTES;
use pressjet_engine::Operation;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::super::{App, Project, digest, new_id, unbundle, worker_job};
use super::cloud::{Document, Open, Recipient, lock_intent, open_envelope, validate_schedule};
use super::cloud_templates::{self, Definition};
use super::{Failure, Result, editing_actor, idempotency_key, read_body, runtime_project};

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Generate {
    template_id: String,
    template_sha256: String,
    data: serde_json::Map<String, Value>,
    #[serde(default, skip_serializing_if = "super::cloud::omit_false")]
    workspace_document: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    primary_document: Option<Document>,
    #[serde(default)]
    additional_documents: Vec<Document>,
    recipients: Vec<Recipient>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    send_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reminder_after_minutes: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reminder_every_minutes: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expires_in_days: Option<i32>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Submission {
    Registered(Generate),
    Published(Published),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Published {
    envelope_template: TemplateVersion,
    variables: serde_json::Map<String, Value>,
    recipients: Vec<Assignment>,
    #[serde(default)]
    send_at: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TemplateVersion {
    id: String,
    version: i32,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Assignment {
    pub role: String,
    pub email: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_code_sha256: Option<String>,
}

pub async fn generate(
    State(app): State<Arc<App>>,
    request: Request,
) -> Result<(StatusCode, [(header::HeaderName, String); 1], Json<Value>)> {
    let actor = editing_actor(&app, request.headers()).await?;
    let sender = &actor.workspace;
    let verification = actor.verification_codes;
    let intent = actor.namespace(&idempotency_key(request.headers())?);
    let (body, submission): (_, Submission) = read_body(&app, request).await?;
    if matches!(submission, Submission::Registered(_)) {
        actor.service()?;
    }
    let intent = format!("send:{intent}");
    let body_sha = digest(&body);
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    lock_intent(&tx, "generate", &sender.project, &intent).await?;
    if let Some(row) = tx
        .query_opt(
            "SELECT id, body_sha FROM signing_cloud_operations WHERE project = $1 AND intent = $2",
            &[&sender.project, &intent],
        )
        .await?
    {
        if row.get::<_, &str>(1) != body_sha {
            return Err(Failure::conflict("idempotency_key_reused"));
        }
        return Ok(accepted(row.get(0)));
    }
    let (generate, job) = normalize(&app, sender, &tx, submission).await?;
    let id = new_id()?;
    enqueue(&tx, &id, &sender.project, &intent, &body_sha, &generate, &job, verification).await?;
    tx.commit().await?;
    Ok(accepted(&id))
}

async fn normalize(
    app: &App,
    sender: &Project,
    tx: &deadpool_postgres::Transaction<'_>,
    submission: Submission,
) -> Result<(Generate, axum::body::Bytes)> {
    let send_at = match &submission {
        Submission::Registered(generate) => generate.send_at.as_deref(),
        Submission::Published(published) => published.send_at.as_deref(),
    };
    if let Some(send_at) = send_at {
        time::OffsetDateTime::parse(send_at, &time::format_description::well_known::Rfc3339)
            .map_err(|_| Failure::bad("invalid_schedule"))?;
    }
    match submission {
        Submission::Registered(generate) => {
            if generate.workspace_document || generate.primary_document.is_some() {
                return Err(Failure::bad("invalid_generation_request"));
            }
            validate_schedule(
                generate.reminder_after_minutes,
                generate.reminder_every_minutes,
                generate.expires_in_days,
            )?;
            let entry = app
                .templates
                .get(&generate.template_id)
                .filter(|_| sender.templates.contains(&generate.template_id))
                .ok_or_else(Failure::missing)?;
            if entry.digest.as_bytes() != generate.template_sha256.as_bytes() {
                return Err(Failure::conflict("template_changed"));
            }
            let job = entry.job(json!({"data": generate.data}).to_string().as_bytes());
            Ok((generate, job))
        }
        Submission::Published(published) => {
            let reference = published.envelope_template;
            let (definition, source) =
                cloud_templates::load(tx, &sender.project, &reference.id, reference.version)
                    .await?;
            let definition: Definition =
                serde_json::from_value(definition).map_err(|_| Failure::internal())?;
            if !definition.visible_to(sender) {
                return Err(Failure::missing());
            }
            let count = published.recipients.len();
            let mut assignments: HashMap<_, _> =
                published.recipients.into_iter().map(|item| (item.role.clone(), item)).collect();
            if assignments.len() != count || count != definition.roles.len() {
                return Err(Failure::bad("invalid_recipient_roles"));
            }
            let recipients = definition
                .roles
                .into_iter()
                .map(|role| {
                    let assignment = assignments
                        .remove(&role.role)
                        .ok_or_else(|| Failure::bad("invalid_recipient_roles"))?;
                    Ok(Recipient {
                        role: role.role,
                        email: assignment.email,
                        kind: role.kind,
                        stage: role.stage,
                        auth: role.auth,
                        delegation_allowed: role.delegation_allowed,
                        certificate_sha256: None,
                        expected_name: assignment.expected_name,
                        access_code_sha256: assignment.access_code_sha256,
                        member_id: None,
                        signature_meaning: None,
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            super::cloud::check_cloud_recipients(&recipients, app.mail_mode.enabled())?;
            let data = if let Some(document) = &definition.document {
                document.render_data(&published.variables)?
            } else {
                json!({"data": published.variables})
            };
            let job = if definition.primary_document.is_some() {
                axum::body::Bytes::new()
            } else {
                format!("[{source},{data}]").into()
            };
            Ok((
                Generate {
                    template_id: definition.template_id,
                    template_sha256: definition.template_sha256,
                    data: published.variables,
                    workspace_document: definition.document.is_some(),
                    primary_document: definition.primary_document,
                    additional_documents: definition.additional_documents,
                    recipients,
                    send_at: published.send_at,
                    reminder_after_minutes: definition.reminder_after_minutes,
                    reminder_every_minutes: definition.reminder_every_minutes,
                    expires_in_days: definition.expires_in_days,
                },
                job,
            ))
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn enqueue(
    tx: &deadpool_postgres::Transaction<'_>,
    id: &str,
    workspace: &str,
    intent: &str,
    body_sha: &str,
    generate: &Generate,
    job: &[u8],
    verification: bool,
) -> Result<()> {
    let wire = serde_json::to_value(generate).map_err(|_| Failure::internal())?;
    tx.execute(
        "INSERT INTO signing_cloud_operations
            (id, project, intent, body_sha, request, render_job, verification_codes, claim_until)
         VALUES ($1,$2,$3,$4,$5,$6,$7,GREATEST(clock_timestamp(), $8::text::timestamptz))",
        &[&id, &workspace, &intent, &body_sha, &wire, &job, &verification, &generate.send_at],
    )
    .await?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn enqueue_template(
    app: &App,
    sender: &Project,
    tx: &deadpool_postgres::Transaction<'_>,
    intent: &str,
    body_sha: &str,
    template: (String, i32),
    variables: serde_json::Map<String, Value>,
    recipients: Vec<Assignment>,
    verification: bool,
) -> Result<String> {
    let id = new_id()?;
    let submission = Submission::Published(Published {
        envelope_template: TemplateVersion { id: template.0, version: template.1 },
        variables,
        recipients,
        send_at: None,
    });
    let (generate, job) = normalize(app, sender, tx, submission).await?;
    enqueue(tx, &id, &sender.project, intent, body_sha, &generate, &job, verification).await?;
    Ok(id)
}

fn accepted(id: &str) -> (StatusCode, [(header::HeaderName, String); 1], Json<Value>) {
    let path = format!("/cloud/v1/operations/{id}");
    (
        StatusCode::ACCEPTED,
        [(header::LOCATION, path.clone())],
        Json(json!({"operationId": id, "location": path})),
    )
}

pub async fn status(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let actor = editing_actor(&app, &headers).await?;
    let sender = &actor.workspace;
    let row = app
        .db
        .get()
        .await?
        .query_opt(
            "SELECT status, result, request->>'sendAt' FROM signing_cloud_operations WHERE project = $1 AND id = $2",
            &[&sender.project, &id],
        )
        .await?
        .ok_or_else(Failure::missing)?;
    Ok(Json(json!({"operationId": id, "status": row.get::<_, &str>(0),
        "result": row.get::<_, Option<Value>>(1), "sendAt": row.get::<_, Option<&str>>(2)})))
}

pub(in crate::signing) async fn run(app: Arc<App>, parallel: usize) {
    let mut tasks = tokio::task::JoinSet::<()>::new();
    for _ in 0..parallel {
        let app = app.clone();
        tasks.spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_millis(250));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                if let Err(error) = process_one(&app).await {
                    eprintln!("PressJet Cloud command worker: {}", error.1);
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            }
        });
    }
    while let Some(result) = tasks.join_next().await {
        if let Err(error) = result {
            eprintln!("PressJet Cloud command worker stopped: {error}");
        }
    }
}

async fn process_one(app: &App) -> Result<()> {
    let db = app.db.get().await?;
    let row = db.query_opt(
        "WITH next AS (
             SELECT id FROM signing_cloud_operations WHERE status IN ('queued','running')
               AND claim_until <= clock_timestamp()
             ORDER BY claim_until, id FOR UPDATE SKIP LOCKED LIMIT 1
         )
         UPDATE signing_cloud_operations op
         SET status = 'running', attempts = attempts + 1, claim_until = clock_timestamp() + interval '120 seconds'
         FROM next WHERE op.id = next.id
         RETURNING op.id, op.project, op.body_sha, op.request, op.render_job, op.verification_codes, op.attempts",
        &[],
    ).await?;
    drop(db);
    let Some(row) = row else {
        return Ok(());
    };
    let id: &str = row.get(0);
    let workspace: &str = row.get(1);
    let attempt: i32 = row.get(6);
    let result = execute(app, &row, id, workspace).await;
    let (state, result) = match result {
        Ok(value) => ("available", Some(value)),
        Err(error)
            if attempt < 8
                && (error.0.is_server_error() || error.0 == StatusCode::TOO_MANY_REQUESTS) =>
        {
            ("queued", None)
        }
        Err(error) => ("failed", Some(json!({"error": {"code": error.1, "details": error.2}}))),
    };
    let wait = 2_i32.pow(attempt.clamp(0, 6) as u32);
    app.db.get().await?.execute(
        "UPDATE signing_cloud_operations
         SET status = $1, result = $2, claim_until = clock_timestamp() + ($3::integer * interval '1 second')
         WHERE id = $4 AND attempts = $5 AND status = 'running'",
        &[&state, &result, &wait, &id, &attempt],
    ).await?;
    Ok(())
}

async fn execute(app: &App, row: &tokio_postgres::Row, id: &str, workspace: &str) -> Result<Value> {
    let request: Generate = serde_json::from_value(row.get(3)).map_err(|_| Failure::internal())?;
    let db = app.db.get().await?;
    let sender = runtime_project(app, &db, workspace, None).await?;
    drop(db);
    let doc = match &request.primary_document {
        Some(document) => document.clone(),
        None => render(app, row, id, workspace, &request).await?,
    };
    let mut documents = Vec::with_capacity(request.additional_documents.len() + 1);
    documents.push(doc);
    documents.extend(request.additional_documents);
    open_envelope(
        app,
        &sender,
        None,
        &format!("generate:{id}"),
        row.get(2),
        Open {
            documents,
            recipients: request.recipients,
            reminder_after_minutes: request.reminder_after_minutes,
            reminder_every_minutes: request.reminder_every_minutes,
            expires_in_days: request.expires_in_days,
            regulated_records: false,
            certificate_policy: None,
            certificate_provider: None,
        },
    )
    .await
}

async fn render(
    app: &App,
    row: &tokio_postgres::Row,
    id: &str,
    workspace: &str,
    request: &Generate,
) -> Result<Document> {
    let lookup = "SELECT pdf_sha FROM signing_revisions WHERE project = $1 AND id = $2";
    if let Some(row) = app.db.get().await?.query_opt(lookup, &[&workspace, &id]).await? {
        return Ok(Document { revision_id: id.to_owned(), pdf_sha256: row.get(0) });
    }
    let job: Vec<u8> = row.get(4);
    let output =
        worker_job(&app.renderer, Operation::PrepareSigning, workspace, row.get(5), job.into())
            .await
            .map_err(|failure| {
                if [400, 422].contains(&failure.status) {
                    Failure::invalid("incompatible_template", json!(failure.detail.as_deref()))
                } else {
                    Failure::new(
                        StatusCode::from_u16(failure.status)
                            .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                        failure.code,
                    )
                }
            })?;
    let (metadata, pdf) = unbundle(output).ok_or_else(Failure::internal)?;
    let mut info: Value = serde_json::from_slice(&metadata).map_err(|_| Failure::internal())?;
    if !pdf.starts_with(b"%PDF-") {
        return Err(Failure::invalid("layout_invalid", info["diagnostics"].clone()));
    }
    if pdf.len() > MAX_CLOUD_PDF_BYTES {
        return Err(Failure::invalid(
            "prepared_pdf_too_large",
            json!({"maxBytes": MAX_CLOUD_PDF_BYTES}),
        ));
    }
    if request.workspace_document {
        let mut roles = request.recipients.iter().filter(|person| person.kind.stamps());
        let fields = info["fields"].as_array_mut().ok_or_else(Failure::internal)?;
        for field in fields {
            let role = roles.next().ok_or_else(Failure::internal)?;
            field["role"] = json!(role.role);
        }
        if roles.next().is_some() {
            return Err(Failure::internal());
        }
    }
    let sha = digest(&pdf);
    let db = app.db.get().await?;
    db.execute(
        "INSERT INTO signing_revisions (id, project, template_id, template_sha, pdf_sha, pdf, pages, fields)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT (id) DO NOTHING",
        &[&id, &workspace, &request.template_id, &request.template_sha256, &sha, &pdf.as_ref(),
          &info["pages"], &info["fields"]],
    ).await?;
    let row = db.query_one(lookup, &[&workspace, &id]).await?;
    Ok(Document { revision_id: id.to_owned(), pdf_sha256: row.get(0) })
}

#[derive(Deserialize)]
#[serde(untagged)]
enum BatchInput {
    Json(Batch),
    Csv(CsvBatch),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch {
    rows: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CsvBatch {
    envelope_template: TemplateVersion,
    csv: String,
}

enum Column {
    Text(String),
    Json(String),
    Recipient(String),
    RecipientName(String),
    RecipientCodeHash(String),
}

impl BatchInput {
    fn rows(self) -> Result<Vec<Value>> {
        match self {
            Self::Json(batch) => Ok(batch.rows),
            Self::Csv(batch) => batch.rows(),
        }
    }
}

impl CsvBatch {
    fn rows(self) -> Result<Vec<Value>> {
        let invalid = || Failure::bad("invalid_batch_csv");
        let mut source = csv::ReaderBuilder::new().flexible(true).from_reader(self.csv.as_bytes());
        let mut headers = std::collections::HashSet::new();
        let columns = source
            .headers()
            .map_err(|_| invalid())?
            .iter()
            .map(|label| {
                let (prefix, key) = label.split_once('.').ok_or_else(invalid)?;
                if !super::cloud::identifier(key)
                    || !headers.insert((
                        if prefix == "json" { "data" } else { prefix }.to_owned(),
                        key.to_owned(),
                    ))
                {
                    return Err(invalid());
                }
                match prefix {
                    "data" => Ok(Column::Text(key.to_owned())),
                    "json" => Ok(Column::Json(key.to_owned())),
                    "recipient" => Ok(Column::Recipient(key.to_owned())),
                    "recipientName" => Ok(Column::RecipientName(key.to_owned())),
                    "recipientCodeSha256" => Ok(Column::RecipientCodeHash(key.to_owned())),
                    _ => Err(invalid()),
                }
            })
            .collect::<Result<Vec<_>>>()?;
        if columns.is_empty()
            || !columns.iter().any(|column| matches!(column, Column::Recipient(_)))
        {
            return Err(invalid());
        }
        let template = json!(self.envelope_template);
        Ok(source.records().take(201).map(|record| {
            let Ok(record) = record else { return Value::Null; };
            if record.len() != columns.len() {
                return Value::Null;
            }
            let mut variables = serde_json::Map::new();
            let mut recipients = std::collections::BTreeMap::<&str, serde_json::Map<String, Value>>::new();
            for (column, cell) in columns.iter().zip(record.iter()) {
                match column {
                    Column::Text(key) => { variables.insert(key.clone(), json!(cell)); }
                    Column::Json(key) => {
                        let Ok(value) = serde_json::from_str(cell) else { return Value::Null; };
                        variables.insert(key.clone(), value);
                    }
                    Column::Recipient(role) => { recipients.entry(role).or_default().insert("email".into(), json!(cell.trim())); }
                    Column::RecipientName(role) => {
                        if !cell.trim().is_empty() { recipients.entry(role).or_default().insert("expectedName".into(), json!(cell.trim())); }
                    }
                    Column::RecipientCodeHash(role) => {
                        if !cell.trim().is_empty() { recipients.entry(role).or_default().insert("accessCodeSha256".into(), json!(cell.trim())); }
                    }
                }
            }
            let recipients: Vec<_> = recipients.into_iter().map(|(role, mut assignment)| {
                assignment.insert("role".into(), json!(role));
                assignment
            }).collect();
            json!({"envelopeTemplate": template, "variables": variables, "recipients": recipients})
        }).collect())
    }
}

fn batch_size(rows: &[Value]) -> Result<()> {
    if !(1..=200).contains(&rows.len()) {
        return Err(Failure::invalid("batch_size_invalid", json!({"maxRows": 200})));
    }
    Ok(())
}

async fn normalize_row(
    app: &App,
    sender: &Project,
    tx: &deadpool_postgres::Transaction<'_>,
    row: Value,
) -> Result<(Generate, axum::body::Bytes)> {
    let request =
        serde_json::from_value(row).map_err(|_| Failure::bad("invalid_generation_request"))?;
    let (generate, job) = normalize(app, sender, tx, request).await?;
    super::cloud::check_cloud_recipients(&generate.recipients, app.mail_mode.enabled())?;
    if generate.additional_documents.len() > 15 {
        return Err(Failure::invalid("invalid_envelope_documents", Value::Null));
    }
    Ok((generate, job))
}

fn problem(failure: Failure) -> Value {
    json!({"code": failure.1, "details": failure.2})
}

pub async fn batch_preview(State(app): State<Arc<App>>, request: Request) -> Result<Json<Value>> {
    let actor = editing_actor(&app, request.headers()).await?;
    let sender = &actor.workspace;
    let (_, batch): (_, BatchInput) = read_body(&app, request).await?;
    let records = batch.rows()?;
    batch_size(&records)?;
    let mut connection = app.db.get().await?;
    let tx = connection.transaction().await?;
    let mut rows = Vec::with_capacity(records.len());
    for (index, row) in records.into_iter().enumerate() {
        match normalize_row(&app, sender, &tx, row).await {
            Ok((generate, _)) => rows.push(json!({"row": index + 1, "valid": true,
                "recipients": generate.recipients.len(), "documents": 1 + generate.additional_documents.len()})),
            Err(error) if error.0.is_client_error() => rows.push(json!({"row": index + 1, "valid": false,
                "error": problem(error)})),
            Err(error) => return Err(error),
        }
    }
    Ok(Json(json!({"rows": rows})))
}

pub async fn batch_start(
    State(app): State<Arc<App>>,
    request: Request,
) -> Result<(StatusCode, Json<Value>)> {
    let actor = editing_actor(&app, request.headers()).await?;
    let sender = &actor.workspace;
    let verification = actor.verification_codes;
    let intent = actor.namespace(&idempotency_key(request.headers())?);
    let (body, batch): (_, BatchInput) = read_body(&app, request).await?;
    let records = batch.rows()?;
    batch_size(&records)?;
    let body_sha = digest(&body);
    let mut connection = app.db.get().await?;
    let tx = connection.transaction().await?;
    lock_intent(&tx, "batch", &sender.project, &intent).await?;
    if let Some(row) = tx
        .query_opt(
            "SELECT id, body_sha FROM signing_cloud_batches WHERE project = $1 AND intent = $2",
            &[&sender.project, &intent],
        )
        .await?
    {
        if row.get::<_, &str>(1) != body_sha {
            return Err(Failure::conflict("idempotency_key_reused"));
        }
        return Ok((StatusCode::ACCEPTED, Json(json!({"batchId": row.get::<_, &str>(0)}))));
    }
    let id = new_id()?;
    tx.execute(
        "INSERT INTO signing_cloud_batches (id, project, intent, body_sha) VALUES ($1,$2,$3,$4)",
        &[&id, &sender.project, &intent, &body_sha],
    )
    .await?;
    let mut remaining = 32 * 1024 * 1024;
    for (index, row) in records.into_iter().enumerate() {
        let position = index as i32 + 1;
        let key = format!("batch:{id}:{position}");
        let (operation, problem) = match normalize_row(&app, sender, &tx, row).await {
            Ok((generate, job)) if job.len() <= remaining => {
                remaining -= job.len();
                let operation = new_id()?;
                enqueue(
                    &tx,
                    &operation,
                    &sender.project,
                    &key,
                    &body_sha,
                    &generate,
                    &job,
                    verification,
                )
                .await?;
                (Some(operation), None)
            }
            Ok(_) => (None, Some(json!({"code": "batch_render_limit"}))),
            Err(error) if error.0.is_client_error() => (None, Some(problem(error))),
            Err(error) => return Err(error),
        };
        tx.execute(
            "INSERT INTO signing_cloud_batch_rows (batch_id, position, operation_id, problem) VALUES ($1,$2,$3,$4)",
            &[&id, &position, &operation, &problem],
        ).await?;
    }
    tx.commit().await?;
    Ok((StatusCode::ACCEPTED, Json(json!({"batchId": id}))))
}

pub async fn batch_status(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let actor = editing_actor(&app, &headers).await?;
    let sender = &actor.workspace;
    let db = app.db.get().await?;
    let rows = db
        .query(
            "SELECT r.position, op.id, COALESCE(op.status, 'failed'), op.result, r.problem
         FROM signing_cloud_batches b JOIN signing_cloud_batch_rows r ON r.batch_id = b.id
         LEFT JOIN signing_cloud_operations op ON op.id = r.operation_id AND op.project = b.project
         WHERE b.project = $1 AND b.id = $2 ORDER BY r.position",
            &[&sender.project, &id],
        )
        .await?;
    if rows.is_empty() {
        return Err(Failure::missing());
    }
    let rows: Vec<_> = rows
        .into_iter()
        .map(|row| {
            json!({
                "row": row.get::<_, i32>(0), "operationId": row.get::<_, Option<&str>>(1),
                "status": row.get::<_, &str>(2), "result": row.get::<_, Option<Value>>(3),
                "error": row.get::<_, Option<Value>>(4),
            })
        })
        .collect();
    Ok(Json(json!({"batchId": id, "rows": rows})))
}

pub async fn batch_retry(
    State(app): State<Arc<App>>,
    Path((id, row)): Path<(String, i32)>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let actor = editing_actor(&app, &headers).await?;
    let sender = &actor.workspace;
    let db = app.db.get().await?;
    let selected = db.query_opt(
        "SELECT r.operation_id FROM signing_cloud_batches b JOIN signing_cloud_batch_rows r ON r.batch_id = b.id
         WHERE b.project = $1 AND b.id = $2 AND r.position = $3",
        &[&sender.project, &id, &row],
    ).await?.ok_or_else(Failure::missing)?;
    let operation =
        selected.get::<_, Option<&str>>(0).ok_or_else(|| Failure::conflict("batch_row_invalid"))?;
    db.execute(
        "UPDATE signing_cloud_operations SET status = 'queued', result = NULL, claim_until = clock_timestamp()
         WHERE project = $1 AND id = $2 AND status = 'failed'",
        &[&sender.project, &operation],
    ).await?;
    Ok(Json(json!({"operationId": operation})))
}
