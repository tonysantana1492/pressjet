use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};

use super::super::{App, digest, new_id};
use super::cloud::{Document, Open, open_in_transaction};
use super::{Actor, Failure, Result, editing_actor, read_body};

pub async fn create(
    State(app): State<Arc<App>>,
    request: Request,
) -> Result<(StatusCode, Json<Value>)> {
    let actor = editing_actor(&app, request.headers()).await?;
    let (_, contents): (_, Open) = read_body(&app, request).await?;
    can_edit(&app, &actor, &contents).await?;
    let value = serde_json::to_value(contents).map_err(|_| Failure::internal())?;
    insert(&app, &actor, value).await
}

async fn insert(app: &App, actor: &Actor<'_>, value: Value) -> Result<(StatusCode, Json<Value>)> {
    let id = new_id()?;
    app.db
        .get()
        .await?
        .execute(
            "INSERT INTO signing_cloud_drafts (id, project, contents, owner_member_id) VALUES ($1,$2,$3,$4)",
            &[&id, &actor.workspace.project, &value, &actor.owner()],
        )
        .await?;
    Ok((StatusCode::CREATED, Json(json!({"draftId": id, "version": 1, "contents": value}))))
}

async fn can_edit(app: &App, actor: &Actor<'_>, contents: &Open) -> Result<()> {
    if contents.documents.len() > 16 || contents.recipients.len() > super::cloud::MAX_RECIPIENTS {
        return Err(Failure::invalid("invalid_draft", Value::Null));
    }
    let ids: Vec<_> = contents.documents.iter().map(|doc| doc.revision_id.as_str()).collect();
    let rows = app
        .db
        .get()
        .await?
        .query(
            "SELECT r.pdf_sha FROM unnest($2::text[]) WITH ORDINALITY ids(id, position)
         JOIN signing_revisions r ON r.id = ids.id AND r.project = $1
           AND (r.owner_member_id IS NULL OR r.owner_member_id = $3) ORDER BY ids.position",
            &[&actor.workspace.project, &ids, &actor.owner()],
        )
        .await?;
    if rows.len() != ids.len() {
        return Err(Failure::missing());
    }
    if rows
        .iter()
        .zip(&contents.documents)
        .any(|(row, doc)| row.get::<_, &str>(0) != doc.pdf_sha256)
    {
        return Err(Failure::conflict("revision_hash_mismatch"));
    }
    Ok(())
}

