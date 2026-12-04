use std::sync::Arc;

use axum::Json;
use axum::extract::{Extension, Request, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Value, json};

use super::super::{App, new_id, otp};
use super::{Failure, InvitationOrigin, Result, read_body, token_sha};

const HEADER: &str = "x-pressjet-access";

pub(super) fn proof_matches(
    app: &App,
    participant: &str,
    nonce: Option<&str>,
    proof: Option<&str>,
) -> bool {
    nonce.zip(proof).is_some_and(|(nonce, proof)| {
        crate::server::same_bytes(
            otp::proof(&app.link_secret, participant, nonce).as_bytes(),
            proof.as_bytes(),
        )
    })
}

pub(super) fn access_proof(headers: &HeaderMap) -> Option<&str> {
    headers.get(HEADER).and_then(|value| value.to_str().ok())
}

pub async fn gate(State(app): State<Arc<App>>, request: Request, next: Next) -> Response {
    if request.method() == Method::OPTIONS
        || matches!(
            request.uri().path(),
            "/cloud/v1/invitation/challenge" | "/cloud/v1/invitation/challenge/verify"
        )
    {
        return next.run(request).await;
    }
    match check(&app, request.headers()).await {
        Ok(()) => next.run(request).await,
        Err(error) => error.into_response(),
    }
}

async fn check(app: &App, headers: &HeaderMap) -> Result<()> {
    let Ok(hash) = token_sha(headers) else {
        return Ok(());
    };
    let row = app
        .db
        .get()
        .await?
        .query_opt(
            "SELECT p.id, c.nonce, c.verified_at + interval '20 minutes' > clock_timestamp()
         FROM signing_participants p LEFT JOIN signing_otp_challenges c ON c.participant_id = p.id
         WHERE p.token_sha = $1 AND p.recipient_auth = 'email_otp'",
            &[&hash],
        )
        .await?;
    let Some(row) = row else {
        return Ok(());
    };
    if row.get::<_, Option<bool>>(2) == Some(true)
        && proof_matches(app, row.get(0), row.get(1), access_proof(headers))
    {
        return Ok(());
    }
    Err(Failure::new(StatusCode::FORBIDDEN, "access_challenge_required"))
}

pub async fn challenge(
    State(app): State<Arc<App>>,
    Extension(InvitationOrigin(origin)): Extension<InvitationOrigin>,
    headers: HeaderMap,
) -> Result<(StatusCode, Json<Value>)> {
    let hash = token_sha(&headers)?;
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    let row = tx.query_opt(
        "SELECT p.id FROM signing_participants p JOIN signing_envelopes e ON e.id = p.envelope_id
         WHERE p.token_sha = $1 AND p.recipient_auth = 'email_otp' AND e.notify_by_email
           AND ($2::text IS NULL OR e.signer_origin = $2) FOR UPDATE OF e",
        &[&hash, &origin],
    ).await?.ok_or_else(Failure::missing)?;
    let id: &str = row.get(0);
    let available = tx.query_opt(
        "SELECT 1 FROM signing_participants p JOIN signing_envelopes e ON e.id = p.envelope_id
         JOIN signing_participant_turns turn ON turn.id = p.id LEFT JOIN signing_artifacts a ON a.envelope_id = e.id
         WHERE p.id = $1 AND turn.unblocked AND (p.participant_kind <> 'cc' OR e.status = 'available')
           AND ((e.status IN ('open','finalizing') AND e.expires_at > clock_timestamp())
                OR (e.status = 'available' AND a.published_at + interval '7 days' > clock_timestamp()))",
        &[&id],
    ).await?;
    if available.is_none() {
        return Err(Failure::missing());
    }
    let nonce = new_id()?;
    let changed = tx
        .execute(
            "INSERT INTO signing_otp_challenges (participant_id, nonce) VALUES ($1,$2)
         ON CONFLICT (participant_id) DO UPDATE SET nonce = $2, requested_at = clock_timestamp(),
         expires_at = clock_timestamp() + interval '10 minutes', attempts = 0, verified_at = NULL
         WHERE signing_otp_challenges.requested_at <= clock_timestamp() - interval '60 seconds'",
            &[&id, &nonce],
        )
        .await?;
    if changed > 0 {
        tx.execute(
            "INSERT INTO signing_notifications (participant_id, kind) VALUES ($1, 'otp')
             ON CONFLICT (participant_id, kind) DO UPDATE SET status = 'queued', attempt = 0,
             claim_until = clock_timestamp(), generation = signing_notifications.generation + 1",
            &[&id],
        )
        .await?;
    }
    tx.commit().await?;
    Ok((StatusCode::ACCEPTED, Json(json!({"status": "queued"}))))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Verify {
    code: String,
}

pub async fn verify(
    State(app): State<Arc<App>>,
    Extension(InvitationOrigin(origin)): Extension<InvitationOrigin>,
    request: Request,
) -> Result<Json<Value>> {
    let hash = token_sha(request.headers())?;
    let (_, submitted): (_, Verify) = read_body(&app, request).await?;
    let invalid = || Failure::new(StatusCode::FORBIDDEN, "invalid_verification_code");
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    let row = tx.query_opt(
        "SELECT p.id, c.nonce FROM signing_otp_challenges c JOIN signing_participants p ON p.id = c.participant_id
         JOIN signing_envelopes e ON e.id = p.envelope_id
         WHERE p.token_sha = $1 AND p.recipient_auth = 'email_otp' AND ($2::text IS NULL OR e.signer_origin = $2)
           AND c.expires_at > clock_timestamp() AND c.verified_at IS NULL AND c.attempts < 5 FOR UPDATE OF c",
        &[&hash, &origin],
    ).await?.ok_or_else(invalid)?;
    let id: &str = row.get(0);
    let nonce: &str = row.get(1);
    let matched = crate::server::same_bytes(
        otp::code(&app.link_secret, id, nonce).as_bytes(),
        submitted.code.as_bytes(),
    );
    tx.execute(
        "UPDATE signing_otp_challenges SET attempts = attempts + 1,
            verified_at = CASE WHEN $1 THEN clock_timestamp() ELSE NULL END WHERE participant_id = $2",
        &[&matched, &id],
    ).await?;
    tx.commit().await?;
    if !matched {
        return Err(invalid());
    }
    Ok(Json(json!({"accessToken": otp::proof(&app.link_secret, id, nonce)})))
}
