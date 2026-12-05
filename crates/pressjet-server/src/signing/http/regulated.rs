use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, StatusCode};
use deadpool_postgres::Transaction;
use serde::Deserialize;
use serde_json::{Value, json};

use super::super::{App, digest};
use super::cloud::{Kind, Open, RecipientAuth};
use super::{
    Failure, Result, cloud_team, editing_actor, mfa, read_body_limited, sessions, token_sha,
};

const SESSION: &str = "regulated_signer_session_required";

pub(super) async fn assignments(
    tx: &Transaction<'_>,
    workspace: &str,
    input: &Open,
    mail_enabled: bool,
) -> Result<HashMap<String, (i64, String)>> {
    if !input.regulated_records {
        if input
            .recipients
            .iter()
            .any(|person| person.member_id.is_some() || person.signature_meaning.is_some())
        {
            return Err(Failure::bad("regulated_records_required"));
        }
        return Ok(HashMap::new());
    }
    if !mail_enabled || input.certificate_policy.is_some() {
        return Err(Failure::bad("unsupported_regulated_envelope"));
    }
    let mut distinct = HashSet::new();
    let mut ids = Vec::with_capacity(input.recipients.len());
    for person in &input.recipients {
        let id =
            person.member_id.as_ref().ok_or_else(|| Failure::bad("regulated_signer_required"))?;
        if !distinct.insert(id)
            || !person.kind.decides()
            || person.auth != RecipientAuth::Link
            || person.delegation_allowed
            || person.certificate_sha256.is_some()
            || !meaning(person.kind, person.signature_meaning.as_deref())
        {
            return Err(Failure::bad("unsupported_regulated_recipient"));
        }
        ids.push(id.clone());
    }
    let rows = tx.query(
        "SELECT r.member_id,r.access_version,r.email,m.display_name
         FROM signing_cloud_regulated_signers r
         JOIN signing_cloud_members m ON m.workspace_id=r.project AND m.id=r.member_id
         JOIN signing_cloud_authenticators a ON a.project=r.project AND a.member_id=r.member_id AND a.enrolled
         WHERE r.project=$1 AND r.member_id=ANY($2) AND m.active AND m.access_version=r.access_version",
        &[&workspace, &ids],
    ).await?;
    let eligible: HashMap<_, _> = rows.iter().map(|row| (row.get::<_, &str>(0), row)).collect();
    input
        .recipients
        .iter()
        .map(|person| {
            let id = person.member_id.as_ref().ok_or_else(Failure::internal)?;
            let row = eligible
                .get(id.as_str())
                .ok_or_else(|| Failure::bad("regulated_signer_unconfirmed"))?;
            let name: String = row.get(3);
            if !person.email.eq_ignore_ascii_case(row.get(2))
                || person.expected_name.as_deref().is_some_and(|expected| expected != name)
                || !pressjet_engine::envelope::cloud_fields::valid_cloud_name(&name)
            {
                return Err(Failure::bad("regulated_signer_identity_mismatch"));
            }
            Ok((id.clone(), (row.get(1), name)))
        })
        .collect()
}

fn meaning(kind: Kind, purpose: Option<&str>) -> bool {
    match kind {
        Kind::Signer => {
            matches!(purpose, Some("signature" | "authorship" | "responsibility" | "review"))
        }
        Kind::Approver => matches!(purpose, Some("approval" | "review")),
        Kind::Witness => purpose == Some("witness"),
        Kind::Reader | Kind::Cc => false,
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Confirm {
    member_id: String,
    email: String,
}

pub(super) async fn confirm(State(app): State<Arc<App>>, request: Request) -> Result<Json<Value>> {
    let actor = cloud_team::admin(&app, request.headers()).await?;
    if actor.owner().is_some() {
        mfa::require_fresh(&app, request.headers()).await?;
    }
    let (_, input): (_, Confirm) = read_body_limited(&app, request, 1024).await?;
    if actor.owner() == Some(input.member_id.as_str()) {
        return Err(Failure::bad("independent_identity_confirmation_required"));
    }
    pressjet_engine::envelope::check_recipients(std::slice::from_ref(&input.email), 1)
        .map_err(super::shared)?;
    let principal = mfa::principal(&actor);
    let project = &actor.workspace.project;
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    let result = tx.execute(
        "INSERT INTO signing_cloud_regulated_signers (project,member_id,access_version,email,confirmed_by)
         SELECT m.workspace_id,m.id,m.access_version,lower($3),$4
         FROM signing_cloud_members m JOIN signing_cloud_authenticators a
              ON a.project=m.workspace_id AND a.member_id=m.id AND a.enrolled
         WHERE m.workspace_id=$1 AND m.id=$2 AND m.active
         ON CONFLICT(project,member_id) DO UPDATE SET email=EXCLUDED.email,access_version=EXCLUDED.access_version,
             confirmed_by=EXCLUDED.confirmed_by,confirmed_at=clock_timestamp()",
        &[project, &input.member_id, &input.email, &principal],
    ).await.map_err(|error| {
        if error.as_db_error().is_some_and(|db| db.code().code()=="23505") {
            Failure::conflict("regulated_email_already_confirmed")
        } else {
            error.into()
        }
    })?;
    if result != 1 {
        return Err(Failure::bad("active_signer_authenticator_required"));
    }
    mfa::record_target(
        &*tx,
        project,
        &principal,
        Some(&input.member_id),
        "regulated_identity_confirmed",
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"memberId":input.member_id,"confirmed":true})))
}