pub async fn get(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let actor = editing_actor(&app, &headers).await?;
    let row = app
        .db
        .get()
        .await?
        .query_opt(
            "SELECT version, contents, sent_envelope_id FROM signing_cloud_drafts
         WHERE id = $1 AND project = $2 AND owner_member_id IS NOT DISTINCT FROM $3",
            &[&id, &actor.workspace.project, &actor.owner()],
        )
        .await?
        .ok_or_else(Failure::missing)?;
    Ok(Json(json!({"draftId": id, "version": row.get::<_, i64>(0),
        "contents": row.get::<_, Value>(1), "envelopeId": row.get::<_, Option<String>>(2)})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    version: i64,
    contents: Open,
}

pub async fn edit(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Json<Value>> {
    let actor = editing_actor(&app, request.headers()).await?;
    let (_, input): (_, Edit) = read_body(&app, request).await?;
    can_edit(&app, &actor, &input.contents).await?;
    let value = serde_json::to_value(input.contents).map_err(|_| Failure::internal())?;
    let db = app.db.get().await?;
    if let Some(row) = db.query_opt(
        "UPDATE signing_cloud_drafts SET version = version + 1, contents = $3, updated_at = clock_timestamp()
         WHERE id = $1 AND project = $2 AND version = $4 AND sent_envelope_id IS NULL
           AND owner_member_id IS NOT DISTINCT FROM $5 RETURNING version",
        &[&id, &actor.workspace.project, &value, &input.version, &actor.owner()],
    ).await? {
        return Ok(Json(json!({"draftId": id, "version": row.get::<_, i64>(0), "contents": value})));
    }
    db.query_opt(
        "SELECT version FROM signing_cloud_drafts
         WHERE id = $1 AND project = $2 AND owner_member_id IS NOT DISTINCT FROM $3",
        &[&id, &actor.workspace.project, &actor.owner()],
    )
    .await?
    .ok_or_else(Failure::missing)?;
    Err(Failure::conflict("draft_changed"))
}

pub async fn duplicate(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<(StatusCode, Json<Value>)> {
    let actor = editing_actor(&app, &headers).await?;
    let sender = &actor.workspace;
    let db = app.db.get().await?;
    let row = db.query_opt(
        "SELECT e.id, (SELECT jsonb_agg(jsonb_build_object('role', p.signing_role,'email',p.email,
            'kind',p.participant_kind,'stage',COALESCE(p.routing_stage, 0),'auth',p.recipient_auth,'expectedName',p.expected_name)
            || CASE WHEN p.delegation_allowed THEN jsonb_build_object('delegationAllowed',true) ELSE '{}'::jsonb END
            || CASE WHEN p.certificate_sha IS NOT NULL THEN jsonb_build_object('certificateSha256',p.certificate_sha) ELSE '{}'::jsonb END
            || CASE WHEN p.regulated_member_id IS NOT NULL THEN jsonb_build_object(
                'memberId',p.regulated_member_id,'signatureMeaning',p.regulated_meaning) ELSE '{}'::jsonb END
            ORDER BY p.position)
          FROM signing_participants p WHERE p.envelope_id = e.id), e.reminder_after_minutes,
          e.regulated_records,e.certificate_policy,e.certificate_provider,e.reminder_every_minutes
         FROM signing_envelopes e WHERE e.id = $1 AND e.project = $2 AND e.review_sha IS NOT NULL",
        &[&id, &sender.project],
    ).await?.ok_or_else(Failure::missing)?;
    let references = db
        .query(
            "SELECT r.id, r.pdf_sha FROM signing_envelope_documents d
         JOIN signing_revisions r ON r.id = d.revision_id AND r.project = d.project
         WHERE d.envelope_id = $1 ORDER BY d.position",
            &[&id],
        )
        .await?;
    let documents: Vec<_> = references
        .into_iter()
        .map(|row| Document { revision_id: row.get(0), pdf_sha256: row.get(1) })
        .collect();
    let recipients: Value = row.get(1);
    let mut contents = json!({"documents": documents, "recipients": recipients});
    if let Some(minutes) = row.get::<_, Option<i32>>(2) {
        contents["reminderAfterMinutes"] = json!(minutes);
    }
    if let Some(minutes) = row.get::<_, Option<i32>>(6) {
        contents["reminderEveryMinutes"] = json!(minutes);
    }
    if row.get::<_, bool>(3) {
        contents["regulatedRecords"] = json!(true);
    }
    if let Some(policy) = row.get::<_, Option<&str>>(4) {
        contents["certificatePolicy"] = json!(policy);
        contents["certificateProvider"] = json!(row.get::<_, &str>(5));
    }
    drop(db);
    insert(&app, &actor, contents).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Send {
    version: i64,
}

pub async fn send(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    request: Request,
) -> Result<(StatusCode, Json<Value>)> {
    let actor = editing_actor(&app, request.headers()).await?;
    let sender = &actor.workspace;
    let (_, input): (_, Send) = read_body(&app, request).await?;
    let mut connection = app.db.get().await?;
    let tx = connection.transaction().await?;
    let draft = tx
        .query_opt(
            "SELECT version, contents FROM signing_cloud_drafts WHERE id = $1 AND project = $2
         AND owner_member_id IS NOT DISTINCT FROM $3 FOR UPDATE",
            &[&id, &sender.project, &actor.owner()],
        )
        .await?
        .ok_or_else(Failure::missing)?;
    if draft.get::<_, i64>(0) != input.version {
        return Err(Failure::conflict("draft_changed"));
    }
    let contents: Value = draft.get(1);
    let body = serde_json::to_vec(&contents).map_err(|_| Failure::internal())?;
    let open = serde_json::from_value(contents).map_err(|_| Failure::internal())?;
    let envelope = open_in_transaction(
        &app,
        sender,
        actor.owner(),
        &tx,
        &format!("draft:{id}"),
        &digest(&body),
        open,
    )
    .await?;
    let envelope_id = envelope["envelopeId"].as_str().ok_or_else(Failure::internal)?;
    tx.execute(
        "UPDATE signing_cloud_drafts SET sent_envelope_id = $1 WHERE id = $2 AND project = $3",
        &[&envelope_id, &id, &sender.project],
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(envelope)))
}
