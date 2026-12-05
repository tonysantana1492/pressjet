use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use pressjet_engine::Operation;
use pressjet_engine::envelope::MAX_PREPARED_PDF_BYTES;
use serde::Deserialize;
use serde_json::{Value, json};

use super::super::{App, digest, new_id, unbundle, worker_job};
use super::{Failure, Result, attachment, editing_actor, project, read_body};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Preparation {
    template_id: String,
    template_sha256: String,
    data: serde_json::Map<String, Value>,
}

pub async fn list_templates(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let project = project(&app, &headers).await?;
    let templates: Vec<_> = app
        .templates
        .iter()
        .filter(|(id, _)| project.templates.contains(id))
        .map(|(id, entry)| {
            json!({
                "id": id, "sha256": entry.digest.to_str().expect("hex digest"),
                "textFields": entry.text_fields,
            })
        })
        .collect();
    Ok(Json(json!(templates)))
}

pub async fn prepare(
    State(app): State<Arc<App>>,
    request: Request,
) -> Result<(StatusCode, Json<Value>)> {
    let actor = editing_actor(&app, request.headers()).await?;
    let sender = &actor.workspace;
    let operation = actor.namespace("prepare");
    let intent = request
        .headers()
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .filter(|key| {
            !key.is_empty() && key.len() <= 128 && key.bytes().all(|c| c.is_ascii_graphic())
        })
        .ok_or_else(|| Failure::bad("idempotency_key_required"))?
        .to_owned();
    let (body, input): (_, Preparation) = read_body(&app, request).await?;
    if input.template_sha256.len() != 64
        || !input.template_sha256.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    {
        return Err(Failure::bad("invalid_template_sha256"));
    }
    let body_sha = digest(&body);
    let params: &[&(dyn tokio_postgres::types::ToSql + Sync)] =
        &[&sender.project, &intent, &operation];
    let lookup = "SELECT body_sha, receipt FROM signing_requests
                  WHERE project = $1 AND operation = $3 AND intent = $2";
    if let Some(row) = app.db.get().await?.query_opt(lookup, params).await? {
        return receipt(row, &body_sha);
    }
    let entry = app
        .templates
        .get(&input.template_id)
        .filter(|_| sender.templates.contains(&input.template_id))
        .ok_or_else(Failure::missing)?;
    if entry.digest.as_bytes() != input.template_sha256.as_bytes() {
        return Err(Failure::conflict("template_changed"));
    }
    let job = json!({"data": input.data}).to_string();
    let bytes = worker_job(
        &app.renderer,
        Operation::PrepareSigning,
        &sender.project,
        actor.verification_codes,
        entry.job(job.as_bytes()),
    )
    .await
    .map_err(|failure| {
        if [400, 422].contains(&failure.status) {
            Failure::invalid("incompatible_template", json!(failure.detail.as_deref()))
        } else {
            Failure::new(
                StatusCode::from_u16(failure.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                failure.code,
            )
        }
    })?;
    let (metadata, pdf) = unbundle(bytes).ok_or_else(Failure::internal)?;
    let metadata: Value = serde_json::from_slice(&metadata).map_err(|_| Failure::internal())?;
    if !pdf.starts_with(b"%PDF-") {
        return Err(Failure::invalid("layout_invalid", metadata["diagnostics"].clone()));
    }
    if pdf.len() > MAX_PREPARED_PDF_BYTES {
        return Err(Failure::invalid(
            "prepared_pdf_too_large",
            json!({"maxBytes": MAX_PREPARED_PDF_BYTES}),
        ));
    }
    let revision = new_id()?;
    let pdf_sha = digest(&pdf);
    let response = json!({
        "revisionId": revision, "templateId": input.template_id, "templateSha256": input.template_sha256,
        "pdfSha256": pdf_sha, "pdfUrl": format!("/v1/signing/revisions/{revision}/pdf"),
        "pages": metadata["pages"], "fields": metadata["fields"],
    });
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    // Render outside this transaction. The lock serializes only publication of the same intent.
    tx.query_one(
        "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
        &[&format!("pressjet-signing:{operation}:{}:{intent}", sender.project)],
    )
    .await?;
    if let Some(row) = tx.query_opt(lookup, params).await? {
        return receipt(row, &body_sha);
    }
    tx.execute(
        "INSERT INTO signing_revisions (id, project, template_id, template_sha, pdf_sha, pdf, pages, fields, owner_member_id)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)",
        &[&revision, &sender.project, &input.template_id, &input.template_sha256,
          &pdf_sha, &pdf.as_ref(), &metadata["pages"], &metadata["fields"], &actor.owner()],
    ).await?;
    tx.execute(
        "INSERT INTO signing_requests (project, operation, intent, body_sha, revision_id, receipt)
         VALUES ($1,$6,$2,$3,$4,$5)",
        &[&sender.project, &intent, &body_sha, &revision, &response, &operation],
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(response)))
}

pub(super) fn receipt(
    row: tokio_postgres::Row,
    body_sha: &str,
) -> Result<(StatusCode, Json<Value>)> {
    if row.get::<_, String>(0) != body_sha {
        return Err(Failure::conflict("idempotency_key_reused"));
    }
    Ok((StatusCode::CREATED, Json(row.get(1))))
}

pub async fn download(
    State(app): State<Arc<App>>,
    Path(revision): Path<String>,
    headers: HeaderMap,
) -> Result<Response> {
    let actor = editing_actor(&app, &headers).await?;
    let row = app
        .db
        .get()
        .await?
        .query_opt(
            "SELECT pdf, pdf_sha FROM signing_revisions WHERE project = $1 AND id = $2
             AND (owner_member_id IS NULL OR owner_member_id = $3)",
            &[&actor.workspace.project, &revision, &actor.owner()],
        )
        .await?
        .ok_or_else(Failure::missing)?;
    attachment(
        row.get(0),
        &row.get::<_, String>(1),
        "inline; filename=agreement.pdf",
        "application/pdf",
    )
}