pub(super) async fn revoke(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<StatusCode> {
    let actor = cloud_team::admin(&app, &headers).await?;
    if actor.owner().is_some() {
        mfa::require_fresh(&app, &headers).await?;
    }
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    let project = &actor.workspace.project;
    if tx
        .execute(
            "DELETE FROM signing_cloud_regulated_signers WHERE project=$1 AND member_id=$2",
            &[project, &id],
        )
        .await?
        == 0
    {
        return Err(Failure::missing());
    }
    mfa::record_target(
        &*tx,
        project,
        &mfa::principal(&actor),
        Some(&id),
        "regulated_identity_revoked",
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn list(State(app): State<Arc<App>>, headers: HeaderMap) -> Result<Json<Value>> {
    let actor = editing_actor(&app, &headers).await?;
    let rows = app.db.get().await?.query(
        "SELECT m.id,m.display_name,s.email
         FROM signing_cloud_regulated_signers s
         JOIN signing_cloud_members m ON m.workspace_id=s.project AND m.id=s.member_id
         JOIN signing_cloud_authenticators a ON a.project=s.project AND a.member_id=s.member_id AND a.enrolled
         WHERE s.project=$1 AND m.active AND m.access_version=s.access_version ORDER BY m.id LIMIT 1001",
        &[&actor.workspace.project],
    ).await?;
    let signers: Vec<_> = rows
        .iter()
        .map(|row| {
            json!({
                "id":row.get::<_,&str>(0),"name":row.get::<_,&str>(1),"email":row.get::<_,&str>(2),
            })
        })
        .collect();
    Ok(Json(json!({"signers":signers})))
}

pub(super) async fn account(
    app: &App,
    headers: &HeaderMap,
    project: &str,
    member: &str,
) -> Result<String> {
    let denied = || Failure::new(StatusCode::FORBIDDEN, SESSION);
    let actor = sessions::current_actor(app, headers)
        .await
        .map_err(|error| if error.0.is_client_error() { denied() } else { error })?;
    if actor.workspace.project != project || actor.owner() != Some(member) {
        return Err(denied());
    }
    Ok(digest(sessions::session_token(app, headers)?.as_bytes()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Verify {
    code: String,
    decision_sha256: String,
}

pub(super) async fn verify(State(app): State<Arc<App>>, request: Request) -> Result<Json<Value>> {
    sessions::require_panel_origin(&app, request.headers())?;
    let actor = sessions::current_actor(&app, request.headers()).await?;
    let member = actor.owner().ok_or_else(Failure::missing)?;
    let project = &actor.workspace.project;
    let session = digest(sessions::session_token(&app, request.headers())?.as_bytes());
    let invitation = token_sha(request.headers())?;
    let (_, input): (_, Verify) = read_body_limited(&app, request, 256).await?;
    if !super::personal::fingerprint(&input.decision_sha256) {
        return Err(Failure::bad("invalid_decision_hash"));
    }
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    let row = tx.query_opt(
        "SELECT p.id FROM signing_participants p
         JOIN signing_envelopes e ON e.id=p.envelope_id
         JOIN signing_participant_turns turn ON turn.id=p.id
         JOIN signing_panel_tokens t ON t.project=e.project AND t.member_id=p.regulated_member_id
             AND t.member_access_version=p.regulated_access_version
         WHERE e.project=$1 AND p.regulated_member_id=$2 AND p.token_sha=$3 AND t.token_sha=$4
           AND e.regulated_records AND turn.unblocked AND p.decision IS NULL AND e.status='open'
           AND e.expires_at>clock_timestamp() AND t.expires_at>clock_timestamp() AND t.mfa_verified_at IS NOT NULL
         FOR UPDATE OF e",
        &[project, &member, &invitation, &session],
    ).await?.ok_or_else(Failure::missing)?;
    let participant: &str = row.get(0);
    let factor = tx.query_opt(
        "UPDATE signing_cloud_authenticators a SET
           attempts=CASE WHEN a.attempt_window <= clock_timestamp()-interval '5 minutes' THEN 1 ELSE a.attempts+1 END,
           attempt_window=CASE WHEN a.attempt_window <= clock_timestamp()-interval '5 minutes'
                               THEN clock_timestamp() ELSE a.attempt_window END
         FROM signing_cloud_members m, signing_cloud_regulated_signers r, signing_participants p
         WHERE a.project=$1 AND a.member_id=$2 AND a.enrolled
           AND m.workspace_id=a.project AND m.id=a.member_id AND m.active
           AND r.project=a.project AND r.member_id=a.member_id AND r.access_version=m.access_version
           AND p.id=$3 AND m.access_version=p.regulated_access_version AND r.email=lower(p.email)
           AND (a.attempts<5 OR a.attempt_window <= clock_timestamp()-interval '5 minutes')
         RETURNING a.salt,a.last_step,floor(extract(epoch from clock_timestamp())/30)::bigint",
        &[project, &member, &participant],
    ).await?.ok_or_else(|| Failure::new(StatusCode::TOO_MANY_REQUESTS,"authenticator_unavailable"))?;
    let secret = mfa::factor_secret(&app.link_secret, factor.get(0));
    let last: i64 = factor.get(1);
    let now: i64 = factor.get(2);
    let step = (now - 1..=now + 1)
        .filter(|&step| {
            step > last
                && crate::server::same_bytes(
                    mfa::totp(&secret[..], step).as_bytes(),
                    input.code.as_bytes(),
                )
        })
        .max();
    let Some(step) = step else {
        tx.commit().await?;
        return Err(Failure::new(StatusCode::FORBIDDEN, "invalid_authenticator_code"));
    };
    tx.execute("UPDATE signing_cloud_authenticators SET last_step=$3,attempts=0 WHERE project=$1 AND member_id=$2",
        &[project, &member, &step]).await?;
    tx.execute(
        "INSERT INTO signing_cloud_regulated_proofs (participant_id,session_sha,decision_sha) VALUES ($1,$2,$3)
         ON CONFLICT (participant_id) DO UPDATE SET session_sha=$2,decision_sha=$3,verified_at=clock_timestamp()",
        &[&participant, &session, &input.decision_sha256],
    ).await?;
    tx.commit().await?;
    Ok(Json(json!({"verified":true})))
}

pub(super) async fn proof(
    tx: &Transaction<'_>,
    project: &str,
    participant: &str,
    session: &str,
    body_sha: &str,
) -> Result<bool> {
    Ok(tx.query_opt(
        "SELECT 1 FROM signing_cloud_regulated_proofs v JOIN signing_participants p ON p.id=v.participant_id
         JOIN signing_panel_tokens t ON t.token_sha=v.session_sha AND t.project=$1 AND t.member_id=p.regulated_member_id
         JOIN signing_cloud_members m ON m.workspace_id=t.project AND m.id=t.member_id
         JOIN signing_cloud_regulated_signers r ON r.project=m.workspace_id AND r.member_id=m.id AND r.access_version=m.access_version
         WHERE p.id=$2 AND v.session_sha=$3 AND v.decision_sha=$4
           AND t.kind='session' AND t.expires_at>clock_timestamp() AND t.mfa_verified_at IS NOT NULL
           AND m.active AND m.access_version=t.member_access_version AND m.access_version=p.regulated_access_version
           AND r.email=lower(p.email) AND v.verified_at+interval '5 minutes'>clock_timestamp()",
        &[&project, &participant, &session, &body_sha],
    ).await?.is_some())
}
