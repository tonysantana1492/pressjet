//! Hosted eID Easy signing. Only a digest leaves the signing server.
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Redirect;
use base64::{Engine, engine::general_purpose::STANDARD};
use deadpool_postgres::Transaction;
use pressjet_pades::{
    Appearance, DigestAlgorithm, PreparedPdf, SignatureOptions, TrustStore, VisibleSignature,
};
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;
use zeroize::Zeroizing;

use super::super::{App, digest, new_id, optional};
use super::{Failure, Result, personal, sessions, token_sha};

pub(super) const PROVIDER: &str = "eid_easy";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ConfigFile {
    origin: String,
    client_id: String,
    secret: String,
    workspaces: Vec<String>,
    assurance_anchors_file: String,
}

pub(crate) struct Config {
    file: ConfigFile,
    trust: TrustStore,
}

impl Config {
    pub(crate) fn read(panel: &str) -> std::result::Result<Option<Self>, String> {
        let Some(path) = optional("PRESSJET_CLOUD_EIDEASY_SIGNING_FILE")? else { return Ok(None) };
        let bytes =
            std::fs::read(path).map_err(|_| "Cannot read the eID Easy signing configuration")?;
        let file: ConfigFile =
            serde_json::from_slice(&bytes).map_err(|_| "Invalid eID Easy signing configuration")?;
        let url = Url::parse(&file.origin).map_err(|_| "Invalid eID Easy signing origin")?;
        let official = url.scheme() == "https"
            && url.port().is_none()
            && matches!(url.host_str(), Some("id.eideasy.com" | "test.eideasy.com"));
        let local = panel.starts_with("http://")
            && url.scheme() == "http"
            && url.host_str() == Some("127.0.0.1");
        if url.origin().ascii_serialization() != file.origin
            || !(official || local)
            || file.client_id.trim().is_empty()
            || file.secret.trim().is_empty()
            || file.workspaces.is_empty()
        {
            return Err("Invalid eID Easy signing origin, credentials or workspaces".into());
        }
        let anchors = std::fs::read(&file.assurance_anchors_file)
            .map_err(|_| "Cannot read eID Easy issuer anchors")?;
        let trust =
            TrustStore::from_bytes(&anchors).map_err(|_| "Invalid eID Easy issuer anchors")?;
        Ok(Some(Self { file, trust }))
    }

    pub(super) fn allows(&self, project: &str) -> bool {
        self.file.workspaces.iter().any(|item| item == project)
    }

    fn post(&self, path: &str, payload: Value) -> Option<Value> {
        let mut body = payload;
        body["client_id"] = json!(self.file.client_id);
        body["secret"] = json!(self.file.secret);
        let body = Zeroizing::new(body.to_string());
        let agent = crate::webhook_transport::agent(Duration::from_secs(12));
        let mut response = agent
            .post(format!("{}{path}", self.file.origin))
            .header("Content-Type", "application/json")
            .send(body.as_bytes())
            .ok()?;
        if response.status().as_u16() != 200 {
            return None;
        }
        let data =
            Zeroizing::new(response.body_mut().with_config().limit(512 * 1024).read_to_vec().ok()?);
        serde_json::from_slice(&data).ok()
    }

    fn authorize(&self, digest: &str, redirect: &str) -> Option<(String, String)> {
        let response=self.post("/api/signatures/prepare-files-for-signing",json!({
            "container_type":"cades","baseline":"T","noemails":true,"signature_redirect":redirect,
            "files":[{"fileName":"agreement.pdf","mimeType":"application/pdf","fileContent":digest}],
        }))?;
        let doc = response["doc_id"].as_str().filter(|item| {
            (1..=128).contains(&item.len())
                && item.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
        })?;
        if response["status"] != "OK" {
            return None;
        }
        let mut hosted =
            Url::parse(&format!("{}/sign_contract_external", self.file.origin)).ok()?;
        hosted
            .query_pairs_mut()
            .append_pair("client_id", &self.file.client_id)
            .append_pair("doc_id", doc);
        Some((doc.to_owned(), hosted.to_string()))
    }

    fn download(&self, doc: &str) -> Option<Vec<u8>> {
        let reply = self.post("/api/signatures/download-signed-file", json!({"doc_id":doc}))?;
        if reply["status"] != "OK" {
            return None;
        }
        let bytes = STANDARD.decode(reply["signed_file_contents"].as_str()?).ok()?;
        if bytes.len() > 65536 || bytes.is_empty() {
            return None;
        }
        Some(bytes)
    }
}

