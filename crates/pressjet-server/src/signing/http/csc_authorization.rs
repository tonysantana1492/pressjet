use std::sync::Arc;

use axum::Json;
use axum::extract::{Extension, Path, Query, Request, State};
use axum::http::HeaderMap;
use axum::response::Redirect;
use serde::Deserialize;
use serde_json::{Value, json};
use zeroize::Zeroizing;

use super::super::{App, digest, new_id};
use super::{Failure, InvitationOrigin, Result, read_body_limited, token_sha};

fn redirect(app: &App, provider: &str) -> String {
    format!("{}/cloud/csc/callback/{provider}", app.panel_origin)
}

pub(super) fn methods(
    app: &App,
    workspace: &str,
    fingerprint: &str,
    selected: Option<&str>,
) -> Vec<Value> {
    app.certificate_providers.csc.iter().filter_map(|(id, provider)| {
        if selected.is_some_and(|selected|selected!=id) || !provider.workspaces.iter().any(|allowed| allowed == workspace) {
            return None;
        }
        let oauth = provider.oauth.as_ref()?;
        let credential = oauth.credential(fingerprint)?;
        Some(json!({"provider":id,"label":oauth.label,"certificate":credential.certificate,"chain":credential.chain}))
    }).collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Start {
    request_id: String,
    provider: String,
}

pub(super) async fn start(
    State(app): State<Arc<App>>,
    Extension(InvitationOrigin(origin)): Extension<InvitationOrigin>,
    request: Request,
) -> Result<Json<Value>> {
    let invitation = token_sha(request.headers())?;
    let (_, input): (_, Start) = read_body_limited(&app, request, 2048).await?;
    let provider =
        app.certificate_providers.csc.get(&input.provider).ok_or_else(Failure::missing)?;
    let oauth = provider.oauth.as_ref().ok_or_else(Failure::missing)?;
    let connection = app.db.get().await?;
    let row = connection
        .query_opt(
            "SELECT e.project,p.certificate_sha,s.signing_digest,e.certificate_policy,e.certificate_provider
         FROM signing_personal_signatures s
         JOIN signing_participants p ON p.id = s.participant_id
         JOIN signing_envelopes e ON e.id = p.envelope_id
         JOIN signing_participant_turns t ON t.id = p.id
         WHERE s.request_id = $1 AND p.token_sha = $2 AND ($3::text IS NULL OR e.signer_origin = $3)
           AND t.unblocked AND e.status = 'open' AND e.expires_at > clock_timestamp()
           AND s.signed_pdf IS NULL AND p.decision IS NULL",
            &[&input.request_id, &invitation, &origin],
        )
        .await?
        .ok_or_else(Failure::missing)?;
    if !provider.workspaces.iter().any(|allowed| allowed == row.get::<_, &str>(0)) {
        return Err(Failure::missing());
    }
    if let Some(policy) = row.get::<_, Option<&str>>(3) {
        if row.get::<_, Option<&str>>(4) != Some(input.provider.as_str()) {
            return Err(Failure::bad("certificate_provider_not_approved"));
        }
        let verified = super::assurance::provider(&app, row.get(0), &input.provider, policy)?;
        if verified.verified_credential(row.get(1), policy == "qualified").is_none() {
            return Err(Failure::bad("certificate_assurance_not_verified"));
        }
    }
    let fingerprint: &str = row.get(1);
    let credential = oauth.credential(fingerprint).ok_or_else(Failure::missing)?;
    let binding = provider.binding(fingerprint).ok_or_else(Failure::missing)?;
    let state = new_id()?;
    let id = new_id()?;
    let verifier = Zeroizing::new(format!("{}{}", new_id()?, new_id()?));
    let url = oauth
        .start(
            &redirect(&app, &input.provider),
            &verifier,
            &state,
            &credential.credential_id,
            row.get(2),
        )
        .ok_or_else(Failure::internal)?;
    let inserted = connection
        .execute(
            "INSERT INTO signing_cloud_csc_authorizations
         (id,request_id,provider,invitation_sha,state_sha,verifier,binding,status,expires_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7,'waiting',clock_timestamp() + interval '10 minutes')
         ON CONFLICT (request_id,provider) DO UPDATE SET
           id=EXCLUDED.id, invitation_sha=EXCLUDED.invitation_sha, state_sha=EXCLUDED.state_sha,
           verifier=EXCLUDED.verifier, binding=EXCLUDED.binding, status='waiting', expires_at=EXCLUDED.expires_at
         WHERE signing_cloud_csc_authorizations.status IN ('waiting','denied')
            OR signing_cloud_csc_authorizations.expires_at <= clock_timestamp()",
            &[
                &id,
                &input.request_id,
                &input.provider,
                &invitation,
                &digest(state.as_bytes()),
                &verifier.as_str(),
            &binding,
            ],
        )
        .await?;
    if inserted == 0 {
        let existing = connection.query_opt(
            "SELECT id,status FROM signing_cloud_csc_authorizations WHERE request_id = $1 AND provider = $2 AND invitation_sha = $3",
            &[&input.request_id,&input.provider,&invitation],
        ).await?.ok_or_else(Failure::missing)?;
        if existing.get::<_, &str>(1) == "ready" || existing.get::<_, &str>(1) == "processing" {
            return Ok(Json(json!({"id":existing.get::<_,&str>(0),"url":null})));
        }
        return Err(Failure::conflict("csc_authorization_already_used"));
    }
    Ok(Json(json!({"id":id,"url":url.as_str()})))
}

#[derive(Deserialize)]
pub(super) struct Callback {
    state: String,
    code: Option<String>,
    error: Option<String>,
}

pub(super) async fn callback(
    State(app): State<Arc<App>>,
    Path(key): Path<String>,
    Query(input): Query<Callback>,
) -> Result<Redirect> {
    let provider = app.certificate_providers.csc.get(&key).ok_or_else(Failure::missing)?;
    if !super::sessions::token_is_well_formed(&input.state) {
        return Err(Failure::missing());
    }
    let connection = app.db.get().await?;
    let row = connection.query_opt(
        "WITH eligible AS (
             SELECT a.id,a.verifier,a.request_id,s.signing_digest,p.certificate_sha,e.project,a.binding
             FROM signing_cloud_csc_authorizations a
             JOIN signing_personal_signatures s ON s.request_id = a.request_id
             JOIN signing_participants p ON p.id = s.participant_id AND p.token_sha = a.invitation_sha
             JOIN signing_envelopes e ON e.id = p.envelope_id
             JOIN signing_participant_turns t ON t.id = p.id
             WHERE a.provider = $1 AND a.state_sha = $2 AND a.status = 'waiting' AND a.expires_at > clock_timestamp()
               AND t.unblocked AND e.status = 'open' AND e.expires_at > clock_timestamp()
               AND s.signed_pdf IS NULL AND p.decision IS NULL
             FOR UPDATE OF a
         )
         UPDATE signing_cloud_csc_authorizations a SET status = 'processing',verifier = NULL
         FROM eligible x WHERE a.id = x.id
         RETURNING a.id,x.verifier,x.request_id,x.signing_digest,x.certificate_sha,x.project,x.binding",
        &[&key,&digest(input.state.as_bytes())],
    ).await?.ok_or_else(Failure::missing)?;
    let id: String = row.get(0);
    let verifier: Zeroizing<String> = Zeroizing::new(row.get(1));
    let request: String = row.get(2);
    let signing_digest: String = row.get(3);
    let workspace: &str = row.get(5);
    let fingerprint: &str = row.get(4);
    let credential = provider.oauth.as_ref().and_then(|oauth| oauth.credential(fingerprint));
    let binding = provider.binding(fingerprint);
    let code = input.code.filter(|code| {
        input.error.is_none()
            && (1..=4096).contains(&code.len())
            && code.bytes().all(|byte| byte.is_ascii_graphic())
    });
    let code = code.map(Zeroizing::new);
    drop(connection);
    let result = if let Some((code, credential)) = code.zip(credential).filter(|_| {
        binding.as_deref() == row.get::<_, Option<&str>>(6)
            && provider.workspaces.iter().any(|allowed| allowed == workspace)
    }) {
        let credential_id = credential.credential_id.clone();
        let provider = provider.clone();
        let callback = redirect(&app, &key);
        tokio::task::spawn_blocking(move || {
            let token = provider
                .oauth
                .as_ref()
                .ok_or("denied")?
                .exchange(&callback, &code, &verifier)
                .map_err(|_| "denied")?;
            provider
                .sign(token, None, &credential_id, &signing_digest, &request)
                .map_err(|_| "failed")
        })
        .await
        .unwrap_or(Err("failed"))
    } else {
        Err("denied")
    };
    let (status, signature) = match result {
        Ok(signature) => ("ready", Some(signature)),
        Err(status) => (status, None),
    };
    app.db.get().await?.execute(
        "UPDATE signing_cloud_csc_authorizations SET status = $2,signature = $3 WHERE id = $1 AND status = 'processing'",
        &[&id,&status,&signature],
    ).await?;
    Ok(Redirect::to("/cloud/csc/return"))
}

