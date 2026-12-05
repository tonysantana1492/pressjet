use std::sync::Arc;

use axum::Json;
use axum::extract::{Extension, Query, Request, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use hmac::{Hmac, KeyInit, Mac};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::Sha256;

use super::super::{App, digest, new_id, otp};
use super::{Failure, InvitationOrigin, Result, read_body, token_sha};

const HEADER: &str = "x-pressjet-access";

pub(super) fn external_code(secret: &[u8], envelope: &str, hash: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).expect("valid HMAC key");
    mac.update(b"pressjet-cloud-external-invitation-v1\0");
    mac.update(envelope.as_bytes());
    mac.update(hash.as_bytes());
    digest(&mac.finalize().into_bytes())
}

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
            "/cloud/v1/invitation/challenge"
                | "/cloud/v1/invitation/challenge/verify"
                | "/cloud/v1/invitation/eid"
        )
        || request.uri().path().starts_with("/cloud/v1/invitation/eid/")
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
            "SELECT p.id, c.nonce, c.verified_at + interval '20 minutes' > clock_timestamp(), p.recipient_auth,
                    e.project,p.regulated_member_id,
                    COALESCE(s.access_version=p.regulated_access_version AND s.email=lower(p.email),false)
         FROM signing_participants p JOIN signing_envelopes e ON e.id=p.envelope_id
         LEFT JOIN signing_otp_challenges c ON c.participant_id = p.id
         LEFT JOIN signing_cloud_regulated_signers s ON s.project=e.project AND s.member_id=p.regulated_member_id
         WHERE p.token_sha = $1 AND (p.recipient_auth <> 'link' OR e.regulated_records)",
            &[&hash],
        )
        .await?;
    let Some(row) = row else {
        return Ok(());
    };
    if let Some(member) = row.get::<_, Option<&str>>(5) {
        if !row.get::<_, bool>(6) {
            return Err(Failure::new(StatusCode::FORBIDDEN, "regulated_identity_revoked"));
        }
        super::regulated::account(app, headers, row.get(4), member).await?;
        return Ok(());
    }
    let method: &str = row.get(3);
    if method == "eid_easy" {
        if let Ok(browser) = super::eid_identity::browser(app, headers) {
            let db = app.db.get().await?;
            if let Some(proof) =
                super::eid_identity::verified(&db, row.get(0), &hash, &browser).await?
                && proof_matches(app, row.get(0), proof.get(0), access_proof(headers))
            {
                return Ok(());
            }
        }
        return Err(Failure(
            StatusCode::FORBIDDEN,
            "access_challenge_required",
            json!({"method":method}),
        ));
    }
    if row.get::<_, Option<bool>>(2) == Some(true)
        && proof_matches(app, row.get(0), row.get(1), access_proof(headers))
    {
        return Ok(());
    }
    Err(Failure(StatusCode::FORBIDDEN, "access_challenge_required", json!({"method":method})))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DecisionChallenge {
    decision_sha256: Option<String>,
}