fn cookie_name(secure: bool) -> &'static str {
    if secure { "__Host-pressjet-eid-sign" } else { "pressjet-eid-sign" }
}

fn browser(app: &App, headers: &HeaderMap) -> Result<String> {
    sessions::named_cookie(headers, cookie_name(app.panel_origin.starts_with("https://")))
        .map(|cookie| digest(cookie.as_bytes()))
        .ok_or_else(Failure::missing)
}

pub(super) async fn start(
    State(app): State<Arc<App>>,
    request: Request,
) -> Result<([(header::HeaderName, HeaderValue); 1], Json<Value>)> {
    let secure = sessions::require_panel_origin(&app, request.headers())?;
    let invitation = token_sha(request.headers())?;
    let config = app.hosted_signature.as_ref().ok_or_else(Failure::missing)?;
    let cookie = sessions::named_cookie(request.headers(), cookie_name(secure))
        .map(str::to_owned)
        .map_or_else(new_id, Ok)?;
    let browser = digest(cookie.as_bytes());
    let cookie = HeaderValue::from_str(&format!(
        "{}={cookie}; Path=/; HttpOnly; SameSite=Lax; Max-Age=1800{}",
        cookie_name(secure),
        if secure { "; Secure" } else { "" }
    ))
    .map_err(|_| Failure::internal())?;
    let headers = [(header::SET_COOKIE, cookie)];
    let mut db = app.db.get().await?;
    let tx = db.transaction().await?;
    let row=tx.query_opt(
        "SELECT p.id,e.id,e.project,p.signing_role,p.routing_stage,p.expected_name
         FROM signing_participants p JOIN signing_envelopes e ON e.id=p.envelope_id
         JOIN signing_participant_turns turn ON turn.id=p.id
         WHERE p.token_sha=$1 AND e.certificate_provider='eid_easy' AND e.certificate_policy IS NOT NULL
           AND p.decision IS NULL AND turn.unblocked AND e.status='open' AND e.expires_at>clock_timestamp()
         FOR UPDATE OF e",
        &[&invitation],
    ).await?.ok_or_else(Failure::missing)?;
    let participant: &str = row.get(0);
    let envelope: &str = row.get(1);
    if !config.allows(row.get(2)) {
        return Err(Failure::missing());
    }
    if let Some(current) = tx
        .query_opt(
            "SELECT id,status,provider_url FROM signing_cloud_hosted_signatures
         WHERE participant_id=$1 AND invitation_sha=$2 AND browser_sha=$3
           AND expires_at>clock_timestamp() AND status<>'failed'",
            &[&participant, &invitation, &browser],
        )
        .await?
    {
        let status: &str = current.get(1);
        if status == "starting" {
            return Err(Failure::conflict("hosted_signature_in_progress"));
        }
        return Ok((
            headers,
            Json(
                json!({"id":current.get::<_,&str>(0),"url":current.get::<_,Option<&str>>(2),"status":status}),
            ),
        ));
    }
    if tx.query_opt(
        "SELECT 1 FROM signing_cloud_hosted_signatures
         WHERE participant_id=$1 AND invitation_sha=$2 AND expires_at>clock_timestamp() AND status<>'failed'",
        &[&participant,&invitation],
    ).await?.is_some() {
        return Err(Failure::conflict("hosted_signature_in_progress"));
    }
    let stage: i32 = row.get(4);
    let document = tx
        .query_one(
            "SELECT COALESCE(s.signed_pdf,r.pdf),r.pages FROM signing_envelope_documents d
         JOIN signing_revisions r ON r.id=d.revision_id AND r.project=d.project
         LEFT JOIN signing_participants p ON p.envelope_id=d.envelope_id AND p.routing_stage=$2-1
         LEFT JOIN signing_personal_signatures s ON s.participant_id=p.id
         WHERE d.envelope_id=$1 AND d.position=1 AND ($2=1 OR s.signed_pdf IS NOT NULL)",
            &[&envelope, &stage],
        )
        .await?;
    let fields = super::cloud::signer_fields(&tx, envelope, row.get(3)).await?;
    let [(_, field)] = fields.as_slice() else { return Err(Failure::internal()) };
    let pages: Value = document.get(1);
    let height = pages
        .get(field.page - 1)
        .and_then(|page| page["height"].as_f64())
        .ok_or_else(Failure::internal)?;
    let left = f64::from(field.x);
    let top = height - f64::from(field.y);
    let rect = [left, top - f64::from(field.height), left + f64::from(field.width), top];
    let name: String = row.get(5);
    let options = SignatureOptions {
        field: Some(format!("PressJet-{stage}")),
        name: Some(name.clone()),
        visible: Some(VisibleSignature {
            page: field.page,
            rect,
            appearance: Appearance::Text(vec![name]),
        }),
        ..SignatureOptions::default()
    };
    let original: Vec<u8> = document.get(0);
    let prepared = tokio::task::spawn_blocking(move || {
        pressjet_pades::prepare_signature(&original, &options, 65536)
    })
    .await
    .map_err(|_| Failure::internal())?
    .map_err(|_| Failure::bad("certificate_cannot_prepare"))?;
    let digest = STANDARD.encode(prepared.digest(DigestAlgorithm::Sha256));
    let range = json!(prepared.byte_range());
    let id = new_id()?;
    let state = new_id()?;
    tx.execute(
        "INSERT INTO signing_cloud_hosted_signatures (id,participant_id,invitation_sha,browser_sha,state_sha,prepared_pdf,byte_range,signing_digest)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8)
         ON CONFLICT (participant_id) DO UPDATE SET id=EXCLUDED.id,invitation_sha=EXCLUDED.invitation_sha,browser_sha=EXCLUDED.browser_sha,
           state_sha=EXCLUDED.state_sha,prepared_pdf=EXCLUDED.prepared_pdf,byte_range=EXCLUDED.byte_range,
           signing_digest=EXCLUDED.signing_digest,status='starting',doc_id=NULL,provider_url=NULL,expires_at=EXCLUDED.expires_at,
           next_check_at=EXCLUDED.next_check_at,certificate=NULL",
        &[&id,&participant,&invitation,&browser,&super::super::digest(state.as_bytes()),&prepared.as_bytes(),&range,&digest],
    ).await?;
    tx.commit().await?;
    drop(db);
    let redirect = format!("{}/cloud/eid-sign/callback?state={state}", app.panel_origin);
    let exchange = app.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        exchange.hosted_signature.as_ref()?.authorize(&digest, &redirect)
    })
    .await
    .map_err(|_| Failure::internal())?;
    let result = app.db.get().await?;
    if let Some((doc, url)) = outcome {
        result.execute("UPDATE signing_cloud_hosted_signatures SET status='waiting',doc_id=$2,provider_url=$3 WHERE id=$1 AND status='starting'",
            &[&id,&doc,&url]).await?;
        Ok((headers, Json(json!({"id":id,"url":url,"status":"waiting"}))))
    } else {
        result.execute("UPDATE signing_cloud_hosted_signatures SET status='failed',prepared_pdf=''::bytea WHERE id=$1",&[&id]).await?;
        Err(Failure::new(StatusCode::BAD_GATEWAY, "hosted_signature_unavailable"))
    }
}