pub(super) async fn result(
    State(app): State<Arc<App>>,
    Extension(InvitationOrigin(origin)): Extension<InvitationOrigin>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let hash = token_sha(&headers)?;
    let row = app
        .db
        .get()
        .await?
        .query_opt(
            "SELECT CASE WHEN a.status = 'waiting' AND a.expires_at <= clock_timestamp() THEN 'denied'
                     WHEN a.status = 'processing' AND a.expires_at <= clock_timestamp() THEN 'failed'
                     ELSE a.status END,a.signature,a.request_id
         FROM signing_cloud_csc_authorizations a
         JOIN signing_personal_signatures s ON s.request_id = a.request_id
         JOIN signing_participants p ON p.id = s.participant_id AND p.token_sha = a.invitation_sha
         JOIN signing_envelopes e ON e.id = p.envelope_id
         WHERE a.id = $1 AND a.invitation_sha = $2 AND ($3::text IS NULL OR e.signer_origin = $3)
           AND e.status = 'open' AND e.expires_at > clock_timestamp() AND p.decision IS NULL",
            &[&id, &hash, &origin],
        )
        .await?
        .ok_or_else(Failure::missing)?;
    Ok(Json(
        json!({"status":row.get::<_,&str>(0),"signature":row.get::<_,Option<&str>>(1),"requestId":row.get::<_,&str>(2)}),
    ))
}
