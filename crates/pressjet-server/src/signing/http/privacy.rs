use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};

use super::super::{App, new_id};
use super::{Actor, Failure, Result, cloud_team, mfa, read_body_limited};

async fn administrator<'a>(app: &'a App, headers: &HeaderMap) -> Result<Actor<'a>> {
    let actor = cloud_team::admin(app, headers).await?;
    if actor.owner().is_some() {
        mfa::require_fresh(app, headers).await?;
    }
    Ok(actor)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Subject {
    email: String,
    after: Option<String>,
}

pub async fn export(State(app): State<Arc<App>>, request: Request) -> Result<Json<Value>> {
    let actor = administrator(&app, request.headers()).await?;
    let (_, body): (_, Subject) = read_body_limited(&app, request, 2048).await?;
    let email = body.email.trim();
    pressjet_engine::envelope::check_recipients(&[email.to_owned()], 1).map_err(super::shared)?;
    if body.after.as_deref().is_some_and(|value| !super::sessions::token_is_well_formed(value)) {
        return Err(Failure::bad("invalid_privacy_cursor"));
    }
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    let rows = tx.query(
        "SELECT p.id,e.id,e.status,p.signing_role,p.expected_name,p.email,p.decision,e.privacy_hold,
            ((e.status IN ('declined','expired','revoked') OR e.status='open' AND e.expires_at <= clock_timestamp()) OR e.status='available' AND e.artifacts_purged_at IS NOT NULL),
            p.recipient_auth,e.regulated_records
         FROM signing_participants p JOIN signing_envelopes e ON e.id=p.envelope_id
         WHERE e.project=$1 AND e.review_sha IS NOT NULL AND lower(p.email)=lower($2)
           AND p.identity_erased_at IS NULL AND ($3::text IS NULL OR p.id>$3)
         ORDER BY p.id LIMIT 51",
        &[&actor.workspace.project, &email, &body.after],
    ).await?;
    mfa::record(&*tx, &actor.workspace.project, &mfa::principal(&actor), "subject_exported")
        .await?;
    tx.commit().await?;
    let entries: Vec<_> = rows
        .iter()
        .take(50)
        .map(|row| {
            json!({
                "participantId":row.get::<_,&str>(0),"envelopeId":row.get::<_,&str>(1),
                "status":row.get::<_,&str>(2),"role":row.get::<_,&str>(3),
                "expectedName":row.get::<_,Option<&str>>(4),"email":row.get::<_,&str>(5),
                "decision":row.get::<_,Option<Value>>(6),"privacyHold":row.get::<_,bool>(7),
                "eligibleForErasure":row.get::<_,bool>(8) && !row.get::<_,bool>(7) && !row.get::<_,bool>(10),
                "accessMethod":row.get::<_,&str>(9),
            })
        })
        .collect();
    Ok(Json(json!({"entries":entries, "after":(rows.len()>50).then(||rows[49].get::<_,&str>(0))})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Hold {
    held: bool,
}

pub async fn hold(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Json<Value>> {
    let actor = administrator(&app, request.headers()).await?;
    let (_, input): (_, Hold) = read_body_limited(&app, request, 128).await?;
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    let row = tx.query_opt(
        "UPDATE signing_envelopes SET privacy_hold=$3 WHERE project=$1 AND id=$2 AND review_sha IS NOT NULL
         RETURNING artifacts_purged_at IS NOT NULL",
        &[&actor.workspace.project, &id, &input.held],
    ).await?.ok_or_else(Failure::missing)?;
    mfa::record_target(
        &*tx,
        &actor.workspace.project,
        &mfa::principal(&actor),
        Some(&id),
        if input.held { "envelope_hold_applied" } else { "envelope_hold_released" },
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"held":input.held,"artifactsAlreadyPurged":row.get::<_,bool>(0)})))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Erasure {
    participant_id: String,
    expected_email: String,
}

pub async fn schedule(
    State(app): State<Arc<App>>,
    request: Request,
) -> Result<(StatusCode, Json<Value>)> {
    let actor = administrator(&app, request.headers()).await?;
    let (_, input): (_, Erasure) = read_body_limited(&app, request, 2048).await?;
    let project = &actor.workspace.project;
    let principal = mfa::principal(&actor);
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    let recipient = tx
        .query_opt(
            "SELECT e.id, NOT e.privacy_hold AND NOT e.regulated_records AND ((e.status IN ('declined','expired','revoked') OR e.status='open' AND e.expires_at <= clock_timestamp())
            OR e.status='available' AND e.artifacts_purged_at IS NOT NULL)
         FROM signing_participants p JOIN signing_envelopes e ON e.id=p.envelope_id
         WHERE e.project=$1 AND p.id=$2 AND lower(p.email)=lower($3) AND e.review_sha IS NOT NULL
           AND p.identity_erased_at IS NULL FOR UPDATE OF e",
            &[project, &input.participant_id, &input.expected_email],
        )
        .await?
        .ok_or_else(Failure::missing)?;
    if !recipient.get::<_, bool>(1) {
        return Err(Failure::conflict("participant_identity_retained"));
    }
    let candidate = new_id()?;
    let row = tx.query_one(
        "INSERT INTO signing_cloud_privacy_requests (id,project,envelope_id,participant_id,requested_by)
         VALUES ($1,$2,$3,$4,$5) ON CONFLICT (participant_id) WHERE status IN ('pending','completed')
         DO UPDATE SET participant_id=EXCLUDED.participant_id
         RETURNING id,to_char(eligible_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')",
        &[&candidate, project, &recipient.get::<_,&str>(0), &input.participant_id, &principal],
    ).await?;
    let id: &str = row.get(0);
    if id == candidate {
        mfa::record_target(&*tx, project, &principal, Some(id), "recipient_erasure_scheduled")
            .await?;
    }
    tx.commit().await?;
    Ok((StatusCode::ACCEPTED, Json(json!({"id":id,"eligibleAt":row.get::<_,&str>(1)}))))
}

#[derive(Deserialize)]
pub struct RequestPage {
    after: Option<String>,
}

pub async fn list(
    State(app): State<Arc<App>>,
    Query(page): Query<RequestPage>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let actor = administrator(&app, &headers).await?;
    let rows = app.db.get().await?.query(
        "SELECT id,envelope_id,participant_id,status,requested_by,to_char(eligible_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
         FROM signing_cloud_privacy_requests WHERE project=$1 AND ($2::text IS NULL OR id>$2)
         ORDER BY id LIMIT 101",
        &[&actor.workspace.project, &page.after],
    ).await?;
    let entries: Vec<_> = rows.iter().take(100).map(|row| json!({
        "id":row.get::<_,&str>(0),"envelopeId":row.get::<_,&str>(1),"participantId":row.get::<_,&str>(2),
        "status":row.get::<_,&str>(3),"requestedBy":row.get::<_,&str>(4),"eligibleAt":row.get::<_,&str>(5),
    })).collect();
    Ok(Json(json!({"requests":entries,"after":(rows.len()>100).then(||rows[99].get::<_,&str>(0))})))
}

pub async fn cancel(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<StatusCode> {
    let actor = administrator(&app, &headers).await?;
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    if tx.execute(
        "UPDATE signing_cloud_privacy_requests SET status='canceled',resolved_at=clock_timestamp()
         WHERE project=$1 AND id=$2 AND status='pending'",
        &[&actor.workspace.project, &id],
    ).await? == 0 {
        return Err(Failure::missing());
    }
    mfa::record_target(
        &*tx,
        &actor.workspace.project,
        &mfa::principal(&actor),
        Some(&id),
        "recipient_erasure_canceled",
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(in crate::signing) async fn erase_due(db: &super::super::Database) -> Result<()> {
    let mut connection = db.get().await?;
    let tx = connection.transaction().await?;
    let rows = tx.query(
        "SELECT r.id,r.project,r.participant_id,e.id,
            NOT e.privacy_hold AND NOT e.regulated_records AND ((e.status IN ('declined','expired','revoked') OR e.status='open' AND e.expires_at <= clock_timestamp())
                OR e.status='available' AND e.artifacts_purged_at IS NOT NULL)
         FROM signing_cloud_privacy_requests r JOIN signing_envelopes e ON e.id=r.envelope_id AND e.project=r.project
         WHERE r.status='pending' AND r.eligible_at <= clock_timestamp() ORDER BY r.eligible_at,r.id
         FOR UPDATE OF r,e SKIP LOCKED LIMIT 16",
        &[],
    ).await?;
    for row in rows {
        let id: &str = row.get(0);
        let project: &str = row.get(1);
        let participant: &str = row.get(2);
        let envelope: &str = row.get(3);
        let allowed: bool = row.get(4);
        if allowed {
            tx.execute(
                "UPDATE signing_participants SET email='erased-'||id||'@invalid.invalid', expected_name=NULL,
                    decision=CASE WHEN decision IS NULL THEN NULL ELSE jsonb_build_object(
                        'receiptId',decision->'receiptId','action',decision->'action',
                        'role',decision->'role','acceptedAt',decision->'acceptedAt') END,
                    request_sha=NULL, certificate_sha=NULL, signature_drawing=NULL, invitation_nonce=NULL,
                    delegation_allowed=false, external_code_sha=NULL, recipient_auth='link',
                    token_sha='erased-'||id, identity_erased_at=clock_timestamp()
                 WHERE id=$1",
                &[&participant],
            ).await?;
            tx.execute(
                "UPDATE signing_cloud_events SET data=data - ARRAY['name','email','previousEmail','reason','ipAddress',
                 'ipAddressSource','userAgent','initials','fieldValues','signatureDrawingSha256','certificate','identityMethod']
                 WHERE envelope_id=$1 AND data->>'participantId'=$2",
                &[&envelope, &participant],
            ).await?;
            for table in [
                "signing_otp_challenges",
                "signing_notifications",
                "signing_cloud_embed_sessions",
                "signing_cloud_eid_attempts",
                "signing_cloud_hosted_signatures",
            ] {
                tx.execute(
                    &format!("DELETE FROM {table} WHERE participant_id=$1"),
                    &[&participant],
                )
                .await?;
            }
            for table in ["signing_cloud_csc_requests", "signing_cloud_csc_authorizations"] {
                tx.execute(
                    &format!(
                        "DELETE FROM {table} WHERE request_id IN (
                    SELECT request_id FROM signing_personal_signatures WHERE participant_id=$1)"
                    ),
                    &[&participant],
                )
                .await?;
            }
            tx.execute(
                "DELETE FROM signing_personal_signatures WHERE participant_id=$1",
                &[&participant],
            )
            .await?;
        }
        tx.execute(
            "UPDATE signing_cloud_privacy_requests SET status=$2,resolved_at=clock_timestamp() WHERE id=$1",
            &[&id, &if allowed { "completed" } else { "blocked" }],
        ).await?;
        mfa::record_target(
            &*tx,
            project,
            "worker",
            Some(id),
            if allowed { "recipient_erasure_completed" } else { "recipient_erasure_blocked" },
        )
        .await?;
    }
    tx.commit().await?;
    Ok(())
}