#[derive(Deserialize)]
pub(super) struct Callback {
    state: String,
}

pub(super) async fn callback(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    Query(input): Query<Callback>,
) -> Result<Redirect> {
    let browser = browser(&app, &headers)?;
    if !sessions::token_is_well_formed(&input.state) {
        return Err(Failure::missing());
    }
    if app.db.get().await?.execute(
        "UPDATE signing_cloud_hosted_signatures SET status='returned'
           WHERE state_sha=$1 AND browser_sha=$2 AND status='waiting' AND expires_at>clock_timestamp()",
        &[&digest(input.state.as_bytes()),&browser],
    ).await?!=1 {
        return Err(Failure::missing());
    }
    Ok(Redirect::to("/cloud/eid/return"))
}

pub(super) async fn result(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let invitation = token_sha(&headers)?;
    let browser = browser(&app, &headers)?;
    let row=app.db.get().await?.query_opt(
        "UPDATE signing_cloud_hosted_signatures a SET status='processing',next_check_at=clock_timestamp()+interval '40 seconds'
         FROM signing_participants p JOIN signing_envelopes e ON e.id=p.envelope_id
         WHERE a.id=$1 AND a.invitation_sha=$2 AND a.browser_sha=$3 AND a.participant_id=p.id AND p.token_sha=$2
           AND p.decision IS NULL AND e.status='open' AND e.expires_at>clock_timestamp() AND a.expires_at>clock_timestamp()
           AND a.status IN ('returned','processing') AND a.next_check_at<=clock_timestamp()
         RETURNING a.doc_id,a.prepared_pdf,a.byte_range,p.expected_name,e.certificate_policy,e.project,a.next_check_at::text",
        &[&id,&invitation,&browser],
    ).await?;
    if let Some(row) = row {
        let doc: String = row.get(0);
        let bytes: Vec<u8> = row.get(1);
        let range: [usize; 4] =
            serde_json::from_value(row.get(2)).map_err(|_| Failure::internal())?;
        let signer: String = row.get(3);
        let qualified = row.get::<_, &str>(4) == "qualified";
        let project: String = row.get(5);
        let lease: &str = row.get(6);
        let exchange = app.clone();
        let result = tokio::task::spawn_blocking(move || {
            let config =
                exchange.hosted_signature.as_ref().filter(|provider| provider.allows(&project))?;
            let cms = config.download(&doc)?;
            Some(PreparedPdf::resume_unsigned(bytes, range).and_then(|prepared| {
                pressjet_pades::assurance::finish_hosted_signature(
                    prepared,
                    &cms,
                    &signer,
                    &config.trust,
                    qualified,
                )
            }))
        })
        .await
        .map_err(|_| Failure::internal())?;
        let db = app.db.get().await?;
        match result {
            Some(Ok((pdf, certificate))) => {
                db.execute(
                    "UPDATE signing_cloud_hosted_signatures SET status='ready',prepared_pdf=$2,certificate=$3
                     WHERE id=$1 AND status='processing' AND next_check_at::text=$4",
                    &[&id,&pdf,&certificate,&lease]).await?;
            }
            Some(Err(_)) => {
                db.execute(
                    "UPDATE signing_cloud_hosted_signatures SET status='failed',prepared_pdf=''::bytea
                     WHERE id=$1 AND status='processing' AND next_check_at::text=$2",
                    &[&id,&lease]).await?;
            }
            None => {
                db.execute(
                    "UPDATE signing_cloud_hosted_signatures SET status='returned',next_check_at=clock_timestamp()+interval '3 seconds'
                     WHERE id=$1 AND status='processing' AND next_check_at::text=$2",
                    &[&id,&lease]).await?;
            }
        }
    }
    let row=app.db.get().await?.query_opt(
        "SELECT a.status FROM signing_cloud_hosted_signatures a JOIN signing_participants p ON p.id=a.participant_id
         WHERE a.id=$1 AND a.invitation_sha=$2 AND a.browser_sha=$3 AND p.token_sha=$2 AND a.expires_at>clock_timestamp()",
        &[&id,&invitation,&browser],
    ).await?.ok_or_else(Failure::missing)?;
    Ok(Json(json!({"id":id,"status":row.get::<_,&str>(0)})))
}