pub async fn challenge(
    State(app): State<Arc<App>>,
    Extension(InvitationOrigin(origin)): Extension<InvitationOrigin>,
    headers: HeaderMap,
    Query(input): Query<DecisionChallenge>,
) -> Result<(StatusCode, Json<Value>)> {
    let hash = token_sha(&headers)?;
    if input.decision_sha256.as_deref().is_some_and(|value| !super::personal::fingerprint(value)) {
        return Err(Failure::bad("invalid_decision_hash"));
    }
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    let row = tx.query_opt(
        "SELECT p.id, p.recipient_auth, e.require_verified_decisions AND e.status='open' AND p.decision IS NULL,
           CASE WHEN c.verified_at + interval '20 minutes' > clock_timestamp() THEN c.nonce END
         FROM signing_participants p JOIN signing_envelopes e ON e.id = p.envelope_id
         LEFT JOIN signing_otp_challenges c ON c.participant_id=p.id
         WHERE p.token_sha = $1 AND (p.recipient_auth = 'email_otp' AND e.notify_by_email
              OR p.recipient_auth='external_code' AND $3::text IS NOT NULL)
           AND ($2::text IS NULL OR e.signer_origin = $2) FOR UPDATE OF e",
        &[&hash, &origin, &input.decision_sha256],
    ).await?.ok_or_else(Failure::missing)?;
    let id: &str = row.get(0);
    let method: &str = row.get(1);
    if input.decision_sha256.is_some()
        && (!row.get::<_, bool>(2) || !proof_matches(&app, id, row.get(3), access_proof(&headers)))
    {
        return Err(Failure::new(StatusCode::FORBIDDEN, "access_challenge_required"));
    }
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
            "INSERT INTO signing_otp_challenges (participant_id, nonce, decision_sha) VALUES ($1,$2,$3)
         ON CONFLICT (participant_id) DO UPDATE SET nonce = $2, requested_at = clock_timestamp(),
         expires_at = clock_timestamp() + interval '10 minutes', attempts = 0, verified_at = NULL, decision_sha=$3
         WHERE signing_otp_challenges.requested_at <= clock_timestamp() - interval '60 seconds'
            OR ($3::text IS NOT NULL AND signing_otp_challenges.verified_at IS NOT NULL)",
            &[&id, &nonce, &input.decision_sha256],
        )
        .await?;
    if changed > 0 && method == "email_otp" {
        tx.execute(
            "INSERT INTO signing_notifications (participant_id, kind) VALUES ($1, 'otp')
             ON CONFLICT (participant_id, kind) DO UPDATE SET status = 'queued', attempt = 0,
             claim_until = clock_timestamp(), generation = signing_notifications.generation + 1",
            &[&id],
        )
        .await?;
    }
    tx.commit().await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({"status": if method == "email_otp" { "queued" } else { "ready" }})),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Verify {
    code: String,
    decision_sha256: Option<String>,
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
    tx.execute(
        "INSERT INTO signing_otp_challenges (participant_id, nonce)
         SELECT p.id, $3 FROM signing_participants p
         JOIN signing_envelopes e ON e.id = p.envelope_id
         JOIN signing_participant_turns turn ON turn.id = p.id
         LEFT JOIN signing_artifacts a ON a.envelope_id=e.id
         WHERE p.token_sha=$1 AND p.recipient_auth='external_code'
           AND ($2::text IS NULL OR e.signer_origin=$2) AND turn.unblocked AND $4::text IS NULL
           AND (CASE WHEN e.status='available' THEN a.published_at + interval '7 days'
                     WHEN e.status IN ('open','finalizing') THEN e.expires_at END) > clock_timestamp()
           AND (p.participant_kind <> 'cc' OR e.status='available')
         ON CONFLICT (participant_id) DO UPDATE SET nonce=$3, requested_at=clock_timestamp(),
            expires_at=clock_timestamp()+interval '10 minutes', attempts=0, verified_at=NULL, decision_sha=NULL
         WHERE signing_otp_challenges.expires_at <= clock_timestamp()
           AND COALESCE(signing_otp_challenges.verified_at + interval '20 minutes', '-infinity') <= clock_timestamp()",
        &[&hash, &origin, &new_id()?, &submitted.decision_sha256],
    ).await?;
    let row = tx.query_opt(
        "SELECT p.id, c.nonce, p.external_code_sha, e.id FROM signing_otp_challenges c JOIN signing_participants p ON p.id = c.participant_id
         JOIN signing_envelopes e ON e.id = p.envelope_id
         WHERE p.token_sha = $1 AND p.recipient_auth IN ('email_otp','external_code') AND ($2::text IS NULL OR e.signer_origin = $2)
           AND c.attempts < 5
           AND (c.expires_at > clock_timestamp() OR (p.external_code_sha IS NOT NULL
                AND $3::text IS NULL AND c.verified_at + interval '20 minutes' > clock_timestamp()))
           AND ((c.verified_at IS NULL AND c.decision_sha IS NOT DISTINCT FROM $3)
                OR (p.external_code_sha IS NOT NULL AND $3 IS NULL))
         FOR UPDATE OF c",
        &[&hash, &origin, &submitted.decision_sha256],
    ).await?.ok_or_else(invalid)?;
    let id: &str = row.get(0);
    let nonce: &str = row.get(1);
    let external: Option<&str> = row.get(2);
    let matched = match external {
        Some(expected) => {
            super::sessions::token_is_well_formed(&submitted.code)
                && crate::server::same_bytes(
                    expected.as_bytes(),
                    external_code(&app.link_secret, row.get(3), &digest(submitted.code.as_bytes()))
                        .as_bytes(),
                )
        }
        None => crate::server::same_bytes(
            otp::code(&app.link_secret, id, nonce).as_bytes(),
            submitted.code.as_bytes(),
        ),
    };
    let rotated = if matched && external.is_some() { Some(new_id()?) } else { None };
    tx.execute(
        "UPDATE signing_otp_challenges SET
            attempts = CASE WHEN $1 THEN 0 ELSE attempts + 1 END,
            verified_at = CASE WHEN $1 THEN clock_timestamp() ELSE verified_at END,
            nonce = COALESCE($3,nonce),
            decision_sha = CASE WHEN $1 THEN $4 ELSE decision_sha END
         WHERE participant_id = $2",
        &[&matched, &id, &rotated, &submitted.decision_sha256],
    )
    .await?;
    tx.commit().await?;
    if !matched {
        return Err(invalid());
    }
    Ok(Json(
        json!({"accessToken": otp::proof(&app.link_secret, id, rotated.as_deref().unwrap_or(nonce))}),
    ))
}
