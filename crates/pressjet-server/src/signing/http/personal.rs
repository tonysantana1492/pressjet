//! Per-invitation certificate signing over server-prepared incremental PDF revisions.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Extension, Request, State};
use axum::http::StatusCode;
use base64::{Engine, engine::general_purpose::STANDARD};
use deadpool_postgres::Transaction;
use pressjet_engine::Operation;
use serde::Deserialize;
use serde_json::{Value, json};

use super::super::{App, digest, new_id, unbundle, worker_job};
use super::{Failure, InvitationOrigin, Result, cloud_access, read_body, token_sha};

pub(super) fn fingerprint(value: &str) -> bool {
    value.len() == 64
        && value.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Prepare {
    review_sha256: String,
    certificate: String,
    #[serde(default)]
    chain: Vec<String>,
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Submission {
    request_id: String,
    signature: String,
}

fn certificate(encoded: &str) -> Result<Vec<u8>> {
    if encoded.len() > 16_384 {
        return Err(Failure::bad("invalid_signer_certificate"));
    }
    let bytes = STANDARD.decode(encoded).map_err(|_| Failure::bad("invalid_signer_certificate"))?;
    // The fingerprint is over the DER bytes, rather than over a PEM representation.
    if bytes.first() != Some(&0x30) {
        return Err(Failure::bad("invalid_signer_certificate"));
    }
    Ok(bytes)
}

pub(super) async fn prepare(
    State(app): State<Arc<App>>,
    Extension(InvitationOrigin(origin)): Extension<InvitationOrigin>,
    request: Request,
) -> Result<Json<Value>> {
    let hash = token_sha(request.headers())?;
    let access = cloud_access::access_proof(request.headers()).map(str::to_owned);
    let (_, input): (_, Prepare) = read_body(&app, request).await?;
    let certificate = certificate(&input.certificate)?;
    if !pressjet_engine::envelope::cloud_fields::valid_cloud_name(&input.name)
        || input.chain.len() > 6
    {
        return Err(Failure::bad("invalid_certificate_request"));
    }
    for item in &input.chain {
        self::certificate(item)?;
    }
    let chain = json!(input.chain);
    let mut connection = app.db.get().await?;
    let tx = connection.transaction().await?;
    let row = tx
        .query_opt(
            "SELECT e.id,e.project,e.review_sha,p.id,p.certificate_sha,p.signing_role,turn.stage,
                p.recipient_auth,
                CASE WHEN c.verified_at + interval '20 minutes' > clock_timestamp() THEN c.nonce END,
                e.certificate_policy,e.certificate_provider
         FROM signing_participants p JOIN signing_envelopes e ON e.id = p.envelope_id
         JOIN signing_participant_turns turn ON turn.id = p.id
         LEFT JOIN signing_otp_challenges c ON c.participant_id = p.id
         WHERE p.token_sha = $1 AND ($2::text IS NULL OR e.signer_origin = $2)
           AND p.certificate_sha IS NOT NULL AND p.decision IS NULL AND turn.unblocked
           AND e.status = 'open' AND e.expires_at > clock_timestamp()
         FOR UPDATE OF e",
            &[&hash, &origin],
        )
        .await?
        .ok_or_else(Failure::missing)?;
    let participant: &str = row.get(3);
    let pin: &str = row.get(4);
    if row.get::<_, &str>(7) != "link"
        && !cloud_access::proof_matches(&app, participant, row.get(8), access.as_deref())
    {
        return Err(Failure::new(StatusCode::FORBIDDEN, "access_challenge_required"));
    }
    if digest(&certificate) != pin || input.review_sha256 != row.get::<_, &str>(2) {
        return Err(Failure::conflict("certificate_or_review_mismatch"));
    }
    if let Some(policy) = row.get::<_, Option<&str>>(9) {
        let provider = super::assurance::provider(&app, row.get(1), row.get(10), policy)?;
        let credential = provider
            .verified_credential(pin, policy == "qualified")
            .ok_or_else(|| Failure::bad("certificate_assurance_not_verified"))?;
        if chain != json!(credential.chain) {
            return Err(Failure::conflict("certificate_or_review_mismatch"));
        }
    }
    if let Some(prior) = tx.query_opt(
        "SELECT request_id, signing_digest, signer_name, chain FROM signing_personal_signatures WHERE participant_id = $1",
        &[&participant],
    ).await? {
        if prior.get::<_, &str>(2) != input.name || prior.get::<_, Value>(3) != chain {
            return Err(Failure::conflict("certificate_request_exists"));
        }
        return Ok(Json(response(prior.get(0), prior.get(1))));
    }
    let id: &str = row.get(0);
    let role: &str = row.get(5);
    let stage: i32 = row.get(6);
    let document = tx.query_one(
        "SELECT COALESCE(previous.signed_pdf, r.pdf), r.pages
         FROM signing_envelope_documents d JOIN signing_revisions r ON r.project = d.project AND r.id = d.revision_id
         LEFT JOIN LATERAL (
             SELECT s.signed_pdf FROM signing_participants p
             JOIN signing_personal_signatures s ON s.participant_id = p.id
             WHERE p.envelope_id = d.envelope_id AND p.routing_stage = $2 - 1 AND s.signed_pdf IS NOT NULL
         ) previous ON true WHERE d.envelope_id = $1 AND d.position = 1
           AND ($2 = 1 OR previous.signed_pdf IS NOT NULL)",
        &[&id, &stage],
    ).await?;
    let fields = super::cloud::signer_fields(&tx, id, role).await?;
    let [(_, field)] = fields.as_slice() else { return Err(Failure::internal()) };
    let pages: Value = document.get(1);
    let page = field.page;
    let height = page
        .checked_sub(1)
        .and_then(|index| pages.get(index))
        .and_then(|page| page["height"].as_f64())
        .ok_or_else(Failure::internal)?;
    let left = f64::from(field.x);
    let top = height - f64::from(field.y);
    let rect = [left, top - f64::from(field.height), left + f64::from(field.width), top];
    let job = json!({
        "personal_pdf": STANDARD.encode(document.get::<_, &[u8]>(0)),
        "certificate": input.certificate, "chain": chain, "field": format!("PressJet-{stage}"),
        "name": input.name, "page": page,
        "rect": rect,
    });
    let output = crypto(&app, row.get(1), job, "certificate_cannot_prepare").await?;
    let (meta, pdf) = unbundle(output).ok_or_else(Failure::internal)?;
    let meta: Value = serde_json::from_slice(&meta).map_err(|_| Failure::internal())?;
    let to_sign = meta["digest"].as_str().ok_or_else(Failure::internal)?;
    let request_id = new_id()?;
    tx.execute(
        "INSERT INTO signing_personal_signatures
            (participant_id,request_id,signer_name,certificate,chain,prepared_pdf,checkpoint,signing_digest)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8)",
        &[&participant, &request_id, &input.name, &certificate, &chain, &&pdf[..], &meta["checkpoint"], &to_sign],
    ).await?;
    tx.commit().await?;
    Ok(Json(response(&request_id, to_sign)))
}

fn response(request: &str, digest: &str) -> Value {
    json!({"requestId": request, "digest": digest, "algorithm": "rsa-pkcs1-sha256"})
}

async fn crypto(
    app: &App,
    project: &str,
    job: Value,
    code: &'static str,
) -> Result<axum::body::Bytes> {
    worker_job(&app.renderer, Operation::PrepareSigning, project, false, job.to_string().into())
        .await
        .map_err(|failure| {
            let status =
                StatusCode::from_u16(failure.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            if status.is_client_error() {
                Failure::invalid(code, Value::Null)
            } else {
                Failure::new(status, failure.code)
            }
        })
}

pub(super) async fn complete(
    app: &App,
    tx: &Transaction<'_>,
    project: &str,
    participant: &str,
    name: &str,
    input: Submission,
) -> Result<Value> {
    if input.signature.is_empty() || input.signature.len() > 4096 {
        return Err(Failure::invalid("invalid_certificate_signature", Value::Null));
    }
    let row = tx
        .query_opt(
            "SELECT s.certificate,s.chain,s.prepared_pdf,s.checkpoint,s.signing_digest,
                e.certificate_policy,e.certificate_provider,p.certificate_sha
         FROM signing_personal_signatures s
         JOIN signing_participants p ON p.id=s.participant_id
         JOIN signing_envelopes e ON e.id=p.envelope_id
         WHERE s.participant_id=$1 AND s.request_id=$2 AND s.signer_name=$3 AND s.signed_pdf IS NULL",
            &[&participant, &input.request_id, &name],
        )
        .await?
        .ok_or_else(|| Failure::conflict("certificate_request_missing"))?;
    let mut authorization = None;
    if let Some(policy) = row.get::<_, Option<&str>>(5) {
        let id: &str = row.get(6);
        let pin: &str = row.get(7);
        let provider = super::assurance::provider(app, project, id, policy)?;
        let verified = provider
            .verified_credential(pin, policy == "qualified")
            .ok_or_else(|| Failure::bad("certificate_assurance_not_verified"))?;
        if row.get::<_, Value>(1) != json!(verified.chain) {
            return Err(Failure::conflict("certificate_configuration_changed"));
        }
        let binding = provider.binding(pin).ok_or_else(Failure::missing)?;
        let found = tx
            .query_opt(
                "SELECT a.id FROM signing_cloud_csc_authorizations a
             JOIN signing_participants p ON p.id=$1 AND p.token_sha=a.invitation_sha
             WHERE a.request_id=$2 AND a.provider=$3 AND a.binding=$4 AND a.signature=$5
               AND a.status='ready' AND a.expires_at>clock_timestamp()",
                &[&participant, &input.request_id, &id, &binding, &input.signature],
            )
            .await?
            .ok_or_else(|| Failure::conflict("approved_certificate_authorization_required"))?;
        authorization = Some(json!({"id":found.get::<_,&str>(0),"provider":id,"policy":policy}));
    }
    let certificate: &[u8] = row.get(0);
    let input = json!({
        "prepared_personal_pdf": STANDARD.encode(row.get::<_, &[u8]>(2)),
        "certificate": STANDARD.encode(certificate), "chain": row.get::<_, Value>(1),
        "checkpoint": row.get::<_, Value>(3), "signature": input.signature,
    });
    let pdf = crypto(app, project, input, "invalid_certificate_signature").await?;
    let sha = digest(&pdf);
    tx.execute(
        "UPDATE signing_personal_signatures SET signed_pdf = $2, signed_sha = $3, prepared_pdf = ''::bytea
         WHERE participant_id = $1",
        &[&participant, &&pdf[..], &sha],
    ).await?;
    // The latest revision is an exact incremental extension of its predecessor.
    // Keep receipt hashes for every stage, while storing only the latest full PDF.
    tx.execute(
        "UPDATE signing_personal_signatures s SET signed_pdf=NULL
         FROM signing_participants earlier, signing_participants current_signer
         WHERE current_signer.id=$1 AND earlier.envelope_id=current_signer.envelope_id
           AND earlier.routing_stage<current_signer.routing_stage AND s.participant_id=earlier.id
           AND s.signed_pdf IS NOT NULL",
        &[&participant],
    )
    .await?;
    let mut receipt = json!({"sha256": digest(certificate), "signedPdfSha256": sha,
              "digest": row.get::<_, &str>(4), "algorithm": "rsa-pkcs1-sha256"});
    if let Some(proof) = authorization {
        receipt["providerAuthorization"] = proof;
    }
    Ok(receipt)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CscSign {
    provider: String,
    request_id: String,
    credential_id: String,
    access_token: String,
    sad: String,
}

pub(super) async fn csc_sign(
    State(app): State<Arc<App>>,
    Extension(InvitationOrigin(origin)): Extension<InvitationOrigin>,
    request: Request,
) -> Result<Json<Value>> {
    use zeroize::Zeroizing;

    let hash = token_sha(request.headers())?;
    let access = cloud_access::access_proof(request.headers()).map(str::to_owned);
    let (_, input): (_, CscSign) = super::read_body_limited(&app, request, 16 * 1024).await?;
    if [&input.access_token, &input.sad, &input.credential_id].iter().any(|value| {
        value.is_empty() || value.len() > 4096 || !value.bytes().all(|byte| byte.is_ascii_graphic())
    }) {
        return Err(Failure::bad("invalid_csc_request"));
    }
    let provider =
        app.certificate_providers.csc.get(&input.provider).ok_or_else(Failure::missing)?;
    let connection = app.db.get().await?;
    let row = connection
        .query_opt(
            "SELECT e.project,p.id,p.recipient_auth,s.signing_digest,
                CASE WHEN c.verified_at + interval '20 minutes' > clock_timestamp() THEN c.nonce END
         FROM signing_personal_signatures s
         JOIN signing_participants p ON p.id = s.participant_id
         JOIN signing_envelopes e ON e.id = p.envelope_id
         JOIN signing_participant_turns turn ON turn.id = p.id
         LEFT JOIN signing_otp_challenges c ON c.participant_id = p.id
         WHERE s.request_id = $1 AND p.token_sha = $2 AND ($3::text IS NULL OR e.signer_origin = $3)
           AND p.decision IS NULL AND s.signed_pdf IS NULL AND turn.unblocked
           AND e.status = 'open' AND e.expires_at > clock_timestamp()",
            &[&input.request_id, &hash, &origin],
        )
        .await?
        .ok_or_else(Failure::missing)?;
    let workspace: &str = row.get(0);
    if !provider.workspaces.iter().any(|allowed| allowed == workspace) {
        return Err(Failure::missing());
    }
    if row.get::<_, &str>(2) != "link"
        && !cloud_access::proof_matches(&app, row.get(1), row.get(4), access.as_deref())
    {
        return Err(Failure::new(StatusCode::FORBIDDEN, "access_challenge_required"));
    }
    let sad = Zeroizing::new(input.sad);
    let access_token = Zeroizing::new(input.access_token);
    let authorization = digest(sad.as_bytes());
    let credential = digest(input.credential_id.as_bytes());
    let reserved = connection.execute(
        "INSERT INTO signing_cloud_csc_requests (request_id,authorization_sha,provider,credential_sha)
         VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING",
        &[&input.request_id,&authorization,&input.provider,&credential],
    ).await?;
    if reserved == 0 {
        let existing = connection
            .query_one(
                "SELECT provider,credential_sha,signature FROM signing_cloud_csc_requests
             WHERE request_id = $1 AND authorization_sha = $2",
                &[&input.request_id, &authorization],
            )
            .await?;
        if existing.get::<_, &str>(0) != input.provider || existing.get::<_, &str>(1) != credential
        {
            return Err(Failure::conflict("csc_authorization_already_used"));
        }
        let signature: Option<&str> = existing.get(2);
        return signature
            .map(|signature| Json(json!({"requestId":input.request_id,"signature":signature})))
            .ok_or_else(|| Failure::conflict("csc_authorization_already_used"));
    }
    drop(connection);
    let signing_digest: String = row.get(3);
    let provider = provider.clone();
    let request_id = input.request_id.clone();
    let signature = tokio::task::spawn_blocking(move || {
        provider.sign(access_token, Some(sad), &input.credential_id, &signing_digest, &request_id)
    })
    .await
    .map_err(|_| Failure::new(StatusCode::BAD_GATEWAY, "csc_result_unavailable"))?
    .map_err(|code| Failure::new(StatusCode::BAD_GATEWAY, code))?;
    app.db.get().await?.execute(
        "UPDATE signing_cloud_csc_requests SET signature = $3 WHERE request_id = $1 AND authorization_sha = $2",
        &[&input.request_id,&authorization,&signature],
    ).await?;
    Ok(Json(json!({"requestId":input.request_id,"signature":signature})))
}