pub(super) async fn complete(
    tx: &Transaction<'_>,
    participant: &str,
    id: &str,
    browser: &str,
    name: &str,
) -> Result<Value> {
    let row=tx.query_opt(
        "DELETE FROM signing_cloud_hosted_signatures a USING signing_participants p, signing_envelopes e
         WHERE a.id=$1 AND a.participant_id=$2 AND a.status='ready' AND a.browser_sha=$3
           AND a.expires_at>clock_timestamp() AND p.id=a.participant_id AND p.token_sha=a.invitation_sha
           AND p.expected_name=$4 AND e.id=p.envelope_id AND e.certificate_provider='eid_easy'
         RETURNING a.prepared_pdf,a.certificate,a.signing_digest,e.certificate_policy",
        &[&id,&participant,&browser,&name],
    ).await?.ok_or_else(||Failure::conflict("approved_certificate_authorization_required"))?;
    let pdf: &[u8] = row.get(0);
    let certificate: &[u8] = row.get(1);
    let signing_digest: &str = row.get(2);
    let hash = digest(pdf);
    let pin = digest(certificate);
    tx.execute(
        "INSERT INTO signing_personal_signatures(participant_id,request_id,signer_name,certificate,chain,prepared_pdf,checkpoint,signing_digest,signed_pdf,signed_sha)
         VALUES ($1,$2,$3,$4,'[]',''::bytea,'{}',$5,$6,$7)",
        &[&participant,&id,&name,&certificate,&signing_digest,&pdf,&hash],
    ).await?;
    tx.execute(
        "UPDATE signing_participants SET certificate_sha=$2 WHERE id=$1",
        &[&participant, &pin],
    )
    .await?;
    personal::prune_previous(tx, participant).await?;
    Ok(json!({"sha256":pin,"signedPdfSha256":hash,"digest":signing_digest,
        "algorithm":"cms-detached-sha256","providerAuthorization":{"id":id,"provider":PROVIDER,"policy":row.get::<_,&str>(3)}}))
}

pub(super) fn browser_for_decision(app: &App, headers: &HeaderMap) -> Option<String> {
    browser(app, headers).ok()
}
